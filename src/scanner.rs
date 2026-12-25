//! Finding caches (parallel directory walk) and measuring them (parallel `du`).

use crate::config::Config;
use crate::model::{Entry, Project, Scope, Snapshot, disk_info, home, now, path_id};
use crate::rules::{Category, Meta, NativeRule, RuleSet, Safety};
use parking_lot::Mutex;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, Default)]
pub struct SizeInfo {
    pub bytes: u64,
    pub files: u64,
    pub newest: i64,
}

impl SizeInfo {
    fn add(mut self, o: SizeInfo) -> SizeInfo {
        self.bytes += o.bytes;
        self.files += o.files;
        self.newest = self.newest.max(o.newest);
        self
    }
}

/// Disk usage of a directory tree: allocated blocks, hard links counted once, symlinks not followed.
pub fn dir_size(path: &Path) -> SizeInfo {
    let seen = Mutex::new(HashSet::new());
    size_rec(path, &seen)
}

fn size_rec(dir: &Path, seen: &Mutex<HashSet<(u64, u64)>>) -> SizeInfo {
    let Ok(rd) = fs::read_dir(dir) else { return SizeInfo::default() };
    let mut acc = SizeInfo::default();
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        // DirEntry::metadata does not follow symlinks on unix.
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            acc.bytes += md.blocks() * 512;
            dirs.push(e.path());
            continue;
        }
        if md.nlink() > 1 && !seen.lock().insert((md.dev(), md.ino())) {
            continue;
        }
        acc.bytes += md.blocks() * 512;
        acc.files += 1;
        acc.newest = acc.newest.max(md.mtime());
    }
    let sub = dirs.par_iter().map(|d| size_rec(d, seen)).reduce(SizeInfo::default, SizeInfo::add);
    acc.add(sub)
}

/// A directory recognised as a cache, before it is measured.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub rule: &'static str,
    pub label: String,
    pub category: Category,
    pub scope: Scope,
    pub safety: Safety,
    pub project: Option<PathBuf>,
    pub hint: Option<String>,
    pub keep_root: bool,
}

impl Candidate {
    fn global(m: &Meta, path: PathBuf) -> Self {
        Candidate {
            path,
            rule: m.id,
            label: m.label.to_string(),
            category: m.category,
            scope: Scope::Global,
            safety: m.safety,
            project: None,
            hint: m.hint.map(str::to_string),
            keep_root: true,
        }
    }

    fn in_project(m: &Meta, path: PathBuf, project: Option<PathBuf>) -> Self {
        Candidate { scope: Scope::Project, project, keep_root: false, ..Candidate::global(m, path) }
    }

    pub fn measure(self, prev: Option<&Entry>) -> Entry {
        let s = dir_size(&self.path);
        self.sized(s, prev)
    }

    fn sized(self, s: SizeInfo, prev: Option<&Entry>) -> Entry {
        let t = now();
        Entry {
            id: path_id(&self.path),
            path: self.path,
            rule: self.rule.to_string(),
            label: self.label,
            category: self.category,
            scope: self.scope,
            safety: self.safety,
            project: self.project,
            size: s.bytes,
            files: s.files,
            newest: s.newest,
            scanned_at: t,
            first_seen: prev.map(|p| p.first_seen).unwrap_or(t),
            last_seen: t,
            hint: self.hint,
            keep_root: self.keep_root,
        }
    }
}

pub fn global_candidates(rules: &RuleSet, cfg: &Config) -> Vec<Candidate> {
    let h = home();
    let mut out = Vec::new();
    for g in rules.globals() {
        for (path, child) in g.locate(&h) {
            let mut c = Candidate::global(&g.meta, path);
            if let Some(name) = child {
                c.label = format!("{} · {name}", g.meta.label);
                c.keep_root = false;
            }
            out.push(c);
        }
    }
    for x in &cfg.extra {
        let p = crate::model::expand_tilde(&x.path);
        if p.is_dir() {
            let label = x.label.clone().unwrap_or_else(|| crate::model::pretty_path(&p));
            let custom = Meta { id: CUSTOM_RULE, label: "", category: Category::Other, safety: Safety::Safe, hint: None };
            out.push(Candidate { label, ..Candidate::global(&custom, p) });
        }
    }
    out
}

/// Rule id of the caches the user added in the config.
const CUSTOM_RULE: &str = "custom";

/// What the tools themselves report (Docker images, build cache ...).
fn native_entries(rules: &RuleSet, prev: &HashMap<&Path, &Entry>) -> Vec<Entry> {
    NativeRule::measure_all(rules.natives())
        .into_iter()
        .map(|(r, bytes)| {
            let path = PathBuf::from(format!("{}:{}", r.bin, r.meta.id));
            let prev = prev.get(path.as_path()).copied();
            let c = Candidate { scope: Scope::Native, ..Candidate::global(&r.meta, path) };
            c.sized(SizeInfo { bytes, ..SizeInfo::default() }, prev)
        })
        .collect()
}

/// Places inside a root that are never walked: other file systems (disk images, network shares) and
/// `~/OrbStack`, where OrbStack shows the live files of containers and volumes.
fn off_limits(home: &Path) -> Vec<PathBuf> {
    let mut v = mount_points();
    v.push(home.join("OrbStack"));
    v
}

#[cfg(target_os = "macos")]
fn mount_points() -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) }.max(0) as usize;
    let mut buf: Vec<libc::statfs> = Vec::with_capacity(count + 8);
    let bytes = (buf.capacity() * std::mem::size_of::<libc::statfs>()) as libc::c_int;
    // SAFETY: the kernel fills at most `bytes` bytes and returns how many entries it wrote.
    unsafe {
        let n = libc::getfsstat(buf.as_mut_ptr(), bytes, libc::MNT_NOWAIT).max(0) as usize;
        buf.set_len(n.min(buf.capacity()));
    }
    buf.iter()
        .map(|s| {
            // SAFETY: f_mntonname is a NUL-terminated string.
            let name = unsafe { std::ffi::CStr::from_ptr(s.f_mntonname.as_ptr()) };
            PathBuf::from(std::ffi::OsStr::from_bytes(name.to_bytes()))
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn mount_points() -> Vec<PathBuf> {
    vec![]
}

/// Bundle-like directories that are never worth walking into.
const SKIP_SUFFIXES: &[&str] = &[
    ".app",
    ".photoslibrary",
    ".musiclibrary",
    ".tvlibrary",
    ".fcpbundle",
    ".imovielibrary",
    ".xcarchive",
    ".dSYM",
    ".vmwarevm",
    ".utm",
    ".pvm",
];

/// Where devblob may look for project caches. The walk, the file watcher and the check right before a
/// delete all ask here, so none of them can reach what another one avoids.
pub struct Limits {
    home: PathBuf,
    roots: Vec<PathBuf>,
    skip_paths: HashSet<PathBuf>,
    skip_names: HashSet<String>,
}

impl Limits {
    pub fn new(rules: &RuleSet, cfg: &Config) -> Self {
        let home = home();
        let mut skip_paths: HashSet<PathBuf> = cfg.exclude_paths().into_iter().collect();
        skip_paths.extend(rules.global_paths(&home));
        skip_paths.extend(off_limits(&home));
        Limits { home, roots: cfg.root_paths(), skip_paths, skip_names: cfg.exclude_names().into_iter().collect() }
    }

    fn blocks(&self, parent: &Path, name: &str) -> bool {
        name == ".git"
            // Hidden folders right under $HOME are tool homes (~/.cargo, ~/.npm ...); global rules cover them.
            || parent == self.home && name.starts_with('.')
            || self.skip_names.contains(name)
            || SKIP_SUFFIXES.iter().any(|s| name.ends_with(s))
            || self.skip_paths.contains(&parent.join(name))
    }

    /// Could a walk from one of the roots arrive at `p`?
    pub fn allows(&self, p: &Path) -> bool {
        self.roots.iter().any(|root| {
            let Ok(below) = p.strip_prefix(root) else { return false };
            let mut at = root.clone();
            below.components().all(|c| {
                let ok = !self.blocks(&at, &c.as_os_str().to_string_lossy());
                at.push(c);
                ok
            })
        })
    }
}

struct Walker<'a> {
    rules: &'a RuleSet,
    limits: Limits,
    max_depth: usize,
    found: Mutex<Vec<Candidate>>,
    projects: Mutex<HashMap<PathBuf, bool>>,
}

impl Walker<'_> {
    fn walk(&self, dir: &Path, depth: usize, git_root: Option<&Path>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut names = HashSet::new();
        let mut subdirs = Vec::new();
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                subdirs.push(name.clone());
            }
            names.insert(name);
        }

        if depth > 0
            && let Some(cr) = self.rules.match_content(&names)
        {
            let project = git_root.map(Path::to_path_buf).or_else(|| dir.parent().map(Path::to_path_buf));
            self.found.lock().push(Candidate::in_project(&cr.meta, dir.to_path_buf(), project));
            return;
        }
        let dir_name = dir.file_name().unwrap_or_default().to_string_lossy();

        let is_git = names.contains(".git");
        if is_git {
            self.projects.lock().insert(dir.to_path_buf(), true);
        }
        let here_git = if is_git { Some(dir) } else { git_root };

        subdirs.par_iter().for_each(|name| {
            if self.limits.blocks(dir, name) {
                return;
            }
            let child = dir.join(name);
            if let Some(rule) = self.rules.match_project(name, &dir_name, &names) {
                // A directory named `build` that is itself a repository is not a cache.
                if !child.join(".git").exists() {
                    let project = here_git.map(Path::to_path_buf).unwrap_or_else(|| dir.to_path_buf());
                    if here_git.is_none() {
                        self.projects.lock().entry(project.clone()).or_insert(false);
                    }
                    self.found.lock().push(Candidate::in_project(&rule.meta, child, Some(project)));
                    return;
                }
            }
            if depth < self.max_depth {
                self.walk(&child, depth + 1, here_git);
            }
        });
    }
}

pub struct Discovery {
    pub candidates: Vec<Candidate>,
    pub projects: Vec<(PathBuf, bool)>,
}

/// Walk the configured roots and collect every cache directory, plus the projects they belong to.
pub fn discover(rules: &RuleSet, cfg: &Config) -> Discovery {
    let w = Walker {
        rules,
        limits: Limits::new(rules, cfg),
        max_depth: cfg.max_depth,
        found: Mutex::new(Vec::new()),
        projects: Mutex::new(HashMap::new()),
    };
    w.limits.roots.par_iter().for_each(|r| {
        if r.is_dir() {
            w.walk(r, 0, None);
        }
    });
    let mut candidates = w.found.into_inner();
    candidates.extend(global_candidates(rules, cfg));
    // Overlapping roots may find the same directory twice.
    let mut seen = HashSet::new();
    candidates.retain(|c| seen.insert(c.path.clone()));
    Discovery { candidates, projects: w.projects.into_inner().into_iter().collect() }
}

/// Is `dir` a cache directory on its own? Used by the file watcher for new directories.
pub fn probe(rules: &RuleSet, limits: &Limits, dir: &Path) -> Option<Candidate> {
    let name = dir.file_name()?.to_string_lossy().to_string();
    let parent = dir.parent()?;
    if !dir.is_dir() || dir.join(".git").exists() || !limits.allows(dir) {
        return None;
    }
    let git_root = parent.ancestors().find(|a| a.join(".git").exists()).map(Path::to_path_buf);
    if rules.is_candidate_name(&name) {
        let siblings: HashSet<String> = fs::read_dir(parent).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        let parent_name = parent.file_name().unwrap_or_default().to_string_lossy();
        if let Some(rule) = rules.match_project(&name, &parent_name, &siblings) {
            let project = git_root.unwrap_or_else(|| parent.to_path_buf());
            return Some(Candidate::in_project(&rule.meta, dir.to_path_buf(), Some(project)));
        }
    }
    let children: HashSet<String> = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    let cr = rules.match_content(&children)?;
    Some(Candidate::in_project(&cr.meta, dir.to_path_buf(), Some(git_root.unwrap_or_else(|| parent.to_path_buf()))))
}

/// Re-check that a path still is what it was recorded as, right before deleting it.
pub fn still_matches(rules: &RuleSet, e: &Entry) -> bool {
    if !e.path.is_dir() || e.path.join(".git").exists() {
        return false;
    }
    match e.scope {
        // The state file may come from an older version whose rules were wider, and a toolchain that
        // was idle at scan time may be the active one now: ask today's rules.
        Scope::Global if e.rule == CUSTOM_RULE => Config::load().extra.iter().any(|x| crate::model::expand_tilde(&x.path) == e.path),
        Scope::Global => rules
            .globals()
            .filter(|g| g.meta.id == e.rule && g.meta.safety != Safety::ReportOnly)
            .any(|g| g.locate(&home()).iter().any(|(p, _)| *p == e.path)),
        Scope::Project => probe(rules, &Limits::new(rules, &Config::load()), &e.path).is_some_and(|c| c.safety != Safety::ReportOnly),
        Scope::Native => false,
    }
}

/// Full scan: discover, measure everything in parallel, keep history from the previous snapshot.
pub fn full_scan(rules: &RuleSet, cfg: &Config, prev: &Snapshot) -> Snapshot {
    let started = Instant::now();
    let d = discover(rules, cfg);
    let prev_by_path: HashMap<&Path, &Entry> = prev.entries.iter().map(|e| (e.path.as_path(), e)).collect();
    let (mut entries, native): (Vec<Entry>, Vec<Entry>) = rayon::join(
        || {
            let measured = d.candidates.into_par_iter().map(|c| {
                let p = prev_by_path.get(c.path.as_path()).copied();
                c.measure(p)
            });
            measured.collect()
        },
        || native_entries(rules, &prev_by_path),
    );
    entries.extend(native);
    entries.retain(|e| e.size >= cfg.min_size);
    entries.sort_by(|a, b| b.size.cmp(&a.size));

    let t = now();
    let projects: Vec<Project> = d
        .projects
        .into_par_iter()
        .map(|(path, git)| Project {
            name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            git_size: if git { dir_size(&path.join(".git")).bytes } else { 0 },
            git,
            path,
            last_seen: t,
        })
        .collect();

    Snapshot {
        version: Snapshot::VERSION,
        entries,
        projects,
        disk: disk_info(&home()),
        last_full_scan: t,
        scan_duration_ms: started.elapsed().as_millis() as u64,
        scanning: false,
        reclaimed_total: prev.reclaimed_total,
        updated_at: t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("devblob-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_project_caches_and_ignores_lookalikes() {
        let root = tmp("walk");
        let rs = root.join("rusty");
        fs::create_dir_all(rs.join(".git")).unwrap();
        fs::write(rs.join("Cargo.toml"), "[package]").unwrap();
        fs::create_dir_all(rs.join("target/debug")).unwrap();
        fs::write(rs.join("target/debug/blob"), vec![0u8; 50_000]).unwrap();
        let js = root.join("web");
        fs::create_dir_all(js.join("node_modules/a/node_modules/b")).unwrap();
        fs::write(js.join("package.json"), "{}").unwrap();
        let docs = root.join("docs");
        fs::create_dir_all(docs.join("build")).unwrap(); // no marker → not a cache
        let cm = root.join("cpp");
        fs::write(cm.join("CMakeLists.txt").tap_mkdir(), "").unwrap();
        fs::create_dir_all(cm.join("xbuild/Release")).unwrap();
        fs::write(cm.join("xbuild/Release/CMakeCache.txt"), "").unwrap();

        let cfg = Config { roots: vec![root.display().to_string()], exclude: vec![], min_size: 0, ..Config::default() };
        let d = discover(&RuleSet::new(), &cfg);
        let mut found: Vec<String> = d
            .candidates
            .iter()
            .filter(|c| c.scope == Scope::Project)
            .map(|c| c.path.strip_prefix(&root).unwrap().display().to_string())
            .collect();
        found.sort();
        assert_eq!(found, vec!["cpp/xbuild/Release", "rusty/target", "web/node_modules"]);
        let t = d.candidates.iter().find(|c| c.rule == "rust-target").unwrap();
        assert_eq!(t.project.as_deref(), Some(rs.as_path()));
        assert!(dir_size(&rs.join("target")).bytes >= 50_000);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_watcher_cannot_go_where_the_walk_does_not() {
        let h = home();
        let roots = vec![h.display().to_string()];
        let cfg = Config { roots, exclude: vec!["~/work/secret".into(), "vendor".into()], ..Config::default() };
        let l = Limits::new(&RuleSet::new(), &cfg);
        assert!(l.allows(&h.join("work/app/node_modules")));
        for p in [
            ".vscode/extensions/x/node_modules",
            "work/secret/app/target",
            "work/app/vendor/x/node_modules",
            "OrbStack/docker/volumes/v/node_modules",
            "work/My.app/node_modules",
        ] {
            assert!(!l.allows(&h.join(p)), "{p}");
        }
        assert!(!l.allows(Path::new("/opt/x/target")));
    }

    trait TapMkdir {
        fn tap_mkdir(self) -> Self;
    }
    impl TapMkdir for PathBuf {
        fn tap_mkdir(self) -> Self {
            fs::create_dir_all(self.parent().unwrap()).unwrap();
            self
        }
    }
}

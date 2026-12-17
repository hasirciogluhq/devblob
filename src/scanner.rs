//! Finding caches (parallel directory walk) and measuring them (parallel `du`).

use crate::config::Config;
use crate::model::{Entry, Project, Scope, Snapshot, disk_info, home, now, path_id};
use crate::rules::{Category, GlobalMode, RuleSet, Safety};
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
    pub fn measure(self, prev: Option<&Entry>) -> Entry {
        let s = dir_size(&self.path);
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
    for g in &rules.globals {
        for rel in g.paths {
            let p = h.join(rel);
            if !p.is_dir() {
                continue;
            }
            match g.mode {
                GlobalMode::Whole => out.push(Candidate {
                    path: p,
                    rule: g.id,
                    label: g.label.to_string(),
                    category: g.category,
                    scope: Scope::Global,
                    safety: g.safety,
                    project: None,
                    hint: g.hint.map(str::to_string),
                    keep_root: true,
                }),
                GlobalMode::EachChild(active) => {
                    let mut keep: Vec<String> = active.map(|f| f(&h)).unwrap_or_default();
                    let Ok(rd) = fs::read_dir(&p) else { continue };
                    // Anything a symlink points at is in use (`stable-…` → `1.100.1-…`).
                    if let Ok(rd2) = fs::read_dir(&p) {
                        for e in rd2.flatten() {
                            if let Ok(t) = fs::read_link(e.path())
                                && let Some(n) = t.file_name()
                            {
                                keep.push(n.to_string_lossy().to_string());
                            }
                        }
                    }
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name.starts_with('.') || !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                            continue;
                        }
                        if keep.iter().any(|k| *k == name || name.starts_with(&format!("{k}-"))) {
                            continue;
                        }
                        out.push(Candidate {
                            path: e.path(),
                            rule: g.id,
                            label: format!("{} · {name}", g.label),
                            category: g.category,
                            scope: Scope::Global,
                            safety: g.safety,
                            project: None,
                            hint: g.hint.map(str::to_string),
                            keep_root: false,
                        });
                    }
                }
            }
        }
    }
    for x in &cfg.extra {
        let p = crate::model::expand_tilde(&x.path);
        if p.is_dir() {
            out.push(Candidate {
                path: p.clone(),
                rule: "custom",
                label: x.label.clone().unwrap_or_else(|| crate::model::pretty_path(&p)),
                category: Category::Other,
                scope: Scope::Global,
                safety: Safety::Safe,
                project: None,
                hint: None,
                keep_root: true,
            });
        }
    }
    out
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

struct Walker<'a> {
    rules: &'a RuleSet,
    home: PathBuf,
    skip_paths: HashSet<PathBuf>,
    skip_names: HashSet<String>,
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
            self.found.lock().push(Candidate {
                path: dir.to_path_buf(),
                rule: cr.id,
                label: cr.label.to_string(),
                category: cr.category,
                scope: Scope::Project,
                safety: Safety::Safe,
                project,
                hint: None,
                keep_root: false,
            });
            return;
        }

        let is_git = names.contains(".git");
        if is_git {
            self.projects.lock().insert(dir.to_path_buf(), true);
        }
        let here_git = if is_git { Some(dir) } else { git_root };

        subdirs.par_iter().for_each(|name| {
            if name == ".git" {
                return;
            }
            let child = dir.join(name);
            if self.skip_names.contains(name) || self.skip_paths.contains(&child) || SKIP_SUFFIXES.iter().any(|s| name.ends_with(s)) {
                return;
            }
            // Hidden folders right under $HOME are tool homes (~/.cargo, ~/.npm ...); global rules cover them.
            if dir == self.home && name.starts_with('.') {
                return;
            }
            if let Some(rule) = self.rules.match_project(name, &names) {
                // A directory named `build` that is itself a repository is not a cache.
                if !child.join(".git").exists() {
                    let project = here_git.map(Path::to_path_buf).unwrap_or_else(|| dir.to_path_buf());
                    if here_git.is_none() {
                        self.projects.lock().entry(project.clone()).or_insert(false);
                    }
                    self.found.lock().push(Candidate {
                        path: child,
                        rule: rule.id,
                        label: rule.label.to_string(),
                        category: rule.category,
                        scope: Scope::Project,
                        safety: rule.safety,
                        project: Some(project),
                        hint: rule.hint.map(str::to_string),
                        keep_root: false,
                    });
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
    let h = home();
    let mut skip_paths: HashSet<PathBuf> = cfg.exclude_paths().into_iter().collect();
    skip_paths.extend(rules.global_paths(&h));
    let w = Walker {
        rules,
        home: h,
        skip_paths,
        skip_names: cfg.exclude_names().into_iter().collect(),
        max_depth: cfg.max_depth,
        found: Mutex::new(Vec::new()),
        projects: Mutex::new(HashMap::new()),
    };
    let roots = cfg.root_paths();
    roots.par_iter().for_each(|r| {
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
pub fn probe(rules: &RuleSet, dir: &Path) -> Option<Candidate> {
    let name = dir.file_name()?.to_string_lossy().to_string();
    let parent = dir.parent()?;
    if !dir.is_dir() || dir.join(".git").exists() {
        return None;
    }
    let git_root = parent.ancestors().find(|a| a.join(".git").exists()).map(Path::to_path_buf);
    if rules.is_candidate_name(&name) {
        let siblings: HashSet<String> = fs::read_dir(parent).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        if let Some(rule) = rules.match_project(&name, &siblings) {
            return Some(Candidate {
                path: dir.to_path_buf(),
                rule: rule.id,
                label: rule.label.to_string(),
                category: rule.category,
                scope: Scope::Project,
                safety: rule.safety,
                project: Some(git_root.unwrap_or_else(|| parent.to_path_buf())),
                hint: rule.hint.map(str::to_string),
                keep_root: false,
            });
        }
    }
    let children: HashSet<String> = fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    let cr = rules.match_content(&children)?;
    Some(Candidate {
        path: dir.to_path_buf(),
        rule: cr.id,
        label: cr.label.to_string(),
        category: cr.category,
        scope: Scope::Project,
        safety: Safety::Safe,
        project: Some(git_root.unwrap_or_else(|| parent.to_path_buf())),
        hint: None,
        keep_root: false,
    })
}

/// Re-check that a path still is what it was recorded as, right before deleting it.
pub fn still_matches(rules: &RuleSet, e: &Entry) -> bool {
    if !e.path.is_dir() || e.path.join(".git").exists() {
        return false;
    }
    if e.scope == Scope::Global {
        return true; // fixed, known locations
    }
    match probe(rules, &e.path) {
        Some(c) => c.rule == e.rule || rules.project(&e.rule).is_some() || rules.content(&e.rule).is_some(),
        None => false,
    }
}

/// Full scan: discover, measure everything in parallel, keep history from the previous snapshot.
pub fn full_scan(rules: &RuleSet, cfg: &Config, prev: &Snapshot) -> Snapshot {
    let started = Instant::now();
    let d = discover(rules, cfg);
    let prev_by_path: HashMap<&Path, &Entry> = prev.entries.iter().map(|e| (e.path.as_path(), e)).collect();
    let mut entries: Vec<Entry> = d
        .candidates
        .into_par_iter()
        .map(|c| {
            let p = prev_by_path.get(c.path.as_path()).copied();
            c.measure(p)
        })
        .filter(|e| e.size >= cfg.min_size)
        .collect();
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

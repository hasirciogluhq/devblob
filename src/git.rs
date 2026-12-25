//! What is not committed and not pushed, for every repository on the disk.
//!
//! The scanner already walks past every `.git`; this module asks git about each one and keeps the
//! answers in `git.json`. The working tree part (`git status`) is refreshed when files change. The
//! commit part is cached under a key made of every ref, so it is only recomputed after a commit,
//! fetch or push. devblob only reads: it never writes to a repository.
//! It also never runs the programs a repository names in its own config.

use crate::config::git_path;
use crate::model::now;
use crate::util::{run, which};
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const GIT_TIMEOUT: Duration = Duration::from_secs(20);
/// Changed files and commits remembered per repository; the counts are always complete.
const MAX_FILES: usize = 50;
const MAX_COMMITS: &str = "-20";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoKind {
    #[default]
    Repo,
    Submodule,
    Worktree,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Two letters like `git status --short`: index state, then working tree state.
    pub code: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub hash: String,
    pub time: i64,
    pub subject: String,
}

/// The working tree: everything `git status` knows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tree {
    /// Empty when HEAD is detached.
    pub branch: String,
    pub head: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// Files with any change; a file both staged and modified counts once here.
    pub changed: u32,
    pub staged: u32,
    pub modified: u32,
    pub untracked: u32,
    pub conflicts: u32,
    pub stashes: u32,
    pub files: Vec<Change>,
}

/// The commits: what exists only on this Mac.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Commits {
    /// Every ref and remote, hashed. Same key, same answer.
    key: String,
    pub has_remote: bool,
    /// Commits on any local branch that no remote has.
    pub unpushed: u32,
    pub list: Vec<Commit>,
    pub last: Option<Commit>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Repo {
    pub path: PathBuf,
    pub name: String,
    pub kind: RepoKind,
    /// Where git keeps this repository's HEAD and index (`.git`, `../.git/modules/x`, ...).
    pub git_dir: PathBuf,
    /// Where the refs live: the main repository's for a linked worktree, else the same as `git_dir`.
    pub common_dir: PathBuf,
    pub tree: Tree,
    pub commits: Commits,
    pub error: Option<String>,
}

impl Repo {
    pub fn needs_attention(&self) -> bool {
        self.error.is_some() || self.tree.changed > 0 || self.commits.unpushed > 0 || self.tree.stashes > 0
    }

    pub fn branch_label(&self) -> String {
        match (self.tree.branch.as_str(), self.tree.head.as_str()) {
            ("", h) => format!("detached {}", h.get(..7).unwrap_or(h)),
            (b, _) => b.to_string(),
        }
    }

    pub fn last_time(&self) -> i64 {
        self.commits.last.as_ref().map_or(0, |c| c.time)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GitSnapshot {
    pub version: u32,
    pub repos: Vec<Repo>,
    pub scanned_at: i64,
    pub duration_ms: u64,
}

impl GitSnapshot {
    const VERSION: u32 = 2;

    pub fn load() -> GitSnapshot {
        std::fs::read(git_path())
            .ok()
            .and_then(|b| serde_json::from_slice::<GitSnapshot>(&b).ok())
            .filter(|s| s.version == Self::VERSION)
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        crate::store::write_atomic(&git_path(), &serde_json::to_vec(self)?)
    }

    /// Analyze exactly these repositories, reusing cached commit data where nothing moved.
    pub fn scan(paths: &[PathBuf], prev: &GitSnapshot) -> GitSnapshot {
        let started = Instant::now();
        let old: HashMap<&Path, &Repo> = prev.repos.iter().map(|r| (r.path.as_path(), r)).collect();
        let repos = paths.par_iter().filter_map(|p| analyze(p, old.get(p.as_path()).copied())).collect();
        let mut s = GitSnapshot { version: Self::VERSION, repos, scanned_at: now(), duration_ms: started.elapsed().as_millis() as u64 };
        s.sort();
        s
    }

    /// Re-analyze `dirty`, drop what is gone, leave the rest. Returns whether anything changed.
    pub fn refresh(&mut self, dirty: &HashSet<PathBuf>) -> bool {
        let old: HashMap<&Path, &Repo> = self.repos.iter().map(|r| (r.path.as_path(), r)).collect();
        let fresh: Vec<(&PathBuf, Option<Repo>)> = dirty.par_iter().map(|p| (p, analyze(p, old.get(p.as_path()).copied()))).collect();
        let changed = fresh.iter().any(|(p, r)| old.get(p.as_path()).copied() != r.as_ref());
        if changed {
            let fresh: Vec<Repo> = fresh.into_iter().filter_map(|(_, r)| r).collect();
            self.repos.retain(|r| !dirty.contains(&r.path));
            self.repos.extend(fresh);
            self.sort();
        }
        changed
    }

    /// Repositories a file system event touches: the innermost one holding the file, or every one
    /// whose git data moved (a submodule's lives inside its parent's `.git`).
    pub fn touched_by(&self, p: &Path) -> Vec<PathBuf> {
        // A bare repository with worktrees has no `.git` in its path.
        let bare = || self.repos.iter().find_map(|r| p.strip_prefix(&r.common_dir).ok()).map(Path::to_path_buf);
        if let Some(inside) = after_git_dir(p).or_else(bare) {
            if !is_state_file(&inside) {
                return vec![];
            }
            // A push from one worktree moves the refs of all of them.
            let shared = inside.components().any(|c| ["refs", "packed-refs", "config"].iter().any(|n| c.as_os_str() == *n));
            let moved = |r: &&Repo| p.starts_with(&r.git_dir) || shared && p.starts_with(&r.common_dir);
            let hit: Vec<_> = self.repos.iter().filter(moved).map(|r| r.path.clone()).collect();
            if hit.is_empty() {
                // `git init` or `git clone` just happened.
                let root = p.ancestors().find(|a| a.file_name().is_some_and(|n| n == ".git")).and_then(Path::parent);
                return root.map(Path::to_path_buf).into_iter().collect();
            }
            return hit;
        }
        let inner = self.repos.iter().filter(|r| p.starts_with(&r.path)).max_by_key(|r| r.path.as_os_str().len());
        inner.map(|r| r.path.clone()).into_iter().collect()
    }

    fn sort(&mut self) {
        self.repos.sort_by(|a, b| {
            b.needs_attention().cmp(&a.needs_attention()).then(b.last_time().cmp(&a.last_time())).then_with(|| a.path.cmp(&b.path))
        });
    }
}

/// The part of a path below `.git`, if it is in one.
fn after_git_dir(p: &Path) -> Option<PathBuf> {
    let mut c = p.components();
    c.by_ref().find(|x| x.as_os_str() == ".git")?;
    Some(c.as_path().to_path_buf())
}

/// Files that move when someone stages, commits, switches, fetches, pushes or stashes.
fn is_state_file(inside_git: &Path) -> bool {
    let name = inside_git.file_name().unwrap_or_default().to_string_lossy();
    if name.ends_with(".lock") || inside_git.components().any(|c| c.as_os_str() == "objects") {
        return false;
    }
    matches!(name.as_ref(), "HEAD" | "index" | "packed-refs" | "config") || inside_git.components().any(|c| c.as_os_str() == "refs")
}

/// Resolve `.git`: a directory, or a file pointing to the real one (submodules and linked worktrees).
/// Returns the git directory, the one holding the refs, and the kind.
fn locate(path: &Path) -> Option<(PathBuf, PathBuf, RepoKind)> {
    let dot = path.join(".git");
    if dot.is_dir() {
        return Some((dot.clone(), dot, RepoKind::Repo));
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let target = path.join(text.strip_prefix("gitdir:")?.trim());
    let target = target.canonicalize().unwrap_or(target);
    // Only linked worktrees have this file.
    if let Ok(common) = std::fs::read_to_string(target.join("commondir")) {
        let common = target.join(common.trim());
        return Some((target, common.canonicalize().unwrap_or(common), RepoKind::Worktree));
    }
    let in_modules = after_git_dir(&target).is_some_and(|p| p.components().any(|c| c.as_os_str() == "modules"));
    Some((target.clone(), target, if in_modules { RepoKind::Submodule } else { RepoKind::Repo }))
}

/// `None` when there is no repository at `path` any more.
fn analyze(path: &Path, prev: Option<&Repo>) -> Option<Repo> {
    let (git_dir, common_dir, kind) = locate(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut repo = Repo { path: path.to_path_buf(), name, kind, git_dir, common_dir, ..Repo::default() };
    let read = || -> Result<(Tree, Commits)> {
        let off = own_filters_off(path)?;
        let mut args: Vec<&str> = off.iter().flat_map(|o| ["-c", o.as_str()]).collect();
        args.extend([
            "status",
            "--porcelain=v2",
            "--branch",
            "--show-stash",
            "--untracked-files=normal",
            "--ignore-submodules=dirty",
            "-z",
        ]);
        let tree = parse_status(&git(path, &args)?);
        let commits = commits(path, &tree.head, prev.map(|r| &r.commits))?;
        Ok((tree, commits))
    };
    match read() {
        Ok((tree, commits)) => (repo.tree, repo.commits) = (tree, commits),
        Err(e) => {
            repo.error = Some(format!("{e:#}"));
            // The last good answer beats zeros that look like "all done".
            if let Some(p) = prev {
                (repo.tree, repo.commits) = (p.tree.clone(), p.commits.clone());
            }
        }
    }
    Some(repo)
}

/// `git status` runs the clean filters named in the config on changed files. Those from the user's own
/// config (Git LFS) are fine; ones that came with the repository are switched off.
fn own_filters_off(repo: &Path) -> Result<Vec<String>> {
    let list = git(repo, &["config", "--list", "--includes", "--show-scope", "--name-only", "-z"])?;
    let fields: Vec<&str> = list.split('\0').collect();
    let mut off = Vec::new();
    for [scope, key] in fields.as_chunks::<2>().0 {
        if !matches!(*scope, "local" | "worktree") || !key.starts_with("filter.") {
            continue;
        }
        let Some((driver, _)) = key.rsplit_once('.') else { continue };
        if driver.contains('=') {
            bail!("its config names a filter devblob cannot switch off");
        }
        off.extend([format!("{driver}.clean="), format!("{driver}.process="), format!("{driver}.required=false")]);
    }
    Ok(off)
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    static GIT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let bin = GIT.get_or_init(|| which("git")).as_ref().context("git is not installed")?;
    let dir = repo.to_string_lossy();
    // Nor may its config start a file system monitor or a signature check.
    let mut full = vec!["-C", dir.as_ref(), "-c", "core.fsmonitor=false", "-c", "log.showSignature=false"];
    full.extend(args);
    run(bin, &full, GIT_TIMEOUT)
}

fn parse_status(out: &str) -> Tree {
    let mut t = Tree::default();
    let mut records = out.split('\0');
    while let Some(rec) = records.next() {
        let (tag, rest) = rec.split_once(' ').unwrap_or((rec, ""));
        // How many fields stand before the path, per record type.
        let fields = match tag {
            "#" => {
                parse_header(rest, &mut t);
                continue;
            }
            "1" => 8,
            "2" => 9,
            "u" => 10,
            "?" => 1,
            _ => continue,
        };
        let path = rec.splitn(fields + 1, ' ').last().unwrap_or_default().to_string();
        let code = match tag {
            "?" => "??".to_string(),
            _ => rest.split(' ').next().unwrap_or_default().replace('.', " "),
        };
        match tag {
            "?" => t.untracked += 1,
            "u" => t.conflicts += 1,
            _ => {
                t.staged += u32::from(!code.starts_with(' '));
                t.modified += u32::from(!code.ends_with(' '));
            }
        }
        if tag == "2" {
            records.next(); // the old name of a rename
        }
        t.changed += 1;
        if t.files.len() < MAX_FILES {
            t.files.push(Change { code, path });
        }
    }
    t
}

fn parse_header(h: &str, t: &mut Tree) {
    let Some((key, val)) = h.split_once(' ') else { return };
    match key {
        "branch.oid" if val != "(initial)" => t.head = val.to_string(),
        "branch.head" if val != "(detached)" => t.branch = val.to_string(),
        "branch.upstream" => t.upstream = Some(val.to_string()),
        "branch.ab" => {
            let mut n = val.split(' ').map(|x| x[1..].parse().unwrap_or(0));
            (t.ahead, t.behind) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
        }
        "stash" => t.stashes = val.parse().unwrap_or(0),
        _ => {}
    }
}

fn commits(path: &Path, head: &str, prev: Option<&Commits>) -> Result<Commits> {
    let refs = git(path, &["for-each-ref", "--format=%(objectname) %(refname)"])?;
    let remotes = git(path, &["remote"])?;
    let key = crate::model::path_id(Path::new(&format!("{head}\n{refs}\n{remotes}")));
    if let Some(p) = prev.filter(|p| p.key == key) {
        return Ok(p.clone());
    }
    let mut c = Commits { key, has_remote: !remotes.trim().is_empty(), ..Commits::default() };
    if head.is_empty() {
        return Ok(c); // no commit yet
    }
    let local = ["HEAD", "--branches", "--not", "--remotes"];
    const FORMAT: &str = "--format=%h%x1f%ct%x1f%s";
    c.last = parse_log(&git(path, &["log", "-1", FORMAT])?).pop();
    c.unpushed = git(path, &[&["rev-list", "--count"], &local[..]].concat())?.trim().parse().unwrap_or(0);
    if c.unpushed > 0 {
        c.list = parse_log(&git(path, &[&["log", MAX_COMMITS, FORMAT], &local[..]].concat())?);
    }
    Ok(c)
}

fn parse_log(out: &str) -> Vec<Commit> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, '\x1f');
            Some(Commit { hash: f.next()?.into(), time: f.next()?.parse().ok()?, subject: f.next()?.into() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sh(dir: &Path, args: &[&str]) {
        let id = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "-c", "protocol.file.allow=always"];
        let ok = std::process::Command::new("git").arg("-C").arg(dir).args(id).args(args).output().unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("devblob-git-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn commit(dir: &Path, file: &str) {
        fs::write(dir.join(file), file).unwrap();
        sh(dir, &["add", "."]);
        sh(dir, &["commit", "-qm", &format!("add {file}")]);
    }

    #[test]
    fn counts_changes_and_unpushed_commits() {
        let root = tmp("status");
        let (origin, work) = (root.join("origin.git"), root.join("work"));
        fs::create_dir_all(&work).unwrap();
        sh(&root, &["init", "-q", "--bare", "origin.git"]);
        sh(&work, &["init", "-q", "-b", "main"]);

        let empty = analyze(&work, None).unwrap();
        assert_eq!((empty.error.as_deref(), empty.tree.branch.as_str(), empty.commits.unpushed), (None, "main", 0));

        commit(&work, "a.txt");
        commit(&work, "b.txt");
        let local = analyze(&work, None).unwrap();
        assert_eq!((local.commits.has_remote, local.commits.unpushed), (false, 2));

        sh(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
        sh(&work, &["push", "-qu", "origin", "main"]);
        let clean = analyze(&work, Some(&local)).unwrap();
        assert!(!clean.needs_attention(), "{clean:?}");
        assert_eq!(clean.tree.upstream.as_deref(), Some("origin/main"));

        commit(&work, "c.txt");
        sh(&work, &["mv", "a.txt", "renamed file.txt"]);
        fs::write(work.join("b.txt"), "edited").unwrap();
        fs::write(work.join("new one.txt"), "x").unwrap();
        let r = analyze(&work, Some(&clean)).unwrap();
        assert_eq!((r.tree.ahead, r.commits.unpushed, r.commits.list[0].subject.as_str()), (1, 1, "add c.txt"));
        assert_eq!((r.tree.changed, r.tree.staged, r.tree.modified, r.tree.untracked), (3, 1, 1, 1));
        let paths: Vec<_> = r.tree.files.iter().map(|f| (f.code.as_str(), f.path.as_str())).collect();
        assert_eq!(paths, vec![(" M", "b.txt"), ("R ", "renamed file.txt"), ("??", "new one.txt")]);

        sh(&work, &["stash", "-qu"]);
        assert_eq!(analyze(&work, Some(&r)).unwrap().tree.stashes, 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tells_submodules_and_worktrees_apart_and_maps_events() {
        let root = tmp("kinds");
        let (lib, app) = (root.join("lib"), root.join("app"));
        for d in [&lib, &app] {
            fs::create_dir_all(d).unwrap();
            sh(d, &["init", "-q", "-b", "main"]);
            commit(d, "a.txt");
        }
        sh(&app, &["submodule", "--quiet", "add", lib.to_str().unwrap(), "vendor/lib"]);
        sh(&app, &["worktree", "add", "-q", "../app-wt"]);
        let (sub, wt) = (app.join("vendor/lib"), root.join("app-wt"));
        let s = GitSnapshot::scan(&[app.clone(), sub.clone(), wt.clone()], &GitSnapshot::default());
        let kind = |p: &Path| s.repos.iter().find(|r| r.path == p).unwrap().kind;
        assert_eq!((kind(&app), kind(&sub), kind(&wt)), (RepoKind::Repo, RepoKind::Submodule, RepoKind::Worktree));

        assert_eq!(s.touched_by(&sub.join("a.txt")), vec![sub.clone()]);
        assert_eq!(s.touched_by(&app.join("a.txt")), vec![app.clone()]);
        assert!(s.touched_by(&app.join(".git/modules/vendor/lib/HEAD")).contains(&sub));
        assert!(s.touched_by(&app.join(".git/objects/ab/cdef")).is_empty());
        assert!(s.touched_by(&app.join(".git/index.lock")).is_empty());
        assert_eq!(s.touched_by(&root.join("fresh/.git/HEAD")), vec![root.join("fresh")]);
        // Pushing from the worktree moves refs in the main repository only.
        let hit = s.touched_by(&app.join(".git/refs/remotes/origin/app-wt"));
        assert!(hit.contains(&app) && hit.contains(&wt), "{hit:?}");
        assert!(!s.touched_by(&app.join(".git/index")).contains(&wt));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_repository_cannot_run_its_own_filter() {
        let root = tmp("filter");
        sh(&root, &["init", "-q", "-b", "main"]);
        commit(&root, "a.txt");
        fs::write(root.join(".gitattributes"), "* filter=evil").unwrap();
        let mark = root.join("ran");
        sh(&root, &["config", "filter.evil.clean", &format!("touch '{}'; cat", mark.display())]);
        sh(&root, &["config", "filter.evil.required", "true"]);
        fs::write(root.join("a.txt"), "b.txt").unwrap(); // same size: git has to read it
        let r = analyze(&root, None).unwrap();
        assert_eq!((r.error, r.tree.modified), (None, 1));
        assert!(!mark.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_unreadable_repository_keeps_its_last_answer_and_asks_for_attention() {
        let root = tmp("broken");
        sh(&root, &["init", "-q", "-b", "main"]);
        commit(&root, "a.txt");
        let good = analyze(&root, None).unwrap();
        fs::write(root.join(".git/HEAD"), "garbage").unwrap();
        let bad = analyze(&root, Some(&good)).unwrap();
        assert!(bad.error.is_some() && bad.needs_attention());
        assert_eq!(bad.commits, good.commits);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refresh_reports_only_real_changes() {
        let root = tmp("refresh");
        sh(&root, &["init", "-q", "-b", "main"]);
        commit(&root, "a.txt");
        let mut s = GitSnapshot::scan(std::slice::from_ref(&root), &GitSnapshot::default());
        let dirty: HashSet<_> = [root.clone()].into();
        assert!(!s.refresh(&dirty));
        fs::write(root.join("a.txt"), "changed").unwrap();
        assert!(s.refresh(&dirty));
        assert_eq!(s.repos[0].tree.modified, 1);
        fs::remove_dir_all(&root).unwrap();
        assert!(s.refresh(&dirty));
        assert!(s.repos.is_empty());
    }
}

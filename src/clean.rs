//! Deleting caches safely and fast.
//!
//! A delete is a `rename` into a hidden sibling (instant, the space shows up as soon as the
//! background purge finishes) followed by `remove_dir_all`. Before anything is touched, the
//! entry is re-validated against the rules, so a stale state file can never delete a directory
//! that stopped being a cache.

use crate::config::data_dir;
use crate::model::{Entry, Scope, home, now};
use crate::rules::{RuleSet, Safety};
use crate::scanner::still_matches;
use anyhow::{Context, Result, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanResult {
    pub id: String,
    pub path: PathBuf,
    pub freed: u64,
    pub ok: bool,
    pub error: Option<String>,
}

fn forbidden(p: &Path) -> bool {
    let h = home();
    let depth = p.components().count();
    p == h || p == Path::new("/") || depth < 4 || !p.starts_with(&h) && !p.starts_with("/Volumes") && !p.starts_with("/opt")
}

/// Validate, then detach the directory from its place. Returns the path that still has to be purged.
pub fn detach(rules: &RuleSet, e: &Entry, use_trash: bool) -> Result<PathBuf> {
    if e.safety == Safety::ReportOnly {
        bail!("{} is report-only; use: {}", e.label, e.hint.as_deref().unwrap_or("its own tool"));
    }
    if forbidden(&e.path) || e.project.as_deref() == Some(e.path.as_path()) {
        bail!("refusing to delete {}", e.path.display());
    }
    if !still_matches(rules, e) {
        bail!("{} no longer looks like a {} cache; rescan first", e.path.display(), e.label);
    }
    let meta = fs::metadata(&e.path).context("stat")?;

    let target = if use_trash {
        let trash = home().join(".Trash");
        let base = format!(
            "{}-{}",
            e.path.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            e.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        );
        let mut t = trash.join(&base);
        let mut i = 1;
        while t.exists() {
            t = trash.join(format!("{base} {i}"));
            i += 1;
        }
        t
    } else {
        let parent = e.path.parent().context("no parent")?;
        parent.join(format!(".devblob-trash-{}-{}", e.id, now()))
    };

    if let Err(err) = fs::rename(&e.path, &target) {
        if use_trash {
            bail!("could not move {} to the Trash ({err}); nothing was deleted", e.path.display());
        }
        return Ok(e.path.clone()); // delete in place instead
    }
    if e.keep_root {
        let _ = fs::create_dir_all(&e.path);
        let _ = fs::set_permissions(&e.path, meta.permissions());
    }
    if use_trash {
        return Ok(PathBuf::new());
    }
    pending_add(&target);
    Ok(target)
}

/// Remove a detached directory for good. Read-only trees (Go module cache) are made writable first.
pub fn purge(p: &Path) -> Result<()> {
    if p.as_os_str().is_empty() || !p.exists() {
        pending_remove(p);
        return Ok(());
    }
    if fs::remove_dir_all(p).is_err() {
        make_writable(p);
        fs::remove_dir_all(p).with_context(|| format!("remove {}", p.display()))?;
    }
    pending_remove(p);
    Ok(())
}

fn make_writable(p: &Path) {
    if let Ok(md) = fs::symlink_metadata(p)
        && md.is_dir()
    {
        let mut perm = md.permissions();
        perm.set_mode(perm.mode() | 0o700);
        let _ = fs::set_permissions(p, perm);
        if let Ok(rd) = fs::read_dir(p) {
            for e in rd.flatten() {
                make_writable(&e.path());
            }
        }
    }
}

impl CleanResult {
    pub fn new(e: &Entry, freed: Result<u64>) -> Self {
        let (freed, error) = match freed {
            Ok(n) => (n, None),
            Err(err) => (0, Some(format!("{err:#}"))),
        };
        CleanResult { id: e.id.clone(), path: e.path.clone(), freed, ok: error.is_none(), error }
    }
}

/// Free a native entry with its tool's own command, looked up by rule id. Returns the bytes freed.
pub fn free_native(rules: &RuleSet, e: &Entry, use_trash: bool) -> Result<u64> {
    if use_trash {
        bail!("{} cannot go to the Trash; to delete it for good run: {}", e.label, e.hint.as_deref().unwrap_or("its own tool"));
    }
    rules.natives().find(|r| r.meta.id == e.rule).with_context(|| format!("no rule named {}", e.rule))?.free()
}

/// Detach + purge in one go (CLI).
pub fn clean_now(rules: &RuleSet, e: &Entry, use_trash: bool) -> CleanResult {
    let freed = match e.scope {
        Scope::Native => free_native(rules, e, use_trash),
        _ => detach(rules, e, use_trash).and_then(|p| purge_detached(e, &p)).map(|()| e.size),
    };
    CleanResult::new(e, freed)
}

/// Finish what `detach` started. When it could not move the directory, `p` is still the entry itself.
pub fn purge_detached(e: &Entry, p: &Path) -> Result<()> {
    if e.keep_root && p == e.path { clear_contents(p) } else { purge(p) }
}

fn clear_contents(p: &Path) -> Result<()> {
    for e in fs::read_dir(p)?.flatten() {
        let c = e.path();
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            purge(&c)?;
        } else {
            fs::remove_file(&c)?;
        }
    }
    Ok(())
}

// Detached directories waiting to be purged survive a crash: they are recorded and retried.
static PENDING_LOCK: Mutex<()> = Mutex::new(());

fn pending_file() -> PathBuf {
    data_dir().join("pending-purge.json")
}

fn pending_list() -> Vec<PathBuf> {
    fs::read(pending_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn pending_add(p: &Path) {
    let _g = PENDING_LOCK.lock();
    let mut v = pending_list();
    v.push(p.to_path_buf());
    let _ = fs::create_dir_all(data_dir());
    let _ = fs::write(pending_file(), serde_json::to_vec(&v).unwrap_or_default());
}

fn pending_remove(p: &Path) {
    let _g = PENDING_LOCK.lock();
    let mut v = pending_list();
    v.retain(|x| x != p);
    let _ = fs::write(pending_file(), serde_json::to_vec(&v).unwrap_or_default());
}

/// Purge whatever a previous run left behind.
pub fn purge_leftovers() {
    for p in pending_list() {
        if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(".devblob-trash-")) {
            let _ = purge(&p);
        } else {
            pending_remove(&p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_dangerous_paths() {
        assert!(forbidden(Path::new("/")));
        assert!(forbidden(&home()));
        assert!(forbidden(Path::new("/usr/lib")));
        assert!(!forbidden(&home().join("projects/x/target")));
    }
}

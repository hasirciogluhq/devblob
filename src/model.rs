//! Data model shared by the scanner, daemon, CLI, menu bar and widget.

use crate::rules::{Category, Safety};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Global,
    Project,
    /// Not a directory: measured and cleaned by its own tool (Docker images, build cache).
    Native,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// Short, stable id derived from the path (used by the CLI and the menus).
    pub id: String,
    pub path: PathBuf,
    pub rule: String,
    pub label: String,
    pub category: Category,
    pub scope: Scope,
    pub safety: Safety,
    /// Project root (nearest git repository, else the directory holding the cache).
    pub project: Option<PathBuf>,
    /// Bytes actually used on disk (allocated blocks).
    pub size: u64,
    pub files: u64,
    /// Newest modification time found inside (unix seconds) — "last used".
    pub newest: i64,
    pub scanned_at: i64,
    /// First and last time devblob saw this entry.
    pub first_seen: i64,
    pub last_seen: i64,
    pub hint: Option<String>,
    /// When cleaning, delete the directory contents but keep the directory itself.
    pub keep_root: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Project {
    pub path: PathBuf,
    pub name: String,
    pub git: bool,
    /// Size of `.git` (not cleanable, but `git gc` can shrink it).
    pub git_size: u64,
    pub last_seen: i64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct DiskInfo {
    pub total: u64,
    pub free: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    pub entries: Vec<Entry>,
    pub projects: Vec<Project>,
    pub disk: DiskInfo,
    pub last_full_scan: i64,
    pub scan_duration_ms: u64,
    pub scanning: bool,
    /// Bytes reclaimed by devblob since install.
    pub reclaimed_total: u64,
    pub updated_at: i64,
}

impl Snapshot {
    pub const VERSION: u32 = 1;

    pub fn sorted(&self) -> Vec<&Entry> {
        let mut v: Vec<&Entry> = self.entries.iter().collect();
        v.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
        v
    }

    /// Total of what can be deleted (excludes report-only entries).
    pub fn reclaimable(&self) -> u64 {
        self.entries.iter().filter(|e| e.safety != Safety::ReportOnly).map(|e| e.size).sum()
    }

    pub fn find(&self, key: &str) -> Option<&Entry> {
        let as_path = expand_tilde(key);
        self.entries.iter().find(|e| e.id == key || e.path == as_path)
    }

    pub fn by_category(&self) -> BTreeMap<Category, (u64, usize)> {
        let mut m: BTreeMap<Category, (u64, usize)> = BTreeMap::new();
        for e in &self.entries {
            let s = m.entry(e.category).or_default();
            s.0 += e.size;
            s.1 += 1;
        }
        m
    }

    /// Every repository, submodule and worktree the last walk passed.
    pub fn repo_paths(&self) -> Vec<PathBuf> {
        self.projects.iter().filter(|p| p.git).map(|p| p.path.clone()).collect()
    }

    /// Project root → entries inside it, largest project first. Global caches are keyed by `None`.
    pub fn by_project(&self) -> Vec<(Option<PathBuf>, u64, Vec<&Entry>)> {
        let mut m: BTreeMap<Option<PathBuf>, Vec<&Entry>> = BTreeMap::new();
        for e in self.sorted() {
            let key = if e.scope == Scope::Project { e.project.clone() } else { None };
            m.entry(key).or_default().push(e);
        }
        let mut v: Vec<_> = m.into_iter().map(|(k, es)| (k, es.iter().map(|e| e.size).sum::<u64>(), es)).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v
    }
}

/// FNV-1a, so ids are stable across builds and Rust versions.
pub fn path_id(p: &Path) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in p.as_os_str().as_encoded_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_tilde(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/") {
        home().join(rest)
    } else if s == "~" {
        home()
    } else {
        PathBuf::from(s)
    }
}

/// `/Users/me/projects/x` → `~/projects/x`
pub fn pretty_path(p: &Path) -> String {
    let h = home();
    match p.strip_prefix(&h) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Human readable size, 1000-based like Finder.
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// Compact form for the menu bar: `42.3G`.
pub fn human_short(bytes: u64) -> String {
    let s = human(bytes);
    let (num, unit) = s.split_once(' ').unwrap_or((&s, ""));
    format!("{num}{}", unit.chars().next().unwrap_or('B'))
}

pub fn ago(ts: i64) -> String {
    if ts <= 0 {
        return "never".into();
    }
    let d = (now() - ts).max(0);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", d / 60),
        3600..=86399 => format!("{}h ago", d / 3600),
        86400..=2_591_999 => format!("{}d ago", d / 86400),
        _ => format!("{}mo ago", d / 2_592_000),
    }
}

pub fn disk_info(path: &Path) -> DiskInfo {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else { return DiskInfo::default() };
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut s) } != 0 {
        return DiskInfo::default();
    }
    let bs = s.f_bsize as u64;
    DiskInfo { total: s.f_blocks as u64 * bs, free: s.f_bavail as u64 * bs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_sizes() {
        assert_eq!(human(999), "999 B");
        assert_eq!(human(1_500_000), "1.5 MB");
        assert_eq!(human(123_000_000_000), "123 GB");
        assert_eq!(human_short(42_300_000_000), "42.3G");
    }

    #[test]
    fn ids_are_stable() {
        assert_eq!(path_id(Path::new("/a/b")), path_id(Path::new("/a/b")));
        assert_ne!(path_id(Path::new("/a/b")), path_id(Path::new("/a/c")));
        assert_eq!(path_id(Path::new("/a/b")).len(), 8);
    }
}

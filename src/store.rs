//! Persisting the last known state ("last seen" cache) and the widget summary.

use crate::config::{data_dir, state_path, widget_path};
use crate::model::{Snapshot, human, now, pretty_path};
use crate::rules::Safety;
use serde::Serialize;
use std::fs;
use std::path::Path;

pub fn load() -> Snapshot {
    fs::read(state_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Snapshot>(&b).ok())
        .filter(|s| s.version == Snapshot::VERSION)
        .unwrap_or_default()
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    fs::create_dir_all(data_dir())?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(tmp, path)?;
    Ok(())
}

pub fn save(s: &Snapshot) -> anyhow::Result<()> {
    write_atomic(&state_path(), &serde_json::to_vec(s)?)?;
    write_widget(s)
}

#[derive(Serialize)]
struct WidgetItem {
    name: String,
    detail: String,
    size: u64,
    size_text: String,
    category: String,
    emoji: String,
}

#[derive(Serialize)]
struct WidgetData {
    reclaimable: u64,
    reclaimable_text: String,
    disk_total: u64,
    disk_free: u64,
    disk_free_text: String,
    entries: usize,
    projects: usize,
    scanning: bool,
    updated_at: i64,
    categories: Vec<WidgetItem>,
    top: Vec<WidgetItem>,
}

/// A tiny JSON file the WidgetKit extension reads (it cannot talk to the daemon).
pub fn write_widget(s: &Snapshot) -> anyhow::Result<()> {
    let mut cats: Vec<_> = s.by_category().into_iter().collect();
    cats.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    let data = WidgetData {
        reclaimable: s.reclaimable(),
        reclaimable_text: human(s.reclaimable()),
        disk_total: s.disk.total,
        disk_free: s.disk.free,
        disk_free_text: human(s.disk.free),
        entries: s.entries.len(),
        projects: s.entries.iter().filter_map(|e| e.project.as_ref()).collect::<std::collections::HashSet<_>>().len(),
        scanning: s.scanning,
        updated_at: now(),
        categories: cats
            .into_iter()
            .take(6)
            .map(|(c, (size, n))| WidgetItem {
                name: c.label().into(),
                detail: format!("{n} caches"),
                size,
                size_text: human(size),
                category: format!("{c:?}").to_lowercase(),
                emoji: c.emoji().into(),
            })
            .collect(),
        top: s
            .sorted()
            .into_iter()
            .filter(|e| e.safety != Safety::ReportOnly)
            .take(8)
            .map(|e| WidgetItem {
                name: display_name(e),
                detail: pretty_path(&e.path),
                size: e.size,
                size_text: human(e.size),
                category: format!("{:?}", e.category).to_lowercase(),
                emoji: e.category.emoji().into(),
            })
            .collect(),
    };
    write_atomic(&widget_path(), &serde_json::to_vec_pretty(&data)?)
}

/// `hsrcpay/target`, `Homebrew download cache` ...
pub fn display_name(e: &crate::model::Entry) -> String {
    match (&e.project, e.scope) {
        (Some(p), crate::model::Scope::Project) => {
            let proj = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let rel = e.path.strip_prefix(p).map(|r| r.display().to_string()).unwrap_or_else(|_| e.path.display().to_string());
            format!("{proj}/{rel}")
        }
        _ => e.label.clone(),
    }
}

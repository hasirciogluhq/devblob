//! The JSON the dashboard draws, and the dashboard as a standalone file.

use crate::git::{GitSnapshot, Repo};
use crate::model::{Entry, Snapshot, ago, human, path_id, pretty_path};
use crate::rules::Category;
use crate::store::display_name;
use serde_json::{Value, json};
use std::path::Path;

pub const DASHBOARD: &str = include_str!("popover.html");

/// A delete that can still be taken back.
pub struct Pending {
    pub count: usize,
    pub size: u64,
    pub ms_left: u64,
}

fn project_key(p: Option<&Path>) -> String {
    p.map_or_else(|| "global".into(), path_id)
}

fn entry(e: &Entry) -> Value {
    json!({
        "id": e.id, "name": display_name(e), "path": pretty_path(&e.path), "label": e.label,
        "cat": e.category, "tool": e.category.label(), "size": e.size, "safety": e.safety, "scope": e.scope,
        "used": e.newest, "used_ago": if e.newest > 0 { ago(e.newest) } else { "—".into() }, "hint": e.hint,
    })
}

fn repo(r: &Repo) -> Value {
    json!({
        "id": path_id(&r.path), "name": r.name, "path": pretty_path(&r.path), "kind": r.kind,
        "branch": r.branch_label(), "upstream": r.tree.upstream, "behind": r.tree.behind,
        "changed": r.tree.changed, "staged": r.tree.staged, "modified": r.tree.modified, "untracked": r.tree.untracked,
        "conflicts": r.tree.conflicts, "stashes": r.tree.stashes, "files": r.tree.files,
        "unpushed": r.commits.unpushed, "has_remote": r.commits.has_remote, "last": r.last_time(),
        "last_ago": r.commits.last.as_ref().map_or("no commits".into(), |c| ago(c.time)),
        "commits": r.commits.list.iter().map(|c| json!({"hash": c.hash, "subject": c.subject, "ago": ago(c.time)})).collect::<Vec<_>>(),
        "error": r.error,
    })
}

/// `git` is `None` when repository tracking is turned off.
pub fn payload(s: &Snapshot, git: Option<&GitSnapshot>, pending: Option<Pending>) -> Value {
    let mut cats: Vec<(Category, (u64, usize))> = s.by_category().into_iter().collect();
    cats.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    let projects: Vec<Value> = s
        .by_project()
        .into_iter()
        .map(|(p, _, es)| {
            json!({
                "key": project_key(p.as_deref()),
                "name": p.as_ref().and_then(|x| x.file_name()).map_or("Global caches".into(), |n| n.to_string_lossy().to_string()),
                "path": p.as_ref().map_or("Shared by every project".into(), |x| pretty_path(x)),
                "ids": es.iter().map(|e| &e.id).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "reclaimable": s.reclaimable(), "disk_total": s.disk.total, "disk_free": s.disk.free,
        "scanning": s.scanning, "scanned": s.last_full_scan > 0, "last_scan_ago": ago(s.last_full_scan),
        "freed_text": (s.reclaimed_total > 0).then(|| human(s.reclaimed_total)),
        "entries": s.sorted().into_iter().map(entry).collect::<Vec<_>>(),
        "categories": cats.into_iter().map(|(c, (size, _))| json!({"key": c, "label": c.label(), "size": size})).collect::<Vec<_>>(),
        "projects": projects,
        "git": git.map(|g| json!({"scanned": g.scanned_at > 0, "repos": g.repos.iter().map(repo).collect::<Vec<_>>()})),
        "pending": pending.map(|p| json!({"count": p.count, "size": p.size, "ms_left": p.ms_left})),
    })
}

/// The dashboard with the data baked in (`devblob report out.html`). It can look, not delete.
pub fn report_html(s: &Snapshot, git: Option<&GitSnapshot>) -> String {
    // `<` only occurs inside JSON strings; escaped, a file name cannot close the script element.
    let data = payload(s, git, None).to_string().replace('<', "\\u003c");
    let boot = format!(
        "<script>window.ipc={{postMessage(m){{const c=JSON.parse(m);\
         if(c.cmd==='ready')window.devblob.update({data});\
         else if(c.cmd==='delete')window.devblob.toast('This is a report. Run: devblob clean '+c.ids.join(' '));}}}};</script>"
    );
    DASHBOARD.replacen("<script>", &format!("{boot}<script>"), 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Change, Tree};

    #[test]
    fn a_file_name_cannot_break_out_of_the_report() {
        let tree = Tree { changed: 1, files: vec![Change { code: "??".into(), path: "</script><b>x".into() }], ..Tree::default() };
        let git = GitSnapshot { repos: vec![Repo { tree, ..Repo::default() }], ..GitSnapshot::default() };
        let html = report_html(&Snapshot::default(), Some(&git));
        assert!(!html.contains("</script><b>x"));
        assert!(html.contains("\\u003c/script>\\u003cb>x"));
    }
}

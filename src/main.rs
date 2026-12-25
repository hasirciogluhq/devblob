//! devblob — find, watch and delete developer caches from the macOS menu bar, the Dock, a widget
//! or the command line. One binary does it all.

#![allow(clippy::unnecessary_sort_by, clippy::manual_checked_ops)]

mod clean;
mod config;
mod daemon;
mod git;
mod ipc;
mod model;
mod rules;
mod scanner;
mod service;
mod store;
#[cfg(target_os = "macos")]
mod ui;
mod util;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use model::{Entry, Scope, Snapshot, ago, human, pretty_path};
use rules::{Category, RuleSet, Safety};
use std::io::{IsTerminal, Write};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "devblob",
    version,
    about = "Find, watch and delete developer caches (node_modules, target, build, ~/.cargo, Homebrew, xmake, xlang ...)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start the menu bar app with the live Dock icon (also runs the daemon).
    Run,
    /// Run only the background daemon (no UI).
    Daemon,
    /// Scan now and print a summary.
    Scan {
        #[arg(long)]
        json: bool,
    },
    /// List caches, largest first.
    #[command(alias = "ls")]
    List(ListArgs),
    /// Show caches as a tree: project → caches.
    Tree {
        /// Only the N largest projects.
        #[arg(short = 'n', long, default_value_t = 25)]
        top: usize,
    },
    /// Projects (git repositories and folders holding caches) with their cache totals.
    Projects {
        #[arg(short = 'n', long, default_value_t = 30)]
        top: usize,
    },
    /// Delete caches by id or path, or by filter.
    #[command(alias = "rm")]
    Clean(CleanArgs),
    /// Uncommitted changes and unpushed commits in every repository, submodule and worktree.
    Git(GitArgs),
    /// Daemon and service status.
    Status,
    /// Developer tools found on this Mac and the caches devblob knows for them.
    #[command(alias = "doctor")]
    Tools,
    /// Every rule devblob uses to recognise caches.
    Rules,
    /// Install / remove the login service (LaunchAgent).
    Service {
        #[command(subcommand)]
        action: ServiceCmd,
    },
    /// Show or create the config file.
    Config {
        /// Write the default config if there is none and print its path.
        #[arg(long)]
        init: bool,
    },
    /// Export the dashboard (HTML) or the full state (JSON) to a file.
    Report {
        /// Output file (.html or .json).
        out: std::path::PathBuf,
    },
    /// Stop the running daemon / menu bar app.
    Quit,
    /// Render the app icon PNG (used by the bundle script).
    #[command(hide = true, name = "__icon")]
    Icon { out: std::path::PathBuf },
}

#[derive(clap::Args)]
struct ListArgs {
    #[arg(short = 'n', long, default_value_t = 30)]
    top: usize,
    /// Filter by category: rust, node, cpp, xmake, xlang, dotnet, python, go, jvm, apple, homebrew ...
    #[arg(short, long)]
    category: Option<String>,
    /// Filter by project name or path substring.
    #[arg(short, long)]
    project: Option<String>,
    /// Only global caches (~/.cargo, Homebrew ...).
    #[arg(long, conflicts_with = "projects_only")]
    global: bool,
    /// Only caches inside projects.
    #[arg(long = "projects")]
    projects_only: bool,
    #[arg(long)]
    json: bool,
    /// Rescan before listing.
    #[arg(long)]
    fresh: bool,
}

#[derive(clap::Args)]
struct GitArgs {
    /// Only repositories whose path contains this; a single match also lists files and commits.
    filter: Option<String>,
    /// Also list repositories with nothing to commit or push.
    #[arg(short, long)]
    all: bool,
    /// List changed files and unpushed commits.
    #[arg(short, long)]
    verbose: bool,
    /// Ask git about every repository again instead of using the live cache.
    #[arg(long)]
    fresh: bool,
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
struct CleanArgs {
    /// Entry ids (from `devblob list`) or paths.
    targets: Vec<String>,
    /// Every cache of this project (name or path substring).
    #[arg(short, long)]
    project: Option<String>,
    #[arg(short, long)]
    category: Option<String>,
    /// Only caches not touched for this many days.
    #[arg(long)]
    older_than: Option<u64>,
    /// Include "caution" entries (toolchains, venvs, Maven repo ...) when filtering.
    #[arg(long)]
    include_caution: bool,
    /// Do not ask.
    #[arg(short, long)]
    yes: bool,
    #[arg(long)]
    dry_run: bool,
    /// Move to the Trash instead of deleting.
    #[arg(long)]
    trash: bool,
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// Start devblob at login (menu bar + daemon; --headless for daemon only).
    Install {
        #[arg(long)]
        headless: bool,
    },
    Uninstall,
    Status,
}

fn color() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn paint(code: &str, s: &str) -> String {
    if color() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
}

fn bar(frac: f64, width: usize) -> String {
    let cells = (frac.clamp(0.0, 1.0) * width as f64 * 8.0).round() as usize;
    let full = cells / 8;
    let part = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉"][cells % 8];
    let mut s = "█".repeat(full);
    if full < width {
        s.push_str(part);
        s.push_str(&" ".repeat(width - full - 1));
    }
    s
}

/// Get the freshest snapshot: from the daemon when it runs, else the state file (scanning if empty).
fn snapshot(force: bool) -> Result<Snapshot> {
    if ipc::daemon_running().is_some() {
        let req = if force { ipc::Request::Rescan { wait: true } } else { ipc::Request::Snapshot };
        if let Some(s) = ipc::request(&req, Duration::from_secs(1800))?.snapshot {
            return Ok(s);
        }
    }
    let prev = store::load();
    if !force && prev.last_full_scan > 0 {
        return Ok(prev);
    }
    eprintln!("{}", paint("2", "scanning (first run can take a minute)…"));
    let cfg = config::Config::load();
    let s = scanner::full_scan(&RuleSet::new(), &cfg, &prev);
    store::save(&s)?;
    Ok(s)
}

fn matches_filters(e: &Entry, category: &Option<String>, project: &Option<String>) -> Result<bool> {
    if let Some(c) = category {
        let Some(cat) = Category::parse(c) else { bail!("unknown category '{c}'") };
        if e.category != cat {
            return Ok(false);
        }
    }
    if let Some(p) = project {
        let hay = e.project.as_ref().map(|x| x.display().to_string()).unwrap_or_default().to_lowercase();
        if e.scope != Scope::Project || !hay.contains(&p.to_lowercase()) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn safety_tag(s: Safety) -> String {
    match s {
        Safety::Safe => String::new(),
        Safety::Caution => paint("33", " [caution]"),
        Safety::ReportOnly => paint("35", " [report-only]"),
    }
}

fn print_summary(s: &Snapshot) {
    let used = s.disk.total.saturating_sub(s.disk.free);
    println!(
        "{}  {} reclaimable in {} caches · disk {} free of {} ({}% used) · scanned {} in {:.1}s",
        paint("1", "devblob"),
        paint("1;32", &human(s.reclaimable())),
        s.entries.len(),
        human(s.disk.free),
        human(s.disk.total),
        if s.disk.total > 0 { used * 100 / s.disk.total } else { 0 },
        ago(s.last_full_scan),
        s.scan_duration_ms as f64 / 1000.0
    );
    if s.reclaimed_total > 0 {
        println!("         {} freed by devblob so far", human(s.reclaimed_total));
    }
}

fn print_entries(es: &[&Entry]) {
    let max = es.first().map(|e| e.size).unwrap_or(1).max(1);
    for e in es {
        println!(
            "{}  {:>9}  {}  {} {}{}  {}",
            paint("2", &e.id),
            paint("1", &human(e.size)),
            paint("36", &bar(e.size as f64 / max as f64, 12)),
            e.category.emoji(),
            pretty_path(&e.path),
            safety_tag(e.safety),
            paint("2", &format!("{} · {}", e.label, ago(e.newest)))
        );
    }
}

fn cmd_list(a: ListArgs) -> Result<()> {
    let s = snapshot(a.fresh)?;
    let mut es: Vec<&Entry> = Vec::new();
    for e in s.sorted() {
        if a.global && e.scope == Scope::Project || a.projects_only && e.scope != Scope::Project {
            continue;
        }
        if matches_filters(e, &a.category, &a.project)? {
            es.push(e);
        }
    }
    if a.json {
        println!("{}", serde_json::to_string_pretty(&es)?);
        return Ok(());
    }
    print_summary(&s);
    println!();
    let total: u64 = es.iter().map(|e| e.size).sum();
    let n = es.len();
    es.truncate(a.top);
    print_entries(&es);
    if n > es.len() {
        println!("{}", paint("2", &format!("… {} more ({} total) — use -n to see more", n - es.len(), human(total))));
    }
    println!("\n{}", paint("2", "delete with: devblob clean <id>   ·   tree view: devblob tree"));
    Ok(())
}

fn cmd_tree(top: usize) -> Result<()> {
    let s = snapshot(false)?;
    print_summary(&s);
    println!();
    let groups = s.by_project();
    let max = groups.first().map(|g| g.1).unwrap_or(1).max(1);
    for (i, (proj, total, es)) in groups.iter().take(top).enumerate() {
        let last_group = i + 1 == groups.len().min(top);
        let name = match proj {
            Some(p) => pretty_path(p),
            None => "Global caches".into(),
        };
        println!(
            "{} {:>9}  {}  {}",
            if last_group { "└─" } else { "├─" },
            paint("1", &human(*total)),
            paint("36", &bar(*total as f64 / max as f64, 10)),
            paint("1", &name)
        );
        for (j, e) in es.iter().enumerate() {
            let rel = match proj {
                Some(p) => e.path.strip_prefix(p).map(|r| r.display().to_string()).unwrap_or_else(|_| pretty_path(&e.path)),
                None => e.label.clone(),
            };
            println!(
                "{}  {} {:>9}  {} {}{}  {}",
                if last_group { "  " } else { "│ " },
                if j + 1 == es.len() { "└─" } else { "├─" },
                human(e.size),
                e.category.emoji(),
                rel,
                safety_tag(e.safety),
                paint("2", &e.id)
            );
        }
    }
    if groups.len() > top {
        println!("{}", paint("2", &format!("… {} more groups (-n)", groups.len() - top)));
    }
    Ok(())
}

fn cmd_projects(top: usize) -> Result<()> {
    let s = snapshot(false)?;
    print_summary(&s);
    println!();
    let mut rows: Vec<(String, u64, usize, u64)> = s
        .projects
        .iter()
        .map(|p| {
            let es: Vec<&Entry> = s.entries.iter().filter(|e| e.project.as_ref() == Some(&p.path) && e.scope == Scope::Project).collect();
            (pretty_path(&p.path), es.iter().map(|e| e.size).sum(), es.len(), p.git_size)
        })
        .filter(|r| r.2 > 0)
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    println!("{:>9}  {:>6}  {:>9}  project", "caches", "count", ".git");
    for (name, size, n, git) in rows.into_iter().take(top) {
        println!("{:>9}  {:>6}  {:>9}  {}", paint("1", &human(size)), n, if git > 0 { human(git) } else { "-".into() }, name);
    }
    Ok(())
}

fn confirm(prompt: &str) -> bool {
    print!("{prompt} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut l = String::new();
    std::io::stdin().read_line(&mut l).is_ok() && matches!(l.trim(), "y" | "Y" | "yes")
}

fn cmd_clean(a: CleanArgs) -> Result<()> {
    let s = snapshot(false)?;
    let mut picked: Vec<Entry> = Vec::new();
    for t in &a.targets {
        match s.find(t) {
            Some(e) => picked.push(e.clone()),
            None => bail!("no cache with id or path '{t}' (see `devblob list`)"),
        }
    }
    let filtering = a.project.is_some() || a.category.is_some() || a.older_than.is_some();
    if filtering {
        let cutoff = a.older_than.map(|d| model::now() - d as i64 * 86400);
        for e in s.sorted() {
            if !matches_filters(e, &a.category, &a.project)? || picked.iter().any(|p| p.id == e.id) {
                continue;
            }
            // `newest` is 0 when nobody knows the age (Docker): that is not "old".
            if cutoff.is_some_and(|c| e.newest == 0 || e.newest > c)
                || e.safety == Safety::ReportOnly
                || e.safety == Safety::Caution && !a.include_caution
            {
                continue;
            }
            picked.push(e.clone());
        }
    }
    if picked.is_empty() {
        bail!("nothing to clean — pass ids/paths or a filter (--project, --category, --older-than)");
    }
    let total: u64 = picked.iter().map(|e| e.size).sum();
    let refs: Vec<&Entry> = picked.iter().collect();
    print_entries(&refs);
    println!("\n{} in {} caches", paint("1", &human(total)), picked.len());
    if a.dry_run {
        println!("{}", paint("2", "dry run: nothing deleted"));
        return Ok(());
    }
    if !a.yes && !confirm(if a.trash { "Move these to the Trash?" } else { "Delete these permanently?" }) {
        println!("cancelled");
        return Ok(());
    }
    let ids: Vec<String> = picked.iter().map(|e| e.id.clone()).collect();
    let results = if ipc::daemon_running().is_some() && !a.trash {
        ipc::request(&ipc::Request::Clean { ids }, Duration::from_secs(700))?.cleaned.unwrap_or_default()
    } else {
        let rules = RuleSet::new();
        let mut st = store::load();
        let r: Vec<_> = picked.iter().map(|e| clean::clean_now(&rules, e, a.trash)).collect();
        for x in r.iter().filter(|x| x.ok) {
            st.entries.retain(|e| e.id != x.id);
            st.reclaimed_total += x.freed;
        }
        st.disk = model::disk_info(&model::home());
        store::save(&st)?;
        r
    };
    let mut freed = 0;
    for r in &results {
        if r.ok {
            freed += r.freed;
            println!("{} {}", paint("32", "✓"), pretty_path(&r.path));
        } else {
            println!("{} {}: {}", paint("31", "✗"), pretty_path(&r.path), r.error.as_deref().unwrap_or("failed"));
        }
    }
    println!("{} freed", paint("1;32", &human(freed)));
    Ok(())
}

fn cmd_tools() -> Result<()> {
    let s = store::load();
    for t in &RuleSet::new().providers {
        let found = t.bins.iter().find_map(|b| util::which(b));
        let ids: Vec<&str> = t.rule_ids().collect();
        let size: u64 = s.entries.iter().filter(|e| ids.contains(&e.rule.as_str())).map(|e| e.size).sum();
        let (mark, place) = match &found {
            Some(p) => (paint("32", "✓"), pretty_path(p)),
            None if size > 0 => (paint("33", "•"), "not on PATH, but its files are here".into()),
            None => (paint("2", "·"), "not installed".into()),
        };
        println!(
            "{mark} {} {:<54} {:>9}  {}",
            t.category.emoji(),
            t.name,
            if size > 0 { human(size) } else { "-".into() },
            paint("2", &place)
        );
    }
    Ok(())
}

/// Repository states: from the daemon when it runs (kept live), else from git itself.
fn git_snapshot(fresh: bool) -> Result<git::GitSnapshot> {
    if ipc::daemon_running().is_some()
        && let Some(g) = ipc::request(&ipc::Request::Git { fresh }, Duration::from_secs(300))?.git
        && !g.repos.is_empty()
    {
        return Ok(g);
    }
    let g = git::GitSnapshot::scan(&snapshot(false)?.repo_paths(), &git::GitSnapshot::load());
    g.save()?;
    Ok(g)
}

/// `3 staged, 2 modified, 1 new`
fn change_text(t: &git::Tree) -> String {
    let parts = [(t.conflicts, "conflicts"), (t.staged, "staged"), (t.modified, "modified"), (t.untracked, "new")];
    parts.iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}")).collect::<Vec<_>>().join(", ")
}

fn cmd_git(a: GitArgs) -> Result<()> {
    let g = git_snapshot(a.fresh)?;
    let q = a.filter.as_deref().unwrap_or("").to_lowercase();
    let matching = |r: &&git::Repo| q.is_empty() || pretty_path(&r.path).to_lowercase().contains(&q);
    let repos: Vec<&git::Repo> = g.repos.iter().filter(matching).filter(|r| a.all || !q.is_empty() || r.needs_attention()).collect();
    if a.json {
        println!("{}", serde_json::to_string_pretty(&repos)?);
        return Ok(());
    }
    let count = |f: fn(&git::Repo) -> bool| g.repos.iter().filter(|r| f(r)).count();
    println!(
        "{}  {} repositories · {} with uncommitted changes · {} with unpushed commits · checked {}\n",
        paint("1", "devblob git"),
        g.repos.len(),
        paint("1;33", &count(|r| r.tree.changed > 0).to_string()),
        paint("1;36", &count(|r| r.commits.unpushed > 0).to_string()),
        ago(g.scanned_at)
    );
    for r in &repos {
        let kind = match r.kind {
            git::RepoKind::Repo => "",
            git::RepoKind::Submodule => " (submodule)",
            git::RepoKind::Worktree => " (worktree)",
        };
        println!("{}{}  {}", paint("1", &pretty_path(&r.path)), paint("2", kind), paint("35", &r.branch_label()));
        if let Some(e) = &r.error {
            println!("   {}", paint("31", e));
        }
        if r.tree.changed > 0 {
            println!("   {}", paint("33", &format!("{} uncommitted: {}", r.tree.changed, change_text(&r.tree))));
        }
        if r.commits.unpushed > 0 {
            let why = if r.commits.has_remote { "" } else { " (no remote)" };
            println!("   {}", paint("36", &format!("{} unpushed{why}", r.commits.unpushed)));
        }
        if r.tree.behind > 0 {
            println!("   {}", paint("2", &format!("{} behind {}", r.tree.behind, r.tree.upstream.as_deref().unwrap_or("upstream"))));
        }
        if r.tree.stashes > 0 {
            println!("   {}", paint("2", &format!("{} stashed", r.tree.stashes)));
        }
        if a.verbose || !q.is_empty() && repos.len() == 1 {
            r.tree.files.iter().for_each(|f| println!("     {} {}", paint("33", &f.code), f.path));
            r.commits.list.iter().for_each(|c| println!("     {} {}  {}", paint("36", &c.hash), c.subject, paint("2", &ago(c.time))));
        }
    }
    if repos.is_empty() {
        println!(
            "{}",
            if q.is_empty() { "Everything is committed and pushed.".to_string() } else { format!("No repository matches '{q}'.") }
        );
    }
    Ok(())
}

fn cmd_rules() {
    let r = RuleSet::new();
    let line = |m: &rules::Meta, what: String| {
        println!("  {:<22} {} {:<34} {what}{}", m.id, m.category.emoji(), m.label, safety_tag(m.safety));
    };
    println!("{}", paint("1", "Global caches (fixed locations under ~)"));
    r.globals().for_each(|g| line(&g.meta, format!("~/{}", g.paths.join(", ~/"))));
    println!("\n{}", paint("1", "Project caches (directory name + marker in the parent)"));
    for p in r.projects() {
        let names = if let Some(pre) = p.prefix { format!("{pre}*") } else { p.names.join(" ") };
        let markers: Vec<String> = p.markers.iter().map(|m| m.to_string()).collect();
        line(&p.meta, format!("{names}  ⟵ {}", if markers.is_empty() { "any".into() } else { markers.join(" | ") }));
    }
    println!("\n{}", paint("1", "Build trees recognised by content"));
    r.contents().for_each(|c| line(&c.meta, format!("contains {}", c.all_of.join(" + "))));
    println!("\n{}", paint("1", "Measured and cleaned by the tool itself"));
    r.natives().for_each(|n| line(&n.meta, format!("{} {}", n.bin, n.measure.join(" "))));
}

fn cmd_status() -> Result<()> {
    match ipc::daemon_running() {
        Some(pid) => println!("daemon:  running (pid {pid})"),
        None => println!("daemon:  not running  (start: devblob run  ·  at login: devblob service install)"),
    }
    println!("service: {}", service::status());
    println!("state:   {}", config::state_path().display());
    println!("config:  {}", config::config_path().display());
    println!("widget:  {}", config::widget_path().display());
    let s = snapshot(false)?;
    println!();
    print_summary(&s);
    Ok(())
}

fn main() -> Result<()> {
    // `devblob list | head` should end quietly, not panic on a closed pipe.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let cli = Cli::parse();
    // Double-clicked DevBlob.app (no arguments): start the menu bar app instead of printing a list.
    let in_bundle = std::env::current_exe().map(|p| p.to_string_lossy().contains(".app/Contents/MacOS/")).unwrap_or(false);
    if cli.cmd.is_none() && in_bundle && !std::io::stdout().is_terminal() {
        return run_ui();
    }
    match cli.cmd {
        None => {
            cmd_list(ListArgs { top: 15, category: None, project: None, global: false, projects_only: false, json: false, fresh: false })
        }
        Some(Cmd::Run) => run_ui(),
        Some(Cmd::Daemon) => daemon::run_headless(),
        Some(Cmd::Scan { json }) => {
            let s = snapshot(true)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&s)?);
            } else {
                print_summary(&s);
                println!();
                let top: Vec<&Entry> = s.sorted().into_iter().take(10).collect();
                print_entries(&top);
            }
            Ok(())
        }
        Some(Cmd::List(a)) => cmd_list(a),
        Some(Cmd::Tree { top }) => cmd_tree(top),
        Some(Cmd::Projects { top }) => cmd_projects(top),
        Some(Cmd::Clean(a)) => cmd_clean(a),
        Some(Cmd::Status) => cmd_status(),
        Some(Cmd::Git(a)) => cmd_git(a),
        Some(Cmd::Tools) => cmd_tools(),
        Some(Cmd::Rules) => {
            cmd_rules();
            Ok(())
        }
        Some(Cmd::Service { action }) => match action {
            ServiceCmd::Install { headless } => {
                service::install(headless)?;
                println!("installed {} — devblob now starts at login", service::plist_path().display());
                Ok(())
            }
            ServiceCmd::Uninstall => {
                service::uninstall()?;
                println!("service removed");
                Ok(())
            }
            ServiceCmd::Status => {
                println!("{}", service::status());
                Ok(())
            }
        },
        Some(Cmd::Config { init }) => {
            if init && !config::config_path().exists() {
                config::Config::default().save()?;
            }
            println!("{}", config::config_path().display());
            if config::config_path().exists() {
                println!("\n{}", std::fs::read_to_string(config::config_path())?);
            } else {
                println!(
                    "(no file yet — defaults in use; `devblob config --init` writes them)\n\n{}",
                    toml::to_string_pretty(&config::Config::default())?
                );
            }
            Ok(())
        }
        Some(Cmd::Report { out }) => {
            let s = snapshot(false)?;
            let body = if out.extension().is_some_and(|e| e == "json") { serde_json::to_string_pretty(&s)? } else { report_html(&s)? };
            std::fs::write(&out, body)?;
            println!("wrote {}", out.display());
            Ok(())
        }
        Some(Cmd::Icon { out }) => write_icon(&out),
        Some(Cmd::Quit) => {
            ipc::request(&ipc::Request::Quit, Duration::from_secs(5))?;
            println!("devblob stopped");
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
fn run_ui() -> Result<()> {
    ui::run()
}

#[cfg(target_os = "macos")]
fn report_html(s: &Snapshot) -> Result<String> {
    let git = if config::Config::load().git { Some(git_snapshot(false)?) } else { None };
    Ok(ui::report_html(s, git.as_ref()))
}

#[cfg(target_os = "macos")]
fn write_icon(out: &std::path::Path) -> Result<()> {
    Ok(std::fs::write(out, ui::app_icon_png())?)
}

#[cfg(not(target_os = "macos"))]
fn write_icon(_: &std::path::Path) -> Result<()> {
    bail!("macOS only")
}

#[cfg(not(target_os = "macos"))]
fn report_html(_: &Snapshot) -> Result<String> {
    bail!("HTML reports are built with the macOS UI; use a .json file")
}

#[cfg(not(target_os = "macos"))]
fn run_ui() -> Result<()> {
    eprintln!("the menu bar UI is macOS-only; running the headless daemon");
    daemon::run_headless()
}

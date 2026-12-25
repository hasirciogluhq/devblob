//! The always-on engine: periodic full scans, live FSEvents updates, deletions and the IPC server.

use crate::clean::{self, CleanResult};
use crate::config::{Config, data_dir, socket_path};
use crate::git::GitSnapshot;
use crate::ipc::{Request, Response};
use crate::model::{Entry, Scope, Snapshot, disk_info, home, now};
use crate::rules::RuleSet;
use crate::scanner::{self, Limits, dir_size};
use crate::store;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use notify::{RecursiveMode, Watcher};
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub type ChangeHook = Box<dyn Fn() + Send + Sync>;

pub struct Engine {
    pub cfg: RwLock<Config>,
    pub rules: RuleSet,
    pub snap: RwLock<Snapshot>,
    pub git: RwLock<GitSnapshot>,
    git_lock: Mutex<()>,
    on_change: RwLock<Option<ChangeHook>>,
    scan_lock: Mutex<()>,
    rescan_now: (Sender<()>, Receiver<()>),
    pub quit: AtomicBool,
}

pub fn log(msg: impl AsRef<str>) {
    let t = now();
    eprintln!("[{t}] {}", msg.as_ref());
}

impl Engine {
    pub fn new() -> Arc<Engine> {
        let mut snap = store::load();
        snap.scanning = false;
        snap.disk = disk_info(&home());
        Arc::new(Engine {
            cfg: RwLock::new(Config::load()),
            rules: RuleSet::new(),
            snap: RwLock::new(snap),
            git: RwLock::new(GitSnapshot::load()),
            git_lock: Mutex::new(()),
            on_change: RwLock::new(None),
            scan_lock: Mutex::new(()),
            rescan_now: unbounded(),
            quit: AtomicBool::new(false),
        })
    }

    pub fn set_on_change(&self, f: ChangeHook) {
        *self.on_change.write() = Some(f);
    }

    fn changed(&self) {
        {
            let mut s = self.snap.write();
            s.updated_at = now();
        }
        let _ = store::save(&self.snap.read());
        self.notify_ui();
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.read().clone()
    }

    /// Full rescan (blocking). Concurrent calls coalesce.
    pub fn rescan(&self) {
        let Some(running) = self.scan_lock.try_lock() else {
            let _g = self.scan_lock.lock(); // wait for the running one
            return;
        };
        self.snap.write().scanning = true;
        self.notify_ui();
        let cfg = self.cfg.read().clone();
        let prev = self.snapshot();
        let t = Instant::now();
        let mut next = scanner::full_scan(&self.rules, &cfg, &prev);
        next.reclaimed_total = self.snap.read().reclaimed_total;
        log(format!(
            "scan: {} caches in {} projects, {} reclaimable, {:.1}s",
            next.entries.len(),
            next.projects.len(),
            crate::model::human(next.reclaimable()),
            t.elapsed().as_secs_f32()
        ));
        {
            let mut s = self.snap.write();
            // What was deleted while the scan ran must not come back with it.
            next.entries.retain(|e| prev.find(&e.id).is_none() || s.find(&e.id).is_some());
            *s = next;
        }
        self.changed();
        drop(running); // the watcher waits for scans, not for git
        self.refresh_git();
    }

    pub fn request_rescan(&self) {
        let _ = self.rescan_now.0.send(());
    }

    /// Delete entries: detach synchronously (instant), purge in the background.
    pub fn clean(self: &Arc<Self>, ids: &[String]) -> Vec<CleanResult> {
        let use_trash = self.cfg.read().use_trash;
        let entries: Vec<_> = {
            let s = self.snap.read();
            ids.iter().filter_map(|id| s.find(id).cloned()).collect()
        };
        let mut results = Vec::new();
        for e in entries {
            let freed = match e.scope {
                Scope::Native => clean::free_native(&self.rules, &e, use_trash),
                _ => clean::detach(&self.rules, &e, use_trash).map(|detached| {
                    self.purge_in_background(e.clone(), detached);
                    e.size
                }),
            };
            if let Ok(freed) = freed {
                log(format!("clean: {} ({})", e.path.display(), crate::model::human(freed)));
                let mut s = self.snap.write();
                s.entries.retain(|x| x.id != e.id);
                s.reclaimed_total += freed;
            }
            results.push(CleanResult::new(&e, freed));
        }
        self.changed();
        results
    }

    fn purge_in_background(self: &Arc<Self>, e: Entry, detached: PathBuf) {
        let me = self.clone();
        std::thread::spawn(move || {
            if let Err(err) = clean::purge_detached(&e, &detached) {
                log(format!("purge failed: {err:#}"));
            }
            me.snap.write().disk = disk_info(&home());
            me.changed();
            // git may have seen the half-deleted directory as a new file.
            me.apply_git_events(std::iter::once(&e.path));
        });
    }

    /// Ask git about every repository the last scan or the watcher found (blocking). Does nothing when turned off.
    pub fn refresh_git(&self) {
        if !self.cfg.read().git {
            return;
        }
        let _g = self.git_lock.lock();
        let cfg = self.cfg.read().clone();
        let limits = Limits::new(&self.rules, &cfg);
        let mut paths = self.snap.read().repo_paths();
        let prev = self.git.read().clone();
        let known: HashSet<PathBuf> = paths.iter().cloned().collect();
        paths.extend(prev.repos.iter().map(|r| &r.path).filter(|p| !known.contains(*p) && limits.allows(p)).cloned());
        let next = GitSnapshot::scan(&paths, &prev);
        log(format!("git: {} repositories in {} ms", next.repos.len(), next.duration_ms));
        self.store_git(next);
    }

    fn store_git(&self, next: GitSnapshot) {
        if let Err(e) = next.save() {
            log(format!("save git state: {e:#}"));
        }
        *self.git.write() = next;
        self.notify_ui();
    }

    fn notify_ui(&self) {
        if let Some(f) = self.on_change.read().as_ref() {
            f();
        }
    }

    /// Start every background thread. Returns immediately.
    pub fn start(self: &Arc<Self>) {
        clean::purge_leftovers();
        // Files may have changed while devblob was not running.
        let me = self.clone();
        std::thread::spawn(move || me.refresh_git());
        self.spawn_scheduler();
        if self.cfg.read().watch {
            self.spawn_watcher();
        }
        self.spawn_ipc();
        self.spawn_disk_poller();
    }

    fn spawn_scheduler(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::Builder::new()
            .name("scheduler".into())
            .spawn(move || {
                loop {
                    let interval = me.cfg.read().rescan_interval.max(60) as i64;
                    let last = me.snap.read().last_full_scan;
                    let due = last + interval - now();
                    if due <= 0 {
                        me.rescan();
                        continue;
                    }
                    match me.rescan_now.1.recv_timeout(Duration::from_secs(due as u64)) {
                        Ok(()) => {
                            while me.rescan_now.1.try_recv().is_ok() {}
                            me.rescan();
                        }
                        Err(RecvTimeoutError::Timeout) => me.rescan(),
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("spawn scheduler");
    }

    fn spawn_disk_poller(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(20));
                let d = disk_info(&home());
                let changed = {
                    let mut s = me.snap.write();
                    let diff = s.disk.free.abs_diff(d.free);
                    s.disk = d;
                    diff > 50_000_000
                };
                if changed {
                    me.changed();
                }
            }
        });
    }

    fn spawn_watcher(self: &Arc<Self>) {
        let (tx, rx) = unbounded::<PathBuf>();
        let roots = {
            let mut r = self.cfg.read().root_paths();
            // Global caches under ~/Library are outside the default walk roots.
            r.push(home().join("Library/Caches"));
            r.push(home().join("Library/Developer"));
            r.retain(|p| p.is_dir());
            r
        };
        let mut watcher = match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                for p in ev.paths {
                    let _ = tx.send(p);
                }
            }
        }) {
            Ok(w) => w,
            Err(e) => {
                log(format!("watcher unavailable: {e}"));
                return;
            }
        };
        for r in &roots {
            if let Err(e) = watcher.watch(r, RecursiveMode::Recursive) {
                log(format!("watch {}: {e}", r.display()));
            }
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("watcher".into())
            .spawn(move || {
                let _keep = watcher;
                let ignore_prefix = data_dir();
                let mut pending: HashSet<PathBuf> = HashSet::new();
                let mut first = Instant::now();
                loop {
                    match rx.recv_timeout(Duration::from_secs(2)) {
                        Ok(p) => {
                            if pending.is_empty() {
                                first = Instant::now();
                            }
                            let s = p.to_string_lossy();
                            if !s.contains("/.git/objects/") && !s.contains(".devblob-trash-") && !p.starts_with(&ignore_prefix) {
                                pending.insert(p);
                            }
                            // Keep collecting while a burst (npm install) is going on, up to 10 s.
                            if first.elapsed() < Duration::from_secs(10) {
                                continue;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    // A running scan would overwrite what is found now: keep the batch until it is done.
                    if !pending.is_empty() && !me.scan_lock.is_locked() {
                        let batch: Vec<PathBuf> = pending.drain().collect();
                        let (git, files): (Vec<_>, Vec<_>) = batch.iter().cloned().partition(|p| p.to_string_lossy().contains("/.git/"));
                        me.apply_fs_events(&files);
                        me.apply_git_events(files.iter().chain(&git));
                    }
                }
            })
            .expect("spawn watcher");
    }

    /// Re-read the repositories these paths belong to. Build output does not count as a change.
    fn apply_git_events<'a>(&self, paths: impl Iterator<Item = &'a PathBuf>) {
        if !self.cfg.read().git {
            return;
        }
        let limits = Limits::new(&self.rules, &self.cfg.read().clone());
        // One lock at a time: the UI thread reads both too.
        let paths: Vec<&PathBuf> = {
            let s = self.snap.read();
            paths.filter(|p| !s.entries.iter().any(|e| p.starts_with(&e.path))).collect()
        };
        let mut dirty: HashSet<PathBuf> = {
            let git = self.git.read();
            paths.into_iter().flat_map(|p| git.touched_by(p)).collect()
        };
        dirty.retain(|repo| limits.allows(repo));
        if dirty.is_empty() {
            return;
        }
        let _g = self.git_lock.lock();
        let mut next = self.git.read().clone();
        if next.refresh(&dirty) {
            self.store_git(next);
        }
    }

    /// Turn raw FSEvents paths into: re-measured entries, new entries, removed entries.
    fn apply_fs_events(&self, paths: &[PathBuf]) {
        // Each new path contributes its possible cache directories, outermost first.
        let (mut dirty, mut new_dirs): (HashSet<PathBuf>, HashSet<Vec<PathBuf>>) = (HashSet::new(), HashSet::new());
        {
            let roots = self.cfg.read().root_paths();
            let s = self.snap.read();
            for p in paths {
                if let Some(e) = s.entries.iter().find(|e| p.starts_with(&e.path)) {
                    dirty.insert(e.path.clone());
                    continue;
                }
                if !roots.iter().any(|r| p.starts_with(r)) {
                    continue;
                }
                // `.../node_modules/x/dist/y` → `.../node_modules`, then `.../node_modules/x/dist`.
                let below_root = p.ancestors().take_while(|a| !roots.iter().any(|r| a == r));
                let mut cands: Vec<PathBuf> = below_root
                    .filter(|a| a.file_name().is_some_and(|n| self.rules.is_candidate_name(&n.to_string_lossy())))
                    .map(Path::to_path_buf)
                    .collect();
                cands.reverse();
                if p.file_name().is_some_and(|n| n == "CMakeCache.txt" || n == "build.ninja") {
                    cands.extend(p.parent().map(Path::to_path_buf));
                }
                if !cands.is_empty() {
                    new_dirs.insert(cands);
                }
            }
        }
        if dirty.is_empty() && new_dirs.is_empty() {
            return;
        }
        let cfg = self.cfg.read().clone();
        let limits = Limits::new(&self.rules, &cfg);
        let measured: Vec<(PathBuf, Option<scanner::SizeInfo>)> =
            dirty.par_iter().map(|p| (p.clone(), if p.is_dir() { Some(dir_size(p)) } else { None })).collect();
        let found: HashMap<PathBuf, scanner::Candidate> = new_dirs
            .par_iter()
            .filter_map(|cands| cands.iter().find_map(|d| scanner::probe(&self.rules, &limits, d)))
            .map(|c| (c.path.clone(), c))
            .collect();
        let fresh: Vec<_> = found.into_par_iter().map(|(_, c)| c.measure(None)).filter(|e| e.size >= cfg.min_size).collect();
        let mut s = self.snap.write();
        let t = now();
        for (p, size) in measured {
            match size {
                Some(sz) => {
                    if let Some(e) = s.entries.iter_mut().find(|e| e.path == p) {
                        e.size = sz.bytes;
                        e.files = sz.files;
                        e.newest = e.newest.max(sz.newest);
                        e.scanned_at = t;
                        e.last_seen = t;
                    }
                }
                None => s.entries.retain(|e| e.path != p),
            }
        }
        for e in fresh {
            if !s.entries.iter().any(|x| x.path == e.path || e.path.starts_with(&x.path)) {
                log(format!("new cache: {} ({})", e.path.display(), crate::model::human(e.size)));
                s.entries.push(e);
            }
        }
        s.entries.sort_by(|a, b| b.size.cmp(&a.size));
        s.disk = disk_info(&home());
        drop(s);
        self.changed();
    }

    fn spawn_ipc(self: &Arc<Self>) {
        let sock = socket_path();
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::remove_file(&sock);
        let listener = match UnixListener::bind(&sock) {
            Ok(l) => l,
            Err(e) => {
                log(format!("ipc bind {}: {e}", sock.display()));
                return;
            }
        };
        let me = self.clone();
        std::thread::Builder::new()
            .name("ipc".into())
            .spawn(move || {
                for conn in listener.incoming().flatten() {
                    let me = me.clone();
                    std::thread::spawn(move || {
                        let mut w = match conn.try_clone() {
                            Ok(w) => w,
                            Err(_) => return,
                        };
                        let mut line = String::new();
                        if BufReader::new(conn).read_line(&mut line).is_err() {
                            return;
                        }
                        let resp = match serde_json::from_str::<Request>(&line) {
                            Ok(req) => me.handle(req),
                            Err(e) => Response::err(format!("bad request: {e}")),
                        };
                        let mut out = serde_json::to_string(&resp).unwrap_or_default();
                        out.push('\n');
                        let _ = w.write_all(out.as_bytes());
                    });
                }
            })
            .expect("spawn ipc");
    }

    fn handle(self: &Arc<Self>, req: Request) -> Response {
        match req {
            Request::Ping => {
                Response { ok: true, pid: Some(std::process::id()), version: Some(env!("CARGO_PKG_VERSION").into()), ..Default::default() }
            }
            Request::Snapshot => Response { ok: true, snapshot: Some(self.snapshot()), ..Default::default() },
            Request::Rescan { wait } => {
                if wait {
                    self.rescan();
                    Response { ok: true, snapshot: Some(self.snapshot()), ..Default::default() }
                } else {
                    self.request_rescan();
                    Response::ok()
                }
            }
            Request::Clean { ids } => Response { ok: true, cleaned: Some(self.clean(&ids)), ..Default::default() },
            Request::Git { fresh } => {
                if fresh {
                    self.refresh_git();
                }
                Response { ok: true, git: Some(self.git.read().clone()), ..Default::default() }
            }
            Request::Quit => {
                self.quit.store(true, Ordering::SeqCst);
                let _ = std::fs::remove_file(socket_path());
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(200));
                    std::process::exit(0);
                });
                Response::ok()
            }
        }
    }
}

/// Headless daemon (no menu bar): blocks forever.
pub fn run_headless() -> anyhow::Result<()> {
    if let Some(pid) = crate::ipc::daemon_running() {
        anyhow::bail!("devblob is already running (pid {pid})");
    }
    let e = Engine::new();
    e.start();
    log("devblob daemon started (headless)");
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

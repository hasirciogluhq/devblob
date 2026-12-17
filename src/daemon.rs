//! The always-on engine: periodic full scans, live FSEvents updates, deletions and the IPC server.

use crate::clean::{self, CleanResult};
use crate::config::{Config, data_dir, socket_path};
use crate::ipc::{Request, Response};
use crate::model::{Snapshot, disk_info, home, now};
use crate::rules::RuleSet;
use crate::scanner::{self, dir_size};
use crate::store;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use notify::{RecursiveMode, Watcher};
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use std::collections::HashSet;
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
        if let Some(f) = self.on_change.read().as_ref() {
            f();
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snap.read().clone()
    }

    /// Full rescan (blocking). Concurrent calls coalesce.
    pub fn rescan(&self) {
        let Some(_g) = self.scan_lock.try_lock() else {
            let _g = self.scan_lock.lock(); // wait for the running one
            return;
        };
        self.snap.write().scanning = true;
        if let Some(f) = self.on_change.read().as_ref() {
            f();
        }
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
        *self.snap.write() = next;
        self.changed();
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
            match clean::detach(&self.rules, &e, use_trash) {
                Ok(detached) => {
                    log(format!("clean: {} ({})", e.path.display(), crate::model::human(e.size)));
                    let me = self.clone();
                    let keep_root = e.keep_root;
                    let orig = e.path.clone();
                    std::thread::spawn(move || {
                        let r = if keep_root && detached == orig {
                            // Could not rename: empty the directory in place.
                            std::fs::read_dir(&orig)
                                .map(|rd| {
                                    for c in rd.flatten() {
                                        let p = c.path();
                                        let _ = if p.is_dir() { clean::purge(&p) } else { std::fs::remove_file(&p).map_err(Into::into) };
                                    }
                                })
                                .map_err(anyhow::Error::from)
                        } else {
                            clean::purge(&detached)
                        };
                        if let Err(err) = r {
                            log(format!("purge failed: {err:#}"));
                        }
                        me.snap.write().disk = disk_info(&home());
                        me.changed();
                    });
                    {
                        let mut s = self.snap.write();
                        s.entries.retain(|x| x.id != e.id);
                        s.reclaimed_total += e.size;
                    }
                    results.push(CleanResult { id: e.id.clone(), path: e.path.clone(), freed: e.size, ok: true, error: None });
                }
                Err(err) => results.push(CleanResult {
                    id: e.id.clone(),
                    path: e.path.clone(),
                    freed: 0,
                    ok: false,
                    error: Some(format!("{err:#}")),
                }),
            }
        }
        self.changed();
        results
    }

    /// Start every background thread. Returns immediately.
    pub fn start(self: &Arc<Self>) {
        clean::purge_leftovers();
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
                            if !s.contains("/.git/") && !s.contains(".devblob-trash-") && !p.starts_with(&ignore_prefix) {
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
                    if !pending.is_empty() {
                        let batch: Vec<PathBuf> = pending.drain().collect();
                        me.apply_fs_events(&batch);
                    }
                }
            })
            .expect("spawn watcher");
    }

    /// Turn raw FSEvents paths into: re-measured entries, new entries, removed entries.
    fn apply_fs_events(&self, paths: &[PathBuf]) {
        if self.scan_lock.is_locked() {
            return; // a full scan will see it anyway
        }
        let (mut dirty, mut new_dirs): (HashSet<PathBuf>, HashSet<PathBuf>) = (HashSet::new(), HashSet::new());
        {
            let s = self.snap.read();
            let roots = self.cfg.read().root_paths();
            for p in paths {
                if let Some(e) = s.entries.iter().find(|e| p.starts_with(&e.path)) {
                    dirty.insert(e.path.clone());
                    continue;
                }
                if !roots.iter().any(|r| p.starts_with(r)) {
                    continue;
                }
                // Topmost ancestor that could be a cache dir (`.../node_modules/x/y` → `.../node_modules`).
                let mut cand: Option<&Path> = None;
                for a in p.ancestors() {
                    if roots.iter().any(|r| a == r) {
                        break;
                    }
                    if let Some(n) = a.file_name()
                        && self.rules.is_candidate_name(&n.to_string_lossy())
                    {
                        cand = Some(a);
                    }
                }
                if let Some(c) = cand {
                    new_dirs.insert(c.to_path_buf());
                } else if p.file_name().is_some_and(|n| n == "CMakeCache.txt" || n == "build.ninja")
                    && let Some(parent) = p.parent()
                {
                    new_dirs.insert(parent.to_path_buf());
                }
            }
        }
        if dirty.is_empty() && new_dirs.is_empty() {
            return;
        }
        let min = self.cfg.read().min_size;
        let measured: Vec<(PathBuf, Option<scanner::SizeInfo>)> =
            dirty.par_iter().map(|p| (p.clone(), if p.is_dir() { Some(dir_size(p)) } else { None })).collect();
        let fresh: Vec<_> =
            new_dirs.par_iter().filter_map(|d| scanner::probe(&self.rules, d)).map(|c| c.measure(None)).filter(|e| e.size >= min).collect();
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

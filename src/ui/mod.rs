//! macOS front end: menu bar item (live title + native tree menu), a popover dashboard (WebKit),
//! and an Activity-Monitor-style live Dock tile. The daemon engine runs in the same process.

mod dock;
mod icons;

use crate::config::{Config, config_path};
use crate::daemon::{Engine, log};
use crate::model::{Entry, Scope, Snapshot, ago, human, human_short, path_id, pretty_path};
use crate::rules::{Category, Safety};
use crate::store::display_name;
use crate::{ipc, service};
use anyhow::Result;
use parking_lot::Mutex;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS, EventLoopWindowTargetExtMacOS, WindowBuilderExtMacOS};
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::{WebView, WebViewBuilder};

const POPOVER_HTML: &str = include_str!("popover.html");
const POP_W: f64 = 452.0;
const POP_H: f64 = 640.0;

#[derive(Debug)]
enum UserEvent {
    Changed,
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    Ipc(String),
    Toast(String),
}

struct App {
    engine: Arc<Engine>,
    proxy: EventLoopProxy<UserEvent>,
    tray: Option<TrayIcon>,
    window: Option<Window>,
    webview: Option<WebView>,
    web_ready: bool,
    last_menu: Instant,
    menu_dirty: bool,
    last_anim: Instant,
    phase: f32,
    last_tray_rect: Option<tray_icon::Rect>,
    hidden_at: Instant,
    shown_at: Instant,
}

fn notify(title: &str, body: &str) {
    let script = format!("display notification \"{}\" with title \"{}\"", body.replace('"', "'"), title.replace('"', "'"));
    std::thread::spawn(move || {
        let _ = std::process::Command::new("osascript").args(["-e", &script]).output();
    });
}

fn item(id: impl AsRef<str>, text: impl AsRef<str>, enabled: bool) -> MenuItem {
    MenuItem::with_id(id.as_ref(), text, enabled, None)
}

fn label(text: impl AsRef<str>) -> MenuItem {
    MenuItem::new(text, false, None)
}

fn entry_submenu(e: &Entry, name: &str) -> Submenu {
    let tag = match e.safety {
        Safety::Safe => "",
        Safety::Caution => "  ⚠︎",
        Safety::ReportOnly => "  ⓘ",
    };
    let sm = Submenu::new(format!("{}   {} {}{}", human(e.size), e.category.emoji(), name, tag), true);
    let items: Vec<Box<dyn IsMenuItem>> = {
        let mut v: Vec<Box<dyn IsMenuItem>> = Vec::new();
        if e.safety != Safety::ReportOnly {
            v.push(Box::new(item(format!("del:{}", e.id), format!("Delete  ({})", human(e.size)), true)));
        }
        v.push(Box::new(item(format!("reveal:{}", e.id), "Reveal in Finder", true)));
        v.push(Box::new(item(format!("copy:{}", e.id), "Copy Path", true)));
        v.push(Box::new(PredefinedMenuItem::separator()));
        v.push(Box::new(label(pretty_path(&e.path))));
        v.push(Box::new(label(format!("{} · {} files · used {}", e.label, e.files, ago(e.newest)))));
        if e.safety == Safety::Caution {
            v.push(Box::new(label("⚠︎ costly to rebuild (toolchain, venv, repo …)")));
        }
        if let Some(h) = &e.hint {
            v.push(Box::new(label(format!("native: {h}"))));
        }
        v
    };
    for i in &items {
        let _ = sm.append(i.as_ref());
    }
    sm
}

fn build_menu(s: &Snapshot, cfg: &Config) -> Menu {
    let m = Menu::new();
    let used = s.disk.total.saturating_sub(s.disk.free);
    let _ = m.append(&label(format!("devblob — {} reclaimable", human(s.reclaimable()))));
    let _ = m.append(&label(format!(
        "Disk {} free of {} ({}% used)",
        human(s.disk.free),
        human(s.disk.total),
        if s.disk.total > 0 { used * 100 / s.disk.total } else { 0 }
    )));
    let _ = m.append(&label(if s.scanning {
        "Scanning…".to_string()
    } else {
        format!("{} caches · scanned {} ({:.1}s)", s.entries.len(), ago(s.last_full_scan), s.scan_duration_ms as f64 / 1000.0)
    }));
    let _ = m.append(&PredefinedMenuItem::separator());

    // Largest caches, flat.
    let _ = m.append(&label("Largest caches"));
    for e in s.sorted().into_iter().take(12) {
        let _ = m.append(&entry_submenu(e, &display_name(e)));
    }
    let _ = m.append(&PredefinedMenuItem::separator());

    // File-tree mode: project → caches.
    let by_project = Submenu::new("By Project", true);
    for (proj, total, es) in s.by_project().into_iter().take(40) {
        let (title, key) = match &proj {
            Some(p) => (pretty_path(p), path_id(p)),
            None => ("Global caches".to_string(), "global".to_string()),
        };
        let sm = Submenu::new(format!("{}   {}", human(total), title), true);
        let safe: u64 = es.iter().filter(|e| e.safety == Safety::Safe).map(|e| e.size).sum();
        if safe > 0 {
            let _ = sm.append(&item(format!("delproj:{key}"), format!("Clean all safe caches ({})", human(safe)), true));
            let _ = sm.append(&PredefinedMenuItem::separator());
        }
        for e in es.iter().take(30) {
            let name = match &proj {
                Some(p) => e.path.strip_prefix(p).map(|r| r.display().to_string()).unwrap_or_else(|_| pretty_path(&e.path)),
                None => e.label.clone(),
            };
            let _ = sm.append(&entry_submenu(e, &name));
        }
        let _ = by_project.append(&sm);
    }
    let _ = m.append(&by_project);

    let by_cat = Submenu::new("By Category", true);
    let mut cats: Vec<(Category, (u64, usize))> = s.by_category().into_iter().collect();
    cats.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    for (c, (size, n)) in cats {
        let sm = Submenu::new(format!("{}   {} {}  ({n})", human(size), c.emoji(), c.label()), true);
        let es: Vec<&Entry> = s.sorted().into_iter().filter(|e| e.category == c).collect();
        let safe: u64 = es.iter().filter(|e| e.safety == Safety::Safe).map(|e| e.size).sum();
        if safe > 0 {
            let key = serde_json::to_value(c).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
            let _ = sm.append(&item(format!("delcat:{key}"), format!("Clean all safe {} caches ({})", c.label(), human(safe)), true));
            let _ = sm.append(&PredefinedMenuItem::separator());
        }
        for e in es.into_iter().take(30) {
            let _ = sm.append(&entry_submenu(e, &display_name(e)));
        }
        let _ = by_cat.append(&sm);
    }
    let _ = m.append(&by_cat);
    let _ = m.append(&PredefinedMenuItem::separator());

    let _ = m.append(&item("gui", "Open Dashboard…", true));
    let _ = m.append(&item("rescan", if s.scanning { "Scanning…" } else { "Rescan Now" }, !s.scanning));
    let _ = m.append(&PredefinedMenuItem::separator());
    let _ = m.append(&CheckMenuItem::with_id("dock", "Live Icon in Dock", true, cfg.dock, None));
    let _ = m.append(&CheckMenuItem::with_id("login", "Launch at Login", true, service::is_installed(), None));
    let title_menu = Submenu::new("Menu Bar Shows", true);
    for (id, t) in [("title:reclaimable", "Reclaimable Size"), ("title:free", "Free Disk Space"), ("title:none", "Icon Only")] {
        let _ = title_menu.append(&CheckMenuItem::with_id(id, t, true, cfg.menubar_title == id.trim_start_matches("title:"), None));
    }
    let _ = m.append(&title_menu);
    let _ = m.append(&item("config", "Open Config File…", true));
    let _ = m.append(&PredefinedMenuItem::separator());
    if s.reclaimed_total > 0 {
        let _ = m.append(&label(format!("{} freed by devblob so far", human(s.reclaimed_total))));
    }
    let _ = m.append(&item("quit", "Quit devblob", true));
    m
}

fn payload(s: &Snapshot) -> serde_json::Value {
    let entries: Vec<_> = s
        .sorted()
        .into_iter()
        .map(|e| {
            json!({
                "id": e.id, "name": display_name(e), "path": pretty_path(&e.path), "label": e.label,
                "cat": e.category, "emoji": e.category.emoji(), "size": e.size, "size_text": human(e.size),
                "safety": e.safety, "used_ago": ago(e.newest), "hint": e.hint, "files": e.files,
            })
        })
        .collect();
    let by_id: HashMap<&str, &serde_json::Value> = entries.iter().map(|v| (v["id"].as_str().unwrap_or(""), v)).collect();
    let mut cats: Vec<_> = s.by_category().into_iter().collect();
    cats.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    let projects: Vec<_> = s
        .by_project()
        .into_iter()
        .map(|(p, size, es)| {
            json!({
                "key": p.as_ref().map(|x| path_id(x)).unwrap_or_else(|| "global".into()),
                "name": p.as_ref().and_then(|x| x.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Global caches".into()),
                "path": p.as_ref().map(|x| pretty_path(x)).unwrap_or_else(|| "~/.cargo, ~/Library/Caches, …".into()),
                "size": size, "entry_ids": es.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "reclaimable": s.reclaimable(), "reclaimable_text": human(s.reclaimable()),
        "disk_total": s.disk.total, "disk_free": s.disk.free,
        "disk_total_text": human(s.disk.total), "disk_free_text": human(s.disk.free),
        "scanning": s.scanning, "last_scan_ago": ago(s.last_full_scan),
        "scan_secs": format!("{:.1}", s.scan_duration_ms as f64 / 1000.0),
        "reclaimed_total": s.reclaimed_total, "reclaimed_total_text": human(s.reclaimed_total),
        "project_count": s.entries.iter().filter_map(|e| e.project.as_ref()).collect::<std::collections::HashSet<_>>().len(),
        "entries": entries,
        "byId": by_id,
        "categories": cats.into_iter().map(|(c, (size, n))| json!({"key": c, "label": c.label(), "emoji": c.emoji(), "size": size, "size_text": human(size), "count": n})).collect::<Vec<_>>(),
        "projects": projects,
    })
}

impl App {
    fn snapshot(&self) -> Snapshot {
        self.engine.snapshot()
    }

    fn title_text(&self, s: &Snapshot) -> Option<String> {
        let cfg = self.engine.cfg.read();
        let scan = if s.scanning { " ⟳" } else { "" };
        match cfg.menubar_title.as_str() {
            "none" => {
                if s.scanning {
                    Some(scan.into())
                } else {
                    None
                }
            }
            "free" => Some(format!(" {} free{scan}", human_short(s.disk.free))),
            _ => Some(format!(" {}{scan}", human_short(s.reclaimable()))),
        }
    }

    fn refresh_tray(&mut self, rebuild_menu: bool) {
        let s = self.snapshot();
        let Some(tray) = &self.tray else { return };
        tray.set_title(self.title_text(&s));
        let _ = tray.set_tooltip(Some(format!("devblob — {} reclaimable, {} free", human(s.reclaimable()), human(s.disk.free))));
        if rebuild_menu {
            if self.last_menu.elapsed() > Duration::from_millis(1500) {
                tray.set_menu(Some(Box::new(build_menu(&s, &self.engine.cfg.read()))));
                self.last_menu = Instant::now();
                self.menu_dirty = false;
            } else {
                self.menu_dirty = true;
            }
        }
    }

    fn refresh_dock(&self) {
        if !self.engine.cfg.read().dock {
            return;
        }
        let s = self.snapshot();
        let total = s.reclaimable().max(1) as f32;
        let mut cats: Vec<u64> = s.by_category().values().map(|v| v.0).collect();
        cats.sort_by(|a, b| b.cmp(a));
        let st = icons::TileState {
            disk_total: s.disk.total,
            disk_free: s.disk.free,
            reclaimable: s.reclaimable(),
            shares: cats.into_iter().map(|c| c as f32 / total).collect(),
            scanning: s.scanning,
            phase: self.phase,
        };
        let badge =
            if s.disk.total > 0 && s.disk.free < s.disk.total / 20 { Some(format!("{} free", human_short(s.disk.free))) } else { None };
        dock::set_icon(&icons::dock_tile(&st), badge.as_deref());
    }

    fn push_web(&self) {
        if let (Some(w), true) = (&self.webview, self.web_ready) {
            let visible = self.window.as_ref().is_some_and(|w| w.is_visible());
            if visible {
                let _ = w.evaluate_script(&format!("window.devblob.update({})", payload(&self.snapshot())));
            }
        }
    }

    fn toggle_popover(&mut self, rect: Option<tray_icon::Rect>) {
        let Some(win) = &self.window else { return };
        if win.is_visible() {
            win.set_visible(false);
            return;
        }
        // Clicking the icon while the popover is open first blurs it (hiding it); don't reopen.
        if self.hidden_at.elapsed() < Duration::from_millis(250) {
            return;
        }
        let scale = win.scale_factor();
        let w = POP_W * scale;
        let rect = rect.or_else(|| self.tray.as_ref().and_then(|t| t.rect())).or(self.last_tray_rect).filter(|r| r.size.width > 0);
        let monitor = win.primary_monitor().or_else(|| win.current_monitor());
        let (mut x, y) = match rect {
            Some(r) => (r.position.x + r.size.width as f64 / 2.0 - w / 2.0, r.position.y + r.size.height as f64 + 2.0 * scale),
            // Not laid out yet (first launch / Dock click): top-right, under the menu bar.
            None => match &monitor {
                Some(m) => (m.position().x as f64 + m.size().width as f64 - w - 10.0 * scale, m.position().y as f64 + 30.0 * scale),
                None => (0.0, 30.0),
            },
        };
        if let Some(m) = &monitor {
            let max_x = m.position().x as f64 + m.size().width as f64 - w - 8.0 * scale;
            x = x.min(max_x).max(m.position().x as f64);
        }
        win.set_outer_position(PhysicalPosition::new(x, y));
        dock::activate();
        win.set_visible(true);
        win.set_focus();
        self.shown_at = Instant::now();
        self.push_web();
    }

    fn delete(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let s = self.snapshot();
        let es: Vec<&Entry> = ids.iter().filter_map(|i| s.find(i)).collect();
        let total: u64 = es.iter().map(|e| e.size).sum();
        if self.engine.cfg.read().confirm_delete {
            let what = if es.len() == 1 { pretty_path(&es[0].path) } else { format!("{} caches", es.len()) };
            if !dock::confirm(
                &format!("Delete {what}?"),
                &format!("{} will be freed. Caches are rebuilt by their tools when needed.", human(total)),
            ) {
                self.push_web();
                return;
            }
        }
        let engine = self.engine.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let r = engine.clean(&ids);
            let freed: u64 = r.iter().filter(|x| x.ok).map(|x| x.freed).sum();
            let failed: Vec<String> = r.iter().filter(|x| !x.ok).filter_map(|x| x.error.clone()).collect();
            let msg = if failed.is_empty() {
                format!("Freed {}", human(freed))
            } else {
                format!("Freed {} · {} failed: {}", human(freed), failed.len(), failed[0])
            };
            notify("devblob", &msg);
            let _ = proxy.send_event(UserEvent::Toast(msg));
        });
    }

    fn on_menu(&mut self, id: &str, target: &tao::event_loop::EventLoopWindowTarget<UserEvent>, cf: &mut ControlFlow) {
        let s = self.snapshot();
        let (cmd, arg) = id.split_once(':').unwrap_or((id, ""));
        match cmd {
            "del" => self.delete(vec![arg.to_string()]),
            "delproj" => {
                let ids = s
                    .entries
                    .iter()
                    .filter(|e| e.safety == Safety::Safe)
                    .filter(|e| match (arg, &e.project, e.scope) {
                        ("global", _, Scope::Global) => true,
                        (k, Some(p), Scope::Project) => path_id(p) == k,
                        _ => false,
                    })
                    .map(|e| e.id.clone())
                    .collect();
                self.delete(ids);
            }
            "delcat" => {
                let ids = s
                    .entries
                    .iter()
                    .filter(|e| e.safety == Safety::Safe && Category::parse(arg) == Some(e.category))
                    .map(|e| e.id.clone())
                    .collect();
                self.delete(ids);
            }
            "reveal" => {
                if let Some(e) = s.find(arg) {
                    let _ = std::process::Command::new("open").arg("-R").arg(&e.path).spawn();
                }
            }
            "copy" => {
                if let Some(e) = s.find(arg) {
                    use std::io::Write;
                    if let Ok(mut c) = std::process::Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn() {
                        let _ = c.stdin.take().map(|mut i| i.write_all(e.path.display().to_string().as_bytes()));
                        let _ = c.wait();
                    }
                }
            }
            "gui" => self.toggle_popover(None),
            "rescan" => self.engine.request_rescan(),
            "dock" => {
                let on = {
                    let mut c = self.engine.cfg.write();
                    c.dock = !c.dock;
                    let _ = c.save();
                    c.dock
                };
                target.set_activation_policy_at_runtime(if on { ActivationPolicy::Regular } else { ActivationPolicy::Accessory });
                if on {
                    self.refresh_dock();
                }
                self.refresh_tray(true);
            }
            "login" => {
                let r = if service::is_installed() { service::remove_login_item() } else { service::install_login_item() };
                if let Err(e) = r {
                    notify("devblob", &format!("Launch at login: {e}"));
                }
                self.refresh_tray(true);
            }
            "title" => {
                {
                    let mut c = self.engine.cfg.write();
                    c.menubar_title = arg.to_string();
                    let _ = c.save();
                }
                self.last_menu = Instant::now() - Duration::from_secs(5);
                self.refresh_tray(true);
            }
            "config" => {
                if !config_path().exists() {
                    let _ = self.engine.cfg.read().save();
                }
                let _ = std::process::Command::new("open").arg("-t").arg(config_path()).spawn();
            }
            "quit" => {
                let _ = std::fs::remove_file(crate::config::socket_path());
                *cf = ControlFlow::Exit;
            }
            _ => {}
        }
    }

    fn on_ipc(&mut self, msg: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(msg) else { return };
        match v["cmd"].as_str().unwrap_or("") {
            "ready" => {
                self.web_ready = true;
                self.push_web();
            }
            "delete" => {
                let ids =
                    v["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                self.delete(ids);
            }
            "reveal" => {
                if let Some(e) = self.snapshot().find(v["id"].as_str().unwrap_or("")) {
                    let _ = std::process::Command::new("open").arg("-R").arg(&e.path).spawn();
                }
            }
            "rescan" => self.engine.request_rescan(),
            "close" => {
                if let Some(w) = &self.window {
                    w.set_visible(false);
                }
            }
            "menu" => {
                if let Some(w) = &self.window {
                    w.set_visible(false);
                }
                if let Some(t) = &self.tray {
                    t.show_menu();
                }
            }
            _ => {}
        }
    }
}

/// Static app icon: the live tile frozen at a pleasant sample state.
pub fn app_icon_png() -> Vec<u8> {
    icons::dock_tile(&icons::TileState {
        disk_total: 500_000_000_000,
        disk_free: 190_000_000_000,
        reclaimable: 42_000_000_000,
        shares: vec![0.38, 0.27, 0.17, 0.1, 0.08],
        scanning: false,
        phase: 0.0,
    })
}

/// The dashboard as a standalone HTML file with the data baked in (`devblob report --html`).
pub fn report_html(s: &Snapshot) -> String {
    let boot = format!(
        "<script>window.ipc={{postMessage(m){{const c=JSON.parse(m);if(c.cmd==='ready')window.devblob.update({});else if(c.cmd==='delete')window.devblob.toast('Run: devblob clean '+c.ids.join(' '));}}}};</script>",
        payload(s)
    );
    POPOVER_HTML.replacen("<script>", &format!("{boot}<script>"), 1)
}

pub fn run() -> Result<()> {
    if let Some(pid) = ipc::daemon_running() {
        // Exit 0 so launchd's KeepAlive does not loop on a second copy.
        eprintln!("devblob is already running (pid {pid})");
        return Ok(());
    }
    let engine = Engine::new();
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let dock_on = engine.cfg.read().dock;
    event_loop.set_activation_policy(if dock_on { ActivationPolicy::Regular } else { ActivationPolicy::Accessory });
    let proxy = event_loop.create_proxy();

    {
        let p = Mutex::new(proxy.clone());
        engine.set_on_change(Box::new(move || {
            let _ = p.lock().send_event(UserEvent::Changed);
        }));
        let p = Mutex::new(proxy.clone());
        TrayIconEvent::set_event_handler(Some(move |e| {
            let _ = p.lock().send_event(UserEvent::Tray(e));
        }));
        let p = Mutex::new(proxy.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            let _ = p.lock().send_event(UserEvent::Menu(e));
        })));
    }

    let window = WindowBuilder::new()
        .with_title("devblob")
        .with_decorations(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_visible(false)
        .with_always_on_top(true)
        .with_visible_on_all_workspaces(true)
        .with_inner_size(LogicalSize::new(POP_W, POP_H))
        .with_has_shadow(false)
        .build(&event_loop)?;
    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_html(POPOVER_HTML)
        .with_transparent(true)
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.body().clone()));
        })
        .build(&window)?;

    let mut app = App {
        engine: engine.clone(),
        proxy: proxy.clone(),
        tray: None,
        window: Some(window),
        webview: Some(webview),
        web_ready: false,
        last_menu: Instant::now() - Duration::from_secs(10),
        menu_dirty: false,
        last_anim: Instant::now(),
        phase: 0.0,
        last_tray_rect: None,
        hidden_at: Instant::now() - Duration::from_secs(10),
        shown_at: Instant::now() - Duration::from_secs(10),
    };

    log(format!("devblob {} started (menu bar)", env!("CARGO_PKG_VERSION")));
    event_loop.run(move |event, target, cf| {
        let scanning = app.engine.snap.read().scanning;
        *cf = if scanning || app.menu_dirty {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(160))
        } else {
            ControlFlow::Wait
        };

        match event {
            Event::NewEvents(StartCause::Init) => {
                let (rgba, w, h) = icons::tray_icon_rgba(false, 0.0);
                let s = app.snapshot();
                let tray = TrayIconBuilder::new()
                    .with_id("devblob")
                    .with_icon_templated(Icon::from_rgba(rgba, w, h).expect("icon"))
                    .with_menu(Box::new(build_menu(&s, &app.engine.cfg.read())))
                    .with_menu_on_left_click(false)
                    .with_title(app.title_text(&s).unwrap_or_default())
                    .with_tooltip("devblob")
                    .build()
                    .expect("tray icon");
                app.tray = Some(tray);
                app.last_menu = Instant::now();
                app.refresh_dock();
                app.engine.start();
                if std::env::var_os("DEVBLOB_SHOW_DASHBOARD").is_some() {
                    let r = app.tray.as_ref().and_then(|t| t.rect());
                    app.toggle_popover(r);
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if scanning && app.last_anim.elapsed() > Duration::from_millis(150) {
                    app.phase = (app.phase + 0.06) % 1.0;
                    app.last_anim = Instant::now();
                    app.refresh_dock();
                    if let Some(t) = &app.tray {
                        let (rgba, w, h) = icons::tray_icon_rgba(true, (app.phase * 2.0) % 1.0);
                        let _ = t.set_icon_templated(Icon::from_rgba(rgba, w, h).ok());
                    }
                }
                if app.menu_dirty {
                    app.refresh_tray(true);
                }
            }
            Event::UserEvent(UserEvent::Changed) => {
                app.refresh_tray(true);
                app.refresh_dock();
                app.push_web();
                if !app.engine.snap.read().scanning
                    && let Some(t) = &app.tray
                {
                    let (rgba, w, h) = icons::tray_icon_rgba(false, 0.0);
                    let _ = t.set_icon_templated(Icon::from_rgba(rgba, w, h).ok());
                }
            }
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click {
                rect,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            })) => {
                app.last_tray_rect = Some(rect);
                app.toggle_popover(Some(rect));
            }
            Event::UserEvent(UserEvent::Tray(_)) => {}
            Event::UserEvent(UserEvent::Menu(e)) => {
                let id = e.id().0.clone();
                app.on_menu(&id, target, cf);
            }
            Event::UserEvent(UserEvent::Ipc(m)) => app.on_ipc(&m),
            Event::UserEvent(UserEvent::Toast(m)) => {
                if let Some(w) = &app.webview {
                    let _ = w.evaluate_script(&format!("window.devblob.toast({})", serde_json::to_string(&m).unwrap_or_default()));
                }
                app.push_web();
            }
            Event::WindowEvent { event: WindowEvent::Focused(false), .. } => {
                // Activation races can blur the window right after it opens; ignore that.
                if let Some(w) = &app.window
                    && w.is_visible()
                    && app.shown_at.elapsed() > Duration::from_millis(400)
                {
                    w.set_visible(false);
                    app.hidden_at = Instant::now();
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                if let Some(w) = &app.window {
                    w.set_visible(false);
                }
            }
            Event::Reopen { .. } => app.toggle_popover(None),
            _ => {}
        }
    });
}

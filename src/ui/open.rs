//! Handing a path over to another app: Finder, the editor, the terminal, the clipboard.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const EDITORS: &[&str] =
    &["Zed", "Cursor", "Visual Studio Code", "Windsurf", "Kiro", "Antigravity", "VSCodium", "IntelliJ IDEA", "Sublime Text", "Xcode"];
const TERMINALS: &[&str] = &["Ghostty", "iTerm", "Warp", "WezTerm", "kitty", "Alacritty", "Terminal"];

fn open(args: &[&str], path: &Path) {
    if let Ok(mut child) = Command::new("open").args(args).arg(path).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

fn installed(app: &str) -> bool {
    let dirs = ["/Applications", "/System/Applications/Utilities"].map(PathBuf::from);
    dirs.into_iter().chain([crate::model::home().join("Applications")]).any(|d| d.join(format!("{app}.app")).is_dir())
}

fn first_installed(apps: &[&'static str]) -> Option<&'static str> {
    apps.iter().copied().find(|a| installed(a))
}

pub fn reveal(path: &Path) {
    open(&["-R"], path);
}

pub fn text_file(path: &Path) {
    open(&["-t"], path);
}

/// `preferred` is the `editor` setting; empty means the first known editor installed.
pub fn editor(preferred: &str, path: &Path) {
    match Some(preferred).filter(|p| !p.is_empty()).or_else(|| first_installed(EDITORS)) {
        Some(app) => open(&["-a", app], path),
        None => open(&[], path),
    }
}

pub fn terminal(path: &Path) {
    open(&["-a", first_installed(TERMINALS).unwrap_or("Terminal")], path);
}

pub fn copy(text: &str) {
    if let Ok(mut c) = Command::new("pbcopy").stdin(Stdio::piped()).spawn() {
        if let Some(mut i) = c.stdin.take() {
            let _ = i.write_all(text.as_bytes());
        }
        let _ = c.wait();
    }
}

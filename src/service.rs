//! launchd LaunchAgent: run devblob at login and keep it alive.

use crate::config::log_dir;
use crate::model::home;
use anyhow::{Context, Result};
use std::path::PathBuf;
use std::process::Command;

pub const LABEL: &str = "com.hasirciogluhq.devblob";

pub fn plist_path() -> PathBuf {
    home().join("Library/LaunchAgents").join(format!("{LABEL}.plist"))
}

fn uid() -> u32 {
    unsafe { libc::getuid() }
}

fn domain() -> String {
    format!("gui/{}", uid())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Register at login without starting a second copy now (used by the menu bar toggle).
pub fn install_login_item() -> Result<()> {
    write_plist(false)
}

/// Stop launching at login, leaving the running instance alone.
pub fn remove_login_item() -> Result<()> {
    if plist_path().exists() {
        std::fs::remove_file(plist_path())?;
    }
    Ok(())
}

pub fn install(headless: bool) -> Result<()> {
    // Replace a previous registration, if any.
    let _ = Command::new("launchctl").args(["bootout", &format!("{}/{LABEL}", domain())]).output();
    write_plist(headless)?;
    let out = Command::new("launchctl").args(["bootstrap", &domain()]).arg(plist_path()).output()?;
    if !out.status.success() {
        anyhow::bail!("launchctl bootstrap failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

fn write_plist(headless: bool) -> Result<()> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let logs = log_dir();
    std::fs::create_dir_all(&logs)?;
    std::fs::create_dir_all(plist_path().parent().unwrap())?;
    let mode = if headless { "daemon" } else { "run" };
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key><string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>{mode}</string>
    </array>
    <key>RunAtLoad</key><true/>
    <key>KeepAlive</key>
    <dict><key>SuccessfulExit</key><false/></dict>
    <key>ProcessType</key><string>Interactive</string>
    <key>LimitLoadToSessionType</key><string>Aqua</string>
    <key>Nice</key><integer>5</integer>
    <key>StandardOutPath</key><string>{out}</string>
    <key>StandardErrorPath</key><string>{err}</string>
</dict>
</plist>
"#,
        exe = xml_escape(&exe.display().to_string()),
        out = xml_escape(&logs.join("devblob.out.log").display().to_string()),
        err = xml_escape(&logs.join("devblob.err.log").display().to_string()),
    );
    std::fs::write(plist_path(), plist).context("write LaunchAgent plist")?;
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let _ = Command::new("launchctl").args(["bootout", &format!("{}/{LABEL}", domain())]).output();
    if plist_path().exists() {
        std::fs::remove_file(plist_path())?;
    }
    Ok(())
}

pub fn is_installed() -> bool {
    plist_path().exists()
}

pub fn status() -> String {
    let out = Command::new("launchctl").args(["print", &format!("{}/{LABEL}", domain())]).output();
    match out {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout);
            let state = s.lines().find_map(|l| l.trim().strip_prefix("state = ")).unwrap_or("unknown");
            let pid = s.lines().find_map(|l| l.trim().strip_prefix("pid = ")).unwrap_or("-");
            format!("installed, {state} (pid {pid})")
        }
        _ if is_installed() => "installed, not loaded".into(),
        _ => "not installed".into(),
    }
}

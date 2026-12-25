//! Which installed version is in use, so devblob never offers to delete it.
//!
//! A resolver gets `$HOME` and returns directory names to keep.

use std::path::Path;

fn toml_table(p: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(p).ok()?.parse().ok()
}

/// Versions named in a plain version file (`.pyenv/version`, `.rbenv/version`), one or more per line.
fn version_file(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .split([' ', '\n', ':'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn xlang(home: &Path, key: &str) -> Vec<String> {
    toml_table(&home.join(".xlang/toolchain.toml")).and_then(|t| t.get(key)?.as_str().map(|s| vec![s.to_string()])).unwrap_or_default()
}

pub fn xlang_xlc(home: &Path) -> Vec<String> {
    xlang(home, "xlc")
}

pub fn xlang_std(home: &Path) -> Vec<String> {
    xlang(home, "std")
}

pub fn rustup(home: &Path) -> Vec<String> {
    let mut keep = Vec::new();
    if let Some(t) = toml_table(&home.join(".rustup/settings.toml")) {
        keep.extend(t.get("default_toolchain").and_then(|v| v.as_str()).map(str::to_string));
        if let Some(over) = t.get("overrides").and_then(|v| v.as_table()) {
            keep.extend(over.values().filter_map(|v| v.as_str().map(str::to_string)));
        }
    }
    // The toolchain `rustc` resolves to right now (may be a pinned version, not `stable`).
    if let Ok(out) = std::process::Command::new(home.join(".cargo/bin/rustc")).arg("--version").env_remove("RUSTUP_TOOLCHAIN").output()
        && let Some(v) = String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1)
    {
        keep.push(v.to_string());
    }
    keep
}

pub fn pyenv(home: &Path) -> Vec<String> {
    version_file(&home.join(".pyenv/version"))
}

pub fn rbenv(home: &Path) -> Vec<String> {
    version_file(&home.join(".rbenv/version"))
}

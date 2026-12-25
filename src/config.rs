//! User configuration (`~/Library/Application Support/devblob/config.toml`) and file locations.

use crate::model::{expand_tilde, home};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Directories walked for project caches. Global caches are always checked.
    pub roots: Vec<String>,
    /// Directory names or absolute paths never walked into.
    pub exclude: Vec<String>,
    /// Maximum directory depth below a root.
    pub max_depth: usize,
    /// Entries smaller than this are not listed.
    pub min_size: u64,
    /// Seconds between two full rescans (file system events keep things live in between).
    pub rescan_interval: u64,
    /// Watch the file system for changes (FSEvents) and update sizes live.
    pub watch: bool,
    /// Show the live usage icon in the Dock.
    pub dock: bool,
    /// What the menu bar title shows: "reclaimable", "free", or "none".
    pub menubar_title: String,
    /// Ask before deleting from the menu bar / popover.
    pub confirm_delete: bool,
    /// Move to the Trash instead of deleting (slower, but undoable).
    pub use_trash: bool,
    /// Track uncommitted and unpushed work in every repository found.
    pub git: bool,
    /// App that opens a repository ("Zed", "Visual Studio Code"); empty picks the first one installed.
    pub editor: String,
    /// Extra global cache directories: `{ path = "~/foo/cache", label = "Foo" }`.
    pub extra: Vec<ExtraCache>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtraCache {
    pub path: String,
    pub label: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            roots: vec!["~".into()],
            exclude: vec![
                "~/Library".into(),
                "~/.Trash".into(),
                "~/Pictures".into(),
                "~/Music".into(),
                "~/Movies".into(),
                "~/Applications".into(),
                "~/Public".into(),
            ],
            max_depth: 14,
            min_size: 1_000_000,
            rescan_interval: 3 * 3600,
            watch: true,
            dock: true,
            menubar_title: "reclaimable".into(),
            confirm_delete: false,
            use_trash: false,
            git: true,
            editor: String::new(),
            extra: vec![],
        }
    }
}

impl Config {
    pub fn load() -> Config {
        let p = config_path();
        match std::fs::read_to_string(&p) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                eprintln!("devblob: {} is invalid ({e}); using defaults", p.display());
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(data_dir())?;
        std::fs::write(config_path(), toml::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn root_paths(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|r| expand_tilde(r)).collect()
    }

    pub fn exclude_paths(&self) -> Vec<PathBuf> {
        self.exclude.iter().filter(|e| e.contains('/')).map(|e| expand_tilde(e)).collect()
    }

    pub fn exclude_names(&self) -> Vec<String> {
        self.exclude.iter().filter(|e| !e.contains('/')).cloned().collect()
    }
}

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("DEVBLOB_HOME") {
        return PathBuf::from(d);
    }
    home().join("Library/Application Support/devblob")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn state_path() -> PathBuf {
    data_dir().join("state.json")
}

/// Last known state of every git repository.
pub fn git_path() -> PathBuf {
    data_dir().join("git.json")
}

/// Small summary read by the WidgetKit extension.
pub fn widget_path() -> PathBuf {
    data_dir().join("widget.json")
}

pub fn socket_path() -> PathBuf {
    data_dir().join("devblob.sock")
}

pub fn log_dir() -> PathBuf {
    home().join("Library/Logs/devblob")
}

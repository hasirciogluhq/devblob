//! The catalogue of every developer cache devblob knows about.
//!
//! Tools are described by [`Provider`]s (see `providers/`), written with the builder in `builder.rs`.
//! A provider can carry four kinds of rules:
//!
//! * **Global rules** point at a fixed path under the home directory (`~/.cargo/registry`,
//!   `~/Library/Caches/Homebrew`, ...). They are checked directly, no walking needed.
//! * **Project rules** match a directory *by name* inside a project (`target`, `node_modules`,
//!   `build`, ...) and are only accepted when the parent directory carries the right marker
//!   file (`Cargo.toml`, `package.json`, `CMakeLists.txt`, `xmake.lua`, `xlang.toml`, ...).
//!   This is what keeps devblob from ever calling your `src/build` folder a cache.
//! * **Content rules** recognise out-of-source build trees by what is inside them
//!   (`CMakeCache.txt`, `build.ninja` + `.ninja_log`), wherever they live.
//! * **Native rules** ask the tool itself (`docker system df`) and clean with its own command.

mod active;
mod builder;
mod providers;

pub use builder::Provider;

use crate::util::{run, which};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

macro_rules! categories {
    ($($variant:ident $emoji:literal $label:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
        #[serde(rename_all = "lowercase")]
        pub enum Category { $($variant),+ }

        impl Category {
            pub const ALL: &[Category] = &[$(Category::$variant),+];

            pub fn label(self) -> &'static str {
                match self { $(Category::$variant => $label),+ }
            }

            pub fn emoji(self) -> &'static str {
                match self { $(Category::$variant => $emoji),+ }
            }

            /// The lowercase name used by the CLI, the dashboard and the state file.
            pub fn key(self) -> String {
                format!("{self:?}").to_lowercase()
            }
        }
    };
}

categories! {
    Rust "🦀" "Rust",
    Node "📦" "Node / JS",
    Cpp "⚙️" "C / C++",
    Xmake "🔨" "xmake",
    Xlang "✳️" "xlang",
    Dotnet "🟣" "C# / .NET",
    Python "🐍" "Python",
    Go "🐹" "Go",
    Jvm "☕" "Java / Kotlin",
    Apple "🍎" "Xcode / Swift",
    Homebrew "🍺" "Homebrew",
    Mobile "📱" "Mobile",
    Ml "🧠" "ML models",
    Agents "🤖" "AI agents",
    Editor "📝" "Editors",
    Containers "🐳" "Containers",
    Infra "☁️" "Cloud / Infra",
    Games "🎮" "Game engines",
    Other "🗂️" "Other",
}

impl Category {
    pub fn parse(s: &str) -> Option<Category> {
        Category::ALL.iter().copied().find(|c| c.key().eq_ignore_ascii_case(s))
    }
}

/// How safe it is to delete an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Safety {
    /// Pure cache / build output, regenerated automatically.
    Safe,
    /// Regenerable, but costly or needs a manual step (re-download a toolchain, recreate a venv).
    Caution,
    /// Only reported; devblob will not delete it (use the hint command instead).
    ReportOnly,
}

/// What every rule has.
#[derive(Debug, Clone)]
pub struct Meta {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub safety: Safety,
    /// Native command that cleans this cache, shown to the user.
    pub hint: Option<&'static str>,
}

/// Names the versions in use, given `$HOME`.
pub type Resolver = fn(&Path) -> Vec<String>;

#[derive(Debug, Clone, Copy, Default)]
pub struct Children {
    pub active: Option<Resolver>,
    pub filter: Option<fn(&str) -> bool>,
}

/// What a global rule's path represents.
#[derive(Debug, Clone, Copy)]
pub enum GlobalMode {
    /// The directory is one cache. Cleaning empties it but keeps the directory itself.
    Whole,
    /// Every child directory is its own entry (toolchain versions, simulators, ...).
    EachChild(Children),
}

#[derive(Debug, Clone)]
pub struct GlobalRule {
    pub meta: Meta,
    /// Paths relative to `$HOME`; every one that exists is reported.
    pub paths: Vec<String>,
    pub mode: GlobalMode,
}

impl GlobalRule {
    /// The directories this rule covers right now, with the child name when there is one.
    pub fn locate(&self, home: &Path) -> Vec<(PathBuf, Option<String>)> {
        let mut out = Vec::new();
        for p in self.paths.iter().map(|rel| home.join(rel)).filter(|p| p.is_dir()) {
            match self.mode {
                GlobalMode::Whole => out.push((p, None)),
                GlobalMode::EachChild(c) => out.extend(c.list(&p, home)),
            }
        }
        out
    }
}

impl Children {
    fn list(&self, dir: &Path, home: &Path) -> Vec<(PathBuf, Option<String>)> {
        let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
        let children: Vec<_> = rd.flatten().collect();
        let mut keep = self.active.map(|f| f(home)).unwrap_or_default();
        // Anything a symlink points at is in use (`stable-…` → `1.100.1-…`).
        // pyenv environments point deeper (`myenv` → `3.12.5/envs/myenv`): the version they live in counts.
        let real = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        keep.extend(children.iter().filter(|e| e.file_type().is_ok_and(|t| t.is_symlink())).filter_map(|e| {
            let target = e.path().canonicalize().ok()?;
            Some(target.strip_prefix(&real).ok()?.components().next()?.as_os_str().to_string_lossy().to_string())
        }));
        children
            .iter()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| (e.path(), e.file_name().to_string_lossy().to_string()))
            .filter(|(_, name)| !name.starts_with('.') && self.filter.is_none_or(|f| f(name)))
            // `3.12` in a version file means the newest installed 3.12.x.
            .filter(|(_, name)| {
                !keep.iter().any(|k| name.strip_prefix(k.as_str()).is_some_and(|r| r.is_empty() || r.starts_with(['-', '.'])))
            })
            .map(|(p, name)| (p, Some(name)))
            .collect()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Marker {
    /// A file or directory with this exact name exists in the parent directory.
    File(&'static str),
    /// A file with this extension exists in the parent directory.
    Ext(&'static str),
    /// The parent directory itself has this name.
    Inside(&'static str),
}

impl Marker {
    fn matches(self, parent: &str, siblings: &HashSet<String>) -> bool {
        match self {
            Marker::File(f) => siblings.contains(f),
            Marker::Ext(e) => siblings.iter().any(|s| s.rsplit_once('.').is_some_and(|(_, x)| x == e)),
            Marker::Inside(d) => parent == d,
        }
    }
}

impl std::fmt::Display for Marker {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Marker::File(n) => write!(f, "{n}"),
            Marker::Ext(e) => write!(f, "*.{e}"),
            Marker::Inside(d) => write!(f, "inside {d}/"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProjectRule {
    pub meta: Meta,
    pub names: Vec<&'static str>,
    /// Match directories whose name starts with this prefix (`cmake-build-debug`).
    pub prefix: Option<&'static str>,
    /// One of these must hold; with none the name alone is enough.
    pub markers: Vec<Marker>,
}

impl ProjectRule {
    fn matches(&self, name: &str, parent: &str, siblings: &HashSet<String>) -> bool {
        let named = self.names.contains(&name) || self.prefix.is_some_and(|p| name.starts_with(p) && name.len() > p.len());
        named && (self.markers.is_empty() || self.markers.iter().any(|m| m.matches(parent, siblings)))
    }
}

#[derive(Debug, Clone)]
pub struct ContentRule {
    pub meta: Meta,
    /// All of these must exist inside the directory.
    pub all_of: Vec<&'static str>,
}

#[derive(Debug, Clone)]
pub struct NativeRule {
    pub meta: Meta,
    pub bin: &'static str,
    /// Arguments that print the sizes; rules with the same ones share a single run.
    pub measure: &'static [&'static str],
    pub parse: fn(&str) -> Option<u64>,
    /// Arguments that free the space. Never read from the state file.
    pub clean: &'static [&'static str],
    /// Arguments and a check on their output that must pass before measuring or cleaning.
    pub guard: Option<Guard>,
}

type Guard = (&'static [&'static str], fn(&str) -> bool);

impl NativeRule {
    const MEASURE_TIMEOUT: Duration = Duration::from_secs(15);
    const CLEAN_TIMEOUT: Duration = Duration::from_secs(600);

    /// Tool location, when it is installed and the guard passes.
    fn tool(&self) -> Option<PathBuf> {
        let bin = which(self.bin)?;
        match self.guard {
            Some((args, ok)) => run(&bin, args, Self::MEASURE_TIMEOUT).is_ok_and(|out| ok(&out)).then_some(bin),
            None => Some(bin),
        }
    }

    /// Bytes each of these rules can free. The same command runs once however many rules read it.
    pub fn measure_all<'a>(rules: impl Iterator<Item = &'a NativeRule>) -> Vec<(&'a NativeRule, u64)> {
        let mut outputs: HashMap<(&str, &[&str]), Option<String>> = HashMap::new();
        rules
            .filter_map(|r| {
                let out = outputs
                    .entry((r.bin, r.measure))
                    .or_insert_with(|| r.tool().and_then(|bin| run(&bin, r.measure, Self::MEASURE_TIMEOUT).ok()));
                Some((r, (r.parse)(out.as_deref()?)?))
            })
            .collect()
    }

    /// Run the tool's clean command; returns the bytes it really freed.
    pub fn free(&self) -> Result<u64> {
        if self.clean.is_empty() {
            bail!("{} is report-only", self.meta.label);
        }
        let bin = self.tool().with_context(|| format!("{} is not available on this Mac right now", self.bin))?;
        let bytes = || run(&bin, self.measure, Self::MEASURE_TIMEOUT).ok().and_then(|o| (self.parse)(&o));
        let before = bytes().unwrap_or(0);
        run(&bin, self.clean, Self::CLEAN_TIMEOUT)?;
        Ok(before.saturating_sub(bytes().unwrap_or(0)))
    }
}

/// Files whose presence means "this is a source tree, never a cache".
pub const SOURCE_ROOT_MARKERS: &[&str] =
    &[".git", "CMakeLists.txt", "xmake.lua", "Cargo.toml", "package.json", "xlang.toml", "go.mod", "pyproject.toml", "meson.build"];

/// Compiled view of the providers for fast lookups during a walk.
pub struct RuleSet {
    pub providers: Vec<Provider>,
    names: HashSet<&'static str>,
    prefixes: Vec<&'static str>,
}

impl RuleSet {
    pub fn new() -> Self {
        let providers = providers::all();
        let names = providers.iter().flat_map(|p| &p.projects).flat_map(|r| r.names.iter().copied()).collect();
        let prefixes = providers.iter().flat_map(|p| &p.projects).filter_map(|r| r.prefix).collect();
        RuleSet { providers, names, prefixes }
    }

    pub fn globals(&self) -> impl Iterator<Item = &GlobalRule> {
        self.providers.iter().flat_map(|p| &p.globals)
    }

    pub fn projects(&self) -> impl Iterator<Item = &ProjectRule> {
        self.providers.iter().flat_map(|p| &p.projects)
    }

    pub fn contents(&self) -> impl Iterator<Item = &ContentRule> {
        self.providers.iter().flat_map(|p| &p.contents)
    }

    pub fn natives(&self) -> impl Iterator<Item = &NativeRule> {
        self.providers.iter().flat_map(|p| &p.natives)
    }

    /// Cheap pre-filter: can a directory with this name be a cache at all?
    pub fn is_candidate_name(&self, name: &str) -> bool {
        self.names.contains(name) || self.prefixes.iter().any(|p| name.starts_with(p))
    }

    /// Match a directory named `name`, inside a directory named `parent` that contains `siblings`.
    pub fn match_project(&self, name: &str, parent: &str, siblings: &HashSet<String>) -> Option<&ProjectRule> {
        if !self.is_candidate_name(name) {
            return None;
        }
        let mut hits = self.projects().filter(|r| r.matches(name, parent, siblings));
        // A specific build-system match (xmake.lua → build/) beats a generic one (package.json → build/).
        let first = hits.next()?;
        if first.meta.safety == Safety::Safe {
            return Some(first);
        }
        hits.find(|r| r.meta.safety == Safety::Safe).or(Some(first))
    }

    /// Match a directory by what is inside it (out-of-source build trees).
    pub fn match_content(&self, children: &HashSet<String>) -> Option<&ContentRule> {
        if SOURCE_ROOT_MARKERS.iter().any(|m| children.contains(*m)) {
            return None;
        }
        self.contents().find(|r| r.all_of.iter().all(|f| children.contains(*f)))
    }

    /// Absolute paths of every global rule (used to keep the project walk out of them).
    pub fn global_paths(&self, home: &Path) -> Vec<PathBuf> {
        self.globals().flat_map(|g| g.paths.iter().map(|p| home.join(p))).collect()
    }
}

impl Default for RuleSet {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    /// Rule id for `name` in a project folder holding `siblings`.
    fn hit(name: &str, siblings: &[&str]) -> Option<&'static str> {
        RuleSet::new().match_project(name, "project", &set(siblings)).map(|r| r.meta.id)
    }

    #[test]
    fn rust_target_requires_cargo_toml() {
        assert_eq!(hit("target", &["Cargo.toml", "src"]), Some("rust-target"));
        assert_eq!(hit("target", &["README.md"]), None);
        assert_eq!(hit("target", &["pom.xml"]), Some("maven-target"));
    }

    #[test]
    fn build_dir_disambiguation() {
        assert_eq!(hit("build", &["CMakeLists.txt"]), Some("cmake-build"));
        assert_eq!(hit("build", &["xmake.lua"]), Some("xmake-build"));
        assert_eq!(hit("build", &["xlang.toml"]), Some("xlang-build"));
        assert_eq!(hit("build", &["src", "README.md"]), None);
        assert_eq!(hit("cmake-build-debug", &[]), Some("cmake-build-prefixed"));
    }

    #[test]
    fn dotnet_by_extension() {
        assert_eq!(hit("obj", &["App.csproj"]), Some("dotnet-bin-obj"));
        assert_eq!(hit("bin", &["main.c"]), None);
    }

    #[test]
    fn specific_build_system_wins_over_js() {
        assert_eq!(hit("build", &["package.json", "xmake.lua"]), Some("xmake-build"));
        assert_eq!(hit("build", &["package.json"]), Some("js-dist"));
    }

    #[test]
    fn only_the_build_half_of_vercel_and_wrangler() {
        let r = RuleSet::new();
        let id = |name, parent| r.match_project(name, parent, &set(&["project.json"])).map(|r| r.meta.id);
        assert_eq!(id("output", ".vercel"), Some("vercel-output"));
        assert_eq!(id("output", "src"), None);
        assert_eq!(id("tmp", ".wrangler"), Some("wrangler-tmp"));
        assert_eq!(id("state", ".wrangler"), None);
        assert_eq!(id(".vercel", "app"), None);
    }

    #[test]
    fn unity_library_needs_project_settings() {
        assert_eq!(hit("Library", &["Assets", "ProjectSettings"]), Some("unity-library"));
        assert_eq!(hit("Library", &["Documents", "Desktop"]), None);
    }

    #[test]
    fn content_rule_never_matches_source_root() {
        let r = RuleSet::new();
        assert!(r.match_content(&set(&["CMakeCache.txt", "CMakeFiles"])).is_some());
        assert!(r.match_content(&set(&["CMakeCache.txt", "CMakeLists.txt"])).is_none());
        assert!(r.match_content(&set(&["build.ninja", "src"])).is_none());
        assert!(r.match_content(&set(&["build.ninja", ".ninja_log"])).is_some());
    }

    #[test]
    fn rule_ids_are_unique() {
        let r = RuleSet::new();
        let mut seen = HashSet::new();
        for id in r.providers.iter().flat_map(|p| p.rule_ids()) {
            assert!(seen.insert(id), "duplicate rule id {id}");
        }
    }

    /// Overlapping rules would count the same bytes twice and could delete more than they show.
    #[test]
    fn global_paths_do_not_overlap() {
        let r = RuleSet::new();
        let paths: Vec<(&str, &Path)> = r.globals().flat_map(|g| g.paths.iter().map(|p| (g.meta.id, Path::new(p)))).collect();
        for (i, (id_a, a)) in paths.iter().enumerate() {
            for (id_b, b) in &paths[i + 1..] {
                assert!(!a.starts_with(b) && !b.starts_with(a), "{id_a} and {id_b} overlap: {a:?} / {b:?}");
            }
        }
    }

    /// Directories that hold logins or user data must never be part of something deletable.
    #[test]
    fn credentials_are_out_of_reach() {
        let r = RuleSet::new();
        let secrets = [
            ".cache/huggingface/token",
            ".gem/credentials",
            ".cargo/credentials.toml",
            ".docker/config.json",
            ".kube/config",
            ".config/gcloud/credentials.db",
            ".stack/config.yaml",
            ".xlang/toolchain.toml",
            ".claude/.credentials.json",
            ".terraform.d/credentials.tfrc.json",
            ".pulumi/credentials.json",
        ];
        for g in r.globals().filter(|g| g.meta.safety != Safety::ReportOnly) {
            for (p, s) in g.paths.iter().flat_map(|p| secrets.iter().map(move |s| (p, s))) {
                assert!(!Path::new(s).starts_with(p), "{} would delete {s}", g.meta.id);
            }
        }
    }

    #[test]
    fn each_child_keeps_active_and_filtered() {
        let home = std::env::temp_dir().join(format!("devblob-children-{}", std::process::id()));
        for d in ["v/1.0.0", "v/1.1.0", "v/1.1.0-arm64", "v/_state", "v/.hidden", "v/2.0.5", "v/3.1.4/envs/mine", "v/3.10.0"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::os::unix::fs::symlink(home.join("v/3.1.4/envs/mine"), home.join("v/mine")).unwrap();
        let c = Children { active: Some(|_| vec!["1.1.0".into(), "2.0".into()]), filter: Some(|n| !n.starts_with('_')) };
        let mut names: Vec<_> = c.list(&home.join("v"), &home).into_iter().filter_map(|(_, n)| n).collect();
        std::fs::remove_dir_all(&home).unwrap();
        names.sort();
        assert_eq!(names, vec!["1.0.0", "3.10.0"]);
    }
}

//! The small language providers are written in.
//!
//! ```ignore
//! Provider::new("Rust (cargo/rustup)", Category::Rust)
//!     .bins(["cargo", "rustup"])
//!     .rule(artifact("rust-target", "Rust target/", ["target"]).near([File("Cargo.toml")]).hint("cargo clean"))
//!     .rule(cache("rustup-toolchains", "rustup toolchain", [".rustup/toolchains"]).each_child().keep(rustup_active).caution())
//! ```
//!
//! Rules are `Safe` unless they say otherwise, and take their category from the provider.

use super::{Category, Children, ContentRule, GlobalMode, GlobalRule, Marker, Meta, NativeRule, ProjectRule, Resolver, Safety};

/// One developer tool: how to notice it is installed, and every cache it leaves behind.
#[derive(Debug, Clone)]
pub struct Provider {
    pub name: &'static str,
    pub category: Category,
    /// Binaries that reveal the tool (`devblob tools`).
    pub bins: Vec<&'static str>,
    pub globals: Vec<GlobalRule>,
    pub projects: Vec<ProjectRule>,
    pub contents: Vec<ContentRule>,
    pub natives: Vec<NativeRule>,
}

impl Provider {
    pub fn new(name: &'static str, category: Category) -> Self {
        Provider { name, category, bins: vec![], globals: vec![], projects: vec![], contents: vec![], natives: vec![] }
    }

    pub fn bins(mut self, bins: impl IntoIterator<Item = &'static str>) -> Self {
        self.bins.extend(bins);
        self
    }

    pub fn rule(mut self, mut rule: impl Rule) -> Self {
        rule.meta_mut().category = self.category;
        rule.attach(&mut self);
        self
    }

    pub fn rule_ids(&self) -> impl Iterator<Item = &'static str> {
        let g = self.globals.iter().map(|r| r.meta.id);
        let p = self.projects.iter().map(|r| r.meta.id);
        let c = self.contents.iter().map(|r| r.meta.id);
        let n = self.natives.iter().map(|r| r.meta.id);
        g.chain(p).chain(c).chain(n)
    }
}

/// What every kind of rule shares.
pub trait Rule: Sized {
    fn meta_mut(&mut self) -> &mut Meta;
    fn attach(self, to: &mut Provider);

    /// Regenerable, but costly: a download, a reinstall, a slow rebuild.
    fn caution(mut self) -> Self {
        self.meta_mut().safety = Safety::Caution;
        self
    }

    /// Shown, never deleted: user data, or something only its own tool may remove.
    fn report_only(mut self) -> Self {
        self.meta_mut().safety = Safety::ReportOnly;
        self
    }

    /// The tool's own command for the job.
    fn hint(mut self, cmd: &'static str) -> Self {
        self.meta_mut().hint = Some(cmd);
        self
    }
}

macro_rules! impl_rule {
    ($ty:ty, $list:ident) => {
        impl Rule for $ty {
            fn meta_mut(&mut self) -> &mut Meta {
                &mut self.meta
            }
            fn attach(self, to: &mut Provider) {
                to.$list.push(self);
            }
        }
    };
}
impl_rule!(GlobalRule, globals);
impl_rule!(ProjectRule, projects);
impl_rule!(ContentRule, contents);
impl_rule!(NativeRule, natives);

fn meta(id: &'static str, label: &'static str) -> Meta {
    Meta { id, label, category: Category::Other, safety: Safety::Safe, hint: None }
}

/// Fixed locations under `$HOME`.
pub fn cache<S: Into<String>>(id: &'static str, label: &'static str, paths: impl IntoIterator<Item = S>) -> GlobalRule {
    GlobalRule { meta: meta(id, label), paths: paths.into_iter().map(Into::into).collect(), mode: GlobalMode::Whole }
}

/// The caches every Electron / VS Code based app keeps in its application support folder.
pub fn electron(id: &'static str, label: &'static str, app_support: &str) -> GlobalRule {
    let dirs = ["Cache", "CachedData", "CachedExtensionVSIXs", "Code Cache", "GPUCache", "DawnGraphiteCache", "DawnWebGPUCache", "logs"];
    cache(id, label, dirs.map(|d| format!("Library/Application Support/{app_support}/{d}")))
}

/// A directory inside a project, by name.
pub fn artifact(id: &'static str, label: &'static str, names: impl IntoIterator<Item = &'static str>) -> ProjectRule {
    ProjectRule { meta: meta(id, label), names: names.into_iter().collect(), prefix: None, markers: vec![] }
}

/// A directory recognised by what is inside it.
pub fn tree(id: &'static str, label: &'static str, all_of: impl IntoIterator<Item = &'static str>) -> ContentRule {
    ContentRule { meta: meta(id, label), all_of: all_of.into_iter().collect() }
}

/// Space only a tool can see and free: `measure` prints it, `parse` reads the bytes, `clean` frees it.
pub fn native(
    id: &'static str,
    label: &'static str,
    bin: &'static str,
    measure: &'static [&'static str],
    parse: fn(&str) -> Option<u64>,
    clean: &'static [&'static str],
) -> NativeRule {
    NativeRule { meta: meta(id, label), bin, measure, parse, clean, guard: None }
}

impl NativeRule {
    /// Run `args` first and go on only when `ok` accepts the output.
    pub fn only_if(mut self, args: &'static [&'static str], ok: fn(&str) -> bool) -> Self {
        self.guard = Some((args, ok));
        self
    }
}

impl GlobalRule {
    /// Every child directory is its own entry (toolchain versions, simulators ...).
    pub fn each_child(mut self) -> Self {
        self.mode = GlobalMode::EachChild(Children::default());
        self
    }

    /// Children in use that must never be offered. Implies `each_child`.
    pub fn keep(self, active: Resolver) -> Self {
        self.children(|c| c.active = Some(active))
    }

    /// Only children whose name passes. Implies `each_child`.
    pub fn only(self, filter: fn(&str) -> bool) -> Self {
        self.children(|c| c.filter = Some(filter))
    }

    fn children(mut self, set: impl FnOnce(&mut Children)) -> Self {
        let mut c = match self.mode {
            GlobalMode::EachChild(c) => c,
            GlobalMode::Whole => Children::default(),
        };
        set(&mut c);
        self.mode = GlobalMode::EachChild(c);
        self
    }
}

impl ProjectRule {
    /// Accept only when one of these sits next to the directory. Without it the name alone is enough.
    pub fn near(mut self, markers: impl IntoIterator<Item = Marker>) -> Self {
        self.markers.extend(markers);
        self
    }

    /// Also match names starting with this (`cmake-build-debug`).
    pub fn prefix(mut self, prefix: &'static str) -> Self {
        self.prefix = Some(prefix);
        self
    }
}

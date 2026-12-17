//! The catalogue of every developer cache devblob knows about.
//!
//! There are two kinds of rules:
//!
//! * **Global rules** point at a fixed path under the home directory (`~/.cargo/registry`,
//!   `~/Library/Caches/Homebrew`, ...). They are checked directly, no walking needed.
//! * **Project rules** match a directory *by name* inside a project (`target`, `node_modules`,
//!   `build`, ...) and are only accepted when the parent directory carries the right marker
//!   file (`Cargo.toml`, `package.json`, `CMakeLists.txt`, `xmake.lua`, `xlang.toml`, ...).
//!   This is what keeps devblob from ever calling your `src/build` folder a cache.
//!
//! On top of that, *content rules* recognise out-of-source build trees by what is inside them
//! (`CMakeCache.txt`, `build.ninja` + `.ninja_log`), wherever they live.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Rust,
    Node,
    Cpp,
    Xmake,
    Xlang,
    Dotnet,
    Python,
    Go,
    Jvm,
    Apple,
    Homebrew,
    Mobile,
    Ml,
    Editor,
    Containers,
    Other,
}

impl Category {
    pub const ALL: [Category; 16] = [
        Category::Rust,
        Category::Node,
        Category::Cpp,
        Category::Xmake,
        Category::Xlang,
        Category::Dotnet,
        Category::Python,
        Category::Go,
        Category::Jvm,
        Category::Apple,
        Category::Homebrew,
        Category::Mobile,
        Category::Ml,
        Category::Editor,
        Category::Containers,
        Category::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Rust => "Rust",
            Category::Node => "Node / JS",
            Category::Cpp => "C / C++ / CMake / Ninja",
            Category::Xmake => "xmake",
            Category::Xlang => "xlang",
            Category::Dotnet => "C# / .NET",
            Category::Python => "Python",
            Category::Go => "Go",
            Category::Jvm => "Java / Kotlin / JVM",
            Category::Apple => "Xcode / Swift",
            Category::Homebrew => "Homebrew",
            Category::Mobile => "Android / Flutter",
            Category::Ml => "ML models",
            Category::Editor => "Editors & IDEs",
            Category::Containers => "Containers",
            Category::Other => "Other",
        }
    }

    pub fn emoji(self) -> &'static str {
        match self {
            Category::Rust => "🦀",
            Category::Node => "📦",
            Category::Cpp => "⚙️",
            Category::Xmake => "🔨",
            Category::Xlang => "✳️",
            Category::Dotnet => "🟣",
            Category::Python => "🐍",
            Category::Go => "🐹",
            Category::Jvm => "☕",
            Category::Apple => "🍎",
            Category::Homebrew => "🍺",
            Category::Mobile => "📱",
            Category::Ml => "🧠",
            Category::Editor => "📝",
            Category::Containers => "🐳",
            Category::Other => "🗂️",
        }
    }

    pub fn parse(s: &str) -> Option<Category> {
        let s = s.to_ascii_lowercase();
        Category::ALL.into_iter().find(|c| serde_json::to_value(c).ok().and_then(|v| v.as_str().map(|x| x == s)).unwrap_or(false))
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

/// What a global rule's path represents.
#[derive(Debug, Clone, Copy)]
pub enum GlobalMode {
    /// The directory is one cache. Cleaning empties it but keeps the directory itself.
    Whole,
    /// Every child directory is its own entry (toolchain versions, simulators, ...).
    /// The `active` resolver names children that are in use and must be kept.
    EachChild(Option<fn(&Path) -> Vec<String>>),
}

#[derive(Debug, Clone)]
pub struct GlobalRule {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    /// Paths relative to `$HOME`. The first that exists wins; others are tried too.
    pub paths: &'static [&'static str],
    pub mode: GlobalMode,
    pub safety: Safety,
    /// Native command that cleans this cache, shown to the user.
    pub hint: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub enum Marker {
    /// A file or directory with this exact name exists in the parent directory.
    File(&'static str),
    /// A file with this extension exists in the parent directory.
    Ext(&'static str),
    /// No marker required.
    Any,
}

#[derive(Debug, Clone)]
pub struct ProjectRule {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    pub names: &'static [&'static str],
    /// Match directories whose name starts with this prefix (`cmake-build-debug`).
    pub prefix: Option<&'static str>,
    /// At least one marker must be present in the parent directory.
    pub markers: &'static [Marker],
    pub safety: Safety,
    pub hint: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct ContentRule {
    pub id: &'static str,
    pub label: &'static str,
    pub category: Category,
    /// All of these must exist inside the directory.
    pub all_of: &'static [&'static str],
}

/// Files whose presence means "this is a source tree, never a cache".
pub const SOURCE_ROOT_MARKERS: &[&str] =
    &[".git", "CMakeLists.txt", "xmake.lua", "Cargo.toml", "package.json", "xlang.toml", "go.mod", "pyproject.toml", "meson.build"];

// ---------------------------------------------------------------------------------------------
// Active-version resolvers (keep what is in use)
// ---------------------------------------------------------------------------------------------

fn read_toml(p: &Path) -> Option<toml::Table> {
    std::fs::read_to_string(p).ok()?.parse::<toml::Table>().ok()
}

fn xlang_active_xlc(home: &Path) -> Vec<String> {
    read_toml(&home.join(".xlang/toolchain.toml"))
        .and_then(|t| t.get("xlc").and_then(|v| v.as_str()).map(|s| vec![s.to_string()]))
        .unwrap_or_default()
}

fn xlang_active_std(home: &Path) -> Vec<String> {
    read_toml(&home.join(".xlang/toolchain.toml"))
        .and_then(|t| t.get("std").and_then(|v| v.as_str()).map(|s| vec![s.to_string()]))
        .unwrap_or_default()
}

fn rustup_active(home: &Path) -> Vec<String> {
    let mut keep = Vec::new();
    if let Some(t) = read_toml(&home.join(".rustup/settings.toml")) {
        if let Some(d) = t.get("default_toolchain").and_then(|v| v.as_str()) {
            keep.push(d.to_string());
        }
        if let Some(over) = t.get("overrides").and_then(|v| v.as_table()) {
            keep.extend(over.values().filter_map(|v| v.as_str().map(str::to_string)));
        }
    }
    // The toolchain `rustc` resolves to right now (may be a pinned version, not `stable`).
    let rustc = home.join(".cargo/bin/rustc");
    if let Ok(out) = std::process::Command::new(&rustc).arg("--version").env_remove("RUSTUP_TOOLCHAIN").output()
        && let Some(v) = String::from_utf8_lossy(&out.stdout).split_whitespace().nth(1)
    {
        keep.push(v.to_string());
    }
    keep
}

// ---------------------------------------------------------------------------------------------
// Global rules
// ---------------------------------------------------------------------------------------------

macro_rules! g {
    ($id:expr, $label:expr, $cat:ident, [$($p:expr),+ $(,)?], $mode:expr, $safety:ident, $hint:expr) => {
        GlobalRule {
            id: $id,
            label: $label,
            category: Category::$cat,
            paths: &[$($p),+],
            mode: $mode,
            safety: Safety::$safety,
            hint: $hint,
        }
    };
}

use GlobalMode::{EachChild, Whole};

pub fn global_rules() -> Vec<GlobalRule> {
    vec![
        // Homebrew
        g!("brew-cache", "Homebrew download cache", Homebrew, ["Library/Caches/Homebrew"], Whole, Safe, Some("brew cleanup --prune=all")),
        g!("brew-logs", "Homebrew logs", Homebrew, ["Library/Logs/Homebrew"], Whole, Safe, None),
        // Rust
        g!(
            "cargo-registry-cache",
            "Cargo registry (.crate archives)",
            Rust,
            [".cargo/registry/cache"],
            Whole,
            Safe,
            Some("cargo cache --autoclean")
        ),
        g!("cargo-registry-src", "Cargo registry (unpacked sources)", Rust, [".cargo/registry/src"], Whole, Safe, None),
        g!("cargo-git", "Cargo git checkouts", Rust, [".cargo/git/checkouts", ".cargo/git/db"], Whole, Safe, None),
        g!(
            "rustup-toolchains",
            "rustup toolchain",
            Rust,
            [".rustup/toolchains"],
            EachChild(Some(rustup_active)),
            Caution,
            Some("rustup toolchain uninstall <name>")
        ),
        g!("rustup-downloads", "rustup downloads", Rust, [".rustup/downloads", ".rustup/tmp"], Whole, Safe, None),
        g!("sccache", "sccache", Rust, ["Library/Caches/Mozilla.sccache", ".cache/sccache"], Whole, Safe, None),
        // Node / JS
        g!("npm-cache", "npm cache", Node, [".npm/_cacache"], Whole, Safe, Some("npm cache clean --force")),
        g!("npx-cache", "npx cache", Node, [".npm/_npx"], Whole, Safe, None),
        g!(
            "pnpm-store",
            "pnpm store",
            Node,
            ["Library/pnpm/store", ".pnpm-store", ".local/share/pnpm/store"],
            Whole,
            Safe,
            Some("pnpm store prune")
        ),
        g!("pnpm-cache", "pnpm metadata cache", Node, ["Library/Caches/pnpm"], Whole, Safe, None),
        g!(
            "yarn-cache",
            "Yarn cache",
            Node,
            ["Library/Caches/Yarn", ".yarn/berry/cache", ".cache/yarn"],
            Whole,
            Safe,
            Some("yarn cache clean")
        ),
        g!("bun-cache", "Bun install cache", Node, [".bun/install/cache"], Whole, Safe, Some("bun pm cache rm")),
        g!("deno-cache", "Deno cache", Node, ["Library/Caches/deno"], Whole, Safe, None),
        g!("node-gyp", "node-gyp headers", Node, ["Library/Caches/node-gyp", ".node-gyp"], Whole, Safe, None),
        g!("electron", "Electron downloads", Node, ["Library/Caches/electron", "Library/Caches/electron-builder"], Whole, Safe, None),
        g!(
            "playwright",
            "Playwright browsers",
            Node,
            ["Library/Caches/ms-playwright"],
            Whole,
            Caution,
            Some("npx playwright uninstall --all")
        ),
        g!("puppeteer", "Puppeteer browsers", Node, [".cache/puppeteer"], Whole, Caution, None),
        g!("cypress", "Cypress binaries", Node, ["Library/Caches/Cypress"], Whole, Safe, None),
        g!("ts-cache", "TypeScript typings cache", Node, ["Library/Caches/typescript"], Whole, Safe, None),
        g!("turbo-cache", "Turborepo cache", Node, ["Library/Caches/turbo"], Whole, Safe, None),
        // C / C++
        g!("ccache", "ccache", Cpp, ["Library/Caches/ccache", ".ccache", ".cache/ccache"], Whole, Safe, Some("ccache -C")),
        g!("conan", "Conan packages", Cpp, [".conan2/p", ".conan/data"], Whole, Caution, Some("conan remove '*' -c")),
        g!("vcpkg", "vcpkg binary cache", Cpp, ["Library/Caches/vcpkg", ".cache/vcpkg"], Whole, Safe, None),
        g!("cpm", "CPM.cmake sources", Cpp, [".cache/CPM"], Whole, Safe, None),
        g!("clangd-index", "clangd index", Cpp, ["Library/Caches/clangd"], Whole, Safe, None),
        // xmake
        g!("xmake-packages", "xmake installed packages", Xmake, [".xmake/packages"], Whole, Caution, Some("xrepo clean")),
        g!("xmake-cache", "xmake download cache", Xmake, [".xmake/cache"], Whole, Safe, None),
        g!("xmake-repos", "xmake package repositories", Xmake, [".xmake/repositories"], Whole, Caution, Some("xrepo update-repo")),
        // xlang
        g!("xlang-xlc", "xlang compiler (xlc)", Xlang, [".xlang/xlc"], EachChild(Some(xlang_active_xlc)), Caution, Some("xl lc")),
        g!("xlang-std", "xlang stdlib", Xlang, [".xlang/std"], EachChild(Some(xlang_active_std)), Caution, Some("xl std")),
        // .NET
        g!("nuget", "NuGet packages", Dotnet, [".nuget/packages"], Whole, Caution, Some("dotnet nuget locals all --clear")),
        g!(
            "nuget-http",
            "NuGet HTTP cache",
            Dotnet,
            [".local/share/NuGet/http-cache", ".local/share/NuGet/v3-cache", "Library/Caches/NuGet"],
            Whole,
            Safe,
            None
        ),
        g!("dotnet-sdk-workloads", ".NET tool cache", Dotnet, [".dotnet/toolResolverCache", ".templateengine"], Whole, Safe, None),
        // Python
        g!("pip", "pip cache", Python, ["Library/Caches/pip", ".cache/pip"], Whole, Safe, Some("pip cache purge")),
        g!("uv", "uv cache", Python, [".cache/uv", "Library/Caches/uv"], Whole, Safe, Some("uv cache clean")),
        g!("poetry", "Poetry cache", Python, ["Library/Caches/pypoetry"], Whole, Safe, None),
        g!(
            "conda-pkgs",
            "Conda package cache",
            Python,
            ["miniconda3/pkgs", "anaconda3/pkgs", "miniforge3/pkgs", ".conda/pkgs"],
            Whole,
            Safe,
            Some("conda clean --all")
        ),
        g!("pre-commit", "pre-commit environments", Python, [".cache/pre-commit"], Whole, Safe, None),
        // Go
        g!("go-build", "Go build cache", Go, ["Library/Caches/go-build"], Whole, Safe, Some("go clean -cache")),
        g!("go-mod", "Go module cache", Go, ["go/pkg/mod"], Whole, Caution, Some("go clean -modcache")),
        g!("golangci", "golangci-lint cache", Go, ["Library/Caches/golangci-lint"], Whole, Safe, None),
        // JVM
        g!("gradle-caches", "Gradle caches", Jvm, [".gradle/caches"], Whole, Safe, None),
        g!("gradle-dists", "Gradle wrapper distributions", Jvm, [".gradle/wrapper/dists"], EachChild(None), Safe, None),
        g!("maven", "Maven repository", Jvm, [".m2/repository"], Whole, Caution, None),
        g!("coursier", "Coursier cache", Jvm, ["Library/Caches/Coursier"], Whole, Safe, None),
        g!("ivy", "Ivy / sbt cache", Jvm, [".ivy2/cache", ".sbt/boot"], Whole, Safe, None),
        g!("konan", "Kotlin/Native toolchains", Jvm, [".konan"], Whole, Caution, None),
        // Apple
        g!("xcode-deriveddata", "Xcode DerivedData", Apple, ["Library/Developer/Xcode/DerivedData"], EachChild(None), Safe, None),
        g!("xcode-archives", "Xcode Archives", Apple, ["Library/Developer/Xcode/Archives"], Whole, Caution, None),
        g!("xcode-ios-support", "iOS DeviceSupport", Apple, ["Library/Developer/Xcode/iOS DeviceSupport"], EachChild(None), Safe, None),
        g!(
            "xcode-macos-support",
            "macOS DeviceSupport",
            Apple,
            ["Library/Developer/Xcode/macOS DeviceSupport"],
            EachChild(None),
            Safe,
            None
        ),
        g!(
            "xcode-watch-support",
            "watchOS DeviceSupport",
            Apple,
            ["Library/Developer/Xcode/watchOS DeviceSupport"],
            EachChild(None),
            Safe,
            None
        ),
        g!(
            "simulator-caches",
            "CoreSimulator caches",
            Apple,
            ["Library/Developer/CoreSimulator/Caches"],
            Whole,
            Safe,
            Some("xcrun simctl delete unavailable")
        ),
        g!("xcode-cache", "Xcode app cache", Apple, ["Library/Caches/com.apple.dt.Xcode"], Whole, Safe, None),
        g!("swiftpm", "SwiftPM cache", Apple, ["Library/Caches/org.swift.swiftpm", "Library/org.swift.swiftpm"], Whole, Safe, None),
        g!("cocoapods", "CocoaPods cache", Apple, ["Library/Caches/CocoaPods"], Whole, Safe, Some("pod cache clean --all")),
        g!("carthage", "Carthage cache", Apple, ["Library/Caches/org.carthage.CarthageKit"], Whole, Safe, None),
        // Mobile
        g!("android-cache", "Android SDK cache", Mobile, [".android/cache"], Whole, Safe, None),
        g!("android-images", "Android system images", Mobile, ["Library/Android/sdk/system-images"], EachChild(None), Caution, None),
        g!("pub-cache", "Dart / Flutter pub cache", Mobile, [".pub-cache"], Whole, Caution, Some("flutter pub cache clean")),
        // Other languages
        g!("zig-cache", "Zig global cache", Other, ["Library/Caches/zig", ".cache/zig"], Whole, Safe, None),
        g!("bazel", "Bazel cache", Other, [".cache/bazel", "Library/Caches/bazel"], Whole, Safe, None),
        g!("stack", "Haskell Stack", Other, [".stack"], Whole, Caution, None),
        g!("cabal", "Cabal packages", Other, [".cabal/packages"], Whole, Safe, None),
        g!("hex", "Elixir Hex cache", Other, [".hex/packages", ".mix/archives"], Whole, Safe, None),
        g!("composer", "Composer cache", Other, ["Library/Caches/composer", ".composer/cache"], Whole, Safe, Some("composer clear-cache")),
        g!("gem", "RubyGems cache", Other, [".gem", ".bundle/cache"], Whole, Caution, None),
        g!("terraform", "Terraform plugin cache", Other, [".terraform.d/plugin-cache"], Whole, Safe, None),
        // ML
        g!("huggingface", "Hugging Face cache", Ml, [".cache/huggingface"], Whole, Caution, Some("huggingface-cli delete-cache")),
        g!("torch", "PyTorch hub cache", Ml, [".cache/torch"], Whole, Caution, None),
        g!("ollama", "Ollama models", Ml, [".ollama/models"], Whole, ReportOnly, Some("ollama rm <model>")),
        g!("lmstudio", "LM Studio models", Ml, [".lmstudio/models", ".cache/lm-studio/models"], Whole, ReportOnly, None),
        // Editors
        g!("jetbrains", "JetBrains caches", Editor, ["Library/Caches/JetBrains"], EachChild(None), Safe, None),
        g!(
            "vscode-cache",
            "VS Code caches",
            Editor,
            [
                "Library/Application Support/Code/Cache",
                "Library/Application Support/Code/CachedData",
                "Library/Application Support/Code/CachedExtensionVSIXs"
            ],
            Whole,
            Safe,
            None
        ),
        g!(
            "cursor-cache",
            "Cursor caches",
            Editor,
            ["Library/Application Support/Cursor/Cache", "Library/Application Support/Cursor/CachedData"],
            Whole,
            Safe,
            None
        ),
        g!("zed-cache", "Zed caches", Editor, ["Library/Caches/Zed", "Library/Caches/dev.zed.Zed"], Whole, Safe, None),
        // Containers
        g!(
            "docker-vm",
            "Docker Desktop VM disk",
            Containers,
            ["Library/Containers/com.docker.docker/Data/vms"],
            Whole,
            ReportOnly,
            Some("docker system prune -a --volumes")
        ),
        g!(
            "orbstack",
            "OrbStack data",
            Containers,
            [".orbstack/data", "Library/Group Containers/HUAQ24HBR6.dev.orbstack/data"],
            Whole,
            ReportOnly,
            Some("orb prune")
        ),
        g!("colima", "Colima VMs", Containers, [".colima/_lima"], Whole, ReportOnly, Some("colima prune")),
    ]
}

// ---------------------------------------------------------------------------------------------
// Project rules
// ---------------------------------------------------------------------------------------------

macro_rules! p {
    ($id:expr, $label:expr, $cat:ident, [$($n:expr),* $(,)?], $prefix:expr, [$($m:expr),+ $(,)?], $safety:ident, $hint:expr) => {
        ProjectRule {
            id: $id,
            label: $label,
            category: Category::$cat,
            names: &[$($n),*],
            prefix: $prefix,
            markers: &[$($m),+],
            safety: Safety::$safety,
            hint: $hint,
        }
    };
}

use Marker::{Any, Ext, File};

pub fn project_rules() -> Vec<ProjectRule> {
    vec![
        // Rust
        p!("rust-target", "Rust target/", Rust, ["target"], None, [File("Cargo.toml")], Safe, Some("cargo clean")),
        // Node / JS
        p!("node-modules", "node_modules", Node, ["node_modules"], None, [Any], Safe, Some("npm install")),
        p!("next", "Next.js .next", Node, [".next"], None, [Any], Safe, None),
        p!("nuxt", "Nuxt build", Node, [".nuxt", ".output"], None, [File("nuxt.config.ts"), File("nuxt.config.js")], Safe, None),
        p!(
            "js-tool-caches",
            "JS tool cache",
            Node,
            [".turbo", ".svelte-kit", ".parcel-cache", ".angular", ".expo", ".docusaurus", ".vercel", ".wrangler", ".astro", ".vite"],
            None,
            [Any],
            Safe,
            None
        ),
        p!("js-dist", "JS build output", Node, ["dist", "build", "out", "storybook-static"], None, [File("package.json")], Caution, None),
        // C / C++ / CMake / Ninja
        p!(
            "cmake-build",
            "CMake build dir",
            Cpp,
            ["build", "out", "_build", "builddir"],
            None,
            [File("CMakeLists.txt"), File("meson.build")],
            Safe,
            None
        ),
        p!("cmake-build-prefixed", "CMake build dir", Cpp, [], Some("cmake-build-"), [Any], Safe, None),
        p!(
            "cpp-build-prefixed",
            "Build dir",
            Cpp,
            [],
            Some("build-"),
            [File("CMakeLists.txt"), File("meson.build"), File("xmake.lua"), File("Makefile")],
            Safe,
            None
        ),
        p!(
            "clangd-cache",
            "clangd / ccls index",
            Cpp,
            [".cache", ".ccls-cache", ".clangd"],
            None,
            [File("compile_commands.json"), File("CMakeLists.txt"), File("xmake.lua"), File("meson.build"), File(".clangd")],
            Safe,
            None
        ),
        // xmake
        p!("xmake-build", "xmake build/", Xmake, ["build"], None, [File("xmake.lua")], Safe, Some("xmake clean -a")),
        p!("xmake-dot", "xmake .xmake/", Xmake, [".xmake"], None, [File("xmake.lua")], Safe, None),
        // xlang
        p!("xlang-cache", "xlang package cache", Xlang, [".xlang"], None, [File("xlang.toml")], Safe, Some("xl pkg clean")),
        p!("xlang-build", "xlang build/", Xlang, ["build", "out"], None, [File("xlang.toml")], Safe, None),
        // .NET
        p!(
            "dotnet-bin-obj",
            ".NET bin/obj",
            Dotnet,
            ["bin", "obj"],
            None,
            [Ext("csproj"), Ext("fsproj"), Ext("vbproj")],
            Safe,
            Some("dotnet clean")
        ),
        // Python
        p!("pycache", "__pycache__", Python, ["__pycache__"], None, [Any], Safe, None),
        p!(
            "py-tool-caches",
            "Python tool cache",
            Python,
            [".pytest_cache", ".mypy_cache", ".ruff_cache", ".tox", ".nox", ".hypothesis"],
            None,
            [Any],
            Safe,
            None
        ),
        p!(
            "py-venv",
            "Python virtualenv",
            Python,
            [".venv", "venv"],
            None,
            [File("pyproject.toml"), File("requirements.txt"), File("setup.py"), File("Pipfile"), File("uv.lock")],
            Caution,
            None
        ),
        // JVM
        p!(
            "gradle-build",
            "Gradle build/",
            Jvm,
            ["build", ".gradle"],
            None,
            [File("build.gradle"), File("build.gradle.kts"), File("settings.gradle"), File("settings.gradle.kts")],
            Safe,
            Some("gradle clean")
        ),
        p!("maven-target", "Maven target/", Jvm, ["target"], None, [File("pom.xml")], Safe, Some("mvn clean")),
        p!("sbt-target", "sbt target/", Jvm, ["target"], None, [File("build.sbt")], Safe, None),
        // Apple
        p!("swiftpm-build", "SwiftPM .build", Apple, [".build"], None, [File("Package.swift")], Safe, Some("swift package clean")),
        p!("xcode-local-dd", "Local DerivedData", Apple, ["DerivedData"], None, [Any], Safe, None),
        p!("pods", "CocoaPods Pods/", Apple, ["Pods"], None, [File("Podfile")], Caution, Some("pod install")),
        // Mobile
        p!("dart-tool", "Dart .dart_tool", Mobile, [".dart_tool"], None, [File("pubspec.yaml")], Safe, Some("flutter clean")),
        p!("flutter-build", "Flutter build/", Mobile, ["build"], None, [File("pubspec.yaml")], Safe, Some("flutter clean")),
        // Other
        p!("zig-project", "Zig cache", Other, [".zig-cache", "zig-cache", "zig-out"], None, [File("build.zig")], Safe, None),
        p!("haskell", "Haskell build", Other, [".stack-work", "dist-newstyle"], None, [Any], Safe, None),
        p!("elixir", "Elixir _build/deps", Other, ["_build", "deps"], None, [File("mix.exs")], Safe, None),
        p!("ocaml", "dune _build", Other, ["_build"], None, [File("dune-project")], Safe, None),
        p!("terraform-dir", ".terraform", Other, [".terraform"], None, [Any], Safe, Some("terraform init")),
        p!("go-vendor-bin", "Go build bin", Go, ["bin"], None, [File("go.mod")], Caution, None),
    ]
}

pub fn content_rules() -> Vec<ContentRule> {
    vec![
        ContentRule { id: "cmake-tree", label: "CMake build tree", category: Category::Cpp, all_of: &["CMakeCache.txt"] },
        ContentRule { id: "ninja-tree", label: "Ninja build tree", category: Category::Cpp, all_of: &["build.ninja", ".ninja_log"] },
    ]
}

/// Compiled view of the project rules for fast lookups during a walk.
pub struct RuleSet {
    pub globals: Vec<GlobalRule>,
    pub projects: Vec<ProjectRule>,
    pub contents: Vec<ContentRule>,
    names: HashSet<&'static str>,
    prefixes: Vec<&'static str>,
}

impl RuleSet {
    pub fn new() -> Self {
        let projects = project_rules();
        let names = projects.iter().flat_map(|r| r.names.iter().copied()).collect();
        let prefixes = projects.iter().filter_map(|r| r.prefix).collect();
        RuleSet { globals: global_rules(), projects, contents: content_rules(), names, prefixes }
    }

    /// Cheap pre-filter: can a directory with this name be a cache at all?
    pub fn is_candidate_name(&self, name: &str) -> bool {
        self.names.contains(name) || self.prefixes.iter().any(|p| name.starts_with(p))
    }

    /// Match a directory named `name` whose parent directory contains `siblings`.
    pub fn match_project(&self, name: &str, siblings: &HashSet<String>) -> Option<&ProjectRule> {
        if !self.is_candidate_name(name) {
            return None;
        }
        let mut hits = self.projects.iter().filter(|r| {
            let name_ok = r.names.contains(&name) || r.prefix.is_some_and(|p| name.starts_with(p) && name.len() > p.len());
            name_ok
                && r.markers.iter().any(|m| match m {
                    Marker::Any => true,
                    Marker::File(f) => siblings.contains(*f),
                    Marker::Ext(e) => siblings.iter().any(|s| s.rsplit_once('.').is_some_and(|(_, x)| x == *e)),
                })
        });
        // A specific build-system match (xmake.lua → build/) beats a generic one (package.json → build/).
        let first = hits.next()?;
        if first.safety == Safety::Safe {
            return Some(first);
        }
        hits.find(|r| r.safety == Safety::Safe).or(Some(first))
    }

    /// Match a directory by what is inside it (out-of-source build trees).
    pub fn match_content(&self, children: &HashSet<String>) -> Option<&ContentRule> {
        if SOURCE_ROOT_MARKERS.iter().any(|m| children.contains(*m)) {
            return None;
        }
        self.contents.iter().find(|r| r.all_of.iter().all(|f| children.contains(*f)))
    }

    pub fn project(&self, id: &str) -> Option<&ProjectRule> {
        self.projects.iter().find(|g| g.id == id)
    }

    pub fn content(&self, id: &str) -> Option<&ContentRule> {
        self.contents.iter().find(|g| g.id == id)
    }

    /// Absolute paths of every global rule (used to keep the project walk out of them).
    pub fn global_paths(&self, home: &Path) -> Vec<PathBuf> {
        self.globals.iter().flat_map(|g| g.paths.iter().map(|p| home.join(p))).collect()
    }
}

impl Default for RuleSet {
    fn default() -> Self {
        Self::new()
    }
}

/// Developer tools devblob knows, with the binary that reveals them and their rule ids.
pub struct Tool {
    pub name: &'static str,
    pub bins: &'static [&'static str],
    pub rules: &'static [&'static str],
}

pub const TOOLS: &[Tool] = &[
    Tool { name: "Homebrew", bins: &["brew"], rules: &["brew-cache", "brew-logs"] },
    Tool {
        name: "Rust (cargo/rustup)",
        bins: &["cargo", "rustup"],
        rules: &["rust-target", "cargo-registry-cache", "cargo-registry-src", "cargo-git", "rustup-toolchains", "sccache"],
    },
    Tool { name: "xlang (xl)", bins: &["xl"], rules: &["xlang-cache", "xlang-build", "xlang-xlc", "xlang-std"] },
    Tool {
        name: "xmake / xrepo",
        bins: &["xmake", "xrepo"],
        rules: &["xmake-build", "xmake-dot", "xmake-packages", "xmake-cache", "xmake-repos"],
    },
    Tool { name: "CMake", bins: &["cmake"], rules: &["cmake-build", "cmake-build-prefixed", "cmake-tree"] },
    Tool { name: "Ninja", bins: &["ninja"], rules: &["ninja-tree"] },
    Tool { name: "Meson", bins: &["meson"], rules: &["cmake-build"] },
    Tool {
        name: "C/C++ (clang, ccache, conan, vcpkg)",
        bins: &["clang", "ccache", "conan", "vcpkg"],
        rules: &["ccache", "conan", "vcpkg", "cpm", "clangd-cache", "clangd-index"],
    },
    Tool { name: "C# / .NET", bins: &["dotnet"], rules: &["dotnet-bin-obj", "nuget", "nuget-http"] },
    Tool { name: "Node.js / npm", bins: &["node", "npm"], rules: &["node-modules", "npm-cache", "npx-cache", "node-gyp"] },
    Tool { name: "pnpm", bins: &["pnpm"], rules: &["pnpm-store", "pnpm-cache"] },
    Tool { name: "Yarn", bins: &["yarn"], rules: &["yarn-cache"] },
    Tool { name: "Bun", bins: &["bun"], rules: &["bun-cache"] },
    Tool { name: "Deno", bins: &["deno"], rules: &["deno-cache"] },
    Tool { name: "Python / pip / uv", bins: &["python3", "pip3", "uv"], rules: &["pip", "uv", "pycache", "py-venv", "py-tool-caches"] },
    Tool { name: "Go", bins: &["go"], rules: &["go-build", "go-mod"] },
    Tool {
        name: "Java / Gradle / Maven",
        bins: &["java", "gradle", "mvn"],
        rules: &["gradle-caches", "maven", "gradle-build", "maven-target"],
    },
    Tool {
        name: "Xcode / Swift",
        bins: &["xcodebuild", "swift"],
        rules: &["xcode-deriveddata", "simulator-caches", "swiftpm", "swiftpm-build"],
    },
    Tool { name: "Flutter / Dart", bins: &["flutter", "dart"], rules: &["pub-cache", "dart-tool"] },
    Tool { name: "Zig", bins: &["zig"], rules: &["zig-cache", "zig-project"] },
    Tool { name: "Docker", bins: &["docker"], rules: &["docker-vm"] },
    Tool { name: "Ollama", bins: &["ollama"], rules: &["ollama"] },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn rust_target_requires_cargo_toml() {
        let r = RuleSet::new();
        assert_eq!(r.match_project("target", &set(&["Cargo.toml", "src"])).unwrap().id, "rust-target");
        assert!(r.match_project("target", &set(&["README.md"])).is_none());
        assert_eq!(r.match_project("target", &set(&["pom.xml"])).unwrap().id, "maven-target");
    }

    #[test]
    fn build_dir_disambiguation() {
        let r = RuleSet::new();
        assert_eq!(r.match_project("build", &set(&["CMakeLists.txt"])).unwrap().id, "cmake-build");
        assert_eq!(r.match_project("build", &set(&["xmake.lua"])).unwrap().id, "xmake-build");
        assert_eq!(r.match_project("build", &set(&["xlang.toml"])).unwrap().id, "xlang-build");
        assert!(r.match_project("build", &set(&["src", "README.md"])).is_none());
        assert_eq!(r.match_project("cmake-build-debug", &set(&[])).unwrap().id, "cmake-build-prefixed");
    }

    #[test]
    fn dotnet_by_extension() {
        let r = RuleSet::new();
        assert_eq!(r.match_project("obj", &set(&["App.csproj"])).unwrap().id, "dotnet-bin-obj");
        assert!(r.match_project("bin", &set(&["main.c"])).is_none());
    }

    #[test]
    fn specific_build_system_wins_over_js() {
        let r = RuleSet::new();
        assert_eq!(r.match_project("build", &set(&["package.json", "xmake.lua"])).unwrap().id, "xmake-build");
        assert_eq!(r.match_project("build", &set(&["package.json"])).unwrap().id, "js-dist");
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
        let mut ids: Vec<&str> = r.globals.iter().map(|g| g.id).collect();
        ids.extend(r.projects.iter().map(|p| p.id));
        ids.extend(r.contents.iter().map(|c| c.id));
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(n, ids.len());
    }
}

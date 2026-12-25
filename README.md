<p align="center"><img src="assets/icon.png" width="128" alt="devblob icon"></p>

<h1 align="center">devblob</h1>

<p align="center"><b>Find, watch and delete every developer cache on your Mac</b>, from the menu bar, a live Dock icon, a desktop widget or the command line.<br>One Rust binary does all of it.</p>

<p align="center"><img src="assets/hero.png" alt="devblob: menu bar dashboard, live Dock icon and CLI"></p>

---

`node_modules`, `target/`, `build/`, `.xmake/`, `~/.cargo/registry`, Homebrew downloads, old rustup and xlang toolchains,
Xcode DerivedData, Gradle caches… they pile up quietly until the disk is full. devblob knows where every one of them lives,
measures them all in seconds, keeps the result live with file system events, and deletes the one you pick with a single click.

## Screenshots

<table>
  <tr>
    <td width="33%"><img src="assets/dashboard-largest.png" alt="Largest caches, one-click delete"></td>
    <td width="33%"><img src="assets/dashboard-projects.png" alt="Caches grouped by project"></td>
    <td width="33%"><img src="assets/dashboard-categories.png" alt="Caches by tool category"></td>
  </tr>
  <tr>
    <td align="center"><b>Largest</b><br><sub>biggest caches first, select and delete in one click</sub></td>
    <td align="center"><b>Projects</b><br><sub>every repo with its <code>target/</code>, <code>build/</code>, <code>node_modules</code></sub></td>
    <td align="center"><b>Categories</b><br><sub>Rust, Node, xmake, C/C++, .NET, Xcode, Homebrew…</sub></td>
  </tr>
  <tr>
    <td colspan="2"><img src="assets/cli.png" alt="devblob CLI"></td>
    <td align="center"><img src="assets/icon.png" width="160" alt="Live Dock icon"><br><b>Live Dock icon</b><br><sub>disk gauge + reclaimable share, redrawn while scanning</sub></td>
  </tr>
</table>

<sub>Screenshots use a demo data set.</sub>

## Features

- **Menu bar, live.** The menu bar title always shows how much you can free (or your free disk space).
  - **Right-click → tree mode:** a native menu with *Largest caches*, *By Project* (project → caches) and *By Category*.
    Every cache has *Delete*, *Reveal in Finder* and *Copy Path*; every project and category has *Clean all safe caches*.
  - **Left-click → dashboard mode:** a sortable table of caches, projects or git repositories. Click a row to select it,
    shift-click for a range, or take *Safe*, *Unused 30 days* or *Over 1 GB* in one click. Works from the keyboard too:
    arrows, space, ⌘A, ⌫, ⌘F, ⌘1–3.
  - **Undo.** A delete from the menu or the dashboard waits 5 seconds before it touches the disk; ⌘Z or *Undo* cancels it.
- **Git at a glance.** Every repository, submodule and worktree with uncommitted files, commits no remote has, and stashes,
  without visiting each project. Results are cached and updated live; devblob only reads, it never writes to a repository.
- **Live Dock icon**, like Activity Monitor: a ring gauge of disk usage with the freeable part highlighted, the
  reclaimable amount in seven-segment digits, per-category bars and a spinner while scanning. A badge appears when the disk
  is almost full. Turn it off from the menu (*Live Icon in Dock*).
- **macOS widget** (WidgetKit, small / medium / large): gauge, free space, top categories and largest caches.
- **Always up to date.** A daemon rescans on a schedule (default 3 h) and listens to **FSEvents** in between: a fresh
  `npm install` or `cargo build` shows up within seconds, deleted folders disappear, sizes are re-measured.
- **Remembers.** The last known state is cached on disk, so the menu and the CLI are instant even right after login.
- **Fast.** A parallel walk + parallel `du` (allocated blocks, hard links counted once) scans a full home folder with
  thousands of repositories in ~10–15 s.
- **Safe by design.**
  - A directory is only a cache when its **parent has the right marker**: `target/` needs `Cargo.toml` or `pom.xml`,
    `build/` needs `CMakeLists.txt`, `xmake.lua`, `xlang.toml`, `build.gradle`, `pubspec.yaml` … A `build/` folder of
    documentation is never touched.
  - Out-of-source CMake/Ninja trees are recognised by content (`CMakeCache.txt`, `build.ninja` + `.ninja_log`), but never
    when the folder is itself a source tree.
  - Every entry is **re-validated right before deletion**; repositories, `$HOME` and shallow paths are refused.
  - Entries are tagged **safe**, **caution** (toolchains, venvs, Maven repo – regenerable but costly) or **report-only**
    (VM disks, Docker volumes, Ollama/LM Studio models, AI agent sessions, Xcode archives – shown with the native command to
    clean them where there is one, never deleted by devblob).
  - Directories that hold logins are out of reach: only the model folders of `~/.cache/huggingface`, not its token.
  - Other file systems and `~/OrbStack` (live container files) are never walked.
  - The toolchain you are using is never offered: the active `rustup` toolchain, the global `pyenv`/`rbenv` version and the
    active xlang `xlc`/`std` from `~/.xlang/toolchain.toml` are skipped.
- **Instant deletes.** The folder is renamed away (space appears at once in the UI) and purged in the background; an
  interrupted purge is resumed on next start. Optional *move to Trash* mode.
- **A real service.** `devblob service install` registers a LaunchAgent; the CLI talks to the running daemon over a Unix
  socket, or works standalone when it is not running.
- **Single binary.** CLI, daemon, menu bar app, dashboard and icon renderer are one ~4.5 MB Rust executable.

## What it knows

`devblob rules` prints the full catalogue. Highlights:

| | Project caches | Global caches |
|---|---|---|
| 🦀 Rust | `target/` (+`Cargo.toml`) | `~/.cargo/registry/{cache,src}`, `~/.cargo/git`, old `~/.rustup/toolchains/*`, sccache |
| ✳️ xlang | `.xlang/` package cache, `build/` (+`xlang.toml`) | old `~/.xlang/xlc/*`, old `~/.xlang/std/*` |
| 🔨 xmake | `build/`, `.xmake/` (+`xmake.lua`) | `~/.xmake/packages`, `~/.xmake/cache`, `~/.xmake/repositories` |
| ⚙️ C / C++ / CMake / Ninja / Meson | `build/ out/ _build/` (+`CMakeLists.txt`/`meson.build`), `cmake-build-*`, any tree with `CMakeCache.txt` or `build.ninja`+`.ninja_log`, clangd/ccls indexes | ccache, Conan, vcpkg, CPM, clangd |
| 🟣 C# / .NET | `bin/ obj/` (+`*.csproj`/`*.fsproj`/`*.vbproj`) | `~/.nuget/packages`, NuGet HTTP cache |
| 🍺 Homebrew | | `~/Library/Caches/Homebrew`, logs |
| 📦 Node / JS | `node_modules`, `.next`, `.nuxt`, `.turbo`, `.svelte-kit`, `.parcel-cache`, `.angular`, `.vercel/output`, `.wrangler/tmp`, `dist/` | npm, npx, pnpm, Yarn, Bun, Deno, node-gyp, Electron, Playwright, Puppeteer, Cypress |
| 🐍 Python | `__pycache__`, `.venv`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.tox` | pip, uv, Poetry, Conda, pre-commit |
| 🐹 Go | | build cache, module cache |
| ☕ JVM | Gradle `build/` & `.gradle`, Maven/sbt `target/` | Gradle caches & wrappers, Maven, Coursier, Ivy, Kotlin/Native |
| 🍎 Xcode / Swift | `.build/` (+`Package.swift`), `DerivedData`, `Pods/` | DerivedData, Archives, DeviceSupport, CoreSimulator caches, SwiftPM, CocoaPods, Carthage |
| 📱 Android / Flutter / Expo | `.dart_tool`, Flutter `build/`, `.cxx`, `.expo` | Android SDK cache, system images, NDK, emulators, pub cache, Expo |
| 🐳 Containers | | Docker build cache, unused images, volumes · OrbStack, Lima, Colima, Podman, Apple `container`, Rancher, Vagrant |
| ☁️ Cloud / Infra | `.terraform`, `.terragrunt-cache`, `cdk.out`, `.serverless`, `.aws-sam` | kubectl, Helm, minikube, Pulumi, Trivy, act |
| 🧠 ML · 🤖 AI agents | | Hugging Face, PyTorch, Whisper, Ollama, LM Studio, Unsloth · Claude, Codex, opencode, Cursor agent |
| 📝 Editors · 🎮 Game engines | Unity `Library/`, Unreal `Intermediate/`, `.godot` | JetBrains, VS Code, Cursor, Windsurf, Kiro, Zed · Unity, Unreal, Godot |

Also: Zig, Nim, Crystal, PlatformIO, Haskell, Elixir, Gleam, OCaml, Elm, Scala, Clojure, R, Julia, Solidity, Bazel, Composer,
RubyGems, mise, asdf, nvm. Add your own in the config (`extra`).

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/hasirciogluhq/devblob/main/scripts/install.sh | bash
```

This puts `DevBlob.app` in `/Applications` and links the CLI to `~/.local/bin/devblob`. Then:

```bash
open /Applications/DevBlob.app     # menu bar + Dock icon + daemon
devblob service install            # start at every login (or tick "Launch at Login" in the menu)
```

Add the widget from the desktop / Notification Center widget gallery (search "devblob").

### From source

```bash
git clone https://github.com/hasirciogluhq/devblob && cd devblob
scripts/bundle.sh                  # → dist/DevBlob.app (UNIVERSAL=1 for arm64 + x86_64)
cargo install --path .             # CLI only
```

Requires macOS 14+, Rust 1.88+ and the Xcode command line tools (for the widget).

## CLI

```
devblob                      summary + 15 largest caches
devblob scan                 rescan now
devblob list [-n 50] [-c rust|node|cpp|xmake|xlang|dotnet|…] [-p hsrcpay] [--global|--projects] [--json]
devblob tree                 project → caches tree
devblob projects             projects ranked by cache size (+ .git size)
devblob clean <id|path>…     delete (asks first; -y to skip, --dry-run, --trash)
devblob clean -p hsrcpay              every safe cache of a project
devblob clean -c node --older-than 30 every node_modules untouched for 30 days
devblob git                  repositories with uncommitted, unpushed or stashed work
devblob git web              changed files and unpushed commits of a match (--all, -v, --fresh, --json)
devblob tools                installed dev tools and how much their caches take
devblob rules                every rule devblob uses
devblob status               daemon / service / paths
devblob service install|uninstall|status [--headless]
devblob report out.html      the dashboard as a standalone HTML file (or out.json)
devblob config [--init]      show / create the config file
devblob run | daemon | quit  menu bar app, headless daemon, stop
```

## Configuration

`~/Library/Application Support/devblob/config.toml` (`devblob config --init`):

```toml
roots = ["~"]                      # walked for project caches
exclude = ["~/Library", "~/.Trash", "~/Pictures", "~/Music", "~/Movies", "~/Applications", "~/Public"]
max_depth = 14
min_size = 1000000                 # hide caches under 1 MB
rescan_interval = 10800            # seconds between full rescans
watch = true                       # FSEvents live updates
dock = true                        # live Dock icon
menubar_title = "reclaimable"      # "reclaimable" | "free" | "none"
confirm_delete = false             # also ask before a delete from the menu/dashboard
use_trash = false                  # move to Trash instead of deleting
git = true                         # track uncommitted and unpushed work
editor = ""                        # app for "Open in editor"; empty = first known one installed

[[extra]]
path = "~/work/big-cache"
label = "My tool cache"
```

Files: `state.json` (last known state), `git.json` (repository states), `widget.json` (widget data), `devblob.sock` (daemon socket) in the same folder;
logs in `~/Library/Logs/devblob/`.

## How it works

```
             ┌──────────── devblob (one process) ─────────────┐
  FSEvents ─▶│ watcher ─▶ engine ◀─ scheduler (full rescans)  │
             │              │  ▲                               │
             │   state.json ◀┤  └── Unix socket ◀── devblob CLI │
             │  widget.json ◀┤                                 │
             │              ▼                                  │
             │  menu bar (tray-icon) · popover (WKWebView)     │
             │  Dock tile (tiny-skia → NSDockTile)             │
             └─────────────────────────────────────────────────┘
  WidgetKit extension (Swift) ── reads widget.json
```

- `src/rules/providers/` – the catalogue, one file per ecosystem
- `src/rules/` – rule types, matching, the provider builder, active-toolchain resolvers
- `src/git.rs` – repository states and their cache
- `src/scanner.rs` – parallel discovery walk and parallel disk-usage measurement
- `src/daemon.rs` – engine, scheduler, FSEvents handling, IPC server
- `src/clean.rs` – validation, detach-then-purge deletion
- `src/ui/` – menu bar, popover dashboard, Dock tile renderer
- `widget/` – WidgetKit extension, built with `swiftc` by `scripts/bundle.sh`

### Adding a tool

Add a `Provider` to the file of its ecosystem in `src/rules/providers/`; the scanner, CLI, menu and dashboard pick it up:

```rust
Provider::new("Zig", Other)
    .bins(["zig"])
    .rule(cache("zig-cache", "Zig global cache", [".cache/zig"]))
    .rule(artifact("zig-project", "Zig cache", [".zig-cache", "zig-out"]).near([File("build.zig")])),
```

`cache` is a fixed folder under `~`, `artifact` a folder inside projects, `tree` a build tree known by its contents, `native`
space only the tool can measure and free. Add `.caution()`, `.report_only()` or `.hint("command")` where they apply.

## Releases

Conventional commits on `main` drive [release-please](https://github.com/googleapis/release-please): it keeps a release
PR open with the changelog and version bump; merging it tags the release, and the release workflow attaches a universal, signed
`DevBlob-<version>-macos.zip`, a CLI tarball and checksums. Builds are ad-hoc signed; set `CODESIGN_IDENTITY` for a
Developer ID build.

## License

[Apache-2.0](LICENSE)

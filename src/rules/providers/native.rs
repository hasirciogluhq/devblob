//! Compiled languages and their build systems: Rust, xlang, xmake, C/C++, Go, Zig, embedded.

use crate::rules::Category::{Cpp, Go, Other, Rust, Xlang, Xmake};
use crate::rules::Marker::{Ext, File};
use crate::rules::active;
use crate::rules::builder::{Provider, Rule, artifact, cache, tree};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Rust (cargo/rustup)", Rust)
            .bins(["cargo", "rustup"])
            .rule(artifact("rust-target", "Rust target/", ["target"]).near([File("Cargo.toml")]).hint("cargo clean"))
            .rule(
                cache("cargo-registry-cache", "Cargo registry (.crate archives)", [".cargo/registry/cache"])
                    .hint("cargo cache --autoclean"),
            )
            .rule(cache("cargo-registry-src", "Cargo registry (unpacked sources)", [".cargo/registry/src"]))
            .rule(cache("cargo-git", "Cargo git checkouts", [".cargo/git/checkouts", ".cargo/git/db"]))
            .rule(
                cache("rustup-toolchains", "rustup toolchain", [".rustup/toolchains"])
                    .keep(active::rustup)
                    .caution()
                    .hint("rustup toolchain uninstall <name>"),
            )
            .rule(cache("rustup-downloads", "rustup downloads", [".rustup/downloads", ".rustup/tmp"]))
            .rule(cache("sccache", "sccache", ["Library/Caches/Mozilla.sccache", ".cache/sccache"])),
        Provider::new("Rust cross builds (xwin, zigbuild, wasm)", Rust)
            .bins(["cargo-xwin", "xwin", "cargo-zigbuild", "wasm-pack", "worker-build", "trunk"])
            .rule(cache("cargo-xwin", "cargo-xwin Windows SDK", ["Library/Caches/cargo-xwin"]).caution())
            .rule(cache("xwin", "xwin Windows SDK", [".xwin"]).caution().hint("xwin splat"))
            .rule(cache("cargo-zigbuild", "cargo-zigbuild cache", ["Library/Caches/cargo-zigbuild"]))
            .rule(cache(
                "wasm-tools",
                "wasm build tools",
                ["Library/Caches/.wasm-pack", "Library/Caches/worker-build", "Library/Caches/dev.trunkrs.trunk"],
            )),
        Provider::new("Kani", Rust)
            .bins(["cargo-kani", "kani"])
            .rule(cache("kani", "Kani verifier bundle", [".kani"]).caution().hint("cargo kani setup")),
        Provider::new("xlang (xl, xlc)", Xlang)
            .bins(["xl", "xlc"])
            .rule(artifact("xlang-cache", "xlang package cache", [".xlang"]).near([File("xlang.toml")]).hint("xl pkg clean"))
            .rule(artifact("xlang-build", "xlang build output", ["build", "out"]).near([File("xlang.toml")]))
            .rule(artifact("xlc-cache", "xlc build cache", [".xlc-cache"]))
            .rule(cache("xlang-xlc", "xlang compiler (xlc)", [".xlang/xlc"]).keep(active::xlang_xlc).caution().hint("xl lc clean"))
            .rule(cache("xlang-std", "xlang stdlib", [".xlang/std"]).keep(active::xlang_std).caution().hint("xl std clean"))
            .rule(cache("xlang-sysroot", "xlang Windows sysroot", [".xlang/sysroot"]).each_child().caution().hint("xl sysroot remove"))
            .rule(cache("xlc-win-llvm", "xlc Windows linker tools", [".cache/xlc-win-llvm"])),
        Provider::new("xmake / xrepo", Xmake)
            .bins(["xmake", "xrepo"])
            .rule(artifact("xmake-build", "xmake build/", ["build"]).near([File("xmake.lua")]).hint("xmake clean -a"))
            .rule(artifact("xmake-dot", "xmake .xmake/", [".xmake"]).near([File("xmake.lua")]))
            .rule(cache("xmake-packages", "xmake installed packages", [".xmake/packages"]).caution().hint("xrepo clean"))
            .rule(cache("xmake-cache", "xmake download cache", [".xmake/cache"]))
            .rule(cache("xmake-repos", "xmake package repositories", [".xmake/repositories"]).caution().hint("xrepo update-repo")),
        Provider::new("CMake / Meson / Ninja", Cpp)
            .bins(["cmake", "meson", "ninja"])
            .rule(
                artifact("cmake-build", "CMake build dir", ["build", "out", "_build", "builddir"])
                    .near([File("CMakeLists.txt"), File("meson.build")]),
            )
            .rule(artifact("cmake-build-prefixed", "CMake build dir", []).prefix("cmake-build-"))
            .rule(artifact("cpp-build-prefixed", "Build dir", []).prefix("build-").near([
                File("CMakeLists.txt"),
                File("meson.build"),
                File("xmake.lua"),
                File("Makefile"),
            ]))
            .rule(tree("cmake-tree", "CMake build tree", ["CMakeCache.txt"]))
            .rule(tree("ninja-tree", "Ninja build tree", ["build.ninja", ".ninja_log"])),
        Provider::new("C/C++ (clangd, ccache, Conan, vcpkg)", Cpp)
            .bins(["clang", "clangd", "ccache", "conan", "vcpkg"])
            .rule(artifact("clangd-cache", "clangd / ccls index", [".cache", ".ccls-cache", ".clangd"]).near([
                File("compile_commands.json"),
                File("CMakeLists.txt"),
                File("xmake.lua"),
                File("meson.build"),
                File(".clangd"),
            ]))
            .rule(cache("ccache", "ccache", ["Library/Caches/ccache", ".ccache", ".cache/ccache"]).hint("ccache -C"))
            .rule(cache("conan", "Conan packages", [".conan2/p", ".conan/data"]).caution().hint("conan remove '*' -c"))
            .rule(cache("vcpkg", "vcpkg binary cache", ["Library/Caches/vcpkg", ".cache/vcpkg"]))
            .rule(cache("cpm", "CPM.cmake sources", [".cache/CPM"]))
            .rule(cache("clangd-index", "clangd index", ["Library/Caches/clangd"])),
        Provider::new("Bazel / Buck / Pants", Cpp)
            .bins(["bazel", "bazelisk", "buck2", "pants"])
            .rule(cache("bazel", "Bazel cache", [".cache/bazel", "Library/Caches/bazel"]).hint("bazel clean --expunge"))
            .rule(cache("bazelisk", "Bazelisk downloads", ["Library/Caches/bazelisk", ".cache/bazelisk"]))
            .rule(cache("pants", "Pants cache", [".cache/pants"]))
            .rule(artifact("buck-out", "Buck output", ["buck-out"]).near([File(".buckconfig")])),
        Provider::new("Go", Go)
            .bins(["go"])
            .rule(cache("go-build", "Go build cache", ["Library/Caches/go-build"]).hint("go clean -cache"))
            .rule(cache("go-mod", "Go module cache", ["go/pkg/mod"]).caution().hint("go clean -modcache"))
            .rule(cache("golangci", "golangci-lint cache", ["Library/Caches/golangci-lint"]))
            .rule(cache("gopls", "gopls cache", ["Library/Caches/gopls"]))
            .rule(cache("staticcheck", "staticcheck cache", ["Library/Caches/staticcheck"]))
            .rule(artifact("go-vendor-bin", "Go build bin", ["bin"]).near([File("go.mod")]).caution()),
        Provider::new("Zig", Other)
            .bins(["zig"])
            .rule(cache("zig-cache", "Zig global cache", ["Library/Caches/zig", ".cache/zig"]))
            .rule(artifact("zig-project", "Zig cache", [".zig-cache", "zig-cache", "zig-out"]).near([File("build.zig")])),
        Provider::new("Nim / Crystal", Other).bins(["nim", "crystal"]).rule(cache("nim", "Nim cache", [".cache/nim"])).rule(cache(
            "crystal",
            "Crystal cache",
            [".cache/crystal", ".cache/shards"],
        )),
        Provider::new("Embedded (PlatformIO, Arduino, ESP-IDF)", Other)
            .bins(["pio", "arduino-cli", "idf.py"])
            .rule(artifact("pio-project", "PlatformIO .pio", [".pio"]).near([File("platformio.ini")]).hint("pio run -t clean"))
            .rule(cache("pio-cache", "PlatformIO downloads", [".platformio/.cache"]).hint("pio system prune"))
            .rule(cache("pio-packages", "PlatformIO toolchains", [".platformio/packages"]).caution())
            .rule(cache("arduino", "Arduino downloads", ["Library/Arduino15/staging", "Library/Caches/arduino"]))
            .rule(cache("espressif", "ESP-IDF downloads", [".espressif/dist"])),
        Provider::new("C# / .NET", crate::rules::Category::Dotnet)
            .bins(["dotnet"])
            .rule(
                artifact("dotnet-bin-obj", ".NET bin/obj", ["bin", "obj"])
                    .near([Ext("csproj"), Ext("fsproj"), Ext("vbproj")])
                    .hint("dotnet clean"),
            )
            .rule(cache("nuget", "NuGet packages", [".nuget/packages"]).caution().hint("dotnet nuget locals all --clear"))
            .rule(cache(
                "nuget-http",
                "NuGet HTTP cache",
                [".local/share/NuGet/http-cache", ".local/share/NuGet/v3-cache", "Library/Caches/NuGet"],
            ))
            .rule(cache("dotnet-sdk-workloads", ".NET tool cache", [".dotnet/toolResolverCache", ".templateengine"])),
    ]
}

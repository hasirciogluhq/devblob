//! Everything else that compiles, installs or bundles: version managers and smaller ecosystems.

use crate::rules::Category::Other;
use crate::rules::Marker::File;
use crate::rules::active;
use crate::rules::builder::{Provider, Rule, artifact, cache};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("mise / asdf", Other)
            .bins(["mise", "asdf"])
            .rule(cache("mise-installs", "mise installed tools", [".local/share/mise/installs"]).report_only().hint("mise prune"))
            .rule(
                cache("mise-cache", "mise downloads", [".local/share/mise/downloads", "Library/Caches/mise", ".cache/mise"])
                    .hint("mise cache clear"),
            )
            .rule(cache("asdf-installs", "asdf installed tools", [".asdf/installs"]).report_only().hint("asdf uninstall <tool> <version>"))
            .rule(cache("asdf-downloads", "asdf downloads", [".asdf/downloads"])),
        Provider::new("Node version managers (nvm, fnm, Volta)", Other)
            .bins(["fnm", "volta"])
            .rule(cache("nvm-cache", "nvm downloads", [".nvm/.cache"]).hint("nvm cache clear"))
            .rule(cache("nvm-versions", "nvm Node.js", [".nvm/versions/node"]).report_only().hint("nvm uninstall <version>"))
            .rule(cache("fnm-versions", "fnm Node.js", [".local/share/fnm/node-versions"]).report_only().hint("fnm uninstall <version>"))
            .rule(cache("volta-cache", "Volta downloads", [".volta/tools/inventory", ".volta/tmp"])),
        Provider::new("Ruby", Other)
            .bins(["ruby", "gem", "bundle", "rbenv"])
            // Never `~/.gem` as a whole: it can hold the RubyGems credentials.
            .rule(cache("gem", "RubyGems user gems", [".gem/ruby"]).caution().hint("gem cleanup"))
            .rule(cache("gem-specs", "RubyGems index cache", [".gem/specs", ".bundle/cache"]))
            .rule(
                cache("rbenv-versions", "rbenv Ruby", [".rbenv/versions"]).keep(active::rbenv).caution().hint("rbenv uninstall <version>"),
            ),
        Provider::new("PHP / Composer", Other)
            .bins(["composer", "php"])
            .rule(cache("composer", "Composer cache", ["Library/Caches/composer", ".composer/cache"]).hint("composer clear-cache"))
            .rule(
                artifact("composer-vendor", "Composer vendor/", ["vendor"])
                    .near([File("composer.json")])
                    .caution()
                    .hint("composer install"),
            ),
        Provider::new("Haskell (Stack, Cabal)", Other)
            .bins(["stack", "cabal", "ghc"])
            .rule(artifact("haskell", "Haskell build", [".stack-work", "dist-newstyle"]))
            .rule(cache("stack", "Haskell Stack", [".stack/programs", ".stack/snapshots", ".stack/pantry"]).caution())
            .rule(cache("cabal", "Cabal packages", [".cabal/packages"])),
        Provider::new("Elixir / Erlang / Gleam", Other)
            .bins(["mix", "rebar3", "gleam"])
            .rule(artifact("elixir", "Elixir _build/deps", ["_build", "deps"]).near([File("mix.exs")]).hint("mix clean --deps"))
            .rule(artifact("erlang", "Erlang _build", ["_build"]).near([File("rebar.config")]))
            .rule(artifact("gleam", "Gleam build/", ["build"]).near([File("gleam.toml")]).hint("gleam clean"))
            .rule(cache("hex", "Hex packages", [".hex/packages", ".cache/rebar3"])),
        Provider::new("OCaml", Other)
            .bins(["opam", "dune"])
            .rule(artifact("ocaml", "dune _build", ["_build"]).near([File("dune-project")]).hint("dune clean"))
            .rule(cache("dune-opam", "dune / opam cache", [".cache/dune", ".opam/download-cache"]).hint("opam clean")),
        Provider::new("Elm / PureScript", Other)
            .bins(["elm", "spago"])
            .rule(artifact("elm", "Elm build", ["elm-stuff"]))
            .rule(artifact("spago", "Spago packages", [".spago"]))
            .rule(cache("elm-cache", "Elm packages", [".elm"])),
        Provider::new("R / Julia", Other)
            .bins(["R", "julia"])
            .rule(cache("r-cache", "R package cache", ["Library/Caches/org.R-project.R"]))
            .rule(
                cache("julia", "Julia packages", [".julia/packages", ".julia/artifacts", ".julia/compiled"])
                    .caution()
                    .hint("julia -e 'using Pkg; Pkg.gc()'"),
            ),
        Provider::new("Lua / Perl", Other)
            .bins(["luarocks", "cpan", "cpanm"])
            .rule(cache("luarocks", "LuaRocks cache", [".cache/luarocks"]))
            .rule(cache("cpan", "CPAN build files", [".cpan/build", ".cpan/sources", ".cpanm/work"])),
        Provider::new("Solidity (Foundry, Hardhat)", Other)
            .bins(["forge", "anvil", "svm"])
            .rule(artifact("foundry", "Foundry build", ["out", "cache"]).near([File("foundry.toml")]).hint("forge clean"))
            .rule(
                artifact("hardhat", "Hardhat build", ["artifacts", "cache"])
                    .near([File("hardhat.config.ts"), File("hardhat.config.js")])
                    .hint("hardhat clean"),
            )
            .rule(cache("foundry-cache", "Foundry RPC cache", [".foundry/cache"]).hint("forge cache clean"))
            .rule(cache("svm", "Solidity compilers", ["Library/Application Support/svm"]).caution()),
        Provider::new("direnv / Nix", Other)
            .bins(["direnv", "nix"])
            .rule(artifact("direnv", "direnv environment", [".direnv"]).near([File(".envrc")]).caution())
            .rule(cache("nix", "Nix evaluation cache", [".cache/nix"])),
        Provider::new("DotSlash", Other).bins(["dotslash"]).rule(cache("dotslash", "DotSlash executables", ["Library/Caches/dotslash"])),
    ]
}

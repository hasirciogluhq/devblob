//! Editors and IDEs.

use crate::rules::Category::Editor;
use crate::rules::builder::{Provider, Rule, cache, electron};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("VS Code", Editor)
            .bins(["code", "code-insiders", "codium"])
            .rule(electron("vscode-cache", "VS Code caches", "Code"))
            .rule(electron("vscode-insiders-cache", "VS Code Insiders caches", "Code - Insiders"))
            .rule(electron("vscodium-cache", "VSCodium caches", "VSCodium")),
        Provider::new("Cursor / Windsurf / Kiro / Antigravity", Editor)
            .bins(["cursor", "windsurf", "kiro", "agy"])
            .rule(electron("cursor-cache", "Cursor caches", "Cursor"))
            .rule(electron("windsurf-cache", "Windsurf caches", "Windsurf"))
            .rule(electron("kiro-cache", "Kiro caches", "Kiro"))
            .rule(electron("antigravity-cache", "Antigravity caches", "Antigravity")),
        Provider::new("Zed", Editor)
            .bins(["zed"])
            .rule(cache("zed-cache", "Zed caches", ["Library/Caches/Zed", "Library/Caches/dev.zed.Zed"]))
            .rule(
                cache(
                    "zed-servers",
                    "Zed language servers",
                    ["Library/Application Support/Zed/languages", "Library/Application Support/Zed/node"],
                )
                .caution(),
            ),
        Provider::new("JetBrains", Editor)
            .bins(["idea", "pycharm", "clion", "rustrover", "goland", "webstorm"])
            // Local History, the only copy of uncommitted edits, lives in here too.
            .rule(
                cache("jetbrains", "JetBrains caches", ["Library/Caches/JetBrains"])
                    .each_child()
                    .report_only()
                    .hint("File → Invalidate Caches"),
            )
            .rule(cache("jetbrains-logs", "JetBrains logs", ["Library/Logs/JetBrains"])),
        Provider::new("Android Studio", Editor).bins(["studio"]).rule(
            cache("android-studio", "Android Studio caches", ["Library/Caches/Google"])
                .only(|n| n.starts_with("AndroidStudio"))
                .report_only()
                .hint("File → Invalidate Caches"),
        ),
        Provider::new("Neovim / Sublime Text", Editor)
            .bins(["nvim", "subl"])
            .rule(cache("nvim", "Neovim cache", [".cache/nvim"]))
            .rule(cache("sublime", "Sublime Text cache", ["Library/Caches/com.sublimetext.4", "Library/Caches/com.sublimetext.3"])),
    ]
}

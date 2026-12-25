//! Model weights, ML runtimes and AI coding agents.

use crate::rules::Category::{Agents, Ml};
use crate::rules::builder::{Provider, Rule, cache, electron};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Hugging Face", Ml)
            .bins(["hf", "huggingface-cli"])
            // Never `~/.cache/huggingface` as a whole: the login token lives there.
            .rule(
                cache(
                    "huggingface",
                    "Hugging Face models",
                    [".cache/huggingface/hub", ".cache/huggingface/datasets", ".cache/huggingface/xet"],
                )
                .caution()
                .hint("hf cache prune"),
            ),
        Provider::new("Ollama", Ml)
            .bins(["ollama"])
            .rule(cache("ollama", "Ollama models", [".ollama/models"]).report_only().hint("ollama rm <model>")),
        Provider::new("LM Studio", Ml)
            .bins(["lms"])
            .rule(cache("lmstudio", "LM Studio models", [".lmstudio/models", ".cache/lm-studio/models"]).report_only().hint("lms ls"))
            .rule(
                cache("lmstudio-runtimes", "LM Studio runtimes", [".lmstudio/extensions/backends"])
                    .report_only()
                    .hint("LM Studio → Settings → Runtime"),
            ),
        Provider::new("PyTorch / Keras / Whisper / llama.cpp", Ml)
            .bins(["llama-cli", "whisper"])
            .rule(cache("torch", "PyTorch hub cache", [".cache/torch"]).caution())
            .rule(cache("keras", "Keras models and datasets", [".keras/models", ".keras/datasets"]).caution())
            .rule(cache("whisper", "Whisper models", [".cache/whisper"]).caution())
            .rule(cache("llama-cpp", "llama.cpp models", ["Library/Caches/llama.cpp"]).caution())
            .rule(cache("kagglehub", "Kaggle / ModelScope downloads", [".cache/kagglehub", ".cache/modelscope"]).caution())
            .rule(
                cache("wandb", "Weights & Biases cache", [".cache/wandb", "Library/Caches/wandb"]).hint("wandb artifact cache cleanup 0"),
            ),
        Provider::new("Local model apps (Unsloth, Speech Studio, DiffusionBee)", Ml)
            .bins(["unsloth"])
            .rule(cache("unsloth", "Unsloth Studio", [".unsloth/studio"]).report_only())
            .rule(cache("qwen3-speech", "Speech Studio models", ["Library/Caches/qwen3-speech"]).caution())
            .rule(cache("diffusionbee", "DiffusionBee models", [".diffusionbee/downloaded_assets"]).caution()),
        Provider::new("Claude", Agents)
            .bins(["claude"])
            .rule(cache("claude-logs", "Claude Code logs", ["Library/Caches/claude-cli-nodejs"]))
            .rule(electron("claude-desktop", "Claude desktop caches", "Claude"))
            .rule(cache("claude-vm", "Claude desktop VM", ["Library/Application Support/Claude/vm_bundles"]).report_only())
            .rule(cache("claude-versions", "Claude Code versions", [".local/share/claude/versions"]).report_only())
            .rule(
                cache("claude-history", "Claude Code sessions", [".claude/projects", ".claude/jobs", ".claude/file-history"]).report_only(),
            ),
        Provider::new("Codex", Agents)
            .bins(["codex"])
            .rule(electron("codex-desktop", "Codex desktop caches", "Codex"))
            .rule(cache("codex-history", "Codex sessions", [".codex/sessions"]).report_only()),
        Provider::new("opencode / Kilo / Continue", Agents)
            .bins(["opencode", "kilo", "cn"])
            .rule(cache("opencode", "opencode cache", [".cache/opencode"]))
            .rule(cache("opencode-worktrees", "opencode worktrees", [".local/share/opencode/worktree"]).report_only())
            .rule(cache("kilo", "Kilo cache", [".cache/kilo"]))
            .rule(cache("continue-index", "Continue index", [".continue/index/lancedb"]))
            .rule(cache("cursor-agent", "Cursor agent versions", [".local/share/cursor-agent/versions"]).report_only()),
    ]
}

//! Python: installers, environments and tool caches.

use crate::rules::Category::Python;
use crate::rules::Marker::File;
use crate::rules::active;
use crate::rules::builder::{Provider, Rule, artifact, cache};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Python / pip", Python)
            .bins(["python3", "pip3"])
            .rule(artifact("pycache", "__pycache__", ["__pycache__"]))
            .rule(artifact(
                "py-tool-caches",
                "Python tool cache",
                [".pytest_cache", ".mypy_cache", ".ruff_cache", ".tox", ".nox", ".hypothesis", ".pytype"],
            ))
            .rule(
                artifact("py-venv", "Python virtualenv", [".venv", "venv"])
                    .near([File("pyproject.toml"), File("requirements.txt"), File("setup.py"), File("Pipfile"), File("uv.lock")])
                    .caution(),
            )
            .rule(cache("pip", "pip cache", ["Library/Caches/pip", ".cache/pip"]).hint("pip cache purge"))
            .rule(cache("ruff-mypy", "Python linter caches", ["Library/Caches/ruff", ".cache/ruff", ".cache/mypy"]))
            .rule(cache("pre-commit", "pre-commit environments", [".cache/pre-commit"]).hint("pre-commit clean")),
        Provider::new("uv", Python)
            .bins(["uv"])
            .rule(cache("uv", "uv cache", [".cache/uv", "Library/Caches/uv"]).hint("uv cache clean"))
            .rule(cache("uv-python", "uv Python", [".local/share/uv/python"]).report_only().hint("uv python uninstall <version>"))
            .rule(cache("uv-tools", "uv tools", [".local/share/uv/tools"]).report_only().hint("uv tool uninstall <name>")),
        Provider::new("pyenv", Python)
            .bins(["pyenv"])
            .rule(
                cache("pyenv-versions", "pyenv Python", [".pyenv/versions"])
                    .keep(active::pyenv)
                    .caution()
                    .hint("pyenv uninstall <version>"),
            )
            .rule(cache("pyenv-cache", "pyenv downloads", [".pyenv/cache"])),
        Provider::new("Poetry / PDM / Hatch / Pipenv", Python)
            .bins(["poetry", "pdm", "hatch", "pipenv"])
            .rule(
                cache("poetry", "Poetry cache", ["Library/Caches/pypoetry/cache", "Library/Caches/pypoetry/artifacts"])
                    .hint("poetry cache clear --all ."),
            )
            .rule(cache("poetry-venvs", "Poetry virtualenv", ["Library/Caches/pypoetry/virtualenvs"]).each_child().caution())
            .rule(cache("pdm-hatch", "PDM / Hatch / Pipenv cache", ["Library/Caches/pdm", "Library/Caches/hatch", "Library/Caches/pipenv"]))
            .rule(cache("pipenv-venvs", "Pipenv virtualenv", [".local/share/virtualenvs"]).each_child().caution()),
        Provider::new("Conda / Mamba / Pixi", Python)
            .bins(["conda", "mamba", "pixi"])
            .rule(
                cache("conda-pkgs", "Conda package cache", ["miniconda3/pkgs", "anaconda3/pkgs", "miniforge3/pkgs", ".conda/pkgs"])
                    .hint("conda clean --all"),
            )
            .rule(cache("pixi", "Pixi / rattler cache", ["Library/Caches/rattler", ".cache/rattler"]).hint("pixi clean cache"))
            .rule(artifact("pixi-env", "Pixi environment", [".pixi"]).near([File("pixi.toml"), File("pyproject.toml")]).caution()),
    ]
}

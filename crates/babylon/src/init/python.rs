//! The Python profile.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::Project;
use super::initializer::Initializer;
use super::overlay::{File, Layer};
use super::pipeline::{Step, run};
use crate::files;

/// The Python every project starts on. `uv` would take the first interpreter
/// it finds on the machine; this one it downloads where it is missing.
const PYTHON: &str = "3.14";

/// The type checker, whose exact version is part of what a check says.
const TY: &str = "1.5.0";

/// `uv`'s own initializer. It makes a package, with its code under `src/`,
/// so that tests can import it. It creates no repository, which the step
/// before did, and does not add the project as a member to a package in a
/// folder above, which would change a file outside the project. Its README
/// would be an empty one, in the way of the overlay's.
pub const INITIALIZER: Initializer = Initializer {
    line: "run `uv init` in it, for a package with a source directory",
    manifest: "pyproject.toml",
    command: |project| {
        let mut command = Command::new("uv");
        command
            .args(["init", "--app", "--package", "--vcs", "none"])
            .args(["--no-workspace", "--no-readme", "--python", PYTHON])
            .args(["--name", &project.name]);
        command
    },
};

pub const LAYER: Layer = Layer {
    files: &[
        File {
            path: "justfile",
            text: include_str!("overlays/python/justfile"),
        },
        File {
            path: "lefthook.yml",
            text: include_str!("overlays/python/lefthook.yml"),
        },
        File {
            path: "ruff.toml",
            text: include_str!("overlays/python/ruff.toml"),
        },
        File {
            path: "ty.toml",
            text: include_str!("overlays/python/ty.toml"),
        },
        File {
            path: "pytest.toml",
            text: include_str!("overlays/python/pytest.toml"),
        },
        File {
            path: "tests/test_main.py",
            text: include_str!("overlays/python/tests/test_main.py"),
        },
    ],
    ignored: include_str!("overlays/python/gitignore"),
    fill: |project, text| {
        let script = script(&project.name);
        text.replace("PROJECT_SCRIPT", &script)
            .replace("PROJECT_MODULE", &script.replace('-', "_"))
    },
};

/// What `uv init` calls the program of the project `name`: each run of `-`
/// and `_` is one `-`. The module is that name with `_` in place of `-`.
fn script(name: &str) -> String {
    let words: Vec<&str> = name
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .collect();
    words.join("-")
}

/// Adds the development tools through `uv`, which writes the lockfile too.
/// It installs nothing: that is `just setup`'s work.
pub const DEPENDENCIES: Step = Step {
    name: "dependencies",
    line: |_| format!("run `uv add --dev` in it, for ruff, ty {TY} and pytest"),
    done: |project| Ok(missing_tools(project)?.is_empty() && lockfile(project).is_file()),
    act: |project| {
        let missing = missing_tools(project)?;
        let mut command = Command::new("uv");
        command.current_dir(&project.folder);
        if missing.is_empty() {
            command.arg("lock");
        } else {
            command.args(["add", "--dev", "--no-sync"]).args(missing);
        }
        run(&mut command)
    },
};

fn lockfile(project: &Project) -> PathBuf {
    project.folder.join("uv.lock")
}

/// The development tools the manifest does not name yet, as `uv add` takes
/// them. One it names stays as it is, whatever the version.
fn missing_tools(project: &Project) -> Result<Vec<String>, String> {
    let named = development_tools(&project.folder.join("pyproject.toml"))?;
    let mut missing = Vec::new();
    for (tool, version) in [("ruff", None), ("ty", Some(TY)), ("pytest", None)] {
        if !named.iter().any(|name| name == tool) {
            missing.push(version.map_or(tool.to_string(), |exact| format!("{tool}=={exact}")));
        }
    }
    Ok(missing)
}

/// The packages in the manifest's `dev` group, by name. None where there is
/// no manifest, as in a dry run.
fn development_tools(manifest: &Path) -> Result<Vec<String>, String> {
    let Some(text) = files::read(manifest)? else {
        return Ok(Vec::new());
    };
    let table: toml::Table = std::str::from_utf8(&text)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            text.parse()
                .map_err(|error: toml::de::Error| error.to_string())
        })
        .map_err(|error| format!("cannot read {}: {error}", manifest.display()))?;
    let group = table
        .get("dependency-groups")
        .and_then(|groups| groups.get("dev"))
        .and_then(toml::Value::as_array);
    Ok(group
        .into_iter()
        .flatten()
        // A requirement such as `ruff>=0.17`. Another group, included by a
        // table, is not looked into.
        .filter_map(toml::Value::as_str)
        .map(|requirement| {
            requirement
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .collect())
}

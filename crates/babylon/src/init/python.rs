//! The Python profile.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use super::initializer::Initializer;
use super::overlay::{File, Layer};
use super::pipeline::{Problem, Step, read, run};
use super::{Framework, Project, fastapi, name};
use crate::files;

pub const MANIFEST: &str = "pyproject.toml";

pub const LOCKFILE: &str = "uv.lock";

const TOOLS: [&str; 3] = ["ruff", "ty", "pytest"];

/// What a run asks for once and its later steps use again.
#[derive(Default)]
pub struct Latest {
    /// The version of the newest `uv`.
    uv: OnceCell<String>,
    /// The Python the project starts on, as `.python-version` names it, once
    /// it is installed and has nothing against the project's name.
    python: OnceCell<String>,
}

/// The newest `uv`, which the installed one fetches into its cache and runs.
/// The installed one knows only the Pythons of its own release day, and it
/// stays as it is.
fn uv(project: &Project) -> Result<Command, String> {
    let version = match project.python.uv.get() {
        Some(version) => version,
        None => {
            // `uv 0.14.0 (5fa93ac02 2026-12-17 ...)`
            let said = read(uv_at("latest").arg("--version"), "")?;
            let version = said
                .split_whitespace()
                .nth(1)
                .ok_or_else(|| format!("uv gives no version: {said}"))?;
            project.python.uv.get_or_init(|| version.to_string())
        }
    };
    Ok(uv_at(version))
}

/// `uvx uv@<version>`, spelled so that `uv` is the one program needed.
fn uv_at(version: &str) -> Command {
    let mut command = Command::new("uv");
    command.args(["tool", "run", &format!("uv@{version}")]);
    command
}

/// Installs the Python the project starts on, and refuses a name with which
/// the project could not work: one that Python cannot import, or finds in
/// its standard library first, and one that `uv` would take for a package
/// the development tools need. A project that has its manifest passed.
pub const NAME: Step = Step {
    name: "name",
    line: |project| {
        format!(
            "check that `{}` is no name of the latest stable Python, which `uv` installs where \
             it is missing, or of the development tools",
            project.name
        )
    },
    done: |project| {
        Ok(project.folder.join(MANIFEST).is_file() || project.python.python.get().is_some())
    },
    act: |project| {
        let root = project.root()?;
        let (release, python) = match recorded_python(project)? {
            Some(version) => (version.clone(), version),
            None => {
                let release = newest_stable(&read(
                    uv_in(project, root)?
                        .args(["python", "list", "--only-downloads"])
                        .args(["--output-format", "json"]),
                    "",
                )?)?;
                let minor = minor(&release);
                (release, minor)
            }
        };
        // Without a `python3.x` beside the owner's programs.
        run(uv_in(project, root)?.args(["python", "install", "--no-bin", &release]))?;
        if let Some(reason) = taken(project, root, &python)? {
            return Err(Problem::Refused(name::refusal(&project.name, &reason)));
        }
        project.python.python.get_or_init(|| python);
        Ok(())
    },
};

/// The newest `uv`, run in `folder`, from which it reads its settings.
pub fn uv_in(project: &Project, folder: &Path) -> Result<Command, String> {
    let mut uv = uv(project)?;
    uv.current_dir(folder);
    Ok(uv)
}

/// What uses the project's name already, as a reason to refuse it: a package
/// `uv` finds for the framework and the development tools on any system, or a
/// module that `python` finds with those packages installed.
fn taken(project: &Project, root: &Path, python: &str) -> Result<Option<String>, String> {
    let on_it = ["--managed-python", "--python", python];
    let script = script(&project.name);
    if let Some(reason) = in_the_way(&script) {
        return Ok(Some(reason.to_string()));
    }
    let mut wanted = TOOLS.to_vec();
    let mut needing = "the development tools need";
    if project.framework == Some(Framework::FastApi) {
        wanted.push(fastapi::PACKAGE);
        needing = "FastAPI or the development tools need";
    }
    // One package a line: `colorama==0.4.6 ; sys_platform == 'win32'`.
    let packages = read(
        uv_in(project, root)?
            .args(["pip", "compile", "--universal"])
            .args(["--no-header", "--no-annotate"])
            .args(on_it)
            .arg("-"),
        &wanted.join("\n"),
    )?;
    let needed = packages
        .lines()
        .any(|line| line.split("==").next() == Some(&script));
    if needed {
        return Ok(Some(format!("{needing} the package of that name")));
    }
    // In an environment of its own, in `uv`'s cache: without `--isolated` it
    // is one on top of the active environment, or of a `.venv` in `root`.
    let reason = read(
        uv_in(project, root)?
            .args(["run", "--no-project", "--isolated"])
            .args(on_it)
            .args(wanted.iter().flat_map(|package| ["--with", package]))
            .args(["python", "-I", "-", &module(&script)]),
        TAKEN,
    )?;
    let reason = reason.trim();
    Ok((!reason.is_empty()).then(|| reason.to_string()))
}

/// What a project whose program is `script` would collide with that neither
/// `uv`'s resolution nor Python tells of.
fn in_the_way(script: &str) -> Option<&'static str> {
    let is_python = script
        .strip_prefix("python")
        .is_some_and(|rest| rest == "w" || rest.chars().all(|c| c.is_ascii_digit()));
    match script {
        _ if is_python => Some("uv keeps that name for Python's own program"),
        "tests" => Some("the project's tests are in a folder of that name"),
        _ => None,
    }
}

/// Asks Python what it uses the module name given for. Prints nothing for
/// one that is free. The standard library's names are those of any system.
const TAKEN: &str = "\
import importlib.metadata, importlib.util, keyword, sys
name = sys.argv[1]
if keyword.iskeyword(name):
    print('it is a keyword of Python')
elif name in sys.stdlib_module_names:
    print('Python has a module of that name in its standard library')
elif importlib.util.find_spec(name):
    packages = importlib.metadata.packages_distributions().get(name, [name])
    print(f'the package {packages[0]} brings a module of that name')
";

/// The version in the project's `.python-version`, which an interrupted run
/// may have left, or the owner put there.
fn recorded_python(project: &Project) -> Result<Option<String>, String> {
    let text = files::read(&project.folder.join(".python-version"))?.unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'));
    Ok(first.map(str::to_string))
}

/// One entry of what `uv python list` prints as JSON.
#[derive(Deserialize)]
struct Download {
    version: String,
    implementation: String,
    /// Such as `freethreaded`, for a special build.
    variant: String,
}

/// The newest stable version of the ordinary Python in `list`, which has
/// prereleases and other implementations too.
fn newest_stable(list: &str) -> Result<String, String> {
    let downloads: Vec<Download> = serde_json::from_str(list)
        .map_err(|error| format!("cannot read what `uv python list` printed: {error}"))?;
    downloads
        .into_iter()
        .filter(|python| python.implementation == "cpython" && python.variant == "default")
        // A prerelease, such as 3.16.0a3, has a part that is no number.
        .filter_map(|python| {
            let parts: Result<Vec<u32>, _> = python.version.split('.').map(str::parse).collect();
            Some((parts.ok()?, python.version))
        })
        .max()
        .map(|(_, version)| version)
        .ok_or_else(|| "`uv python list` names no stable Python".to_string())
}

/// The minor version of `release`, `3.15` of `3.15.3`. A project records no
/// more than that, so it takes the security releases of its Python.
fn minor(release: &str) -> String {
    release.split('.').take(2).collect::<Vec<_>>().join(".")
}

/// `uv`'s own initializer. It makes a package, with its code under `src/`,
/// so that tests can import it. It creates no repository, which the step
/// before did, and does not add the project as a member to a package in a
/// folder above, which would change a file outside the project. Its README
/// would be an empty one, in the way of the overlay's. Left to itself it
/// would take the first Python it finds on the machine.
pub const INITIALIZER: Initializer = Initializer {
    line: "run `uv init` in it, for a package with a source directory on that Python",
    manifest: MANIFEST,
    commands: |project| Ok(vec![uv_init(project)?]),
};

/// `uv init` for a package, as every Python project starts.
pub fn uv_init(project: &Project) -> Result<Command, String> {
    let python = project.python.python.get();
    let python = python.ok_or("no Python was chosen for the project")?;
    let mut command = uv(project)?;
    command
        .args(["init", "--app", "--package", "--vcs", "none"])
        .args(["--no-workspace", "--no-readme", "--python", python])
        .args(["--name", &project.name]);
    Ok(command)
}

pub const LAYER: Layer = Layer {
    files: &[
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
    ],
    ignored: include_str!("overlays/python/gitignore"),
    settings: include_str!("overlays/python/settings.just"),
    recipes: include_str!("overlays/python/recipes.just"),
    install: include_str!("overlays/python/install.sh"),
    fill: |project, text| {
        let script = script(&project.name);
        Ok(text
            .replace("PROJECT_TOOLS", "uv")
            .replace("PROJECT_FORMATTED", "*.{py,pyi,ipynb}")
            .replace("PROJECT_CODE", "*.{py,pyi,ipynb}")
            .replace("PROJECT_SCRIPT", &script)
            .replace("PROJECT_MODULE", &module(&script)))
    },
};

/// The test of the program that `uv init` writes, and how it is run.
pub const PLAIN: Layer = Layer {
    files: &[File {
        path: "tests/test_main.py",
        text: include_str!("overlays/python/tests/test_main.py"),
    }],
    fill: |project, text| {
        let run = format!("uv run {}", script(&project.name));
        Ok(text.replace("PROJECT_DEV", &run))
    },
    ..Layer::EMPTY
};

/// What `uv init` calls the program of the project `name`: each run of `-`
/// and `_` is one `-`. The package has the same name.
pub fn script(name: &str) -> String {
    let words: Vec<&str> = name
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .collect();
    words.join("-")
}

/// The module of the program `script`.
pub fn module(script: &str) -> String {
    script.replace('-', "_")
}

/// Adds the development tools through `uv`, which writes the lockfile too.
/// It installs nothing: that is `just setup`'s work.
pub const DEPENDENCIES: Step = Step {
    name: "dependencies",
    line: |_| "run `uv add --dev` in it, for the latest ruff, ty and pytest".to_string(),
    done: |project| Ok(missing_tools(project)?.is_empty() && lockfile(project).is_file()),
    act: |project| {
        let missing = missing_tools(project)?;
        let mut command = uv_in(project, &project.folder)?;
        if missing.is_empty() {
            command.arg("lock");
        } else {
            command.args(["add", "--dev", "--no-sync"]).args(missing);
        }
        run(&mut command)?;
        Ok(())
    },
};

fn lockfile(project: &Project) -> PathBuf {
    project.folder.join(LOCKFILE)
}

/// The development tools the manifest does not name yet. One it names stays
/// as it is, whatever the version.
fn missing_tools(project: &Project) -> Result<Vec<&'static str>, String> {
    let named = requirements(project, &["dependency-groups", "dev"])?;
    let missing = |tool: &&str| !named.iter().any(|name| name == tool);
    Ok(TOOLS.into_iter().filter(missing).collect())
}

/// The packages, by name, in the list at `keys` in the manifest. None where
/// there is no manifest, as in a dry run.
pub fn requirements(project: &Project, keys: &[&str]) -> Result<Vec<String>, String> {
    let manifest = project.folder.join(MANIFEST);
    let Some(text) = files::read(&manifest)? else {
        return Ok(Vec::new());
    };
    let table: toml::Table = std::str::from_utf8(&text)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            text.parse()
                .map_err(|error: toml::de::Error| error.to_string())
        })
        .map_err(|error| format!("cannot read {}: {error}", manifest.display()))?;
    let table = toml::Value::Table(table);
    let list = keys
        .iter()
        .try_fold(&table, |value, key| value.get(key))
        .and_then(toml::Value::as_array);
    Ok(list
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

//! The redirect from scaffolding by hand to `babylon init` (ADR 0015): the
//! command a refusal names, and what it says.

use std::path::{Path, PathBuf};

use crate::init::{Profile, Stack, flags, name};
use crate::projects::Greenfield;

/// The profile of a project with this manifest at its root.
fn profile_of(manifest: &str) -> Profile {
    match manifest {
        "Cargo.toml" => Profile::Rust,
        "package.json" => Profile::TypeScript,
        _ => Profile::Python,
    }
}

/// The name that `folder` gives the project started in it, if it is one that
/// `babylon init` takes.
fn name(folder: &Greenfield) -> Option<&str> {
    let name = folder.name()?;
    name::check(name).is_ok().then_some(name)
}

/// The command that starts a project in `folder`, with `<name>` where that
/// gives no name.
fn init(folder: &Greenfield, stack: Stack) -> String {
    let name = name(folder).unwrap_or("<name>");
    format!("`~/.local/bin/babylon init {name} {}`", flags(stack))
}

/// Why a command that starts a project in `folder` is refused, where
/// `written` is that command.
pub fn clause(folder: &Greenfield, stack: Stack, written: &str) -> String {
    format!(
        "run {}, not `{written}` (a new project directly under the projects root starts with it)",
        init(folder, stack)
    )
}

/// `add`, a command in backticks that adds to a `pyproject.toml`, after the
/// one that makes it: the one that starts the project in `folder`, or, where
/// `babylon init` starts none there, `uv init`, which does.
pub fn then_add(folder: Option<&Greenfield>, add: &str) -> String {
    let Some(folder) = folder else {
        return format!("`uv init --bare` and then {add}");
    };
    let there = match name(folder) {
        Some(_) => "",
        None => ", in its folder,",
    };
    format!(
        "{} and then{there} {add}",
        init(folder, (Profile::Python, None))
    )
}

/// Why a write is refused that creates `manifest` in the greenfield directory
/// `folder`.
pub fn write_refusal(folder: &Greenfield, manifest: &str) -> String {
    format!(
        "Babylon refused this change and nothing was written: run {}, not a `{manifest}` written \
         by hand (a new project directly under the projects root starts with it).",
        init(folder, (profile_of(manifest), None))
    )
}

/// Where a project is started that is in `folders`: the first, or, of several,
/// any of them. `None` when one of them is not greenfield: then perhaps it is
/// started outside every greenfield directory.
pub fn started(
    mut folders: impl Iterator<Item = Option<PathBuf>>,
    mut greenfield: impl FnMut(&Path) -> Option<Greenfield>,
) -> Option<Greenfield> {
    let mut found = greenfield(&folders.next()??)?;
    for folder in folders {
        if greenfield(&folder?)? != found {
            found.folder = None;
        }
    }
    Some(found)
}

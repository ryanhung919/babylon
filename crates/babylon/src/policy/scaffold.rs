//! The redirect from scaffolding by hand to `babylon init` (ADR 0015): the
//! command a refusal names, and what it says.

use std::path::{Path, PathBuf};

use crate::projects::Greenfield;

/// The longest name `babylon init` takes.
const LONGEST: usize = 64;

/// What `babylon init` is told to provision.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Profile {
    Python,
    TypeScript,
    NextJs,
    Rust,
}

impl Profile {
    /// The profile of a project with this manifest at its root.
    fn of_manifest(name: &str) -> Profile {
        match name {
            "Cargo.toml" => Profile::Rust,
            "package.json" => Profile::TypeScript,
            _ => Profile::Python,
        }
    }

    fn flags(self) -> &'static str {
        match self {
            Profile::Python => "--python",
            Profile::TypeScript => "--typescript",
            Profile::NextJs => "--typescript --nextjs",
            Profile::Rust => "--rust",
        }
    }
}

/// The name that `folder` gives the project started in it, if it is one that
/// `babylon init` takes: lowercase ASCII letters, digits, `-` and `_`, from a
/// letter to a letter or digit.
fn name(folder: &Greenfield) -> Option<&str> {
    let name = folder.name.as_deref()?;
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_');
    let is_taken = name.len() <= LONGEST
        && name.chars().all(is_plain)
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && !name.ends_with(['-', '_']);
    is_taken.then_some(name)
}

/// The command that starts a project in `folder`, with `<name>` where that
/// gives no name.
fn init(folder: &Greenfield, profile: Profile) -> String {
    let name = name(folder).unwrap_or("<name>");
    format!("`~/.local/bin/babylon init {name} {}`", profile.flags())
}

/// Why a command that starts a project in `folder` is refused, where
/// `written` is that command.
pub fn clause(folder: &Greenfield, profile: Profile, written: &str) -> String {
    format!(
        "run {}, not `{written}` (a new project directly under the projects root starts with it)",
        init(folder, profile)
    )
}

/// `add`, a command in backticks that adds to a `pyproject.toml`, after the
/// one that makes it: the one that starts the project in `folder`, or, where
/// none is to be started, `uv init`, which runs there.
pub fn then_add(folder: Option<&Greenfield>, add: &str) -> String {
    let Some(folder) = folder else {
        return format!("`uv init --bare` and then {add}");
    };
    let there = match name(folder) {
        Some(_) => "",
        None => ", in its folder,",
    };
    format!("{} and then{there} {add}", init(folder, Profile::Python))
}

/// Why a write is refused that creates `manifest` in the greenfield directory
/// `folder`.
pub fn write_refusal(folder: &Greenfield, manifest: &str) -> String {
    format!(
        "Babylon refused this change and nothing was written: run {}, not a `{manifest}` written \
         by hand (a new project directly under the projects root starts with it).",
        init(folder, Profile::of_manifest(manifest))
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
            found.name = None;
        }
    }
    Some(found)
}

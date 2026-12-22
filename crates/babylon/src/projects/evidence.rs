//! Which package manager a repository's own files declare, one ecosystem at
//! a time (ADR 0012).
//!
//! This module knows the evidence: which files speak for which manager, and
//! which win within one folder. [`Resolver::declared`](super::Resolver::declared)
//! knows which folders to ask, and adds the registry's override and
//! Babylon's defaults.
//!
//! A wrong answer would refuse legitimate work, so evidence that conflicts,
//! names a manager Babylon does not know or cannot be read declares none,
//! and no folder further up is asked instead.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::read_regular_file_within;

/// One set of package managers of which a folder declares at most one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ecosystem {
    JavaScript,
    Python,
    TaskRunner,
}

impl Ecosystem {
    pub const ALL: [Ecosystem; 3] = [
        Ecosystem::JavaScript,
        Ecosystem::Python,
        Ecosystem::TaskRunner,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Ecosystem::JavaScript => "javascript",
            Ecosystem::Python => "python",
            Ecosystem::TaskRunner => "task runner",
        }
    }

    /// Babylon's own default, for a greenfield directory.
    pub(super) fn default_manager(self) -> PackageManager {
        match self {
            Ecosystem::JavaScript => PackageManager::Pnpm,
            Ecosystem::Python => PackageManager::Uv,
            Ecosystem::TaskRunner => PackageManager::Just,
        }
    }

    /// The manifest that a project needs for the default to stand in there.
    /// `None`: it never does. A task runner is optional, so its absence there
    /// is no silence to fill.
    pub(super) fn manifest(self) -> Option<&'static str> {
        match self {
            Ecosystem::JavaScript => Some("package.json"),
            Ecosystem::Python => Some("pyproject.toml"),
            Ecosystem::TaskRunner => None,
        }
    }
}

/// A package manager a repository can declare. `make` is not one: a
/// `Makefile` only keeps `just` from being declared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PackageManager {
    Npm,
    Pnpm,
    Yarn,
    Pip,
    Poetry,
    Uv,
    Just,
}

impl PackageManager {
    pub(super) const ALL: [PackageManager; 7] = [
        PackageManager::Npm,
        PackageManager::Pnpm,
        PackageManager::Yarn,
        PackageManager::Pip,
        PackageManager::Poetry,
        PackageManager::Uv,
        PackageManager::Just,
    ];

    /// The manager with exactly this name, as on the command line.
    pub(super) fn named(name: &str) -> Option<PackageManager> {
        PackageManager::ALL
            .into_iter()
            .find(|manager| manager.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            PackageManager::Npm => "npm",
            PackageManager::Pnpm => "pnpm",
            PackageManager::Yarn => "yarn",
            PackageManager::Pip => "pip",
            PackageManager::Poetry => "poetry",
            PackageManager::Uv => "uv",
            PackageManager::Just => "just",
        }
    }

    pub fn ecosystem(self) -> Ecosystem {
        match self {
            PackageManager::Npm | PackageManager::Pnpm | PackageManager::Yarn => {
                Ecosystem::JavaScript
            }
            PackageManager::Pip | PackageManager::Poetry | PackageManager::Uv => Ecosystem::Python,
            PackageManager::Just => Ecosystem::TaskRunner,
        }
    }
}

/// A declared package manager, and what declares it.
#[derive(Debug, PartialEq)]
pub struct Declared {
    pub manager: PackageManager,
    pub evidence: Evidence,
}

/// What declares a package manager. Its text (`Display`) is what a person
/// or an agent is shown.
#[derive(Debug, PartialEq)]
pub enum Evidence {
    /// The project's entry in the registry.
    Registry,
    /// The `packageManager` field of this `package.json`.
    PackageJson(PathBuf),
    /// This lockfile, requirements file or justfile, by being there.
    File(PathBuf),
    /// Nothing: Babylon's default in this greenfield directory.
    GreenfieldDefault {
        folder: PathBuf,
        /// Whether the ecosystem's manifest is there all the same, in a
        /// folder below the top.
        has_manifest: bool,
    },
    /// Nothing: Babylon's default in the project with this ID.
    ProjectDefault(String),
    /// Nothing: Babylon's default in this unversioned folder.
    UnversionedDefault(PathBuf),
}

impl Evidence {
    pub fn is_default(&self) -> bool {
        !matches!(
            self,
            Evidence::Registry | Evidence::PackageJson(_) | Evidence::File(_)
        )
    }
}

impl fmt::Display for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Evidence::Registry => write!(f, "Babylon's registry"),
            Evidence::PackageJson(path) => write!(f, "packageManager in {}", path.display()),
            Evidence::File(path) => write!(f, "{}", path.display()),
            Evidence::GreenfieldDefault { folder, .. } => write!(
                f,
                "Babylon's default in the greenfield directory {}",
                folder.display()
            ),
            Evidence::ProjectDefault(id) => write!(f, "Babylon's default in project `{id}`"),
            Evidence::UnversionedDefault(folder) => {
                write!(f, "Babylon's default in the folder {}", folder.display())
            }
        }
    }
}

/// What the evidence in one folder says about one ecosystem.
pub(super) enum Found {
    Declared(Declared),
    /// There is evidence, but no one manager Babylon knows is declared.
    Undeclared,
}

impl Found {
    fn file(manager: PackageManager, path: PathBuf) -> Found {
        Found::Declared(Declared {
            manager,
            evidence: Evidence::File(path),
        })
    }
}

/// A lockfile's name and its manager; `None` for one Babylon does not know.
type Lockfile = (&'static str, Option<PackageManager>);

/// npm's shrinkwrap file comes first, as npm itself prefers it.
const JAVASCRIPT_LOCKFILES: [Lockfile; 6] = [
    ("pnpm-lock.yaml", Some(PackageManager::Pnpm)),
    ("npm-shrinkwrap.json", Some(PackageManager::Npm)),
    ("package-lock.json", Some(PackageManager::Npm)),
    ("yarn.lock", Some(PackageManager::Yarn)),
    ("bun.lock", None),
    ("bun.lockb", None),
];

const PYTHON_LOCKFILES: [Lockfile; 4] = [
    ("uv.lock", Some(PackageManager::Uv)),
    ("poetry.lock", Some(PackageManager::Poetry)),
    ("Pipfile.lock", None),
    ("pdm.lock", None),
];

/// The evidence directly in `folder` for `ecosystem`, or `None` when it
/// holds none. Looks at that ecosystem's files only. `folder` may be a file
/// or missing: neither holds anything.
pub(super) fn in_folder(folder: &Path, ecosystem: Ecosystem) -> Option<Found> {
    match ecosystem {
        Ecosystem::JavaScript => {
            package_json(folder).or_else(|| lockfile(folder, &JAVASCRIPT_LOCKFILES))
        }
        Ecosystem::Python => lockfile(folder, &PYTHON_LOCKFILES).or_else(|| {
            first_file(folder, &["requirements.txt"])
                .map(|path| Found::file(PackageManager::Pip, path))
        }),
        Ecosystem::TaskRunner => {
            // The names `make` looks for, then the usual ones of `just`,
            // which accepts any case.
            if first_file(folder, &["Makefile", "makefile", "GNUmakefile"]).is_some() {
                return Some(Found::Undeclared);
            }
            first_file(folder, &["justfile", "Justfile", ".justfile"])
                .map(|path| Found::file(PackageManager::Just, path))
        }
    }
}

/// Whether `folder` holds a sign of other tooling for `ecosystem`: a file
/// or folder that names no manager, so it is no evidence, but shows that
/// Babylon's default is not what the repository uses. Only Python has any.
pub(super) fn other_tooling(folder: &Path, ecosystem: Ecosystem) -> bool {
    if ecosystem != Ecosystem::Python {
        return false;
    }
    match fs::read_dir(folder) {
        Ok(entries) => entries
            .flatten()
            .any(|entry| entry.file_name().to_str().is_some_and(is_python_sign)),
        // What cannot be listed could hold one.
        Err(error) => !is_absent(&error),
    }
}

fn is_python_sign(name: &str) -> bool {
    matches!(
        name,
        "Pipfile"
            | "setup.py"
            | "setup.cfg"
            | "environment.yml"
            | "environment.yaml"
            | "requirements"
    ) || (name.contains("requirements") && (name.ends_with(".txt") || name.ends_with(".in")))
}

/// Whether a lookup in a folder failed because there is nothing there.
/// `NotADirectory`: the folder is itself a file.
fn is_absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// The first of `names` that is a file in `folder`. A folder of that name
/// is not one; a symlink counts as what it leads to.
fn first_file(folder: &Path, names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .map(|name| folder.join(name))
        .find(|path| path.is_file())
}

/// The one manager whose lockfiles are in `folder`.
fn lockfile(folder: &Path, lockfiles: &[Lockfile]) -> Option<Found> {
    let mut found: Option<(PathBuf, Option<PackageManager>)> = None;
    for (name, manager) in lockfiles {
        let Some(path) = first_file(folder, &[name]) else {
            continue;
        };
        match &found {
            Some((_, first)) if first != manager => return Some(Found::Undeclared),
            Some(_) => {}
            None => found = Some((path, *manager)),
        }
    }
    let (path, manager) = found?;
    Some(manager.map_or(Found::Undeclared, |manager| Found::file(manager, path)))
}

/// The largest `package.json` read. Real ones are a few kilobytes.
const LIMIT: u64 = 1024 * 1024;

/// The only field of a `package.json` read here. The rest is skipped, not
/// kept.
#[derive(Deserialize)]
struct PackageJson {
    #[serde(rename = "packageManager")]
    package_manager: Option<serde_json::Value>,
}

/// What `folder`'s `package.json` declares: `None` when there is no such
/// file or it has no `packageManager`. One that cannot be read could
/// declare anything, so it leaves the ecosystem undeclared.
fn package_json(folder: &Path) -> Option<Found> {
    let path = folder.join("package.json");
    let text = match read_regular_file_within(&path, LIMIT) {
        Ok(text) => text,
        Err(error) => return (!is_absent(&error)).then_some(Found::Undeclared),
    };
    let package = match serde_json::from_str::<PackageJson>(&text) {
        // Serde also reads a struct from an array, taking its items as the
        // fields in order.
        Ok(package) if text.trim_start().starts_with('{') => package,
        _ => return Some(Found::Undeclared),
    };
    let declared = package.package_manager?;
    // `pnpm@9.1.0+sha512...`: the name, then the version.
    let manager = declared
        .as_str()
        .and_then(|declared| declared.split('@').next())
        .and_then(PackageManager::named)
        .filter(|manager| manager.ecosystem() == Ecosystem::JavaScript);
    Some(manager.map_or(Found::Undeclared, |manager| {
        Found::Declared(Declared {
            manager,
            evidence: Evidence::PackageJson(path),
        })
    }))
}

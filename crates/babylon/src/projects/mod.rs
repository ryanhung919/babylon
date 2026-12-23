//! Which projects exist (ADR 0018).
//!
//! A project is any git repository directly under the projects root, unless
//! the registry ignores its folder, plus any repository the registry lists.
//! Its ID is its folder name unless the registry gives another. How that is
//! worked out (registry parsing, discovery by location, the ignore list,
//! manifest descriptions, git common directories, the last-known-good
//! snapshot) stays inside this module; callers see only [`Projects`], for
//! what the projects are, and [`Resolver`], for which project and worktree a
//! path belongs to and which package managers it declares, each with the
//! [`Source`] of the registry it used.

mod edit;
mod evidence;
mod manifest;
mod registry;
mod resolve;
mod snapshot;

pub use resolve::{
    Greenfield, Resolution, Resolver, WorktreeKind, main_checkout_of, repository_below,
};
pub use snapshot::{FirstSnapshot, Source, Use as SnapshotUse, path as snapshot_path};

pub use edit::{add, remove};
pub use evidence::{Declared, Ecosystem, Evidence, PackageManager};
pub use manifest::{NAMES as MANIFESTS, at_root as manifest_at_root};
pub use registry::PATH as REGISTRY_PATH;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use registry::Registry;

/// The two folders every registry operation starts from: the canonical
/// Babylon checkout, whose `config/` holds the registry, and the home
/// directory, which a leading `~` in the registry means and under which
/// Babylon keeps its state, such as the registry snapshot.
#[derive(Clone, Copy)]
pub struct Roots<'a> {
    pub checkout: &'a Path,
    pub home: &'a Path,
}

impl Roots<'_> {
    /// Where the registry is, as the checkout names it.
    fn registry(&self) -> PathBuf {
        self.checkout.join(registry::PATH)
    }
}

/// One project.
#[derive(Debug)]
pub struct Project {
    pub id: String,
    pub path: PathBuf,
    /// From the registry when given, otherwise from the repository's own
    /// manifest, otherwise absent.
    pub description: Option<String>,
}

/// Every project, sorted by ID, with any warnings found on the way.
pub struct Projects {
    pub projects: Vec<Project>,
    /// Problems that did not stop the listing, such as a listed path that
    /// does not exist. One line each.
    pub warnings: Vec<String>,
    /// The live registry, or the snapshot standing in for it.
    pub source: Source,
}

/// Whether finding the projects also reads each repository's manifest for
/// a description.
#[derive(Clone, Copy, PartialEq)]
enum Manifests {
    /// `ls` shows descriptions, so it reads them.
    Read,
    /// `add` and `rm` need only IDs and paths. They hold the registry's
    /// lock while they look, and must not open a file in someone else's
    /// repository to do it.
    Skip,
}

impl Projects {
    /// Reads the registry from the Babylon checkout and finds every project.
    ///
    /// `snapshot` says whether a compatible snapshot may stand in for a live
    /// registry that cannot be used (ADR 0009). Fails only when neither can
    /// be used; the error is one line naming the problem.
    pub fn load(roots: Roots, snapshot: SnapshotUse) -> Result<Projects, String> {
        let (registry, source) = snapshot::load(roots, snapshot)?;
        let mut projects = Projects::find(&registry, Manifests::Read);
        projects.source = source;
        Ok(projects)
    }

    /// Finds every project a validated `registry` gives: the ones it lists
    /// and the ones found by location under its projects root. With
    /// [`Manifests::Skip`] a description is only ever the registry's own.
    fn find(registry: &Registry, manifests: Manifests) -> Projects {
        let describe = |repo: &Path| match manifests {
            Manifests::Read => manifest::description(repo),
            Manifests::Skip => None,
        };
        let mut warnings = Vec::new();

        // Listed projects first. Each is keyed by its resolved location so
        // that a listed path inside the projects root replaces the project
        // found there by location: that is how an override works.
        let mut by_id: BTreeMap<String, Project> = BTreeMap::new();
        let mut listed_locations = HashMap::new();
        for entry in &registry.entries {
            let Some(place) = location(&entry.path) else {
                warnings.push(format!(
                    "listed project `{}` is skipped: {} does not exist",
                    entry.id,
                    entry.path.display()
                ));
                continue;
            };
            if !is_git_repository(&entry.path) {
                warnings.push(format!(
                    "listed project `{}` is skipped: {} is not a git repository",
                    entry.id,
                    entry.path.display()
                ));
                continue;
            }
            listed_locations.insert(place, entry.id.clone());
            let description = entry.description.clone().or_else(|| describe(&entry.path));
            by_id.insert(
                entry.id.clone(),
                Project {
                    id: entry.id.clone(),
                    path: entry.path.clone(),
                    description,
                },
            );
        }

        // Then every git repository directly under the projects root.
        let root = &registry.projects_root;
        let children = match fs::read_dir(root) {
            Ok(children) => children,
            Err(error) => {
                warnings.push(format!(
                    "the projects root {} cannot be read: {error}",
                    root.display()
                ));
                return Projects::sorted(by_id, warnings);
            }
        };
        for child in children.flatten() {
            let name = child.file_name().to_string_lossy().into_owned();
            let path = root.join(&name);
            if registry.ignore.contains(&name) || !is_main_checkout(&path) {
                continue;
            }
            if location(&path).is_some_and(|place| listed_locations.contains_key(&place)) {
                continue;
            }
            if let Some(listed) = by_id.get(&name) {
                warnings.push(format!(
                    "{} is not listed under ID `{name}`: the listed project at {} already has it",
                    path.display(),
                    listed.path.display()
                ));
                continue;
            }
            let description = describe(&path);
            by_id.insert(
                name.clone(),
                Project {
                    id: name,
                    path,
                    description,
                },
            );
        }

        Projects::sorted(by_id, warnings)
    }

    fn sorted(by_id: BTreeMap<String, Project>, warnings: Vec<String>) -> Projects {
        // A BTreeMap keeps its keys in order, so its values come out sorted
        // by ID.
        Projects {
            projects: by_id.into_values().collect(),
            warnings,
            source: Source::Live,
        }
    }
}

/// Whether `path` is a git repository: it has a `.git` folder, or a `.git`
/// file as a linked worktree does. This is the rule for a listed project.
fn is_git_repository(path: &Path) -> bool {
    path.join(".git").exists()
}

/// Whether `path` is the main checkout of a git repository: it has a `.git`
/// folder. A linked worktree has a `.git` file instead and belongs to the
/// project of the repository it was made from, not a project of its own.
fn is_main_checkout(path: &Path) -> bool {
    path.join(".git").is_dir()
}

/// Where `path` really is: the device and file number the operating system
/// gives the folder, after following symlinks. Two spellings of one folder
/// (through a symlink, or in a different case on a volume that ignores
/// case) have the same location. `None` when nothing is there.
fn location(path: &Path) -> Option<(u64, u64)> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.dev(), metadata.ino()))
}

/// Reads a whole text file, refusing anything that is not a regular file.
/// Opening a named pipe waits until something writes to it, and a device
/// such as `/dev/zero` never ends; reading either would hang the command.
fn read_regular_file(path: &Path) -> io::Result<String> {
    read_regular_file_within(path, u64::MAX)
}

/// As [`read_regular_file`], also refusing a file larger than `limit` bytes.
fn read_regular_file_within(path: &Path, limit: u64) -> io::Result<String> {
    // `fs::metadata` follows symlinks, so this checks what the path leads
    // to, not the link itself.
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::other("it is not a regular file"));
    }
    if metadata.len() > limit {
        return Err(io::Error::other(format!("it is larger than {limit} bytes")));
    }
    fs::read_to_string(path)
}

/// Reduces a description to one line: its first non-blank line, with each
/// run of spaces, tabs or other whitespace made a single space. `None` when
/// nothing is left.
fn one_line(text: &str) -> Option<String> {
    let line = text.lines().find(|line| !line.trim().is_empty())?;
    Some(line.split_whitespace().collect::<Vec<_>>().join(" "))
}

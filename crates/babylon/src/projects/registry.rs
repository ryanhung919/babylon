//! Reading and validating the registry, `config/projects.toml` (ADR 0018).
//!
//! The registry lists only what location cannot tell: the projects root,
//! projects outside it, overrides for projects inside it, and folders to
//! ignore. A registry that breaks any rule here is rejected whole, with a
//! message naming the first problem found.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::Roots;
use super::evidence::PackageManager;
use crate::toml_problem;

/// The registry's path inside a Babylon checkout.
pub const PATH: &str = "config/projects.toml";

/// A registry that passed validation, with every path made absolute.
pub struct Registry {
    pub projects_root: PathBuf,
    /// Folder names directly under the projects root that are not projects.
    pub ignore: Vec<String>,
    pub entries: Vec<Entry>,
}

/// One `[[project]]` entry: a project outside the projects root, or an
/// override for one inside it.
pub struct Entry {
    pub id: String,
    pub path: PathBuf,
    pub description: Option<String>,
    /// Replaces the repository's own evidence for this manager's ecosystem.
    pub package_manager: Option<PackageManager>,
}

/// The file as written. `deny_unknown_fields` turns a misspelt key into an
/// error instead of silently ignoring it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    projects_root: String,
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default, rename = "project")]
    projects: Vec<FileEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEntry {
    id: Option<String>,
    path: String,
    description: Option<String>,
    package_manager: Option<String>,
}

/// Reads the registry from the checkout of `roots`; their home expands a
/// leading `~`.
///
/// The error is a one-line description of what is wrong, naming the file.
pub fn read(roots: Roots) -> Result<Registry, String> {
    let path = roots.registry();
    let text = read_text(&path)?;
    check(&path, &text, roots.home)
}

/// Reads the registry's text from `path`, without validating it. A registry
/// that is not a regular file (a named pipe, say) is an error, not a wait.
pub fn read_text(path: &Path) -> Result<String, String> {
    super::read_regular_file(path)
        .map_err(|error| format!("cannot read the registry {}: {error}", path.display()))
}

/// Validates registry `text`, read from `path`, by every rule `read`
/// applies. The error names the file as invalid.
pub fn check(path: &Path, text: &str, home: &Path) -> Result<Registry, String> {
    validate(text, home)
        .map_err(|problem| format!("the registry {} is invalid: {problem}", path.display()))
}

/// The same validation as [`check`], with the bare problem as the error.
/// `babylon add` and `rm` call it on the text they are about to write, so
/// they cannot write a registry that `ls` would reject, and can say the
/// edit is at fault rather than the file as it stands.
pub fn validate(text: &str, home: &Path) -> Result<Registry, String> {
    parse(text, home).and_then(|registry| check_one_entry_per_folder(&registry).map(|()| registry))
}

/// Refuses two entries that name the same folder in different spellings,
/// such as through a symlink or in another case. Entries whose folder does
/// not exist are left to the caller, which reports them.
fn check_one_entry_per_folder(registry: &Registry) -> Result<(), String> {
    let mut seen: HashMap<(u64, u64), &Entry> = HashMap::new();
    for entry in &registry.entries {
        let Some(place) = super::location(&entry.path) else {
            continue;
        };
        if let Some(first) = seen.insert(place, entry) {
            return Err(format!(
                "projects `{}` ({}) and `{}` ({}) are the same folder",
                first.id,
                first.path.display(),
                entry.id,
                entry.path.display()
            ));
        }
    }
    Ok(())
}

fn parse(text: &str, home: &Path) -> Result<Registry, String> {
    let file: File = toml::from_str(text).map_err(|error| toml_problem::describe(text, &error))?;

    let projects_root =
        expand(&file.projects_root, home).map_err(|problem| format!("projects_root {problem}"))?;

    for name in &file.ignore {
        if !is_folder_name(name) {
            return Err(format!(
                "ignore entry `{name}` is not a folder name; list folder names directly under the projects root"
            ));
        }
    }

    let mut entries = Vec::with_capacity(file.projects.len());
    let mut ids = HashSet::new();
    let mut paths = HashSet::new();
    for entry in file.projects {
        let path =
            expand(&entry.path, home).map_err(|problem| format!("project path {problem}"))?;
        // Without an ID, a project is named after its folder, as one found
        // by location would be.
        let id = match entry.id {
            Some(id) => id,
            None => match path.file_name().and_then(|name| name.to_str()) {
                Some(name) => name.to_string(),
                None => {
                    return Err(format!(
                        "project path `{}` has no folder name to use as its ID; give it an id",
                        entry.path
                    ));
                }
            },
        };
        check_id(&id)?;
        if !ids.insert(id.clone()) {
            return Err(format!("two projects have the ID `{id}`"));
        }
        if !paths.insert(path.clone()) {
            return Err(format!("two projects have the path `{}`", entry.path));
        }
        let description = entry.description.as_deref().and_then(super::one_line);
        let package_manager = entry
            .package_manager
            .map(|name| {
                PackageManager::named(&name).ok_or_else(|| {
                    format!(
                        "project path `{}` has the package manager `{name}`; Babylon knows {}",
                        entry.path,
                        PackageManager::ALL.map(PackageManager::name).join(", ")
                    )
                })
            })
            .transpose()?;
        entries.push(Entry {
            id,
            path,
            description,
            package_manager,
        });
    }

    Ok(Registry {
        projects_root,
        ignore: file.ignore,
        entries,
    })
}

/// Makes a registry path absolute: `~` and `~/...` are relative to the home
/// directory, and any other path must already be absolute. Trailing slashes
/// and `.` parts are dropped so equal paths compare equal.
fn expand(raw: &str, home: &Path) -> Result<PathBuf, String> {
    let path = if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        return Err(format!(
            "`{raw}` is neither an absolute path nor a path starting with ~/"
        ));
    };
    if path.components().any(|part| part == Component::ParentDir) {
        return Err(format!("`{raw}` must not contain `..`"));
    }
    Ok(path.components().collect())
}

/// Refuses an ID that is not a non-empty name without spaces or slashes.
pub fn check_id(id: &str) -> Result<(), String> {
    if !is_folder_name(id) || id.chars().any(char::is_whitespace) {
        return Err(format!(
            "project ID `{id}` is not valid; an ID is a non-empty name without spaces or slashes"
        ));
    }
    Ok(())
}

fn is_folder_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

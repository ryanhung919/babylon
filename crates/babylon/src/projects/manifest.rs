//! A repository's own description, read from the manifest at its root.
//!
//! Manifests are tried in a fixed order: `Cargo.toml` (`[package]
//! description`), `package.json` (`description`), then `pyproject.toml`
//! (`[project] description`). The first non-empty one wins. A manifest that
//! is missing, unreadable, malformed or not a regular file simply has no
//! description: a broken file in one repository must not stop Babylon
//! listing the others, or make it wait.

use std::path::Path;

use super::read_regular_file;

/// Returns the repository's description, if its manifest has one, reduced
/// to one line.
pub fn description(repo: &Path) -> Option<String> {
    // `fn(&Path) -> Option<String>` is the type of a plain function pointer,
    // so the three readers can sit in one array and be tried in order.
    let readers: [fn(&Path) -> Option<String>; 3] = [cargo, package_json, pyproject];
    readers
        .iter()
        .find_map(|read| read(repo).as_deref().and_then(super::one_line))
}

/// The files that are a manifest.
pub const NAMES: [&str; 3] = ["Cargo.toml", "package.json", "pyproject.toml"];

/// The first manifest at the root of `folder`, whatever is in it. Only looks
/// the files up; reads none of them.
pub fn at_root(folder: &Path) -> Option<&'static str> {
    NAMES.into_iter().find(|name| folder.join(name).exists())
}

/// Whether `folder` has a manifest at its root.
pub fn exists(folder: &Path) -> bool {
    at_root(folder).is_some()
}

fn cargo(repo: &Path) -> Option<String> {
    toml_string(&repo.join("Cargo.toml"), "package")
}

fn pyproject(repo: &Path) -> Option<String> {
    toml_string(&repo.join("pyproject.toml"), "project")
}

fn package_json(repo: &Path) -> Option<String> {
    let text = read_regular_file(&repo.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("description")?.as_str().map(str::to_string)
}

/// Reads `[table] description` from a TOML manifest, if it is a string.
fn toml_string(path: &Path, table: &str) -> Option<String> {
    let text = read_regular_file(path).ok()?;
    let document: toml::Table = toml::from_str(&text).ok()?;
    document
        .get(table)?
        .get("description")?
        .as_str()
        .map(str::to_string)
}

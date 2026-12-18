//! A repository's own description, read from the manifest at its root.
//!
//! Manifests are tried in a fixed order: `Cargo.toml` (`[package]
//! description`), `package.json` (`description`), then `pyproject.toml`
//! (`[project] description`). The first non-empty one wins. A manifest that
//! is missing, unreadable or malformed simply has no description: a broken
//! file in one repository must not stop Babylon listing the others.

use std::fs;
use std::path::Path;

/// Returns the repository's description, if its manifest has one. Only its
/// first line is kept, so the description always fits on one line.
pub fn description(repo: &Path) -> Option<String> {
    // `fn(&Path) -> Option<String>` is the type of a plain function pointer,
    // so the three readers can sit in one array and be tried in order.
    let readers: [fn(&Path) -> Option<String>; 3] = [cargo, package_json, pyproject];
    readers
        .iter()
        .find_map(|read| read(repo).as_deref().and_then(first_line))
}

fn cargo(repo: &Path) -> Option<String> {
    toml_string(&repo.join("Cargo.toml"), "package")
}

fn pyproject(repo: &Path) -> Option<String> {
    toml_string(&repo.join("pyproject.toml"), "project")
}

fn package_json(repo: &Path) -> Option<String> {
    let text = fs::read_to_string(repo.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("description")?.as_str().map(str::to_string)
}

/// Reads `[table] description` from a TOML manifest, if it is a string.
fn toml_string(path: &Path, table: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let document: toml::Table = toml::from_str(&text).ok()?;
    document
        .get(table)?
        .get("description")?
        .as_str()
        .map(str::to_string)
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

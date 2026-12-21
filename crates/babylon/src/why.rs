//! `babylon why <path>`: say which project and worktree a path belongs to,
//! whether it is in a greenfield directory, and the instruction chain each
//! installed provider would load for it.
//!
//! Plain output is one `key: value` line per fact, so later answers
//! (delivery state) can be added as more lines:
//!
//! ```text
//! path: <the path, absolute, symlinks resolved>
//! project: <project ID> | none
//! worktree: <the worktree's top folder>               (only with a project)
//! worktree kind: main checkout | linked worktree      (only with a project)
//! repository: <the git common directory>              (only with a project)
//! greenfield directory: <folder> | none
//! <provider> chain: none | (nothing, then a line per version)
//!   <content hash>  <path from the worktree's top folder>
//! ```
//!
//! A chain is given for each installed provider, in [`Provider::ALL`]'s
//! order and named alike, only with a project.
//!
//! `--json` prints the same on one line:
//! `{"path", "project": {"id", "worktree", "worktree_kind": "main" |
//! "linked", "repository", "chains": {<provider>: [{"path", "hash"}]}} |
//! null, "greenfield_directory": <folder> | null}`.

use std::path::Path;

use serde::ser::{Serialize, SerializeMap, Serializer};

use crate::projects::{Resolution, WorktreeKind};
use crate::provider::Provider;
use crate::resolver::{self, Place, Version};

/// One provider's instruction chain for the path.
pub struct Chain {
    /// The provider's name, as on the command line.
    pub provider: &'static str,
    pub versions: Vec<Version>,
}

/// The chain each provider installed in `home` would load for the path
/// `resolution` answers, in [`Provider::ALL`]'s order. None outside a
/// project.
pub fn chains(resolution: &Resolution, home: &Path) -> Vec<Chain> {
    let Some(project) = &resolution.project else {
        return Vec::new();
    };
    let place = Place {
        worktree: &project.worktree,
        target: &resolution.path,
        home,
    };
    Provider::ALL
        .into_iter()
        .filter(|provider| provider.is_installed(home))
        .map(|provider| Chain {
            provider: provider.name(),
            versions: resolver::chain(&provider.dialect(home, &place), &place),
        })
        .collect()
}

/// Renders the answer as the complete text to write to standard output.
pub fn render(resolution: &Resolution, chains: &[Chain], json: bool) -> Result<String, String> {
    if json {
        render_json(resolution, chains)
    } else {
        Ok(render_text(resolution, chains))
    }
}

fn render_text(resolution: &Resolution, chains: &[Chain]) -> String {
    let mut out = format!("path: {}\n", resolution.path.display());
    match &resolution.project {
        Some(project) => {
            let kind = match project.kind {
                WorktreeKind::Main => "main checkout",
                WorktreeKind::Linked => "linked worktree",
            };
            out.push_str(&format!(
                "project: {}\nworktree: {}\nworktree kind: {kind}\nrepository: {}\n",
                project.id,
                project.worktree.display(),
                project.repository.display()
            ));
        }
        None => out.push_str("project: none\n"),
    }
    let greenfield = resolution
        .greenfield
        .as_deref()
        .map_or_else(|| "none".into(), Path::to_string_lossy);
    out.push_str(&format!("greenfield directory: {greenfield}\n"));
    for chain in chains {
        if chain.versions.is_empty() {
            out.push_str(&format!("{} chain: none\n", chain.provider));
            continue;
        }
        out.push_str(&format!("{} chain:\n", chain.provider));
        for version in &chain.versions {
            out.push_str(&format!("  {}  {}\n", version.hash, version.path));
        }
    }
    out
}

#[derive(serde::Serialize)]
struct JsonAnswer<'a> {
    path: String,
    project: Option<JsonProject<'a>>,
    greenfield_directory: Option<String>,
}

#[derive(serde::Serialize)]
struct JsonProject<'a> {
    id: &'a str,
    worktree: String,
    worktree_kind: &'static str,
    repository: String,
    chains: JsonChains<'a>,
}

/// The chains as one object keyed by provider name, in the order given.
struct JsonChains<'a>(&'a [Chain]);

impl Serialize for JsonChains<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for chain in self.0 {
            let versions: Vec<JsonVersion> = chain
                .versions
                .iter()
                .map(|version| JsonVersion {
                    path: &version.path,
                    hash: version.hash.to_string(),
                })
                .collect();
            map.serialize_entry(chain.provider, &versions)?;
        }
        map.end()
    }
}

#[derive(serde::Serialize)]
struct JsonVersion<'a> {
    path: &'a str,
    hash: String,
}

fn render_json(resolution: &Resolution, chains: &[Chain]) -> Result<String, String> {
    let answer = JsonAnswer {
        path: text(&resolution.path),
        project: resolution.project.as_ref().map(|project| JsonProject {
            id: &project.id,
            worktree: text(&project.worktree),
            worktree_kind: match project.kind {
                WorktreeKind::Main => "main",
                WorktreeKind::Linked => "linked",
            },
            repository: text(&project.repository),
            chains: JsonChains(chains),
        }),
        greenfield_directory: resolution.greenfield.as_deref().map(text),
    };
    let mut out = serde_json::to_string(&answer)
        .map_err(|error| format!("cannot write the answer as JSON: {error}"))?;
    out.push('\n');
    Ok(out)
}

/// A path as text. A path that is not valid UTF-8 has the invalid bytes
/// replaced, since JSON strings must be UTF-8.
fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

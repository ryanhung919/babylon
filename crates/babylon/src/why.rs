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
//!   <n>. <content hash>  <path from the worktree's top folder>[  <budget>]
//!     import not delivered: <import as written> (outside the worktree | not found)
//! ```
//!
//! A chain is given for each installed provider, in [`Provider::ALL`]'s
//! order and named alike, only with a project.
//!
//! A chain's versions are numbered from 1 in the order the provider reads
//! them: a version with a later number is read later and takes precedence
//! over one with an earlier number. `<budget>` is there only for a version
//! the provider does not read whole by itself under its own size budget:
//! `(the provider cuts it short)` or `(the provider skips it)`. Babylon
//! still delivers such a version. Under a version, one indented line names
//! each import it gives that is not delivered with it, in the order it is
//! reached, as the file spells it, and why.
//!
//! With `--provider <name> --session <id>`, and `--agent <id>` for a
//! subagent, more lines say how that agent stands to each version of its
//! provider's chain, as Babylon's state for it has it:
//!
//! ```text
//! <provider> session <id>, main agent | subagent <id>: no state | epoch <n>
//!   <n>. native-held | delivered | emitted | not held  <path>
//! ```
//!
//! An emitted version is one Babylon produced and has no proof yet that the
//! model saw. An agent with no state holds nothing. Nothing is written.
//!
//! `--json` prints the same on one line:
//! `{"path", "project": {"id", "worktree", "worktree_kind": "main" |
//! "linked", "repository", "chains": {<provider>: [{"path", "hash",
//! "native": "whole" | "cut" | "skipped", "not_delivered": [{"import",
//! "reason": "outside_worktree" | "not_found"}]}]}} | null,
//! "greenfield_directory": <folder> | null}`. Each chain's array is in the
//! same reading order, the first entry being version 1. For a named agent
//! there is also `"agent": {"provider", "session", "subagent": <id> | null,
//! "epoch": <n> | null, "versions": [{"path", "hash", "holding":
//! "native_held" | "delivered" | "emitted" | "not_held"}]}`.

use std::path::Path;

use serde::ser::{Serialize, SerializeMap, Serializer};

use crate::checkout::InstallationId;
use crate::projects::{Resolution, WorktreeKind};
use crate::provider::Provider;
use crate::resolver::{
    self, Agent, Holding, NativeLoad, NotDelivered, Place, Store, Unresolved, Version, VersionId,
};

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

/// How one agent stands to its provider's chain for the path.
pub struct AgentView {
    agent: Agent,
    /// Its context epoch; `None` when Babylon has no state for it.
    epoch: Option<u64>,
    /// The chain's versions, in its order.
    versions: Vec<(Version, Holding)>,
}

/// How `agent` stands to its provider's chain in `chains`, by the state
/// `home` has for it under `installation`. Without a trusted installation
/// identity no state is trusted, so it is as if there were none.
pub fn agent_view(
    agent: Agent,
    installation: Option<&InstallationId>,
    resolution: &Resolution,
    chains: &[Chain],
    home: &Path,
) -> AgentView {
    let state = installation.and_then(|id| Store::new(home).read(id, &agent));
    let versions = match &resolution.project {
        Some(project) => chains
            .iter()
            .filter(|chain| chain.provider == agent.namespace())
            .flat_map(|chain| &chain.versions)
            .map(|version| {
                let id = VersionId::new(&project.repository, version);
                let holding = state
                    .as_ref()
                    .map_or(Holding::NotHeld, |state| state.holding(&id));
                (version.clone(), holding)
            })
            .collect(),
        None => Vec::new(),
    };
    AgentView {
        epoch: state.map(|state| state.epoch()),
        agent,
        versions,
    }
}

fn agent_lines(view: &AgentView) -> String {
    let who = match view.agent.subagent() {
        None => "main agent".to_string(),
        Some(id) => format!("subagent {id}"),
    };
    let epoch = match view.epoch {
        None => "no state".to_string(),
        Some(epoch) => format!("epoch {epoch}"),
    };
    let mut out = format!(
        "{} session {}, {who}: {epoch}\n",
        view.agent.namespace(),
        view.agent.session()
    );
    for (number, (version, holding)) in view.versions.iter().enumerate() {
        let holding = match holding {
            Holding::NativeHeld => "native-held",
            Holding::Delivered => "delivered",
            Holding::Emitted => "emitted",
            Holding::NotHeld => "not held",
        };
        out.push_str(&format!("  {}. {holding}  {}\n", number + 1, version.path));
    }
    out
}

/// Renders the answer as the complete text to write to standard output.
pub fn render(
    resolution: &Resolution,
    chains: &[Chain],
    agent: Option<&AgentView>,
    json: bool,
) -> Result<String, String> {
    if json {
        render_json(resolution, chains, agent)
    } else {
        Ok(render_text(resolution, chains) + &agent.map(agent_lines).unwrap_or_default())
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
        for (number, version) in chain.versions.iter().enumerate() {
            out.push_str(&format!(
                "  {}. {}  {}",
                number + 1,
                version.hash,
                version.path
            ));
            match version.native {
                NativeLoad::Whole => {}
                NativeLoad::Cut => out.push_str("  (the provider cuts it short)"),
                NativeLoad::Skipped => out.push_str("  (the provider skips it)"),
            }
            out.push('\n');
            for import in &version.not_delivered {
                out.push_str(&not_delivered_line(import));
            }
        }
    }
    out
}

/// The line under a version that names an import not delivered with it.
fn not_delivered_line(import: &NotDelivered) -> String {
    let reason = match import.reason {
        Unresolved::OutsideWorktree => "outside the worktree",
        Unresolved::NotFound => "not found",
    };
    format!("    import not delivered: {} ({reason})\n", import.import)
}

#[derive(serde::Serialize)]
struct JsonAnswer<'a> {
    path: String,
    project: Option<JsonProject<'a>>,
    greenfield_directory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<JsonAgent<'a>>,
}

#[derive(serde::Serialize)]
struct JsonAgent<'a> {
    provider: &'a str,
    session: &'a str,
    subagent: Option<&'a str>,
    epoch: Option<u64>,
    versions: Vec<JsonHolding<'a>>,
}

#[derive(serde::Serialize)]
struct JsonHolding<'a> {
    path: &'a str,
    hash: String,
    holding: &'static str,
}

impl<'a> JsonAgent<'a> {
    fn new(view: &'a AgentView) -> JsonAgent<'a> {
        JsonAgent {
            provider: view.agent.namespace(),
            session: view.agent.session(),
            subagent: view.agent.subagent(),
            epoch: view.epoch,
            versions: view
                .versions
                .iter()
                .map(|(version, holding)| JsonHolding {
                    path: &version.path,
                    hash: version.hash.to_string(),
                    holding: match holding {
                        Holding::NativeHeld => "native_held",
                        Holding::Delivered => "delivered",
                        Holding::Emitted => "emitted",
                        Holding::NotHeld => "not_held",
                    },
                })
                .collect(),
        }
    }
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
                    native: match version.native {
                        NativeLoad::Whole => "whole",
                        NativeLoad::Cut => "cut",
                        NativeLoad::Skipped => "skipped",
                    },
                    not_delivered: version
                        .not_delivered
                        .iter()
                        .map(|import| JsonNotDelivered {
                            import: &import.import,
                            reason: match import.reason {
                                Unresolved::OutsideWorktree => "outside_worktree",
                                Unresolved::NotFound => "not_found",
                            },
                        })
                        .collect(),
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
    native: &'static str,
    not_delivered: Vec<JsonNotDelivered<'a>>,
}

#[derive(serde::Serialize)]
struct JsonNotDelivered<'a> {
    import: &'a str,
    reason: &'static str,
}

fn render_json(
    resolution: &Resolution,
    chains: &[Chain],
    agent: Option<&AgentView>,
) -> Result<String, String> {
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
        agent: agent.map(JsonAgent::new),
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

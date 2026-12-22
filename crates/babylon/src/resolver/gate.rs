//! The gate (ADR 0001, 0002): whether a tool call may touch a project, and
//! how the project's instruction chain reaches the agent on a first touch.
//!
//! Every call but a file write is let through with what is missing attached,
//! where the provider can attach it. A write is refused until every version
//! it needs is held: with the text of what is missing, or, while that is
//! emitted and nothing shows yet that the model saw it, with a reminder.
//! Every refusal says what the agent must do next.
//!
//! Text never goes out cut. A project's missing versions are sent whole or
//! not at all. Where several projects' do not fit together, those left out
//! come with the next refusal, and a call that is let through names their
//! files, or says there is more.

use std::path::PathBuf;

use super::capability::{Capabilities, Channel, Limit};
use super::decision::Decision;
use super::discovery::Version;
use super::event::{Agent, ToolClass};
use super::state::{Holding, Record, State, Store, VersionId};
use crate::checkout::InstallationId;

/// A project a tool call touches, and the chain that applies there.
pub struct ProjectChain {
    /// The project's ID.
    pub id: String,
    pub worktree: PathBuf,
    /// The chain, in order.
    pub chain: Vec<(VersionId, Version)>,
}

/// Where the state of the agent that makes the call is.
pub struct Kept<'a> {
    pub store: &'a Store,
    pub installation: &'a InstallationId,
    pub agent: &'a Agent,
    /// The call's receipt, if it has one.
    pub receipt: Option<&'a str>,
}

/// The gate's answer: the decision, and what to record once the whole of it
/// is written.
pub type Answer = (Decision, Option<Record>);

/// Decides a call of a tool of class `class` that touches the projects of
/// `chains`. `kept` is an error when no state can be kept.
pub fn decide(
    capabilities: &Capabilities,
    class: ToolClass,
    chains: &[ProjectChain],
    kept: Result<Kept, String>,
) -> Answer {
    let channel = capabilities.first_touch(class);
    let limit = capabilities.limit(channel);
    let kept = match kept {
        Ok(kept) => kept,
        Err(problem) => return unusable(channel, limit, &problem, &missing(chains, None)),
    };
    let known = kept
        .store
        .read(kept.installation, kept.agent)
        .map(|mut state| {
            // This call is itself the proof, so it counts even when it
            // cannot be recorded.
            let proven = state.confirm();
            (state, proven)
        });
    if let Some((state, proven)) = &known
        && missing(chains, Some(state)).is_empty()
    {
        if *proven {
            let _ = kept.store.ensure(kept.installation, kept.agent);
        }
        return (nothing_missing(channel, chains, state), None);
    }
    let mut held = match kept.store.hold(kept.installation, kept.agent) {
        Ok(held) => held,
        Err(problem) => {
            let known = known.as_ref().map(|(state, _)| state);
            return unusable(channel, limit, &problem, &missing(chains, known));
        }
    };
    // Another hook of the agent may have emitted meanwhile.
    let missing = missing(chains, Some(&held.state));
    if missing.is_empty() {
        let decision = nothing_missing(channel, chains, &held.state);
        let _ = held.prepare().and_then(Record::commit);
        return (decision, None);
    }
    let lead = match channel {
        Channel::Context => {
            "Follow these repository instructions from here on. They came with this result because \
             it is your first touch of the project."
        }
        Channel::Refusal => {
            "This operation did not run: it needs the repository instructions below, which you did \
             not have yet. Read them, then retry it in your next response."
        }
    };
    let (text, sent) = compose(channel, lead, &missing, limit);
    if sent.is_empty() {
        return (too_long(channel, limit, &missing), None);
    }
    for id in sent {
        held.state.emit(id, kept.receipt);
    }
    match held.prepare() {
        Ok(record) => (carried(channel, text), Some(record)),
        Err(problem) => unusable(channel, limit, &problem, &missing),
    }
}

/// The versions of one project an agent does not have.
#[derive(Clone)]
struct Missing<'a> {
    project: &'a ProjectChain,
    versions: Vec<&'a (VersionId, Version)>,
}

/// What `state` holds nothing of, each version once.
fn missing<'a>(chains: &'a [ProjectChain], state: Option<&State>) -> Vec<Missing<'a>> {
    let mut seen: Vec<&VersionId> = Vec::new();
    let mut found = Vec::new();
    for project in chains {
        let mut versions = Vec::new();
        for version in &project.chain {
            let held = state.is_some_and(|state| state.holding(&version.0) != Holding::NotHeld);
            if !held && !seen.contains(&&version.0) {
                seen.push(&version.0);
                versions.push(version);
            }
        }
        if !versions.is_empty() {
            found.push(Missing { project, versions });
        }
    }
    found
}

/// The decision when every version is held or emitted.
fn nothing_missing(channel: Channel, chains: &[ProjectChain], state: &State) -> Decision {
    let waiting = chains.iter().find(|project| {
        project
            .chain
            .iter()
            .any(|(id, _)| state.holding(id) == Holding::Emitted)
    });
    match (channel, waiting) {
        (Channel::Context, _) | (_, None) => Decision::Allow,
        (Channel::Refusal, Some(waiting)) => Decision::Refuse(format!(
            "This operation did not run: Babylon gave you the instructions of project `{}` with \
             an earlier operation, and has no proof yet that you have read them. Read them, then \
             retry it in your next response. If a call you make after reading them is refused \
             with this message again, do not keep retrying: stop, and ask the owner to run \
             `babylon doctor`, to approve Babylon's hooks if the provider asks, and to start a \
             new session.",
            waiting.id
        )),
    }
}

/// The answer when what is emitted cannot be recorded, because of
/// `problem`. A call that is let through is told where the instructions
/// are, since their text would come again with every call.
fn unusable(channel: Channel, limit: Limit, problem: &str, missing: &[Missing]) -> Answer {
    let problem = problem.replace(['\n', '\r'], " ");
    let decision = match channel {
        Channel::Refusal => Decision::Refuse(format!(
            "This operation did not run: Babylon cannot record which repository instructions you \
             have: {problem}. Retry it once. If it is refused with this message again, stop, and \
             ask the owner to repair that; `babylon doctor` says what else is wrong with Babylon."
        )),
        Channel::Context => {
            let text = format!(
                "Babylon cannot record which repository instructions you have: {problem}. Until \
                 that is repaired, it refuses changes to the project and gives no instructions. \
                 Read them yourself before you rely on them. The files:"
            );
            carried(channel, name_files(text, missing, limit))
        }
    };
    (decision, None)
}

/// The decision when no project's missing versions fit in `limit`.
fn too_long(channel: Channel, limit: Limit, missing: &[Missing]) -> Decision {
    let (then, project) = match channel {
        Channel::Context => ("Read them yourself before you rely on them.", "a change"),
        Channel::Refusal => (
            "This operation did not run. Stop, and ask the owner to shorten or split them; \
             retrying does not help.",
            "this change",
        ),
    };
    let text = format!(
        "Babylon cannot give you the instructions that apply here, because they are longer than \
         one message holds, and it refuses {project} without them. {then} The files:"
    );
    carried(channel, name_files(text, missing, limit))
}

/// `text` with the files of `missing` after it on the same line, as many as
/// fit in `limit`.
fn name_files(mut text: String, missing: &[Missing], limit: Limit) -> String {
    const MORE: &str = ", and more";
    let files = missing.iter().flat_map(|one| {
        let path = |version: &Version| one.project.worktree.join(&version.path);
        one.versions.iter().map(move |(_, version)| path(version))
    });
    for (number, file) in files.enumerate() {
        let comma = if number == 0 { "" } else { "," };
        let name = format!("{comma} {}", file.display());
        if limit.unit.size(&text) + limit.unit.size(&name) + MORE.len() > limit.size {
            text.push_str(MORE);
            break;
        }
        text.push_str(&name);
    }
    text
}

fn carried(channel: Channel, text: String) -> Decision {
    match channel {
        Channel::Context => Decision::AllowWithContext(text),
        Channel::Refusal => Decision::Refuse(text),
    }
}

/// `lead`, then each project's missing versions while they fit whole in
/// `limit`, and the versions the text holds. On the context channel no retry
/// brings what does not fit, so the text ends with the names of its files, or
/// where they leave no room for any project's versions, with a line saying
/// there is more, if it fits.
fn compose(
    channel: Channel,
    lead: &str,
    missing: &[Missing],
    limit: Limit,
) -> (String, Vec<VersionId>) {
    const REST: &str = "\n\nThis message has no room for the other instructions that apply. Read \
                        them yourself before you rely on them. The files:";
    const LATER: &str =
        "\n\nOther instructions apply too. A later call gives them or names their files.";
    /// Room for the longest path macOS takes, and a word after it.
    const NAMES: usize = 1_100;
    let (mut text, sent, rest) = fill(lead, missing, limit);
    if channel == Channel::Refusal || rest.is_empty() || sent.is_empty() {
        return (text, sent);
    }
    let kept_free = limit.unit.size(REST) + NAMES;
    let (shorter, fewer, rest) = fill(
        lead,
        missing,
        Limit {
            size: limit.size.saturating_sub(kept_free),
            ..limit
        },
    );
    if fewer.is_empty() {
        if limit.unit.size(&text) + limit.unit.size(LATER) <= limit.size {
            text.push_str(LATER);
        }
        return (text, sent);
    }
    (name_files(shorter + REST, &rest, limit), fewer)
}

/// `lead` and each of `missing` that fits after it whole in `limit`, the
/// versions the text holds, and those left out.
fn fill<'a>(
    lead: &str,
    missing: &[Missing<'a>],
    limit: Limit,
) -> (String, Vec<VersionId>, Vec<Missing<'a>>) {
    let mut text = lead.to_string();
    let mut size = limit.unit.size(lead);
    let mut sent = Vec::new();
    let mut rest = Vec::new();
    for one in missing {
        let block = block(one);
        let block_size = limit.unit.size(&block);
        if size + block_size <= limit.size {
            size += block_size;
            text.push_str(&block);
            sent.extend(one.versions.iter().map(|(id, _)| id.clone()));
        } else {
            rest.push(one.clone());
        }
    }
    (text, sent, rest)
}

/// The text of `missing`: which repository it applies to, each import that
/// is not delivered with it and why (ADR 0007), then each file.
fn block(missing: &Missing) -> String {
    let mut text = format!(
        "\n\nInstructions of project `{}`, as its files read in the worktree {}. A file here \
         replaces any earlier text of the same file there. In another worktree they apply too, \
         unless you are given others. Where two files disagree, the one for the more specific \
         folder counts, otherwise the later one.",
        missing.project.id,
        missing.project.worktree.display()
    );
    for (_, version) in &missing.versions {
        for (number, import) in version.not_delivered.iter().enumerate() {
            if version.not_delivered[..number].contains(import) {
                continue;
            }
            text.push_str(&format!(
                "\nNot delivered: the import `{}` of {} ({}).",
                import.import, version.path, import.reason
            ));
        }
    }
    for (_, version) in &missing.versions {
        for (number, part) in version.parts.iter().enumerate() {
            let from = match number {
                0 => String::new(),
                _ => format!(" (imported by {})", version.path),
            };
            text.push_str(&format!(
                "\n\n--- {}{from} ---\n{}",
                part.path,
                String::from_utf8_lossy(&part.text).trim_end()
            ));
        }
    }
    text
}

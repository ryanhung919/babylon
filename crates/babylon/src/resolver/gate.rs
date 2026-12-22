//! The gate (ADR 0001, 0002): whether a file tool may touch a project, and
//! how the project's instruction chain reaches the agent on a first touch.
//!
//! A read or a search is let through with what is missing attached, where
//! the provider can attach it. Any other file tool is refused until every
//! version it needs is held: with the text of what is missing, or, while
//! that is emitted and nothing shows yet that the model saw it, with a
//! reminder. Every refusal says what the agent must do next.
//!
//! Text never goes out cut. A project's missing versions are sent whole or
//! not at all; where several projects' do not fit together, those left out
//! come with the next refusal.

use std::path::PathBuf;

use super::capability::{Capabilities, Channel, Limit, Unit};
use super::decision::Decision;
use super::discovery::Version;
use super::event::{Agent, ToolClass};
use super::state::{Holding, Record, State, Store, VersionId};
use crate::checkout::InstallationId;

/// What a tool call touches in one project, and the chain that applies.
pub struct Touched {
    /// The project's ID.
    pub project: String,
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

/// Decides a call of a file tool of class `class` that touches `touched`.
/// `kept` is an error when no state can be kept.
pub fn decide(
    capabilities: &Capabilities,
    class: ToolClass,
    touched: &[Touched],
    kept: Result<Kept, String>,
) -> Answer {
    let channel = capabilities.first_touch(class);
    let limit = capabilities.limit(channel);
    let kept = match kept {
        Ok(kept) => kept,
        Err(problem) => return unusable(channel, limit, &problem, &missing(touched, None)),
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
        && missing(touched, Some(state)).is_empty()
    {
        if *proven {
            let _ = kept.store.ensure(kept.installation, kept.agent);
        }
        return (nothing_missing(channel, touched, state), None);
    }
    let mut held = match kept.store.hold(kept.installation, kept.agent) {
        Ok(held) => held,
        Err(problem) => {
            let known = known.as_ref().map(|(state, _)| state);
            return unusable(channel, limit, &problem, &missing(touched, known));
        }
    };
    // Another hook of the agent may have emitted meanwhile.
    let missing = missing(touched, Some(&held.state));
    if missing.is_empty() {
        let decision = nothing_missing(channel, touched, &held.state);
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
    let (text, sent) = compose(lead, &missing, limit);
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
struct Missing<'a> {
    touched: &'a Touched,
    versions: Vec<&'a (VersionId, Version)>,
}

/// What `state` holds nothing of, each version once.
fn missing<'a>(touched: &'a [Touched], state: Option<&State>) -> Vec<Missing<'a>> {
    let mut seen: Vec<&VersionId> = Vec::new();
    let mut found = Vec::new();
    for touched in touched {
        let mut versions = Vec::new();
        for version in &touched.chain {
            let held = state.is_some_and(|state| state.holding(&version.0) != Holding::NotHeld);
            if !held && !seen.contains(&&version.0) {
                seen.push(&version.0);
                versions.push(version);
            }
        }
        if !versions.is_empty() {
            found.push(Missing { touched, versions });
        }
    }
    found
}

/// The decision when every version is held or emitted.
fn nothing_missing(channel: Channel, touched: &[Touched], state: &State) -> Decision {
    let waiting = touched.iter().find(|touched| {
        touched
            .chain
            .iter()
            .any(|(id, _)| state.holding(id) == Holding::Emitted)
    });
    match (channel, waiting) {
        (Channel::Context, _) | (_, None) => Decision::Allow,
        (Channel::Refusal, Some(touched)) => Decision::Refuse(format!(
            "This operation did not run: Babylon gave you the instructions of project `{}` with \
             an earlier operation, and has no proof yet that you have read them. Read them, then \
             retry it in your next response. If a call you make after reading them is refused \
             with this message again, do not keep retrying: stop, and ask the owner to run \
             `babylon doctor`, to approve Babylon's hooks if the provider asks, and to start a \
             new session.",
            touched.project
        )),
    }
}

/// The answer when what is emitted cannot be recorded, because of
/// `problem`: a read still gets what may be missing.
fn unusable(channel: Channel, limit: Limit, problem: &str, missing: &[Missing]) -> Answer {
    let problem = problem.replace(['\n', '\r'], " ");
    let decision = match channel {
        Channel::Refusal => Decision::Refuse(format!(
            "This operation did not run: Babylon cannot record which repository instructions you \
             have: {problem}. Retry it once. If it is refused with this message again, stop, and \
             ask the owner to repair that; `babylon doctor` says what else is wrong with Babylon."
        )),
        Channel::Context => {
            let lead = format!(
                "Babylon cannot record which repository instructions you have: {problem}. Until \
                 the owner repairs that, it refuses changes to the project and repeats the \
                 instructions with each read."
            );
            match compose(&lead, missing, limit) {
                (_, sent) if sent.is_empty() => too_long(channel, limit, missing),
                (text, _) => carried(channel, text),
            }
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
    let mut text = format!(
        "Babylon cannot give you the instructions that apply here, because they are longer than \
         one message holds, and it refuses {project} without them. {then} The files:"
    );
    for one in missing {
        for (_, version) in &one.versions {
            let line = format!("\n- {}", one.touched.worktree.join(&version.path).display());
            if measure(&text, limit.unit) + measure(&line, limit.unit) + 10 > limit.size {
                text.push_str("\n- and more");
                return carried(channel, text);
            }
            text.push_str(&line);
        }
    }
    carried(channel, text)
}

fn carried(channel: Channel, text: String) -> Decision {
    match channel {
        Channel::Context => Decision::AllowWithContext(text),
        Channel::Refusal => Decision::Refuse(text),
    }
}

/// `lead`, then each project's missing versions while they fit whole in
/// `limit`, and the versions the text holds.
fn compose(lead: &str, missing: &[Missing], limit: Limit) -> (String, Vec<VersionId>) {
    let mut text = lead.to_string();
    let mut size = measure(lead, limit.unit);
    let mut sent = Vec::new();
    for one in missing {
        let block = block(one);
        let block_size = measure(&block, limit.unit);
        if size + block_size <= limit.size {
            size += block_size;
            text.push_str(&block);
            sent.extend(one.versions.iter().map(|(id, _)| id.clone()));
        }
    }
    (text, sent)
}

/// The text of `missing`: which repository it applies to, each import that
/// is not delivered with it and why (ADR 0007), then each file.
fn block(missing: &Missing) -> String {
    let mut text = format!(
        "\n\nInstructions of project `{}`, as its files read in the worktree {}. A file here \
         replaces any earlier text of the same file there. In another worktree they apply too, \
         unless you are given others. Where two files disagree, the one for the more specific \
         folder counts, otherwise the later one.",
        missing.touched.project,
        missing.touched.worktree.display()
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

/// The size of `text` in `unit`. Characters are counted as UTF-16 does,
/// which gives the most of the ways a provider may count them.
fn measure(text: &str, unit: Unit) -> usize {
    match unit {
        Unit::Characters => text.encode_utf16().count(),
        Unit::Bytes => text.len(),
    }
}

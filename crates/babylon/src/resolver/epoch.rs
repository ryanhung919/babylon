//! What an agent holds when a context epoch begins (ADR 0007): the versions
//! the provider loaded by itself, as its dialect description declares.
//!
//! Every doubt ends in no credit. A version credited wrongly is an
//! instruction the agent never gets; one not credited is delivered once
//! more.

use std::path::Path;

use super::dialect::{Dialect, Held, NativeHeld};
use super::discovery::{NativeLoad, Place, chain};
use super::event::{Agent, EventKind, StartSource};
use super::state::VersionId;

/// The versions native-held in the epoch that `kind`, an event of `agent`,
/// begins. `place` is the session's working directory in its worktree, and
/// `repository` that worktree's repository.
pub fn native_held(
    kind: &EventKind,
    agent: &Agent,
    dialect: &Dialect,
    place: &Place,
    repository: &Path,
) -> Vec<VersionId> {
    match declared(kind, agent, &dialect.native_held) {
        Some(Held::CwdChain) => chain(dialect, place)
            .into_iter()
            // A version cut or skipped under the budget is not held whole.
            // A rule that names paths can apply to the working directory
            // itself, but the provider loads it only when a path is touched.
            .filter(|version| version.native == NativeLoad::Whole && !version.path_scoped)
            .map(|version| VersionId::new(repository, &version))
            .collect(),
        // What is held after a compaction is credited with the rest of
        // compaction (#32). Until then it is delivered again.
        Some(Held::RootSet | Held::EpochStart | Held::Nothing) | None => Vec::new(),
    }
}

/// The set `declarations` gives for the way this epoch begins, or `None`
/// when they do not cover it: a resumed or forked session, one that did not
/// say how it started, or any other event.
fn declared<'d>(kind: &EventKind, agent: &Agent, declarations: &'d NativeHeld) -> Option<&'d Held> {
    match kind {
        EventKind::SubagentStarted => Some(&declarations.subagent),
        // Whatever event says a subagent started, it is a subagent.
        EventKind::SessionStarted { .. } if agent.subagent().is_some() => {
            Some(&declarations.subagent)
        }
        EventKind::SessionStarted {
            source: Some(source),
        } => match source {
            StartSource::Startup => Some(&declarations.at_start),
            StartSource::Clear => Some(&declarations.after_clear),
            StartSource::Compact => Some(&declarations.after_compaction),
            StartSource::Resume | StartSource::Fork => None,
        },
        _ => None,
    }
}

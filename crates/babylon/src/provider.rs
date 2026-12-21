//! The provider boundary (ADR 0021): the coding agents Babylon works with,
//! and the one place the rest of `babylon` reaches them through.
//!
//! Everything that knows a provider's formats, files or programs is in that
//! provider's module. [`Provider`] is an enum, not a trait: the providers
//! are a closed set, and each method is one `match`, so adding a variant
//! makes the compiler name every place the new provider must fill.
//!
//! So far the hook path goes through [`Provider`]; registration, health and
//! the self-test still call `claude` and `codex` directly.

use std::process::ExitCode;

use crate::hook::Decision;

pub mod claude;
pub mod codex;
mod protocol;

pub use protocol::{Hook, Parsed};

/// A coding agent Babylon works with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// Claude Code.
    Claude,
    /// Codex.
    Codex,
}

/// What every method gives for Codex's hooks until its adapter is built.
const NO_CODEX_ADAPTER: &str = "Babylon cannot read Codex's hook payloads yet";

impl Provider {
    /// Every provider.
    const ALL: [Provider; 2] = [Provider::Claude, Provider::Codex];

    /// The provider's name on the command line, as in `babylon hook codex`.
    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
        }
    }

    /// The provider whose command-line name is `name`, exactly.
    pub fn named(name: &str) -> Option<Provider> {
        Provider::ALL
            .into_iter()
            .find(|provider| provider.name() == name)
    }

    /// The provider's hook table: every hook Babylon registers with it.
    pub fn hooks(self) -> &'static [Hook] {
        match self {
            Provider::Claude => claude::HOOKS,
            // None yet: Babylon registers no Codex hook until its adapter is
            // built.
            Provider::Codex => &[],
        }
    }

    /// Reads a hook payload, the complete standard input the provider gave
    /// the hook. Never panics, whatever the input.
    pub fn parse(self, input: &[u8]) -> Parsed {
        match self {
            Provider::Claude => claude::parse(input),
            // A payload that names no event that can be trusted, so an
            // enforcement event is blocked rather than let through.
            Provider::Codex => Parsed::Malformed {
                kind: None,
                problem: NO_CODEX_ADAPTER.to_string(),
            },
        }
    }

    /// Ends the hook with `decision` for the event `hook` registers, in the
    /// provider's response format.
    pub fn answer(self, decision: &Decision, hook: &Hook) -> ExitCode {
        match self {
            Provider::Claude => claude::answer(decision, hook),
            // Never reached: no Codex payload is read into an event (see
            // `parse`), so there is nothing to answer. Closed, if it were.
            Provider::Codex => protocol::block(NO_CODEX_ADAPTER),
        }
    }

    /// Ends the hook by blocking the operation, with `reason` for the agent.
    pub fn block(self, reason: &str) -> ExitCode {
        match self {
            Provider::Claude | Provider::Codex => protocol::block(reason),
        }
    }

    /// Ends the hook with no objection and nothing to say. Used for an
    /// operation outside Babylon's scope, an unregistered event, and a
    /// lifecycle hook failing open.
    pub fn silent(self) -> ExitCode {
        match self {
            Provider::Claude | Provider::Codex => protocol::silent(),
        }
    }
}

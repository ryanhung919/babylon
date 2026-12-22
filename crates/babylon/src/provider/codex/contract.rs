//! How Codex says each step of the contract suite (`provider/contract.rs`):
//! a recorded payload where one fits, changed only in what the step names,
//! and otherwise one recorded live or written from Codex's source, in
//! `tests/fixtures/codex/0.179.0/contract/`, whose README says which.

use serde_json::json;

use super::RECORDED;
use crate::provider::contract::{Adapter, Call, INPUT, Step, Who, recorded, source_word, with};

pub(in crate::provider) const ADAPTER: Adapter = Adapter { payload, context };

/// A payload of the contract folder, by its file name without `.json`.
macro_rules! contract {
    ($name:literal) => {
        include_str!(concat!(
            "../../../tests/fixtures/codex/0.179.0/contract/",
            $name,
            ".json"
        ))
        .to_string()
    };
}

fn payload(step: Step) -> Option<String> {
    Some(match step {
        Step::SessionStart(source) => with(
            recorded(RECORDED, "session-start"),
            &["source"],
            json!(source_word(source)),
        ),
        Step::SubagentStart => contract!("subagent-start"),
        Step::Tool(call) => tool(call)?,
        Step::ResponseBoundary => contract!("pre-model-request"),
        Step::RetriedRequest => contract!("pre-model-request-retry"),
        Step::CompactionRequest => contract!("pre-model-request-compaction"),
        Step::ResponseFinished(Who::Main) => contract!("stop"),
        Step::ResponseFinished(Who::Subagent) => contract!("subagent-stop"),
        Step::CompactionStarting(Who::Main) => contract!("pre-compact"),
        Step::CompactionStarting(Who::Subagent) => contract!("pre-compact-subagent"),
        Step::CompactionFinished(Who::Main) => contract!("post-compact"),
        Step::CompactionFinished(Who::Subagent) => contract!("post-compact-subagent"),
        Step::SessionEnd => contract!("session-end"),
    })
}

/// The recorded `PreToolUse` payload of the tool that makes `call`, naming
/// what `call` names. Codex has no structured read or search tool, so it
/// never makes those calls.
fn tool(call: Call) -> Option<String> {
    Some(match call {
        Call::Read(_) | Call::Search(_) => return None,
        Call::Write(path) => with(
            recorded(RECORDED, "pre-tool-use-apply-patch"),
            &["tool_input", "command"],
            json!(format!(
                "*** Begin Patch\n*** Add File: {path}\n+ok\n*** End Patch"
            )),
        ),
        Call::Shell(command) => with(
            recorded(RECORDED, "pre-tool-use-bash"),
            &["tool_input", "command"],
            json!(command),
        ),
        // Not recorded: the recorded tool call, under the name Codex gives
        // an MCP tool, `mcp__<server>__<tool>`.
        Call::Mcp { server, tool } => with(
            &with(
                recorded(RECORDED, "pre-tool-use-bash"),
                &["tool_name"],
                json!(format!("mcp__{server}__{tool}")),
            ),
            &["tool_input"],
            input(),
        ),
        Call::Other(name) => with(
            &with(
                recorded(RECORDED, "pre-tool-use-bash"),
                &["tool_name"],
                json!(name),
            ),
            &["tool_input"],
            input(),
        ),
    })
}

/// Codex's `hookSpecificOutput`, as one line: the event's name first, then
/// the context.
fn context(event: &str, text: &str) -> String {
    format!(
        "{{\"hookSpecificOutput\":{{\"hookEventName\":\"{event}\",\"additionalContext\":\"{text}\"}}}}\n"
    )
}

/// The input of a tool whose input has no shape of its own.
fn input() -> serde_json::Value {
    serde_json::from_str(INPUT).expect("JSON")
}

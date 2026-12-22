//! How Claude Code says each step of the contract suite
//! (`provider/contract.rs`): a recorded payload where one fits, changed only
//! in what the step names, and otherwise one written from Claude Code's
//! hooks reference, in `tests/fixtures/claude-code/2.1.352/contract/`.

use serde_json::json;

use super::RECORDED;
use crate::provider::contract::{Adapter, Call, INPUT, Step, Who, recorded, source_word, with};

pub(in crate::provider) const ADAPTER: Adapter = Adapter { payload, context };

/// A payload written from the docs, by its file name without `.json`.
macro_rules! from_docs {
    ($name:literal) => {
        include_str!(concat!(
            "../../../tests/fixtures/claude-code/2.1.352/contract/",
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
        Step::SubagentStart => from_docs!("subagent-start"),
        Step::Tool(call) => tool(call),
        Step::ResponseBoundary => from_docs!("post-tool-batch"),
        // `PostToolBatch` fires once for a batch, whatever happens to the
        // request after it, and never for a compaction.
        Step::RetriedRequest | Step::CompactionRequest => return None,
        Step::ResponseFinished(Who::Main) => from_docs!("stop"),
        Step::ResponseFinished(Who::Subagent) => from_docs!("subagent-stop"),
        Step::CompactionStarting(Who::Main) => from_docs!("pre-compact"),
        Step::CompactionStarting(Who::Subagent) => from_docs!("pre-compact-subagent"),
        Step::CompactionFinished(Who::Main) => from_docs!("post-compact"),
        Step::CompactionFinished(Who::Subagent) => from_docs!("post-compact-subagent"),
        Step::SessionEnd => from_docs!("session-end"),
    })
}

/// The recorded `PreToolUse` payload of the tool that makes `call`, naming
/// what `call` names.
fn tool(call: Call) -> String {
    match call {
        Call::Read(path) => with(
            recorded(RECORDED, "pre-tool-use-read"),
            &["tool_input", "file_path"],
            json!(path),
        ),
        Call::Search(root) => with(
            recorded(RECORDED, "pre-tool-use-grep"),
            &["tool_input", "path"],
            json!(root),
        ),
        Call::Write(path) => with(
            recorded(RECORDED, "pre-tool-use-write"),
            &["tool_input", "file_path"],
            json!(path),
        ),
        Call::Shell(command) => with(
            recorded(RECORDED, "pre-tool-use-bash"),
            &["tool_input", "command"],
            json!(command),
        ),
        Call::Mcp { server, tool } => with(
            &with(
                recorded(RECORDED, "pre-tool-use-mcp"),
                &["tool_name"],
                json!(format!("mcp__{server}__{tool}")),
            ),
            &["tool_input"],
            input(),
        ),
        Call::Other(name) => with(
            &with(
                recorded(RECORDED, "pre-tool-use-unknown-tool"),
                &["tool_name"],
                json!(name),
            ),
            &["tool_input"],
            input(),
        ),
    }
}

/// Claude Code's `hookSpecificOutput`, as one line: the context first, then
/// the event's name.
fn context(event: &str, text: &str) -> String {
    format!(
        "{{\"hookSpecificOutput\":{{\"additionalContext\":\"{text}\",\"hookEventName\":\"{event}\"}}}}\n"
    )
}

/// The input of a tool whose input has no shape of its own.
fn input() -> serde_json::Value {
    serde_json::from_str(INPUT).expect("JSON")
}

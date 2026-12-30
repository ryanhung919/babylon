//! Runs Claude Code on a replayed ticket, for `babylon eval`.
//!
//! `--restricted` holds its file tools to the folder it starts in and loads
//! no settings of the owner's, no `CLAUDE.md`, hook or skill. Its shell
//! commands go through Babylon's sandbox, the one the hidden tests run in.
//! Claude Code's own is not used: it refuses to write any `.git/config`, so
//! an agent could not run tests that make a repository.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::eval::{Assignment, Ending, SHELL, Transcript};

const TOOLS: &str = "Bash,Read,Edit,Write,Glob,Grep";

/// The command that has Claude Code, at `program`, do `assignment`.
pub fn command(program: &Path, assignment: &Assignment) -> Command {
    let sandbox = assignment.sandbox;
    let mut command = Command::new(program);
    command
        .current_dir(assignment.folder)
        .env_clear()
        .envs(sandbox.environment())
        // Claude Code notes each command's folder here, from inside it.
        .env("CLAUDE_CODE_TMPDIR", sandbox.writable.join("tmp"))
        .env("CLAUDE_CODE_SHELL_PREFIX", assignment.wrapper)
        .env("CLAUDE_CODE_SHELL", SHELL)
        .args(["-p", assignment.prompt])
        .args(["--append-system-prompt", assignment.instructions])
        .args(["--model", &assignment.setup.model])
        .args(["--effort", &assignment.setup.effort])
        .args(["--max-budget-usd", &assignment.dollars.to_string()])
        .args(["--restricted", "--strict-mcp-config", "--tools", TOOLS])
        .args(["--permission-mode", "acceptEdits", "--allowedTools", "Bash"])
        .args(["--settings", &settings().to_string()])
        .args(["--output-format", "stream-json", "--verbose"])
        .arg("--no-session-persistence");
    command
}

/// Claude Code still asks about some shell commands, such as one that changes
/// `lefthook.yml`, and no one is there to answer. The sandbox holds them, so
/// all may run. A file tool that asks is refused: no sandbox holds it.
fn settings() -> Value {
    let answer = json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": { "behavior": "allow" }
        }
    });
    json!({
        "hooks": {
            "PermissionRequest": [{
                "matcher": "Bash",
                "hooks": [{ "type": "command", "command": format!("echo '{answer}'") }]
            }]
        }
    })
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    message: Option<Message>,
    subtype: Option<String>,
    #[serde(default)]
    is_error: bool,
    result: Option<String>,
    #[serde(default)]
    errors: Vec<String>,
    total_cost_usd: Option<f64>,
    #[serde(rename = "modelUsage", default)]
    models: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Value,
}

/// Reads what Claude Code printed: a JSON event a line, the last of which is
/// its result unless it was stopped. A line of another form is passed over.
pub fn transcript(printed: &[u8]) -> Transcript {
    let mut calls = BTreeSet::new();
    let mut result = None;
    for line in printed.split(|&byte| byte == b'\n') {
        let Ok(event) = serde_json::from_slice::<Event>(line) else {
            continue;
        };
        match event.kind.as_str() {
            "assistant" => {
                let content = event.message.map(|message| message.content);
                let blocks = content.as_ref().and_then(Value::as_array);
                calls.extend(
                    blocks
                        .into_iter()
                        .flatten()
                        .filter(|block| block["type"] == "tool_use")
                        .filter_map(|block| block["id"].as_str().map(str::to_string)),
                );
            }
            "result" => result = Some(event),
            _ => {}
        }
    }
    let calls = calls.len();
    let Some(result) = result else {
        let printed = String::from_utf8_lossy(printed);
        let last = printed.lines().last().unwrap_or("it printed nothing");
        return Transcript {
            ending: Ending::Problem(format!("it ended without a result: {last}")),
            cost: None,
            calls,
            models: Vec::new(),
        };
    };
    let ending = match result.subtype.as_deref() {
        Some("error_max_budget_usd") => Ending::CostLimit,
        Some("success") if !result.is_error => Ending::Done,
        _ => Ending::Problem(
            result
                .result
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| result.errors.join("; ")),
        ),
    };
    Transcript {
        ending,
        cost: result.total_cost_usd,
        calls,
        models: result.models.into_keys().collect(),
    }
}

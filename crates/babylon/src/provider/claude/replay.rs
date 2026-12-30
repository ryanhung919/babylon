//! Runs Claude Code on a replayed ticket, for `babylon eval`.
//!
//! `--restricted` holds its file tools to the folder it starts in and loads
//! no settings of the owner's, no `CLAUDE.md`, hook or skill. Its shell
//! commands are held by its own sandbox, which the settings below set up.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::eval::{Assignment, Ending, Sandbox, Transcript};

/// The folders of other sessions, below the one where Claude Code lets every
/// command write. It keeps files of its own for each command directly in it,
/// and a command that cannot write them seems to fail.
const OTHER_SESSIONS: &str = "//private/tmp/claude-*/*/**/*";

const TOOLS: &str = "Bash,Read,Edit,Write,Glob,Grep";

/// The command that has Claude Code, at `program`, do `assignment`.
pub fn command(program: &Path, assignment: &Assignment) -> Command {
    let sandbox = assignment.sandbox;
    let mut command = Command::new(program);
    command
        .current_dir(assignment.folder)
        .env_clear()
        .envs(sandbox.environment())
        .env("CLAUDE_CODE_TMPDIR", sandbox.writable.join("tmp"))
        .args(["-p", assignment.prompt])
        .args(["--append-system-prompt", assignment.instructions])
        .args(["--model", &assignment.setup.model])
        .args(["--effort", &assignment.setup.effort])
        .args(["--max-budget-usd", &assignment.dollars.to_string()])
        .args(["--restricted", "--strict-mcp-config", "--tools", TOOLS])
        .args(["--settings", &settings(sandbox).to_string()])
        .args(["--permission-mode", "acceptEdits"])
        .args(["--output-format", "stream-json", "--verbose"])
        .arg("--no-session-persistence");
    command
}

fn settings(sandbox: &Sandbox) -> Value {
    let hidden: Vec<_> = sandbox.hidden.iter().map(|path| rooted(path)).collect();
    let mut readable: Vec<_> = sandbox.readable.iter().map(|path| rooted(path)).collect();
    readable.push(rooted(&sandbox.writable));
    json!({
        "sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": true,
            "network": {
                "allowedDomains": [],
                "strictAllowlist": true,
                "allowLocalBinding": true
            },
            "filesystem": {
                "allowWrite": [rooted(&sandbox.writable)],
                "denyWrite": [OTHER_SESSIONS],
                "denyRead": hidden,
                "allowRead": readable
            }
        }
    })
}

/// An absolute path as the sandbox settings spell one: with one `/` it would
/// start at the settings' own folder.
fn rooted(path: &Path) -> String {
    format!("/{}", path.display())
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

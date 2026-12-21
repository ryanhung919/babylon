//! The Claude Code adapter (ADR 0011, 0021): the only module that knows
//! Claude's hook formats.
//!
//! It holds the hook table, turns the tools named in the JSON payload Claude
//! writes to a hook's standard input into Babylon's own [`Tool`], and turns
//! Babylon's [`Decision`] back into what Claude reads from the hook's
//! standard output. Reading the payload's envelope, the exit statuses and
//! writing the response are the mechanics every provider shares
//! ([`protocol`]). The payloads it was checked against are recorded in
//! `tests/fixtures/claude-code/`.

use std::path::PathBuf;
use std::process::ExitCode;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::protocol::{self, Envelope, Hook, Parsed, field, mcp_or_other, tool_input};
use crate::hook::{Decision, Event, HookKind, Tool};

mod fixtures;
pub mod health;
pub mod settings;
pub mod version;

pub use fixtures::RECORDED;

/// The arguments after `babylon` that Claude's managed hook entries run:
/// the provider is named, as every provider is (ADR 0021).
pub const HOOK_ARGUMENTS: &[&str] = &["hook", "claude"];

/// The hook table: every hook Babylon registers with Claude, in one place.
/// A later event is added here and nowhere else in this adapter: the
/// registration, how its payload is read and the event name its response
/// carries all come from its row.
pub const HOOKS: &[Hook] = &[
    Hook {
        event: "PreToolUse",
        matcher: Some("*"),
        kind: HookKind::Enforcement,
        timeout_seconds: Some(5),
        read: read_tool_use,
    },
    Hook {
        event: "SessionStart",
        matcher: None,
        kind: HookKind::Lifecycle,
        // Without one, a hung hook would hold up session start for
        // Claude's default of 600 seconds.
        timeout_seconds: Some(5),
        read: |cwd, _| Ok(Event::SessionStart { cwd }),
    },
];

/// Reads a hook payload against Claude's hook table: the complete standard
/// input Claude gave the hook. Never panics, whatever the input.
pub fn parse(input: &[u8]) -> Parsed {
    protocol::parse(input, HOOKS)
}

/// Ends the hook with `decision`, written as Claude reads it.
pub fn answer(decision: &Decision, hook: &Hook) -> ExitCode {
    protocol::write_answer(&response(decision, hook), hook.kind)
}

/// The complete response to `hook`'s event for `decision`, ready to write
/// to standard output in one go.
fn response(decision: &Decision, hook: &Hook) -> Vec<u8> {
    match decision {
        // Exit status 0 with nothing on standard output is Claude's "no
        // objection". It is not an approval: the call still goes through
        // Claude's own permission prompts. Printing
        // `"permissionDecision": "allow"` instead would skip them.
        Decision::Allow => Vec::new(),
        // A `SessionStart` hook adds context the model sees through
        // `hookSpecificOutput.additionalContext`; Claude Code wraps it in a
        // system reminder. Only a session start gives a notice, but the
        // event name is the row's, never written out here. Written as one
        // line of compact JSON.
        Decision::Notice(notice) => {
            let response = Response {
                hook_specific_output: SpecificOutput {
                    additional_context: notice,
                    hook_event_name: hook.event,
                },
            };
            // Writing these plain structs into memory cannot fail.
            let Ok(mut bytes) = serde_json::to_vec(&response) else {
                return Vec::new();
            };
            bytes.push(b'\n');
            bytes
        }
    }
}

/// A response as Claude reads it from a hook's standard output. Fields are
/// written in this order.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response<'a> {
    hook_specific_output: SpecificOutput<'a>,
}

/// The part of a response only one event reads, named by `hookEventName`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpecificOutput<'a> {
    /// Text the model sees, wrapped by Claude Code in a system reminder.
    additional_context: &'a str,
    hook_event_name: &'static str,
}

/// Reads a `PreToolUse` payload: which tool is about to run, and on what.
fn read_tool_use(cwd: PathBuf, envelope: &Envelope) -> Result<Event, String> {
    let name: String = field(envelope.tool_name, "tool_name")?;
    let tool = tool(name, envelope.tool_input)?;
    Ok(Event::ToolUse { cwd, tool })
}

/// `tool_input` for the tools that name one file or folder.
#[derive(Deserialize)]
struct FileInput {
    file_path: String,
}

#[derive(Deserialize)]
struct NotebookInput {
    notebook_path: String,
}

/// `Glob` and `Grep` search `path`, or the working directory without one.
#[derive(Deserialize)]
struct SearchInput {
    path: Option<String>,
}

#[derive(Deserialize)]
struct BashInput {
    command: String,
}

/// Sorts a tool call by kind and reads the arguments Babylon needs. The
/// input of an MCP tool or a tool Babylon does not know is not read.
fn tool(name: String, input: Option<&RawValue>) -> Result<Tool, String> {
    let tool = match name.as_str() {
        "Read" | "Write" | "Edit" => {
            let input: FileInput = tool_input(input, &name)?;
            Tool::File {
                paths: vec![PathBuf::from(input.file_path)],
            }
        }
        "NotebookEdit" => {
            let input: NotebookInput = tool_input(input, &name)?;
            Tool::File {
                paths: vec![PathBuf::from(input.notebook_path)],
            }
        }
        "Glob" | "Grep" => {
            let input: SearchInput = tool_input(input, &name)?;
            Tool::File {
                paths: input.path.map(PathBuf::from).into_iter().collect(),
            }
        }
        "Bash" => {
            let input: BashInput = tool_input(input, &name)?;
            Tool::Bash {
                command: input.command,
            }
        }
        _ => mcp_or_other(name),
    };
    Ok(tool)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registrations the spec asks for, written out by hand. What
    /// install writes into Claude's settings from them is in
    /// `tests/install/`.
    #[test]
    fn the_table_registers_pre_tool_use_for_every_tool_as_enforcement_and_session_start_as_lifecycle()
     {
        let table: Vec<_> = HOOKS
            .iter()
            .map(|hook| (hook.event, hook.matcher, hook.kind, hook.timeout_seconds))
            .collect();
        assert_eq!(
            table,
            [
                ("PreToolUse", Some("*"), HookKind::Enforcement, Some(5)),
                ("SessionStart", None, HookKind::Lifecycle, Some(5)),
            ]
        );
    }

    /// Claude Code's command is stated twice: the string install writes
    /// into the settings, and the arguments the self-test runs a candidate
    /// with before install activates it. If the two drifted, the self-test
    /// would pass a release on a command the settings do not hold.
    #[test]
    fn the_managed_command_is_the_stable_symlink_followed_by_exactly_the_hook_arguments() {
        // Each written by hand.
        assert_eq!(
            settings::MANAGED_COMMAND,
            "~/.local/bin/babylon hook claude"
        );
        assert_eq!(HOOK_ARGUMENTS, ["hook", "claude"]);
        // And the one in terms of the other, so neither is changed alone.
        let mut words = settings::MANAGED_COMMAND.split(' ');
        assert_eq!(words.next(), Some("~/.local/bin/babylon"));
        assert_eq!(words.collect::<Vec<_>>(), HOOK_ARGUMENTS);
    }

    /// The exact bytes a session start's notice is written as, by hand:
    /// one line of compact JSON, keys in this order, ending in a line
    /// break, with the notice's quote and line break escaped.
    #[test]
    fn a_notice_is_written_as_one_line_of_compact_json() {
        let notice = Decision::Notice("Babylon: \"x\"\nfix it".to_string());
        let session_start = HOOKS
            .iter()
            .find(|hook| hook.event == "SessionStart")
            .expect("a SessionStart row");
        assert_eq!(
            String::from_utf8(response(&notice, session_start)).expect("UTF-8"),
            "{\"hookSpecificOutput\":{\"additionalContext\":\"Babylon: \\\"x\\\"\\nfix it\",\
             \"hookEventName\":\"SessionStart\"}}\n"
        );
    }

    #[test]
    fn allowing_writes_nothing() {
        for hook in HOOKS {
            assert!(response(&Decision::Allow, hook).is_empty());
        }
    }

    /// Every row reads its own event's payload and is the row the parsed
    /// event carries, so the response names the event it answers.
    #[test]
    fn every_row_reads_its_own_payload() {
        for hook in HOOKS {
            let payload = format!(
                r#"{{"hook_event_name":"{}","cwd":"/work","tool_name":"Read","tool_input":{{"file_path":"/work/a"}}}}"#,
                hook.event
            );
            match parse(payload.as_bytes()) {
                Parsed::Event { hook: parsed, .. } => {
                    assert_eq!(parsed.event, hook.event)
                }
                _ => panic!("{} was not read", hook.event),
            }
        }
    }
}

//! The Codex hook adapter (ADR 0021): the only module that knows Codex's
//! hook formats.
//!
//! It holds the hook table, turns the tools named in the JSON payload Codex
//! writes to a hook's standard input into Babylon's own [`Tool`], and turns
//! Babylon's [`Decision`] back into what Codex reads from the hook's
//! standard output. Reading the payload's envelope, the exit statuses and
//! writing the response are the mechanics every provider shares
//! ([`protocol`]). The payloads it was checked against are recorded in
//! `tests/fixtures/codex/`, and what Codex does with a hook's answer is in
//! `docs/hooks.md` ("Observed on Codex 0.179.0").

use std::path::PathBuf;
use std::process::ExitCode;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::super::protocol::{self, Envelope, Hook, Parsed, field, mcp_or_other, tool_input};
use crate::hook::{Decision, Event, HookKind, Tool};

/// The arguments after `babylon` that Codex's managed hook entries run.
pub const HOOK_ARGUMENTS: &[&str] = &["hook", "codex"];

/// The hook table: every hook Babylon registers with Codex, in one place.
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
        // Without one, a hung hook would hold up session start for Codex's
        // default of 600 seconds.
        timeout_seconds: Some(5),
        read: |cwd, _| Ok(Event::SessionStart { cwd }),
    },
];

/// Reads a hook payload against Codex's hook table: the complete standard
/// input Codex gave the hook. Never panics, whatever the input.
pub fn parse(input: &[u8]) -> Parsed {
    protocol::parse(input, HOOKS)
}

/// Ends the hook with `decision`, written as Codex reads it.
pub fn answer(decision: &Decision, hook: &Hook) -> ExitCode {
    protocol::write_answer(&response(decision, hook), hook.kind)
}

/// The complete response to `hook`'s event for `decision`, ready to write
/// to standard output in one go.
fn response(decision: &Decision, hook: &Hook) -> Vec<u8> {
    match decision {
        // Exit status 0 with nothing on standard output is Codex's "no
        // objection", as it is Claude Code's.
        Decision::Allow => Vec::new(),
        // Codex reads a hook's JSON strictly: a key it does not know makes
        // the answer a failure. So the notice carries these two keys and no
        // other, as one line of compact JSON. The event name is the row's.
        Decision::Notice(notice) => {
            let response = Response {
                hook_specific_output: SpecificOutput {
                    hook_event_name: hook.event,
                    additional_context: notice,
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

/// A response as Codex reads it from a hook's standard output. Fields are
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
    hook_event_name: &'static str,
    /// Text the model sees, as a developer message.
    additional_context: &'a str,
}

/// Reads a `PreToolUse` payload: which tool is about to run, and on what.
fn read_tool_use(cwd: PathBuf, envelope: &Envelope) -> Result<Event, String> {
    let name: String = field(envelope.tool_name, "tool_name")?;
    let tool = tool(name, envelope.tool_input)?;
    Ok(Event::ToolUse { cwd, tool })
}

/// `tool_input` for `Bash`, the shell command, and for `apply_patch`, the
/// patch text: both are `command`.
#[derive(Deserialize)]
struct CommandInput {
    command: String,
}

/// Sorts a tool call by kind and reads the arguments Babylon needs. Codex
/// has no tool that reads or searches files: that is a shell command. The
/// input of an MCP tool or a tool Babylon does not know is not read.
fn tool(name: String, input: Option<&RawValue>) -> Result<Tool, String> {
    let tool = match name.as_str() {
        "Bash" => {
            let input: CommandInput = tool_input(input, &name)?;
            Tool::Bash {
                command: input.command,
            }
        }
        "apply_patch" => {
            let input: CommandInput = tool_input(input, &name)?;
            Tool::File {
                paths: patched_files(&input.command),
            }
        }
        _ => mcp_or_other(name),
    };
    Ok(tool)
}

/// The lines of a patch that name a file it touches: one it adds, changes
/// or deletes, and the new name of one it moves.
const FILE_LINES: [&str; 4] = [
    "*** Add File: ",
    "*** Update File: ",
    "*** Delete File: ",
    "*** Move to: ",
];

/// Every file the patch text names, as it names them: relative to the
/// working directory or absolute. Space around a line is not part of it,
/// so a file is found even where Codex would be more particular; finding
/// one too many can only bring a call into scope.
fn patched_files(patch: &str) -> Vec<PathBuf> {
    patch
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            FILE_LINES.iter().find_map(|start| line.strip_prefix(start))
        })
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registrations the spec asks for, written out by hand.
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

    /// The exact bytes a session start's notice is written as, by hand:
    /// one line of compact JSON with only the two keys Codex reads, the
    /// event's name first, and the notice's quote and line break escaped.
    #[test]
    fn a_notice_is_one_line_with_the_event_name_and_the_context_and_nothing_else() {
        let notice = Decision::Notice("Babylon: \"x\"\nfix it".to_string());
        let session_start = HOOKS
            .iter()
            .find(|hook| hook.event == "SessionStart")
            .expect("a SessionStart row");
        assert_eq!(
            String::from_utf8(response(&notice, session_start)).expect("UTF-8"),
            "{\"hookSpecificOutput\":{\"hookEventName\":\"SessionStart\",\
             \"additionalContext\":\"Babylon: \\\"x\\\"\\nfix it\"}}\n"
        );
    }

    #[test]
    fn allowing_writes_nothing() {
        for hook in HOOKS {
            assert!(response(&Decision::Allow, hook).is_empty());
        }
    }

    /// The tool of a `PreToolUse` payload for `tool` with `input`.
    fn read(tool: &str, input: &str) -> Tool {
        let payload = format!(
            r#"{{"hook_event_name":"PreToolUse","cwd":"/work","tool_name":"{tool}","tool_input":{input}}}"#
        );
        match parse(payload.as_bytes()) {
            Parsed::Event {
                event: Event::ToolUse { tool, .. },
                ..
            } => tool,
            _ => panic!("{payload} was not read as a tool call"),
        }
    }

    /// The files a patch with `text` touches.
    fn files(text: &str) -> Vec<PathBuf> {
        match read("apply_patch", &format!(r#"{{"command":"{text}"}}"#)) {
            Tool::File { paths } => paths,
            _ => panic!("the patch was not read as a file tool"),
        }
    }

    /// Every file a patch names, by each of the four lines that name one,
    /// relative or absolute, and nothing from its other lines.
    #[test]
    fn a_patch_touches_every_file_its_text_names() {
        let patch = "*** Begin Patch\\n\
                     *** Add File: notes.txt\\n+ok\\n\
                     *** Update File: src/a.rs\\n*** Move to: /elsewhere/b.rs\\n@@\\n-x\\n+y\\n\
                     *** Delete File: ../other/c.txt\\n\
                     +*** Add File: not-a-file.txt\\n\
                     *** End Patch";
        assert_eq!(
            files(patch),
            ["notes.txt", "src/a.rs", "/elsewhere/b.rs", "../other/c.txt"].map(PathBuf::from)
        );
        // Codex's own lines end in a line feed; a carriage return or
        // indentation does not hide a file.
        assert_eq!(
            files(r"*** Begin Patch\r\n  *** Add File: a.txt\r\n*** End Patch"),
            [PathBuf::from("a.txt")]
        );
        // A patch naming no file touches only the working directory.
        assert_eq!(files(r"*** Begin Patch\n*** End Patch"), [] as [PathBuf; 0]);
    }

    /// A patch whose text is missing or not a string cannot be read.
    #[test]
    fn a_patch_without_its_text_is_malformed() {
        for input in ["{}", r#"{"command":7}"#, "\"patch\""] {
            let payload = format!(
                r#"{{"hook_event_name":"PreToolUse","cwd":"/work","tool_name":"apply_patch","tool_input":{input}}}"#
            );
            assert!(
                matches!(
                    parse(payload.as_bytes()),
                    Parsed::Malformed {
                        kind: Some(HookKind::Enforcement),
                        ..
                    }
                ),
                "{input}"
            );
        }
    }

    /// A shell command, an MCP tool and any other tool are read as on
    /// Claude Code; the input of the last two is not read at all.
    #[test]
    fn bash_mcp_and_other_tools_are_read_as_on_claude_code() {
        assert!(matches!(
            read("Bash", r#"{"command":"cat README.md"}"#),
            Tool::Bash { .. }
        ));
        assert!(matches!(read("mcp__fixture__ping", "17"), Tool::Mcp { .. }));
        assert!(matches!(read("update_plan", "null"), Tool::Other { .. }));
        assert!(matches!(read("mcp__", "null"), Tool::Other { .. }));
    }
}

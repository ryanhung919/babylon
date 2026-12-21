//! The Codex hook adapter (ADR 0021): the only module that knows Codex's
//! hook formats.
//!
//! It holds the hook table and the reading table, turns the tools named
//! in the JSON payload Codex writes to a hook's standard input into
//! Babylon's own [`Tool`], and writes Babylon's [`Decision`] as Codex reads
//! it from the hook's standard output. Reading the payload's envelope, the
//! exit statuses and writing the response are the mechanics every provider
//! shares ([`protocol`]). The payloads it was checked against are recorded
//! in `tests/fixtures/codex/`, and what Codex does with a hook's answer is
//! in `docs/hooks.md` ("Observed on Codex 0.179.0").

use std::path::PathBuf;
use std::process::ExitCode;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::super::protocol::{
    self, Envelope, Hook, Parsed, Reading, check_carried, field, mcp_or_other, session_started,
    tool_input,
};
use super::declaration::CAPABILITIES;
use crate::hook::HookKind;
use crate::resolver::{Decision, EventClass, EventKind, Tool};

/// The provider's name: on the command line, and as the namespace of its
/// agents.
pub const NAMESPACE: &str = "codex";

/// The arguments after `babylon` that Codex's managed hook entries run.
pub const HOOK_ARGUMENTS: &[&str] = &["hook", NAMESPACE];

/// The hook table: every hook Babylon registers with Codex, which is what
/// install writes. Each has a row of the same kind in [`READINGS`]. On
/// Codex each new registration needs the owner's trust approval (ADR 0021).
pub const HOOKS: &[Hook] = &[
    Hook {
        event: "PreToolUse",
        matcher: Some("*"),
        kind: HookKind::Enforcement,
        timeout_seconds: Some(5),
    },
    Hook {
        event: "SessionStart",
        matcher: None,
        kind: HookKind::Lifecycle,
        // Without one, a hung hook would hold up session start for Codex's
        // default of 600 seconds.
        timeout_seconds: Some(5),
    },
];

/// The reading table: every Codex event Babylon reads, and how. An event
/// is read here before it is registered in [`HOOKS`]; the event name its
/// response carries comes from its row.
pub const READINGS: &[Reading] = &[
    Reading {
        event: "PreToolUse",
        kind: HookKind::Enforcement,
        read: read_tool_use,
    },
    Reading {
        event: "SessionStart",
        kind: HookKind::Lifecycle,
        read: session_started,
    },
];

/// Reads a hook payload against Codex's reading table: the complete
/// standard input Codex gave the hook. Never panics, whatever the input.
pub fn parse(input: &[u8]) -> Parsed {
    protocol::parse(input, NAMESPACE, READINGS)
}

/// Ends the hook with `decision` on an event of class `event`, read by
/// `reading`, written as Codex reads it. Refuses, writing nothing, a
/// decision [`CAPABILITIES`] says the event cannot carry.
pub fn answer(
    decision: &Decision,
    event: EventClass,
    reading: &Reading,
) -> Result<ExitCode, String> {
    let response = response(decision, event, reading)?;
    Ok(protocol::write_answer(&response, reading.kind))
}

/// The complete response to `reading`'s event for `decision`, ready to
/// write to standard output in one go.
fn response(decision: &Decision, event: EventClass, reading: &Reading) -> Result<Vec<u8>, String> {
    check_carried(&CAPABILITIES, event, decision)?;
    let output = match decision {
        // Exit status 0 with nothing on standard output is Codex's "no
        // objection", as it is Claude Code's.
        Decision::Allow => return Ok(Vec::new()),
        // Text the model sees as a developer message: on a tool call,
        // before the call's output (facts B2).
        Decision::AllowWithContext(text) | Decision::Notice(text) => SpecificOutput {
            additional_context: Some(text),
            ..SpecificOutput::of(reading)
        },
        // A denial with its reason, which the model reads as the call's
        // output (facts B2). Without a reason Codex reads it as a failure.
        Decision::Refuse(reason) => SpecificOutput {
            permission_decision: Some("deny"),
            permission_decision_reason: Some(reason),
            ..SpecificOutput::of(reading)
        },
    };
    // Codex reads a hook's JSON strictly: a key it does not know makes the
    // answer a failure. So the response carries only the keys the decision
    // needs, as one line of compact JSON. Writing these plain structs into
    // memory cannot fail.
    let Ok(mut bytes) = serde_json::to_vec(&Response {
        hook_specific_output: output,
    }) else {
        return Ok(Vec::new());
    };
    bytes.push(b'\n');
    Ok(bytes)
}

/// A response as Codex reads it from a hook's standard output. Fields are
/// written in this order.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response<'a> {
    hook_specific_output: SpecificOutput<'a>,
}

/// The part of a response only one event reads, named by `hookEventName`.
/// A key with no value is left out.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpecificOutput<'a> {
    /// The row's event name, never written out here.
    hook_event_name: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    permission_decision: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    permission_decision_reason: Option<&'a str>,
    /// Text the model sees, as a developer message.
    #[serde(skip_serializing_if = "Option::is_none")]
    additional_context: Option<&'a str>,
}

impl SpecificOutput<'_> {
    /// An output for `reading`'s event that says nothing yet.
    fn of(reading: &Reading) -> Self {
        SpecificOutput {
            hook_event_name: reading.event,
            permission_decision: None,
            permission_decision_reason: None,
            additional_context: None,
        }
    }
}

/// Reads a `PreToolUse` payload: which tool is about to run, and on what.
fn read_tool_use(envelope: &Envelope) -> Result<EventKind, String> {
    let name: String = field(envelope.tool_name, "tool_name")?;
    let tool = tool(name, envelope.tool_input)?;
    Ok(EventKind::ToolUse { tool })
}

/// `tool_input` for `Bash`: the shell command.
#[derive(Deserialize)]
struct CommandInput {
    command: String,
}

/// `tool_input` for `apply_patch`: the patch text is `command`, read
/// straight into the files it touches.
#[derive(Deserialize)]
struct PatchInput {
    command: PatchedFiles,
}

/// Sorts a tool call into its class and reads the arguments Babylon needs.
/// Codex has no tool that reads or searches files: that is a shell
/// command. The input of an MCP tool or a tool Babylon does not know is not
/// read.
fn tool(name: String, input: Option<&RawValue>) -> Result<Tool, String> {
    let tool = match name.as_str() {
        "Bash" => {
            let input: CommandInput = tool_input(input, &name)?;
            Tool::Shell {
                command: input.command,
            }
        }
        "apply_patch" => {
            let input: PatchInput = tool_input(input, &name)?;
            Tool::Write {
                paths: input.command.0,
            }
        }
        _ => mcp_or_other(name),
    };
    Ok(tool)
}

/// The files a patch touches, read from its text where the JSON parser
/// holds it. A patch can be tens of megabytes, and its text always has
/// escapes (`\n`), so it cannot be borrowed from the payload: the parser
/// decodes it once, and this reads that copy instead of taking another.
struct PatchedFiles(Vec<PathBuf>);

impl<'de> Deserialize<'de> for PatchedFiles {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(PatchedFiles(Vec::new()))
    }
}

impl serde::de::Visitor<'_> for PatchedFiles {
    type Value = PatchedFiles;

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("the patch text")
    }

    fn visit_str<E: serde::de::Error>(self, patch: &str) -> Result<Self::Value, E> {
        Ok(PatchedFiles(patched_files(patch)))
    }
}

/// The line that starts a change to a file.
const UPDATE_FILE: &str = "*** Update File: ";

/// The line that gives a changed file its new name.
const MOVE_TO: &str = "*** Move to: ";

/// The lines that start adding a file and deleting one.
const ADD_OR_DELETE_FILE: [&str; 2] = ["*** Add File: ", "*** Delete File: "];

/// Every file the patch text names, as it names them: relative to the
/// working directory or absolute. A line is read as Codex 0.179.0's parser
/// reads it (`streaming_parser.rs`): inside a change, a line starting with
/// a space is the file's own text, so there a marker counts only at the
/// start of the line; elsewhere space before it is ignored. Space after a
/// line is never part of it, and the path is the rest of the line after
/// the marker, kept as it is. A `*** Move to: ` line counts wherever it
/// stands, though Codex refuses a patch with one anywhere but straight
/// after `*** Update File: `: one file too many only brings a call into
/// scope.
fn patched_files(patch: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut in_change = false;
    for line in patch.lines() {
        let line = if in_change {
            line.trim_end()
        } else {
            line.trim()
        };
        if let Some(path) = line.strip_prefix(UPDATE_FILE) {
            files.push(PathBuf::from(path));
            in_change = true;
        } else if let Some(path) = line.strip_prefix(MOVE_TO) {
            files.push(PathBuf::from(path));
        } else if let Some(path) = ADD_OR_DELETE_FILE
            .iter()
            .find_map(|marker| line.strip_prefix(marker))
        {
            files.push(PathBuf::from(path));
            in_change = false;
        }
    }
    files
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

    /// The reading row of `event`.
    fn row(event: &str) -> &'static Reading {
        READINGS
            .iter()
            .find(|reading| reading.event == event)
            .expect("a reading row")
    }

    /// `decision`'s response on an event of `class`, read by the row of
    /// `event`, as text.
    fn written(decision: &Decision, class: EventClass, event: &str) -> Result<String, String> {
        response(decision, class, row(event)).map(|bytes| String::from_utf8(bytes).expect("UTF-8"))
    }

    /// The exact bytes a session start's notice is written as, by hand:
    /// one line of compact JSON with only the two keys Codex reads, the
    /// event's name first, and the notice's quote and line break escaped.
    #[test]
    fn a_notice_is_one_line_with_the_event_name_and_the_context_and_nothing_else() {
        let notice = Decision::Notice("Babylon: \"x\"\nfix it".to_string());
        assert_eq!(
            written(&notice, EventClass::SessionStarted, "SessionStart"),
            Ok(
                "{\"hookSpecificOutput\":{\"hookEventName\":\"SessionStart\",\
                \"additionalContext\":\"Babylon: \\\"x\\\"\\nfix it\"}}\n"
                    .to_string()
            )
        );
    }

    /// Context on a tool call is `additionalContext` alone; a refusal is a
    /// denial with its reason (facts B2). Each written out by hand, with
    /// no key Codex does not read.
    #[test]
    fn context_and_a_refusal_on_a_tool_call_are_written_as_codex_reads_them() {
        assert_eq!(
            written(
                &Decision::AllowWithContext("chain \"a\"".to_string()),
                EventClass::ToolUse,
                "PreToolUse"
            ),
            Ok("{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\
                \"additionalContext\":\"chain \\\"a\\\"\"}}\n"
                .to_string())
        );
        assert_eq!(
            written(
                &Decision::Refuse("read the chain\nfirst".to_string()),
                EventClass::ToolUse,
                "PreToolUse"
            ),
            Ok("{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\
                \"permissionDecision\":\"deny\",\
                \"permissionDecisionReason\":\"read the chain\\nfirst\"}}\n"
                .to_string())
        );
    }

    #[test]
    fn allowing_writes_nothing() {
        for (class, event) in [
            (EventClass::ToolUse, "PreToolUse"),
            (EventClass::SessionStarted, "SessionStart"),
        ] {
            assert_eq!(written(&Decision::Allow, class, event), Ok(String::new()));
        }
    }

    /// A decision the declaration says an event cannot carry is refused,
    /// with nothing written. On Codex a subagent start and a response
    /// boundary carry an allow only.
    #[test]
    fn a_decision_the_event_cannot_carry_is_refused() {
        let text = || "text".to_string();
        for (decision, class) in [
            (Decision::Notice(text()), EventClass::SubagentStarted),
            (Decision::Notice(text()), EventClass::ResponseBoundary),
            (
                Decision::AllowWithContext(text()),
                EventClass::SessionStarted,
            ),
            (Decision::Refuse(text()), EventClass::SessionStarted),
            (Decision::Notice(text()), EventClass::ToolUse),
        ] {
            let refused = response(&decision, class, row("SessionStart"));
            assert!(refused.is_err(), "{decision:?} on {class:?}: {refused:?}");
        }
        assert_eq!(
            response(
                &Decision::Notice(text()),
                EventClass::ResponseBoundary,
                row("SessionStart")
            ),
            Err(
                "it was asked to answer a response boundary with a notice, which that event \
                 cannot carry"
                    .to_string()
            )
        );
    }

    /// The tool of a `PreToolUse` payload for `tool` with `input`.
    fn read(tool: &str, input: &str) -> Tool {
        let payload = format!(
            r#"{{"hook_event_name":"PreToolUse","cwd":"/work","tool_name":"{tool}","tool_input":{input}}}"#
        );
        match parse(payload.as_bytes()) {
            Parsed::Event {
                event:
                    crate::resolver::Event {
                        kind: EventKind::ToolUse { tool },
                        ..
                    },
                ..
            } => tool,
            _ => panic!("{payload} was not read as a tool call"),
        }
    }

    /// The files a patch with `text` touches.
    fn files(text: &str) -> Vec<PathBuf> {
        match read("apply_patch", &format!(r#"{{"command":"{text}"}}"#)) {
            Tool::Write { paths } => paths,
            _ => panic!("the patch was not read as a write"),
        }
    }

    /// Every file a patch names, by each of the four lines that name one,
    /// relative or absolute, and nothing from its other lines: an added
    /// line, or a context line (one space, then the file's own text) inside
    /// a change, as Codex reads them.
    #[test]
    fn a_patch_touches_every_file_its_text_names() {
        let patch = "*** Begin Patch\\n\
                     *** Add File: notes.txt\\n+ok\\n\
                     *** Update File: src/a.rs\\n*** Move to: /elsewhere/b.rs\\n@@\\n-x\\n+y\\n \
                     *** Update File: context.rs\\n\
                     *** Update File: d.rs\\n *** Move to: context-move.rs\\n@@\\n-x\\n+y\\n\
                     *** Delete File: ../other/c.txt\\n\
                     +*** Add File: not-a-file.txt\\n\
                     *** End Patch";
        assert_eq!(
            files(patch),
            [
                "notes.txt",
                "src/a.rs",
                "/elsewhere/b.rs",
                "d.rs",
                "../other/c.txt"
            ]
            .map(PathBuf::from)
        );
        // Codex's own lines end in a line feed; a carriage return or space
        // after a line does not hide a file, nor indentation outside a
        // change.
        assert_eq!(
            files(concat!(
                r"*** Begin Patch\r\n  *** Add File: a.txt\r\n+x\r\n",
                r"*** Update File: b.txt\r\n@@\r\n-x\r\n+y\r\n*** Delete File: c.txt \r\n",
                r"*** End Patch"
            )),
            ["a.txt", "b.txt", "c.txt"].map(PathBuf::from)
        );
        // The path is the rest of the line after the marker's one space, as
        // Codex keeps it: a second space is part of the file's name.
        assert_eq!(
            files(r"*** Begin Patch\n*** Add File:  spaced.txt\n+x\n*** End Patch"),
            [PathBuf::from(" spaced.txt")]
        );
        // A change ends at the next file that is added or deleted, so an
        // indented marker after one names a file again.
        assert_eq!(
            files(concat!(
                r"*** Begin Patch\n*** Update File: a.txt\n@@\n-x\n+y\n",
                r"*** Delete File: b.txt\n  *** Add File: c.txt\n+x\n",
                r"*** Update File: d.txt\n@@\n-x\n+y\n",
                r"*** Add File: e.txt\n+x\n  *** Delete File: f.txt\n*** End Patch"
            )),
            ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"].map(PathBuf::from)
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
            Tool::Shell { .. }
        ));
        assert!(matches!(read("mcp__fixture__ping", "17"), Tool::Mcp { .. }));
        assert!(matches!(read("update_plan", "null"), Tool::Other { .. }));
        assert!(matches!(read("mcp__", "null"), Tool::Other { .. }));
    }
}

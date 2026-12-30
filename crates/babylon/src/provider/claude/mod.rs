//! The Claude Code adapter (ADR 0011, 0021): the only module that knows
//! Claude's hook formats.
//!
//! It holds the hook table and the reading table, turns the tools named
//! in the JSON payload Claude writes to a hook's standard input into
//! Babylon's own [`Tool`], and writes text for the model as Claude reads
//! it from the hook's standard output. It declares what Claude's
//! hooks can do and which instruction files Claude loads by itself
//! ([`declaration`]). Reading the payload's envelope, the exit statuses and
//! writing the response are the mechanics every provider shares
//! ([`protocol`]). The payloads it was checked against are recorded in
//! `tests/fixtures/claude-code/`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::protocol::{
    self, Ending, Envelope, Hook, Parsed, Reading, Response, compaction_finished,
    compaction_starting, field, mcp_or_other, receipt, response_boundary, response_finished,
    session_ended, session_started, subagent_started, tool_input,
};
use crate::hook::HookKind;
use crate::resolver::{Decision, EventClass, EventKind, Tool};

#[cfg(test)]
pub(super) mod contract;
mod declaration;
mod fixtures;
pub mod health;
mod prices;
pub mod replay;
pub mod session_logs;
pub mod settings;
pub mod version;

#[cfg(test)]
pub use declaration::InstructionFiles;
pub use declaration::{CAPABILITIES, dialect};
pub use fixtures::RECORDED;

/// The provider's name: on the command line, and as the namespace of its
/// agents.
pub const NAMESPACE: &str = "claude";

/// The folder Claude Code reads the owner's own skills from. It follows a
/// symlink there to a folder elsewhere.
pub fn skill_folder(home: &Path) -> PathBuf {
    home.join(".claude/skills")
}

/// Where Claude Code copies the skills of the owner's account, below the home
/// directory.
pub const DOWNLOADED_SKILLS: [&str; 2] = [".claude/skills/synced", ".agents/skills/synced"];

/// Where Claude Code reads the Markdown it gives agents, below the home
/// directory and below a repository.
pub const OWN_PROMPTS: &[&str] = &[
    ".claude/CLAUDE.md",
    ".claude/rules",
    ".claude/skills",
    ".claude/agents",
    ".claude/commands",
];
pub const REPOSITORY_PROMPTS: &[&str] = &[
    "CLAUDE.md",
    "CLAUDE.local.md",
    ".claude/CLAUDE.md",
    ".claude/rules",
    ".claude/skills",
    ".claude/agents",
    ".claude/commands",
];

/// The arguments after `babylon` that Claude's managed hook entries run:
/// the provider is named, as every provider is (ADR 0021).
pub const HOOK_ARGUMENTS: &[&str] = &["hook", NAMESPACE];

/// The hook table: every hook Babylon registers with Claude, which is what
/// install writes. Each has a row of the same kind in [`READINGS`].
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
        // Without one, a hung hook would hold up session start for
        // Claude's default of 600 seconds.
        timeout_seconds: Some(5),
    },
    Hook {
        event: "SessionEnd",
        matcher: None,
        kind: HookKind::Lifecycle,
        // Without one, Claude allows 1.5 seconds for a session's end, and
        // the hook waits up to 1 for a lock.
        timeout_seconds: Some(5),
    },
    // The response boundary (ADR 0002). Claude acts on a hook that exits 2
    // on either: it ends the turn at `PostToolBatch` and goes on working at
    // `Stop`. So both fail open, and neither takes a matcher.
    Hook {
        event: "PostToolBatch",
        matcher: None,
        kind: HookKind::Lifecycle,
        timeout_seconds: Some(5),
    },
    Hook {
        event: "Stop",
        matcher: None,
        kind: HookKind::Lifecycle,
        timeout_seconds: Some(5),
    },
];

/// The reading table: every Claude event Babylon reads, and how. An event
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
    // The payloads of the events below are in
    // `tests/fixtures/claude-code/2.1.352/contract/`. One that is not in
    // `HOOKS` is read and not registered (ADR 0022).
    Reading {
        event: "SubagentStart",
        kind: HookKind::Lifecycle,
        read: subagent_started,
    },
    Reading {
        event: "PostToolBatch",
        kind: HookKind::Lifecycle,
        read: response_boundary,
    },
    Reading {
        event: "Stop",
        kind: HookKind::Lifecycle,
        read: response_finished,
    },
    Reading {
        event: "SubagentStop",
        kind: HookKind::Lifecycle,
        read: response_finished,
    },
    Reading {
        event: "PreCompact",
        kind: HookKind::Lifecycle,
        read: compaction_starting,
    },
    Reading {
        event: "PostCompact",
        kind: HookKind::Lifecycle,
        read: compaction_finished,
    },
    Reading {
        event: "SessionEnd",
        kind: HookKind::Lifecycle,
        read: session_ended,
    },
];

/// The lifecycle events whose entry stays silent when its payload is cut
/// short, because exit status 2 there makes Claude do something:
/// end the turn, go on working, or not compact ("Exit code 2 behavior per
/// event" in Claude Code's hooks reference).
const SILENCED: &[&str] = &["PostToolBatch", "Stop", "SubagentStop", "PreCompact"];

/// Reads a hook payload against Claude's reading table: the complete
/// standard input Claude gave the hook. Never panics, whatever the input.
pub fn parse(input: &[u8]) -> Parsed {
    protocol::parse(input, NAMESPACE, READINGS, SILENCED, receipts)
}

/// A tool call's receipt is its `tool_use_id`. `PostToolBatch` lists every
/// call of the batch, a blocked one too, by that id (Claude Code's hooks
/// reference). A list with an entry that names no call says nothing.
fn receipts(envelope: &Envelope) -> Vec<String> {
    #[derive(Deserialize)]
    struct Called<'a> {
        #[serde(borrow)]
        tool_use_id: Option<&'a RawValue>,
    }
    let Some(calls) = envelope.tool_calls() else {
        return receipt(envelope.tool_use_id()).into_iter().collect();
    };
    let calls: Vec<Called> = serde_json::from_str(calls.get()).unwrap_or_default();
    calls
        .iter()
        .map(|call| receipt(call.tool_use_id))
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// Ends the hook with `decision` on an event of class `event`, read by
/// `reading`, written as Claude reads it. Refuses, writing nothing, a
/// decision [`CAPABILITIES`] says the event cannot carry.
pub fn answer(decision: &Decision, event: EventClass, reading: &Reading) -> Result<Ending, String> {
    let response = response(decision, event, reading)?;
    Ok(protocol::end(response, reading.kind))
}

/// How the hook ends on `reading`'s event for `decision`: the mechanics
/// every provider shares, with Claude's format for text the model sees.
fn response<'a>(
    decision: &'a Decision,
    event: EventClass,
    reading: &Reading,
) -> Result<Response<'a>, String> {
    protocol::response(&CAPABILITIES, decision, event, reading, context)
}

/// The complete response that gives the model `text` on `reading`'s
/// event, ready to write to standard output in one go.
/// `hookSpecificOutput.additionalContext` is text the model sees; Claude
/// Code wraps it in a system reminder. On a tool call it is read beside the
/// result, without approving the call: printing
/// `"permissionDecision": "allow"` would skip Claude's own permission
/// prompts.
fn context(text: &str, reading: &Reading) -> Vec<u8> {
    let output = SpecificOutput {
        additional_context: text,
        hook_event_name: reading.event,
    };
    // Writing these plain structs into memory cannot fail.
    let Ok(mut bytes) = serde_json::to_vec(&Output {
        hook_specific_output: output,
    }) else {
        return Vec::new();
    };
    bytes.push(b'\n');
    bytes
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Output<'a> {
    hook_specific_output: SpecificOutput<'a>,
}

/// The part of a response only one event reads, named by `hookEventName`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SpecificOutput<'a> {
    /// Text the model sees, wrapped by Claude Code in a system reminder.
    additional_context: &'a str,
    /// The row's event name, never written out here.
    hook_event_name: &'static str,
}

/// Reads a `PreToolUse` payload: which tool is about to run, and on what.
fn read_tool_use(envelope: &Envelope) -> Result<Option<EventKind>, String> {
    let name: String = field(envelope.tool_name, "tool_name")?;
    let tool = tool(name, envelope.tool_input)?;
    Ok(Some(EventKind::ToolUse { tool }))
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

/// Sorts a tool call into its class and reads the arguments Babylon needs.
/// Of an MCP tool or a tool Babylon does not know, only the strings of the
/// input are read.
fn tool(name: String, input: Option<&RawValue>) -> Result<Tool, String> {
    let tool = match name.as_str() {
        "Read" => {
            let input: FileInput = tool_input(input, &name)?;
            Tool::Read {
                path: PathBuf::from(input.file_path),
            }
        }
        "Write" | "Edit" => {
            let input: FileInput = tool_input(input, &name)?;
            Tool::Write {
                paths: vec![PathBuf::from(input.file_path)],
            }
        }
        "NotebookEdit" => {
            let input: NotebookInput = tool_input(input, &name)?;
            Tool::Write {
                paths: vec![PathBuf::from(input.notebook_path)],
            }
        }
        "Glob" | "Grep" => {
            let input: SearchInput = tool_input(input, &name)?;
            Tool::Search {
                root: input.path.map(PathBuf::from),
            }
        }
        "Bash" => {
            let input: BashInput = tool_input(input, &name)?;
            Tool::Shell {
                command: input.command,
            }
        }
        _ => mcp_or_other(name, input),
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
    fn the_table_registers_pre_tool_use_for_every_tool_as_enforcement_and_every_other_event_as_lifecycle()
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
                ("SessionEnd", None, HookKind::Lifecycle, Some(5)),
                ("PostToolBatch", None, HookKind::Lifecycle, Some(5)),
                ("Stop", None, HookKind::Lifecycle, Some(5)),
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

    /// Exit status 2 makes Claude act on these events, so a payload cut short
    /// after it named one is let through. Written by hand.
    #[test]
    fn a_payload_cut_short_after_it_named_an_event_claude_acts_on_is_a_lifecycle_failure() {
        for (event, kind) in [
            ("PostToolBatch", Some(HookKind::Lifecycle)),
            ("Stop", Some(HookKind::Lifecycle)),
            ("SubagentStop", Some(HookKind::Lifecycle)),
            ("PreCompact", Some(HookKind::Lifecycle)),
            ("PreToolUse", None),
            ("SessionStart", None),
        ] {
            protocol::damaged_payloads_are_read_as(parse, event, kind);
        }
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
        match response(decision, class, row(event))? {
            Response::Write(bytes) => Ok(String::from_utf8(bytes).expect("UTF-8")),
            other => panic!("{decision:?} on {event} is not written: {other:?}"),
        }
    }

    /// The exact bytes a session start's notice is written as, by hand:
    /// one line of compact JSON, keys in this order, ending in a line
    /// break, with the notice's quote and line break escaped.
    #[test]
    fn a_notice_is_written_as_one_line_of_compact_json() {
        let notice = Decision::Notice("Babylon: \"x\"\nfix it".to_string());
        assert_eq!(
            written(&notice, EventClass::SessionStarted, "SessionStart"),
            Ok(
                "{\"hookSpecificOutput\":{\"additionalContext\":\"Babylon: \\\"x\\\"\\nfix it\",\
                \"hookEventName\":\"SessionStart\"}}\n"
                    .to_string()
            )
        );
    }

    /// Context on a tool call is `additionalContext` with no permission
    /// decision, so Claude's own permission prompts still run; a refusal
    /// blocks through exit status 2 with its reason on standard error.
    /// Each written out by hand.
    #[test]
    fn context_on_a_tool_call_is_written_as_claude_reads_it_and_a_refusal_blocks() {
        assert_eq!(
            written(
                &Decision::AllowWithContext("chain \"a\"".to_string()),
                EventClass::ToolUse,
                "PreToolUse"
            ),
            Ok(
                "{\"hookSpecificOutput\":{\"additionalContext\":\"chain \\\"a\\\"\",\
                \"hookEventName\":\"PreToolUse\"}}\n"
                    .to_string()
            )
        );
        let refusal = Decision::Refuse("read the chain\nfirst".to_string());
        assert_eq!(
            response(&refusal, EventClass::ToolUse, row("PreToolUse")),
            Ok(Response::Block("read the chain\nfirst"))
        );
    }

    #[test]
    fn allowing_writes_nothing() {
        for (class, event) in [
            (EventClass::ToolUse, "PreToolUse"),
            (EventClass::SessionStarted, "SessionStart"),
        ] {
            assert_eq!(
                response(&Decision::Allow, class, row(event)),
                Ok(Response::Silent)
            );
        }
    }

    /// A decision the declaration says an event cannot carry is refused,
    /// with nothing written: context or a refusal at session start, a
    /// notice on a tool call, anything but an allow on a finished response.
    #[test]
    fn a_decision_the_event_cannot_carry_is_refused() {
        let text = || "text".to_string();
        for (decision, class) in [
            (
                Decision::AllowWithContext(text()),
                EventClass::SessionStarted,
            ),
            (Decision::Refuse(text()), EventClass::SessionStarted),
            (Decision::Notice(text()), EventClass::ToolUse),
            (Decision::Notice(text()), EventClass::ResponseFinished),
            (Decision::Refuse(text()), EventClass::SubagentStarted),
        ] {
            let refused = response(&decision, class, row("SessionStart"));
            assert!(refused.is_err(), "{decision:?} on {class:?}: {refused:?}");
        }
        assert_eq!(
            response(
                &Decision::Refuse(text()),
                EventClass::SessionStarted,
                row("SessionStart")
            ),
            Err(
                "it was asked to answer a session start with a refusal, which that event cannot \
                 carry"
                    .to_string()
            )
        );
    }

    /// Every row reads its own event's payload and is the row the parsed
    /// event carries, so the response names the event it answers.
    #[test]
    fn every_row_reads_its_own_payload() {
        for reading in READINGS {
            let payload = format!(
                r#"{{"session_id":"s","hook_event_name":"{}","cwd":"/work","tool_name":"Read","tool_input":{{"file_path":"/work/a"}}}}"#,
                reading.event
            );
            match parse(payload.as_bytes()) {
                Parsed::Event {
                    reading: parsed, ..
                } => {
                    assert_eq!(parsed.event, reading.event)
                }
                _ => panic!("{} was not read", reading.event),
            }
        }
    }

    /// The receipts of `event` with `fields`. The payload is never
    /// malformed because of them.
    fn receipts_of(event: &str, fields: &str) -> Vec<String> {
        let payload = format!(
            r#"{{"session_id":"s","hook_event_name":"{event}","cwd":"/work","tool_name":"X"{fields}}}"#
        );
        match parse(payload.as_bytes()) {
            Parsed::Event { event, .. } => event.receipts,
            _ => panic!("{payload} was not read"),
        }
    }

    /// A call's receipt is its id, and a batch's are the ids of all its
    /// calls. Anything Babylon cannot read whole says nothing.
    #[test]
    fn receipts_are_the_ids_of_the_calls_or_nothing() {
        assert_eq!(receipts_of("PreToolUse", r#","tool_use_id":"a""#), ["a"]);
        let long = format!(r#","tool_use_id":"{}""#, "x".repeat(129));
        for fields in [
            "",
            r#","tool_use_id":7"#,
            r#","tool_use_id":"""#,
            r#","tool_use_id":"a","tool_use_id":"b""#,
            &long,
        ] {
            assert!(receipts_of("PreToolUse", fields).is_empty(), "{fields}");
        }
        let batch = |calls: &str| {
            let calls = format!(r#","tool_use_id":"own","tool_calls":{calls}"#);
            receipts_of("PostToolBatch", &calls)
        };
        assert_eq!(
            batch(
                r#"[{"tool_use_id":"a","tool_response":"x"},{"tool_name":"Y","tool_use_id":"b"}]"#
            ),
            ["a", "b"]
        );
        for calls in [
            "[]",
            "null",
            "7",
            r#"{"tool_use_id":"a"}"#,
            r#"["a"]"#,
            r#"[{"tool_use_id":"a"},{}]"#,
            r#"[{"tool_use_id":"a"},{"tool_use_id":7}]"#,
            r#"[{"tool_use_id":"a","tool_use_id":"b"}]"#,
        ] {
            assert!(batch(calls).is_empty(), "{calls}");
        }
    }

    /// The tool of a `PreToolUse` payload for `tool` with `input`.
    fn read(tool: &str, input: &str) -> Tool {
        let payload = format!(
            r#"{{"session_id":"s","hook_event_name":"PreToolUse","cwd":"/work","tool_name":"{tool}","tool_input":{input}}}"#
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

    /// Each of Claude's file tools is sorted into its class, with the path
    /// it names: `Read` reads, `Glob` and `Grep` search, the rest write.
    #[test]
    fn each_file_tool_is_sorted_into_its_class() {
        let path = || PathBuf::from("/work/a");
        assert!(matches!(read("Read", r#"{"file_path":"/work/a"}"#),
            Tool::Read { path: p } if p == path()));
        for tool in ["Write", "Edit"] {
            assert!(matches!(read(tool, r#"{"file_path":"/work/a"}"#),
                Tool::Write { paths } if paths == [path()]));
        }
        assert!(
            matches!(read("NotebookEdit", r#"{"notebook_path":"/work/a"}"#),
            Tool::Write { paths } if paths == [path()])
        );
        assert!(
            matches!(read("Glob", r#"{"pattern":"*","path":"/work/a"}"#),
            Tool::Search { root: Some(p) } if p == path())
        );
        assert!(matches!(
            read("Grep", r#"{"pattern":"x"}"#),
            Tool::Search { root: None }
        ));
        assert!(matches!(
            read("Bash", r#"{"command":"ls"}"#),
            Tool::Shell { .. }
        ));
    }
}

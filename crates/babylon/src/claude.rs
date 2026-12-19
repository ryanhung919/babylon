//! The Claude Code adapter (ADR 0011): the only module that knows Claude's
//! hook formats.
//!
//! It holds the hook table, turns the JSON payload Claude writes to a hook's
//! standard input into Babylon's own [`Event`], and turns Babylon's
//! [`Decision`] back into what Claude reads from the hook's standard output.
//! The payloads it was checked against are recorded in
//! `tests/fixtures/claude-code/`.
//!
//! It also knows how a hook ends in Claude's protocol. Exit status 0 with
//! nothing written is "no objection". Exit status 2 blocks the operation an
//! enforcement hook guards, whatever the registration says, and Claude
//! hands what the hook wrote to standard error to the agent as the reason.
//! Any other non-zero status is a failure that never blocks by itself.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::hook::{Decision, Event, HookKind, Tool};

pub mod settings;

/// One hook registration in Claude's settings. Every registration runs the
/// same command, `babylon hook`; the event is read from the payload.
pub struct Hook {
    /// Claude's name for the event.
    pub event: &'static str,
    /// Which tools (or, for `SessionStart`, which ways of starting) it fires
    /// for. `"*"` means all of them; `None` writes no matcher, which also
    /// means all.
    pub matcher: Option<&'static str>,
    /// An enforcement hook is registered with `"onFailure": "block"`, so
    /// that Claude blocks the operation when the hook fails (ADR 0005).
    pub kind: HookKind,
    /// How long Claude waits before treating the hook as failed. `None`
    /// keeps Claude's default.
    pub timeout_seconds: Option<u32>,
    /// Builds Babylon's event from the payload, given its working
    /// directory, already read.
    read: fn(PathBuf, &Envelope) -> Result<Event, String>,
}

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

/// The exit status Claude reads as "block this operation".
const BLOCK: u8 = 2;

/// Ends the hook by blocking the operation, with `reason` for the agent.
pub fn block(reason: &str) -> ExitCode {
    eprintln!("babylon hook: {reason}");
    ExitCode::from(BLOCK)
}

/// Ends the hook with no objection and nothing to say. Used for an
/// operation outside Babylon's scope, an unregistered event, and a
/// lifecycle hook failing open.
pub fn silent() -> ExitCode {
    ExitCode::SUCCESS
}

/// Ends the hook with `decision`. The whole response exists before its
/// first byte is written, so a failure part-way through can never leave
/// half of it on standard output. A response that cannot be written blocks
/// an enforcement event; on a lifecycle event it exits 1, which is non-zero
/// (so whatever did reach standard output is not taken as an answer) but
/// never blocks.
pub fn answer(decision: &Decision, hook: &Hook) -> ExitCode {
    let response = response(decision, hook);
    // With nothing to say, exit status 0 alone is the answer, and standard
    // output is not touched.
    let written = if response.is_empty() {
        Ok(())
    } else {
        write_whole(&response)
    };
    match (written, hook.kind) {
        (Ok(()), _) => ExitCode::SUCCESS,
        (Err(error), HookKind::Enforcement) => block(&format!(
            "Babylon blocked this operation because it cannot write its answer: {error}"
        )),
        (Err(error), HookKind::Lifecycle) => {
            eprintln!("babylon hook: cannot write the answer to standard output: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Writes all of `response` to standard output, or says why it could not.
fn write_whole(response: &[u8]) -> io::Result<()> {
    if stdout_was_closed() {
        return Err(io::Error::other("it was closed when the hook started"));
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(response)?;
    stdout.flush()
}

/// Whether this program was started with standard output closed, so that
/// nobody can receive what is written to it.
///
/// A write would not show it. When a standard stream is closed at startup,
/// Rust's runtime opens the null device in its place, for reading and
/// writing, so that a file opened later cannot land on the stream's number
/// and be written to by mistake. Every write then succeeds and reaches
/// nobody. So this looks at what standard output is: the null device, open
/// for reading too, is the runtime's stand-in. A shell's `> /dev/null`
/// opens it for writing only, which is someone's choice to discard the
/// answer and no failure. When it cannot tell, it says no, and the write
/// decides.
fn stdout_was_closed() -> bool {
    use std::fs::{self, File};
    use std::io::Read;
    use std::os::fd::AsFd;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    // A second handle on the same open file, so that dropping it does not
    // close standard output itself.
    let Ok(copy) = io::stdout().as_fd().try_clone_to_owned() else {
        return false;
    };
    let mut copy = File::from(copy);
    let (Ok(stdout), Ok(null)) = (copy.metadata(), fs::metadata("/dev/null")) else {
        return false;
    };
    stdout.file_type().is_char_device()
        && stdout.rdev() == null.rdev()
        // Reading the null device gives end-of-file at once; a stream open
        // for writing only refuses the read.
        && copy.read(&mut [0u8; 1]).is_ok()
}

/// What a payload turned out to be.
pub enum Parsed {
    /// An event in the hook table, fully read, with its row.
    Event { event: Event, hook: &'static Hook },
    /// A readable payload for an event Babylon does not register. Claude
    /// only sends one if the settings hold a registration the table no
    /// longer has, so it is ignored.
    Unregistered,
    /// A payload that could not be read. `kind` is the event's kind when the
    /// payload still said which event it was, and `None` when it did not.
    Malformed {
        kind: Option<HookKind>,
        problem: String,
    },
}

/// The fields every event shares, plus `PreToolUse`'s two. Each is kept as
/// the raw JSON text it was sent as (borrowed from the input, not copied),
/// so that a field of the wrong type does not hide which event this is, and
/// a large `tool_input` (a `Write` of a big file) is never copied. Other
/// fields are skipped.
#[derive(Deserialize)]
struct Envelope<'a> {
    #[serde(borrow)]
    hook_event_name: Option<&'a RawValue>,
    #[serde(borrow)]
    cwd: Option<&'a RawValue>,
    #[serde(borrow)]
    tool_name: Option<&'a RawValue>,
    #[serde(borrow)]
    tool_input: Option<&'a RawValue>,
}

/// Reads a hook payload: the complete standard input Claude gave the hook.
/// Never panics, whatever the input.
pub fn parse(input: &[u8]) -> Parsed {
    // Serde would also read the envelope from a JSON array, taking its
    // items as the fields in order. A payload is always an object.
    let first = input.iter().find(|byte| !b" \t\n\r".contains(byte));
    if first != Some(&b'{') {
        return Parsed::Malformed {
            kind: None,
            problem: "it is not a JSON object".to_string(),
        };
    }
    let envelope: Envelope = match serde_json::from_slice(input) {
        Ok(envelope) => envelope,
        Err(error) => {
            return Parsed::Malformed {
                kind: None,
                problem: format!("it is not a JSON object: {error}"),
            };
        }
    };
    let name: String = match field(envelope.hook_event_name, "hook_event_name") {
        Ok(name) => name,
        Err(problem) => {
            return Parsed::Malformed {
                kind: None,
                problem,
            };
        }
    };
    let Some(hook) = HOOKS.iter().find(|hook| hook.event == name) else {
        return Parsed::Unregistered;
    };
    match event(hook, &envelope) {
        Ok(event) => Parsed::Event { event, hook },
        Err(problem) => Parsed::Malformed {
            kind: Some(hook.kind),
            problem,
        },
    }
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

/// Builds `hook`'s event from the payload's fields: the working directory
/// every event has, then what the row reads.
fn event(hook: &Hook, envelope: &Envelope) -> Result<Event, String> {
    let cwd: String = field(envelope.cwd, "cwd")?;
    let cwd = PathBuf::from(cwd);
    if !cwd.is_absolute() {
        return Err(format!("cwd `{}` is not an absolute path", cwd.display()));
    }
    (hook.read)(cwd, envelope)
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
                path: Some(PathBuf::from(input.file_path)),
            }
        }
        "NotebookEdit" => {
            let input: NotebookInput = tool_input(input, &name)?;
            Tool::File {
                path: Some(PathBuf::from(input.notebook_path)),
            }
        }
        "Glob" | "Grep" => {
            let input: SearchInput = tool_input(input, &name)?;
            Tool::File {
                path: input.path.map(PathBuf::from),
            }
        }
        "Bash" => {
            let input: BashInput = tool_input(input, &name)?;
            Tool::Bash {
                command: input.command,
            }
        }
        _ => match mcp_parts(&name) {
            Some((server, tool)) => Tool::Mcp {
                server: server.to_string(),
                tool: tool.to_string(),
            },
            None => Tool::Other { name },
        },
    };
    Ok(tool)
}

/// An MCP tool is named `mcp__<server>__<tool>`.
fn mcp_parts(name: &str) -> Option<(&str, &str)> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}

/// Reads a tool's `tool_input` as `T`. Fields `T` does not name are
/// skipped without being copied.
fn tool_input<T: DeserializeOwned>(raw: Option<&RawValue>, tool: &str) -> Result<T, String> {
    let raw = raw.ok_or_else(|| format!("the {tool} call has no tool_input"))?;
    serde_json::from_str(raw.get())
        .map_err(|error| format!("the {tool} call's tool_input is invalid: {error}"))
}

/// Reads one top-level field as `T`. A missing field and a `null` are both
/// "missing".
fn field<T: DeserializeOwned>(raw: Option<&RawValue>, name: &str) -> Result<T, String> {
    let raw = raw.ok_or_else(|| format!("it has no {name}"))?;
    serde_json::from_str(raw.get()).map_err(|error| format!("its {name} is invalid: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registrations the spec asks for, written out by hand. What
    /// install writes into Claude's settings from them is in
    /// `tests/install.rs`.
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

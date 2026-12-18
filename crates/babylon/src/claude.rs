//! The Claude Code adapter (ADR 0011): the only module that knows Claude's
//! hook formats.
//!
//! It holds the hook table, turns the JSON payload Claude writes to a hook's
//! standard input into Babylon's own [`Event`], and turns Babylon's
//! [`Decision`] back into what Claude reads from the hook's standard output.
//! The payloads it was checked against are recorded in
//! `tests/fixtures/claude-code/`.

use std::path::PathBuf;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;

use crate::hook::{Decision, Event, HookKind, Tool};

/// One hook registration in Claude's settings. Every registration runs the
/// same command, `babylon hook`; the event is read from the payload.
pub struct Hook {
    /// Claude's name for the event.
    pub event: &'static str,
    /// Which tools (or, for `SessionStart`, which ways of starting) it fires
    /// for. `"*"` means all of them; `None` writes no matcher, which also
    /// means all.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "install writes it into Claude's settings")
    )]
    pub matcher: Option<&'static str>,
    /// An enforcement hook is registered with `"onFailure": "block"`, so
    /// that Claude blocks the operation when the hook fails (ADR 0005).
    pub kind: HookKind,
    /// How long Claude waits before treating the hook as failed. `None`
    /// keeps Claude's default.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "install writes it into Claude's settings")
    )]
    pub timeout_seconds: Option<u32>,
}

/// The hook table: every hook Babylon registers with Claude, in one place.
/// A later event is added here and nowhere else.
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
        timeout_seconds: None,
    },
];

/// What a payload turned out to be.
pub enum Parsed {
    /// An event in the hook table, fully read.
    Event { event: Event, kind: HookKind },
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
    match event(&name, &envelope) {
        Ok(event) => Parsed::Event {
            event,
            kind: hook.kind,
        },
        Err(problem) => Parsed::Malformed {
            kind: Some(hook.kind),
            problem,
        },
    }
}

/// The complete response for `decision`, ready to write to standard output
/// in one go.
pub fn response(decision: &Decision) -> Vec<u8> {
    match decision {
        // Exit status 0 with nothing on standard output is Claude's "no
        // objection". It is not an approval: the call still goes through
        // Claude's own permission prompts. Printing
        // `"permissionDecision": "allow"` instead would skip them.
        Decision::Allow => Vec::new(),
    }
}

/// Builds the event named `name` from the payload's fields.
fn event(name: &str, envelope: &Envelope) -> Result<Event, String> {
    let cwd: String = field(envelope.cwd, "cwd")?;
    let cwd = PathBuf::from(cwd);
    if !cwd.is_absolute() {
        return Err(format!("cwd `{}` is not an absolute path", cwd.display()));
    }
    match name {
        "PreToolUse" => {
            let name: String = field(envelope.tool_name, "tool_name")?;
            let tool = tool(name, envelope.tool_input)?;
            Ok(Event::ToolUse { cwd, tool })
        }
        "SessionStart" => Ok(Event::SessionStart { cwd }),
        // An event added to the table but not here. Failing keeps an
        // enforcement event closed instead of letting it through unread.
        other => Err(format!("Babylon cannot read a `{other}` payload")),
    }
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

    /// The registrations the spec asks for, written out by hand. Install
    /// will write these into Claude's settings; until it exists, this is
    /// the only place they show.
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
                ("SessionStart", None, HookKind::Lifecycle, None),
            ]
        );
    }
}

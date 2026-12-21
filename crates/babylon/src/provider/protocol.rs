//! The hook mechanics no provider owns (ADR 0021): what Claude Code and
//! Codex agree on, written once for every adapter.
//!
//! A hook gets one JSON object on standard input, its payload. Exit status
//! 0 with nothing written is "no objection". Exit status 2 blocks the
//! operation an enforcement hook guards, whatever the registration says,
//! and the provider hands what the hook wrote to standard error to the
//! agent as the reason. Any other non-zero status is a failure that never
//! blocks by itself. A response is serialized whole before its first byte
//! is written.
//!
//! An adapter brings the rest: its hook table, how its tool names and
//! inputs become Babylon's tools, and the response it writes.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;

use crate::hook::{Event, HookKind, Tool};

/// One hook registration, a row of a provider's hook table. Every
/// registration of a provider runs the same command; the event is read
/// from the payload.
pub struct Hook {
    /// The provider's name for the event.
    pub event: &'static str,
    /// Which tools (or, for `SessionStart`, which ways of starting) it fires
    /// for. `"*"` means all of them; `None` writes no matcher, which also
    /// means all.
    pub matcher: Option<&'static str>,
    /// An enforcement hook is registered with `"onFailure": "block"`, so
    /// that the provider blocks the operation when the hook fails (ADR
    /// 0005).
    pub kind: HookKind,
    /// How long the provider waits before treating the hook as failed.
    /// `None` keeps the provider's default.
    pub timeout_seconds: Option<u32>,
    /// Builds Babylon's event from the payload, given its working
    /// directory, already read.
    pub(super) read: fn(PathBuf, &Envelope) -> Result<Event, String>,
}

/// What a payload turned out to be.
pub enum Parsed {
    /// An event in the hook table, fully read, with its row.
    Event { event: Event, hook: &'static Hook },
    /// A readable payload for an event Babylon does not register. A
    /// provider only sends one if its configuration holds a registration the
    /// table no longer has, so it is ignored.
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
pub(super) struct Envelope<'a> {
    #[serde(borrow)]
    hook_event_name: Option<&'a RawValue>,
    #[serde(borrow)]
    cwd: Option<&'a RawValue>,
    #[serde(borrow)]
    pub(super) tool_name: Option<&'a RawValue>,
    #[serde(borrow)]
    pub(super) tool_input: Option<&'a RawValue>,
}

/// Reads a hook payload, the complete standard input the provider gave the
/// hook, against the provider's hook `table`. Never panics, whatever the
/// input.
pub(super) fn parse(input: &[u8], table: &'static [Hook]) -> Parsed {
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
    let Some(hook) = table.iter().find(|hook| hook.event == name) else {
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

/// Reads a tool's `tool_input` as `T`. Fields `T` does not name are
/// skipped without being copied.
pub(super) fn tool_input<T: DeserializeOwned>(
    raw: Option<&RawValue>,
    tool: &str,
) -> Result<T, String> {
    let raw = raw.ok_or_else(|| format!("the {tool} call has no tool_input"))?;
    serde_json::from_str(raw.get())
        .map_err(|error| format!("the {tool} call's tool_input is invalid: {error}"))
}

/// Reads one top-level field as `T`. A missing field and a `null` are both
/// "missing".
pub(super) fn field<T: DeserializeOwned>(raw: Option<&RawValue>, name: &str) -> Result<T, String> {
    let raw = raw.ok_or_else(|| format!("it has no {name}"))?;
    serde_json::from_str(raw.get()).map_err(|error| format!("its {name} is invalid: {error}"))
}

/// A tool an adapter has no reading of its own for: an MCP tool, which
/// every provider names `mcp__<server>__<tool>`, or any other tool. Its
/// input is not read.
pub(super) fn mcp_or_other(name: String) -> Tool {
    match mcp_parts(&name) {
        Some((server, tool)) => Tool::Mcp {
            server: server.to_string(),
            tool: tool.to_string(),
        },
        None => Tool::Other { name },
    }
}

/// The server and tool an MCP tool's name holds.
fn mcp_parts(name: &str) -> Option<(&str, &str)> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}

/// The exit status a provider reads as "block this operation".
const BLOCK: u8 = 2;

/// Ends the hook by blocking the operation, with `reason` for the agent.
pub(super) fn block(reason: &str) -> ExitCode {
    eprintln!("babylon hook: {reason}");
    ExitCode::from(BLOCK)
}

/// Ends the hook with no objection and nothing to say.
pub(super) fn silent() -> ExitCode {
    ExitCode::SUCCESS
}

/// Ends the hook of kind `kind` by writing `response`, the whole response
/// already serialized, so a failure part-way through can never leave half
/// of it on standard output. A response that cannot be written blocks an
/// enforcement event; on a lifecycle event it exits 1, which is non-zero
/// (so whatever did reach standard output is not taken as an answer) but
/// never blocks.
pub(super) fn write_answer(response: &[u8], kind: HookKind) -> ExitCode {
    // With nothing to say, exit status 0 alone is the answer, and standard
    // output is not touched.
    let written = if response.is_empty() {
        Ok(())
    } else {
        write_whole(response)
    };
    match (written, kind) {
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

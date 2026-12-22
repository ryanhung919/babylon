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
//! An adapter brings the rest: its hook table (what install registers),
//! its reading table (how each provider event becomes Babylon's own
//! event), how its tool names and inputs become Babylon's tools, and the
//! response it writes. The two tables are separate, so an adapter can read
//! an event it does not register (ADR 0022).

use std::fmt;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::ExitCode;

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::value::RawValue;

use crate::hook::HookKind;
use crate::resolver::{
    Agent, Capabilities, Decision, Event, EventClass, EventKind, StartSource, Tool,
};

/// One hook registration, a row of a provider's hook table: what install
/// writes. Every registration of a provider runs the same command; the
/// event is read from the payload.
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
}

/// How one provider event is read, a row of an adapter's reading table.
/// Its answer names the same event.
pub struct Reading {
    /// The provider's name for the event, its `hook_event_name`.
    pub event: &'static str,
    /// Whether a failure on this event blocks the operation (ADR 0005).
    /// A registered event's row has its registration's kind.
    pub kind: HookKind,
    /// Builds the kind of Babylon's event from the payload, or `None` when
    /// this payload of the event is none of the core's concern. The agent
    /// and the working directory every event has are already read.
    pub(super) read: fn(&Envelope) -> Result<Option<EventKind>, String>,
}

/// What a payload turned out to be.
pub enum Parsed {
    /// An event in the reading table, fully read, with its row.
    Event {
        event: Event,
        reading: &'static Reading,
    },
    /// A readable payload for an event the adapter does not read, or one
    /// its reading row says is none of the core's concern. A provider only
    /// sends an event the adapter does not read if its configuration holds
    /// a registration the hook table no longer has. Either is ignored.
    Unread,
    /// A payload that could not be read. `kind` is the event's kind when the
    /// payload still said which event it was, and `None` when it did not.
    Malformed {
        kind: Option<HookKind>,
        problem: String,
    },
}

/// The fields events share, plus those of the events read so far. Each is
/// kept as the raw JSON text it was sent as (borrowed from the input, not
/// copied), so that a field of the wrong type does not hide which event
/// this is, and a large `tool_input` (a `Write` of a big file) is never
/// copied. Other fields are skipped. A field named here and sent twice makes
/// the payload malformed.
///
/// The fields read leniently are not named here: [`parse`] reads them into
/// `identity` in a pass of their own.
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
    #[serde(skip)]
    identity: Identity<'a>,
}

impl<'a> Envelope<'a> {
    /// What a model request is for, as sent once: read leniently, so a
    /// repeated or mistyped `kind` is unknown and never makes the payload
    /// malformed.
    pub(super) fn kind(&self) -> Option<&'a RawValue> {
        self.identity.kind.once()
    }

    /// The id of a tool call, as sent once.
    pub(super) fn tool_use_id(&self) -> Option<&'a RawValue> {
        self.identity.tool_use_id.once()
    }

    /// The tool calls a batch held, as sent once.
    pub(super) fn tool_calls(&self) -> Option<&'a RawValue> {
        self.identity.tool_calls.once()
    }

    /// The id of the user's turn an event is part of, as sent once.
    pub(super) fn turn_id(&self) -> Option<&'a RawValue> {
        self.identity.turn_id.once()
    }
}

/// The fields read on their own, so that a key sent twice is an error in
/// that field and never the payload malformed: a session start's `source`,
/// a model request's `kind` and what an event's receipts are read from,
/// where any error is "unknown", and the agent's `session_id` and `agent_id`, which [`agent`] requires.
#[derive(Default)]
struct Identity<'a> {
    session_id: Sent<'a>,
    agent_id: Sent<'a>,
    source: Sent<'a>,
    kind: Sent<'a>,
    tool_use_id: Sent<'a>,
    tool_calls: Sent<'a>,
    turn_id: Sent<'a>,
}

impl<'a> Identity<'a> {
    /// Reads the identity fields of `input`, a JSON object. Anything wrong
    /// with the object leaves them all unknown.
    fn read(input: &'a [u8]) -> Identity<'a> {
        serde_json::from_slice(input).unwrap_or_default()
    }
}

/// How often one field was sent, and its value if once.
#[derive(Default)]
enum Sent<'a> {
    #[default]
    Never,
    Once(&'a RawValue),
    More,
}

impl<'a> Sent<'a> {
    /// The value, when the field was sent once.
    fn once(&self) -> Option<&'a RawValue> {
        match self {
            Sent::Once(value) => Some(value),
            Sent::Never | Sent::More => None,
        }
    }

    /// The value, when the field was sent; an error when more than once.
    fn at_most_once(&self, name: &str) -> Result<Option<&'a RawValue>, String> {
        match self {
            Sent::Never => Ok(None),
            Sent::Once(value) => Ok(Some(value)),
            Sent::More => Err(format!("it has more than one {name}")),
        }
    }

    /// Records one more sending of the field, with `value`.
    fn add(&mut self, value: &'a RawValue) {
        *self = match self {
            Sent::Never => Sent::Once(value),
            Sent::Once(_) | Sent::More => Sent::More,
        };
    }
}

/// The top-level keys [`Identity`] looks at; every other is skipped.
#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "snake_case")]
enum IdentityKey {
    SessionId,
    AgentId,
    Source,
    Kind,
    ToolUseId,
    ToolCalls,
    TurnId,
    #[serde(other)]
    Other,
}

impl<'de: 'a, 'a> Deserialize<'de> for Identity<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(IdentityVisitor(std::marker::PhantomData))
    }
}

/// Reads [`Identity`] from a JSON object, unlike a derived reader
/// tolerating a key sent twice.
struct IdentityVisitor<'a>(std::marker::PhantomData<&'a ()>);

impl<'de: 'a, 'a> Visitor<'de> for IdentityVisitor<'a> {
    type Value = Identity<'a>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a hook payload, a JSON object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut found = Identity::default();
        while let Some(key) = map.next_key::<IdentityKey>()? {
            let sent = match key {
                IdentityKey::SessionId => &mut found.session_id,
                IdentityKey::AgentId => &mut found.agent_id,
                IdentityKey::Source => &mut found.source,
                IdentityKey::Kind => &mut found.kind,
                IdentityKey::ToolUseId => &mut found.tool_use_id,
                IdentityKey::ToolCalls => &mut found.tool_calls,
                IdentityKey::TurnId => &mut found.turn_id,
                IdentityKey::Other => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            sent.add(map.next_value()?);
        }
        Ok(found)
    }
}

/// Reads the top-level `hook_event_name` of `input` into its field, as far
/// as `input` can be read: what was found before it ends stays there.
struct EventNameVisitor<'n, 'a>(&'n mut Sent<'a>);

/// The one top-level key [`EventNameVisitor`] looks at.
#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "snake_case")]
enum EventNameKey {
    HookEventName,
    #[serde(other)]
    Other,
}

impl<'de: 'a, 'a> Visitor<'de> for EventNameVisitor<'_, 'a> {
    type Value = ();

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a hook payload, a JSON object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        while let Some(key) = map.next_key::<EventNameKey>()? {
            match key {
                EventNameKey::HookEventName => self.0.add(map.next_value()?),
                EventNameKey::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

/// The event `input`, a payload cut short, names before it ends, when that
/// is the only place its bytes hold the key.
///
/// A tool call's text that was not escaped can close its own field and name
/// an event, and leave the input without its end. The call's real name is
/// then a second one, wherever the damage put it, so the bytes are counted
/// and not the fields read.
fn named_before_the_end(input: &[u8]) -> Option<String> {
    let spelled = (0..input.len()).filter(|&at| spells_event_name(&input[at..]));
    if spelled.take(2).count() != 1 {
        return None;
    }
    let mut name = Sent::Never;
    // The error is the missing end, already known of.
    let _ =
        serde_json::Deserializer::from_slice(input).deserialize_map(EventNameVisitor(&mut name));
    lenient_field(name.once())
}

/// Whether `text` starts with `hook_event_name` as JSON may spell it: each
/// character as itself or as its `\u` escape, its hexadecimal digits in
/// either case. No character of it has a shorter escape.
fn spells_event_name(mut text: &[u8]) -> bool {
    b"hook_event_name".iter().all(|letter| {
        let rest = match text {
            [first, rest @ ..] if first == letter => rest,
            [b'\\', b'u', a, b, c, d, rest @ ..]
                if [*a, *b, *c, *d].eq_ignore_ascii_case(format!("{letter:04x}").as_bytes()) =>
            {
                rest
            }
            _ => return false,
        };
        text = rest;
        true
    })
}

/// Reads a hook payload, the complete standard input the provider gave the
/// hook, against the adapter's reading table `readings`. The event's agent
/// is in the adapter's `namespace`. Never panics, whatever the input.
///
/// `silenced` names the lifecycle events whose entry must stay silent when
/// its payload is cut short. A payload that cannot be read blocks, for it
/// may be a tool call's. Only one that is whole up to where its input ends,
/// and holds the event's name once, is still believed about it: with any
/// other damage, what looks like the name can be text from inside another
/// field.
///
/// `receipts` reads the event's receipts ([`Event::receipts`]), leniently.
pub(super) fn parse(
    input: &[u8],
    namespace: &'static str,
    readings: &'static [Reading],
    silenced: &[&str],
    receipts: fn(&Envelope) -> Vec<String>,
) -> Parsed {
    // Serde would also read the envelope from a JSON array, taking its
    // items as the fields in order. A payload is always an object.
    let first = input.iter().find(|byte| !b" \t\n\r".contains(byte));
    if first != Some(&b'{') {
        return Parsed::Malformed {
            kind: None,
            problem: "it is not a JSON object".to_string(),
        };
    }
    let mut envelope: Envelope = match serde_json::from_slice(input) {
        Ok(envelope) => envelope,
        Err(error) => {
            let kind = error
                .is_eof()
                .then(|| named_before_the_end(input))
                .flatten()
                .filter(|name| silenced.contains(&name.as_str()))
                .map(|_| HookKind::Lifecycle);
            return Parsed::Malformed {
                kind,
                problem: format!("it is not a JSON object: {error}"),
            };
        }
    };
    envelope.identity = Identity::read(input);
    let name: String = match field(envelope.hook_event_name, "hook_event_name") {
        Ok(name) => name,
        Err(problem) => {
            return Parsed::Malformed {
                kind: None,
                problem,
            };
        }
    };
    let Some(reading) = readings.iter().find(|reading| reading.event == name) else {
        return Parsed::Unread;
    };
    match event(reading, namespace, &envelope) {
        Ok(Some(mut event)) => {
            event.receipts = receipts(&envelope);
            Parsed::Event { event, reading }
        }
        Ok(None) => Parsed::Unread,
        Err(problem) => Parsed::Malformed {
            kind: Some(reading.kind),
            problem,
        },
    }
}

/// Builds `reading`'s event from the payload's fields: the working
/// directory every event has, what the row reads, then the agent. `None`
/// when the row reads the payload as nothing.
///
/// A payload that does not say its agent is malformed on an enforcement
/// event, which cannot be decided without the agent's state, so it fails
/// closed (ADR 0005, 0022). A lifecycle event is read without an agent, so
/// it fails open and a session start still gives its notice.
fn event(
    reading: &Reading,
    namespace: &'static str,
    envelope: &Envelope,
) -> Result<Option<Event>, String> {
    let cwd: String = field(envelope.cwd, "cwd")?;
    let cwd = PathBuf::from(cwd);
    if !cwd.is_absolute() {
        return Err(format!("cwd `{}` is not an absolute path", cwd.display()));
    }
    let Some(kind) = (reading.read)(envelope)? else {
        return Ok(None);
    };
    let agent = match (agent(namespace, &envelope.identity), reading.kind) {
        (Ok(agent), _) => Some(agent),
        (Err(problem), HookKind::Enforcement) => return Err(problem),
        (Err(_), HookKind::Lifecycle) => None,
    };
    Ok(Some(Event {
        agent,
        cwd,
        kind,
        receipts: Vec::new(),
    }))
}

/// The longest receipt taken; a provider's own ids are about 36. A longer
/// one is unknown, so that an agent's state stays small enough to read.
const RECEIPT_LIMIT: usize = 128;

/// The receipt in `raw`, an id: none when it is missing or no usable id.
pub(super) fn receipt(raw: Option<&RawValue>) -> Option<String> {
    lenient_field(raw).filter(|id: &String| (1..=RECEIPT_LIMIT).contains(&id.len()))
}

/// The agent the payload names. The session id is required. A missing or
/// `null` agent id is the session's main agent; one that is there but
/// cannot be read is an error, never the main agent, whose state is not
/// this agent's.
fn agent(namespace: &'static str, identity: &Identity) -> Result<Agent, String> {
    let session: String = field(
        identity.session_id.at_most_once("session_id")?,
        "session_id",
    )?;
    let subagent: Option<String> = match identity.agent_id.at_most_once("agent_id")? {
        Some(raw) => field(Some(raw), "agent_id")?,
        None => None,
    };
    Agent::new(namespace, session, subagent)
}

/// Reads a session start: how it started, from `source`, which both
/// providers spell the same way. A missing source, one of the wrong type,
/// one sent twice, or one Babylon does not know, is read as unknown, so a
/// provider adding a way to start does not stop its sessions' notices.
pub(super) fn session_started(envelope: &Envelope) -> Result<Option<EventKind>, String> {
    let source: Option<String> = lenient_field(envelope.identity.source.once());
    let source = match source.as_deref() {
        Some("startup") => Some(StartSource::Startup),
        Some("resume") => Some(StartSource::Resume),
        Some("clear") => Some(StartSource::Clear),
        Some("compact") => Some(StartSource::Compact),
        Some("fork") => Some(StartSource::Fork),
        _ => None,
    };
    Ok(Some(EventKind::SessionStarted { source }))
}

/// Reads a subagent's start. Its agent is the subagent, from `agent_id`.
pub(super) fn subagent_started(_: &Envelope) -> Result<Option<EventKind>, String> {
    Ok(Some(EventKind::SubagentStarted))
}

/// Reads an event every payload of which is a response boundary.
pub(super) fn response_boundary(_: &Envelope) -> Result<Option<EventKind>, String> {
    Ok(Some(EventKind::ResponseBoundary))
}

/// Reads the end of an agent's response.
pub(super) fn response_finished(_: &Envelope) -> Result<Option<EventKind>, String> {
    Ok(Some(EventKind::ResponseFinished))
}

/// Reads the start of an agent's compaction.
pub(super) fn compaction_starting(_: &Envelope) -> Result<Option<EventKind>, String> {
    Ok(Some(EventKind::CompactionStarting))
}

/// Reads the end of an agent's compaction.
pub(super) fn compaction_finished(_: &Envelope) -> Result<Option<EventKind>, String> {
    Ok(Some(EventKind::CompactionFinished))
}

/// Reads the end of a session.
pub(super) fn session_ended(_: &Envelope) -> Result<Option<EventKind>, String> {
    Ok(Some(EventKind::SessionEnded))
}

/// How a hook ends, decided whole before anything is written.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Response<'a> {
    /// Exit status 0 with nothing written: no objection.
    Silent,
    /// Exit status 0 with this complete response on standard output.
    Write(Vec<u8>),
    /// Exit status 2 with this reason on standard error: the operation is
    /// blocked.
    Block(&'a str),
}

/// The response to `decision` on an event of class `event`, read by
/// `reading`. `context` writes text the model sees, in the adapter's
/// format; everything else is the same for every provider.
///
/// A refusal blocks through exit status 2 with its reason on standard
/// error, never through JSON on standard output: both providers block on
/// it (`docs/hooks.md`), and Claude Code lets a call run when its JSON
/// output fails to parse.
///
/// An error, with nothing written, when the adapter's `capabilities` say
/// the event cannot carry `decision`.
pub(super) fn response<'a>(
    capabilities: &Capabilities,
    decision: &'a Decision,
    event: EventClass,
    reading: &Reading,
    context: fn(&str, &Reading) -> Vec<u8>,
) -> Result<Response<'a>, String> {
    check_carried(capabilities, event, decision)?;
    Ok(match decision {
        // Exit status 0 with nothing on standard output is "no objection".
        // It is not an approval: the call still goes through the
        // provider's own permission prompts.
        Decision::Allow => Response::Silent,
        Decision::AllowWithContext(text) | Decision::Notice(text) => {
            Response::Write(context(text, reading))
        }
        Decision::Refuse(reason) => Response::Block(reason),
    })
}

/// How the hook of kind `kind` ends with `response`.
pub(super) fn end(response: Response, kind: HookKind) -> Ending {
    match response {
        Response::Silent => silent(),
        Response::Write(bytes) => Ending::Answer {
            stdout: bytes,
            kind,
        },
        Response::Block(reason) => block(reason),
    }
}

/// How a hook ends, as it will be written: its exit status and what it
/// writes to each stream. [`Ending::exit`] writes it.
#[derive(Debug, PartialEq, Eq)]
pub enum Ending {
    /// Exits with `status`, after writing `stderr`, if any. Nothing is
    /// written to standard output.
    Status { status: u8, stderr: String },
    /// Writes `stdout`, a complete response, and exits with status 0. One
    /// that cannot be written blocks an enforcement hook, and exits 1 from
    /// a lifecycle hook, as `kind` says.
    Answer { stdout: Vec<u8>, kind: HookKind },
}

impl Ending {
    /// Ends the hook: writes what it says and gives the exit status. The
    /// one place a hook's ending is written.
    pub fn exit(self) -> Exit {
        match self {
            Ending::Status { status, stderr } => Exit {
                status: ExitCode::from(status),
                written: stderr.is_empty() || write_whole(io::stderr(), stderr.as_bytes()).is_ok(),
            },
            Ending::Answer { stdout, kind } => write_answer(&stdout, kind),
        }
    }
}

/// How a hook ended.
pub struct Exit {
    pub status: ExitCode,
    /// Whether all of what the ending says reached its stream.
    pub written: bool,
}

/// Refuses `decision` on an event of class `event` when the adapter's
/// `capabilities` say that event cannot carry it. The core never asks for
/// one; if it did, the hook fails as any hook failure does (ADR 0022).
fn check_carried(
    capabilities: &Capabilities,
    event: EventClass,
    decision: &Decision,
) -> Result<(), String> {
    let class = decision.class();
    if capabilities.can_carry(event, class) {
        Ok(())
    } else {
        Err(format!(
            "it was asked to answer {} with {}, which that event cannot carry",
            event.name(),
            class.name()
        ))
    }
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

/// Reads one top-level field that may be missing as `T`. A missing field,
/// a `null` and a value of the wrong type are all `None`: unknown, never
/// malformed.
pub(super) fn lenient_field<T: DeserializeOwned>(raw: Option<&RawValue>) -> Option<T> {
    raw.and_then(|raw| serde_json::from_str(raw.get()).ok())
}

/// A tool an adapter has no reading of its own for: an MCP tool, which
/// every provider names `mcp__<server>__<tool>`, or any other tool. Only
/// the strings of its input are read, which any of them may name a path
/// with, so no input is invalid.
pub(super) fn mcp_or_other(name: String, input: Option<&RawValue>) -> Tool {
    let strings = input.map_or(Vec::new(), |input| strings(input.get()));
    match mcp_parts(&name) {
        Some((server, tool)) => Tool::Mcp {
            server: server.to_string(),
            tool: tool.to_string(),
            strings,
        },
        None => Tool::Other { name, strings },
    }
}

/// Every string in `json`, which is valid JSON, at any depth and in order,
/// but no key. It is read as text, not as a tree, so no depth of nesting is
/// too much. A string that is not Unicode (half of a surrogate pair) is
/// left out: no path is spelt with it.
fn strings(json: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = json;
    while let Some(start) = rest.find('"') {
        rest = &rest[start..];
        let mut escaped = false;
        let end = rest.bytes().skip(1).position(|byte| {
            let closes = byte == b'"' && !escaped;
            escaped = byte == b'\\' && !escaped;
            closes
        });
        let Some(end) = end else { break };
        let (string, after) = rest.split_at(end + 2);
        rest = after;
        if !after.trim_start().starts_with(':') {
            found.extend(serde_json::from_str::<String>(string));
        }
    }
    found
}

/// The server and tool an MCP tool's name holds.
fn mcp_parts(name: &str) -> Option<(&str, &str)> {
    let (server, tool) = name.strip_prefix("mcp__")?.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}

/// The exit status a provider reads as "block this operation".
const BLOCK: u8 = 2;

/// Ends the hook by blocking the operation, with `reason` for the agent.
pub(super) fn block(reason: &str) -> Ending {
    Ending::Status {
        status: BLOCK,
        stderr: format!("babylon hook: {reason}\n"),
    }
}

/// Ends the hook with no objection and nothing to say.
pub(super) fn silent() -> Ending {
    Ending::Status {
        status: 0,
        stderr: String::new(),
    }
}

/// Ends the hook of kind `kind` by writing `response`, the whole response
/// already serialized, so a failure part-way through can never leave half
/// of it on standard output. A response that cannot be written blocks an
/// enforcement event; on a lifecycle event it exits 1, which is non-zero
/// (so whatever did reach standard output is not taken as an answer) but
/// never blocks.
fn write_answer(response: &[u8], kind: HookKind) -> Exit {
    // With nothing to say, exit status 0 alone is the answer, and standard
    // output is not touched.
    let written = if response.is_empty() {
        Ok(())
    } else {
        write_whole(io::stdout(), response)
    };
    let failed = match (written, kind) {
        (Ok(()), _) => {
            return Exit {
                status: ExitCode::SUCCESS,
                written: true,
            };
        }
        (Err(error), HookKind::Enforcement) => block(&format!(
            "Babylon blocked this operation because it cannot write its answer: {error}"
        )),
        (Err(error), HookKind::Lifecycle) => Ending::Status {
            status: 1,
            stderr: format!("babylon hook: cannot write the answer to standard output: {error}\n"),
        },
    };
    Exit {
        written: false,
        ..failed.exit()
    }
}

/// Writes all of `text` to `stream`, standard output or standard error, or
/// says why it could not. It never panics, as `eprint!` does.
fn write_whole(mut stream: impl Write + AsFd, text: &[u8]) -> io::Result<()> {
    if was_closed(&stream) {
        return Err(io::Error::other("it was closed when the hook started"));
    }
    stream.write_all(text)?;
    stream.flush()
}

/// Whether this program was started with the standard stream `stream` closed, so that
/// nobody can receive what is written to it.
///
/// A write would not show it. When a standard stream is closed at startup,
/// Rust's runtime opens the null device in its place, for reading and
/// writing, so that a file opened later cannot land on the stream's number
/// and be written to by mistake. Every write then succeeds and reaches
/// nobody. So this looks at what the stream is: the null device, open
/// for reading too, is the runtime's stand-in. A shell's `> /dev/null`
/// opens it for writing only, which is someone's choice to discard the
/// answer and no failure. When it cannot tell, it says no, and the write
/// decides.
fn was_closed(stream: &impl AsFd) -> bool {
    use std::fs::{self, File};
    use std::io::Read;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    // A second handle on the same open file, so that dropping it does not
    // close the stream itself.
    let Ok(copy) = stream.as_fd().try_clone_to_owned() else {
        return false;
    };
    let mut copy = File::from(copy);
    let (Ok(found), Ok(null)) = (copy.metadata(), fs::metadata("/dev/null")) else {
        return false;
    };
    found.file_type().is_char_device()
        && found.rdev() == null.rdev()
        // Reading the null device gives end-of-file at once; a stream open
        // for writing only refuses the read.
        && copy.read(&mut [0u8; 1]).is_ok()
}

/// Asserts `parse` reads a payload cut short anywhere after it named
/// `event` as malformed and of `kind`, and one that is damaged in any other
/// way, or does not name it for certain, as malformed and of no known kind.
#[cfg(test)]
#[track_caller]
pub(super) fn damaged_payloads_are_read_as(
    parse: fn(&[u8]) -> Parsed,
    event: &str,
    kind: Option<HookKind>,
) {
    let kind_of = |payload: &[u8]| match parse(payload) {
        Parsed::Malformed { kind, .. } => kind,
        _ => panic!("{} was read", String::from_utf8_lossy(payload)),
    };
    let named = format!(r#"{{"cwd":"/","hook_event_name":"{event}","#);
    // The rest of a payload, cut at every byte, the middle of a character
    // and of an escape included.
    let rest = "\"tool_calls\":[{\"a\":\"b\\u00e9é\",\"n\":[12,true,null]}],\"tool_input\":{}}";
    let whole = format!("{named}{rest}").into_bytes();
    for end in named.len()..whole.len() {
        let cut = &whole[..end];
        assert_eq!(kind_of(cut), kind, "{}", String::from_utf8_lossy(cut));
    }
    let mut not_utf8 = format!("{named}\"tool_name\":\"").into_bytes();
    not_utf8.extend(b"\xff\"}");
    assert_eq!(kind_of(&not_utf8), None, "{event}: not UTF-8");
    for payload in [
        format!("{named}\"cwd\":\"/\"}}"),
        format!("{named}x}}"),
        format!("{named}\"a\":1}} {{}}"),
        // A tool call whose input holds an unescaped quote, so that its
        // text closes the payload with an event name of its own.
        format!(
            r#"{{"tool_input":"","hook_event_name":"{event}"}},"cwd":"/","hook_event_name":"PreToolUse","tool_name":"Write"}}"#
        ),
        // The same, where the text opens an object the payload's own end
        // closes, so that the input ends early: whole, then cut after its
        // real name, then with the forged key spelled another way.
        format!(
            r#"{{"tool_input":"","hook_event_name":"{event}","x":{{"a":"","cwd":"/","hook_event_name":"PreToolUse","tool_name":"Write"}}"#
        ),
        format!(
            r#"{{"tool_input":"","hook_event_name":"{event}","x":{{"a":"","cwd":"/","hook_event_name":"Pre"#
        ),
        format!(
            r#"{{"tool_input":"","\u0068ook\u005fevent\u005Fname":"{event}","x":{{"a":"","hook_event_name":"PreToolUse"}}"#
        ),
        // The other name first, and spelled another way.
        format!(
            r#"{{"x":{{"hook_event_nam\u0065":"PreToolUse"}},"hook_event_name":"{event}","a":"#
        ),
        format!(r#"{{"cwd":"/","hook_event_name":"{event}"#),
        format!(r#"{{"cwd":x,"hook_event_name":"{event}"}}"#),
        format!(r#"{{"tool_input":{{"hook_event_name":"{event}"}},"#),
        format!("{named}\"hook_event_name\":\"PreToolUse\","),
        format!(r#"{{"hook_event_name":"PreToolUse","hook_event_name":"{event}","#),
        format!("[{named}"),
    ] {
        assert_eq!(kind_of(payload.as_bytes()), None, "{payload}");
    }
}

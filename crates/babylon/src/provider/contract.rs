//! The contract suite (ADR 0022): each scenario written once, in neutral
//! terms, and run through every adapter.
//!
//! A scenario is a list of steps, such as "a subagent starts" or "a tool
//! call of the write class", each with what the core must get from it. Each
//! adapter says every step with its own payload ([`Adapter`]): recorded
//! from its provider where one was, otherwise from its docs or its source,
//! as its fixture folder's README marks. For each step the suite checks the
//! neutral event the adapter reads, written by hand, and, for each of the
//! four decisions, the exit status and bytes the adapter writes, or its
//! refusal of a decision the event cannot carry.
//!
//! Where providers differ, the expectation reads the declared capability.
//! Nothing here asks which provider it is running.

use std::path::PathBuf;

use serde_json::Value;

use super::{Ending, Parsed, Provider, Reading};
use crate::hook::HookKind;
use crate::resolver::{Agent, Decision, Event, EventKind, StartSource, Tool};

/// How one adapter says the suite's steps.
pub(super) struct Adapter {
    /// The payload the provider sends for a step, with the `{CWD}` and
    /// `{HOME}` placeholders its fixtures have; `None` for a step the
    /// provider never sends.
    pub(super) payload: fn(Step) -> Option<String>,
    /// The complete standard output the adapter writes to give the model
    /// `text` on the provider event `event`, written by hand.
    pub(super) context: fn(event: &str, text: &str) -> String,
}

/// One step of a scenario, in neutral terms.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    /// A session starts, in this way.
    SessionStart(StartSource),
    /// A subagent starts.
    SubagentStart,
    /// A tool is about to run.
    Tool(Call),
    /// The model is sent the next request of a response.
    ResponseBoundary,
    /// The same request is sent again, after a failed attempt.
    RetriedRequest,
    /// The model is sent a request to compact the conversation.
    CompactionRequest,
    /// The agent finished its response.
    ResponseFinished(Who),
    /// The agent's conversation is about to be compacted.
    CompactionStarting(Who),
    /// The agent's conversation was compacted.
    CompactionFinished(Who),
    /// The session ends.
    SessionEnd,
}

/// Which agent a step is from.
#[derive(Clone, Copy, Debug)]
pub(super) enum Who {
    Main,
    Subagent,
}

/// A tool call of each class, with what it names. Paths are absolute.
#[derive(Clone, Copy, Debug)]
pub(super) enum Call {
    /// A structured read of this file.
    Read(&'static str),
    /// A structured search under this folder.
    Search(&'static str),
    /// A write that creates this file.
    Write(&'static str),
    /// This shell command.
    Shell(&'static str),
    /// A tool an MCP server provides, called with [`INPUT`].
    Mcp {
        server: &'static str,
        tool: &'static str,
    },
    /// A tool of this name that is none of the above, called with
    /// [`INPUT`].
    Other(&'static str),
}

/// The input of an MCP tool or an unknown tool: a string at the top, and
/// one deeper.
pub(super) const INPUT: &str = r#"{"at": "/work/a", "n": 1, "to": [{"more": "b"}]}"#;

/// The working directory of every step.
const CWD: &str = "/work/project";

/// The home folder the payloads' transcript paths are under.
const HOME: &str = "/home/someone";

/// The session every step belongs to, as the fixtures anonymise its id.
const SESSION: &str = "00000000-0000-0000-0000-000000000000";

/// The subagent's id, as the fixtures anonymise it.
const SUBAGENT: &str = "00000000-0000-0000-0000-000000000001";

/// What the core must get from a step.
enum Expect {
    /// The provider sends the step, and it is read as an event of this
    /// kind from this agent.
    Event(Who, EventKind),
    /// The provider may send the step; if it does, it is read as this
    /// event.
    IfSent(Who, EventKind),
    /// If the provider sends the step, it is read as nothing: none of the
    /// core's concern.
    Nothing,
    /// The provider never sends the step.
    NotSent,
}

/// The way a session start of `source` is spelt in a payload, the same for
/// every provider (`protocol::session_started`).
pub(super) fn source_word(source: StartSource) -> &'static str {
    match source {
        StartSource::Startup => "startup",
        StartSource::Resume => "resume",
        StartSource::Clear => "clear",
        StartSource::Compact => "compact",
        StartSource::Fork => "fork",
    }
}

/// The payload `name` of `table`, an adapter's recorded payloads.
pub(super) fn recorded(table: &[(&str, &'static str)], name: &str) -> &'static str {
    table
        .iter()
        .find(|(recorded, _)| *recorded == name)
        .map(|(_, text)| *text)
        .expect("a recorded payload")
}

/// `payload` with the field at `path` set to `value`: a recorded payload
/// made to name what a step names.
pub(super) fn with(payload: &str, path: &[&str], value: Value) -> String {
    let mut whole: Value = serde_json::from_str(payload).expect("a JSON payload");
    let mut field = &mut whole;
    for key in path {
        field = &mut field[*key];
    }
    *field = value;
    whole.to_string()
}

/// Checks that `provider` says `step` as `expect` requires, and answers
/// each decision on it as its capabilities allow.
#[track_caller]
fn check(provider: Provider, step: Step, expect: Expect) {
    let case = format!("{provider:?}, {step:?}");
    let payload = (provider.contract().payload)(step)
        .map(|text| text.replace("{CWD}", CWD).replace("{HOME}", HOME));
    match (expect, payload) {
        (Expect::NotSent | Expect::Nothing | Expect::IfSent(..), None) => {}
        (Expect::NotSent, Some(_)) => {
            panic!("{case}: a payload for a step the capabilities say is never sent")
        }
        (Expect::Event(..), None) => panic!("{case}: no payload"),
        (Expect::Nothing, Some(payload)) => assert!(
            matches!(provider.parse(payload.as_bytes()), Parsed::Unread),
            "{case}: read as an event"
        ),
        (Expect::Event(who, kind) | Expect::IfSent(who, kind), Some(payload)) => {
            let Parsed::Event { event, reading } = provider.parse(payload.as_bytes()) else {
                panic!("{case}: not read as an event");
            };
            let expected = Event {
                agent: Some(
                    Agent::new(
                        provider.name(),
                        SESSION.to_string(),
                        match who {
                            Who::Main => None,
                            Who::Subagent => Some(SUBAGENT.to_string()),
                        },
                    )
                    .expect("the fixtures' ids name an agent"),
                ),
                cwd: PathBuf::from(CWD),
                kind,
                receipts: event.receipts.clone(),
            };
            assert_eq!(event, expected, "{case}");
            answers(provider, &event, reading, &case);
        }
    }
}

/// Checks the answer to each decision on `event`, read by `reading`: what
/// the adapter writes when the event can carry the decision, and a refusal
/// to write anything when it cannot.
#[track_caller]
fn answers(provider: Provider, event: &Event, reading: &Reading, case: &str) {
    // A tool call guards an operation; every other event only tracks state
    // or adds a notice (ADR 0005).
    let kind = match event.kind {
        EventKind::ToolUse { .. } => HookKind::Enforcement,
        _ => HookKind::Lifecycle,
    };
    assert_eq!(reading.kind, kind, "{case}: hook kind");

    let class = event.kind.class();
    let context = provider.contract().context;
    for decision in [
        Decision::Allow,
        Decision::AllowWithContext("Read the chain first.".to_string()),
        Decision::Refuse("Not in this project.".to_string()),
        Decision::Notice("Babylon is unwell.".to_string()),
    ] {
        let written = provider.answer(&decision, class, reading);
        if !provider.capabilities().can_carry(class, decision.class()) {
            assert!(
                written.is_err(),
                "{case}: wrote {decision:?}, which the event cannot carry"
            );
            continue;
        }
        let expected = match &decision {
            Decision::Allow => Ending::Status {
                status: 0,
                stderr: String::new(),
            },
            Decision::Refuse(_) => Ending::Status {
                status: 2,
                stderr: "babylon hook: Not in this project.\n".to_string(),
            },
            Decision::AllowWithContext(text) | Decision::Notice(text) => Ending::Answer {
                stdout: context(reading.event, text).into_bytes(),
                kind,
            },
        };
        assert_eq!(written, Ok(expected), "{case}: {decision:?}");
    }
}

/// A session starts in each way the provider declares, and is read with
/// how it started.
#[test]
fn a_session_starts_in_each_way() {
    for provider in Provider::ALL {
        for source in [
            StartSource::Startup,
            StartSource::Resume,
            StartSource::Clear,
            StartSource::Compact,
            StartSource::Fork,
        ] {
            let expect = if provider.capabilities().start_sources.contains(&source) {
                Expect::Event(
                    Who::Main,
                    EventKind::SessionStarted {
                        source: Some(source),
                    },
                )
            } else {
                Expect::NotSent
            };
            check(provider, Step::SessionStart(source), expect);
        }
    }
}

/// A subagent's start is read with the subagent's own id.
#[test]
fn a_subagent_starts() {
    for provider in Provider::ALL {
        check(
            provider,
            Step::SubagentStart,
            Expect::Event(Who::Subagent, EventKind::SubagentStarted),
        );
    }
}

/// A tool call of each class is read into its class, with what it names. A
/// provider without structured read and search tools never sends one of
/// those classes: it reads through the shell.
#[test]
fn a_tool_call_of_each_class() {
    let tool_use = |tool| EventKind::ToolUse { tool };
    for provider in Provider::ALL {
        let structured = |tool| {
            if provider.capabilities().structured_tools {
                Expect::Event(Who::Main, tool_use(tool))
            } else {
                Expect::NotSent
            }
        };
        let steps = [
            (
                Call::Read("/work/project/a.txt"),
                structured(Tool::Read {
                    path: PathBuf::from("/work/project/a.txt"),
                }),
            ),
            (
                Call::Search("/work/project/src"),
                structured(Tool::Search {
                    root: Some(PathBuf::from("/work/project/src")),
                }),
            ),
            (
                Call::Write("/work/project/notes.txt"),
                Expect::Event(
                    Who::Main,
                    tool_use(Tool::Write {
                        paths: vec![PathBuf::from("/work/project/notes.txt")],
                    }),
                ),
            ),
            (
                Call::Shell("cat README.md"),
                Expect::Event(
                    Who::Main,
                    tool_use(Tool::Shell {
                        command: "cat README.md".to_string(),
                    }),
                ),
            ),
            (
                Call::Mcp {
                    server: "fixture",
                    tool: "ping",
                },
                Expect::Event(
                    Who::Main,
                    tool_use(Tool::Mcp {
                        server: "fixture".to_string(),
                        tool: "ping".to_string(),
                        strings: vec!["/work/a".to_string(), "b".to_string()],
                    }),
                ),
            ),
            (
                Call::Other("WebFetch"),
                Expect::Event(
                    Who::Main,
                    tool_use(Tool::Other {
                        name: "WebFetch".to_string(),
                        strings: vec!["/work/a".to_string(), "b".to_string()],
                    }),
                ),
            ),
        ];
        for (call, expect) in steps {
            check(provider, Step::Tool(call), expect);
        }
    }
}

/// The request that sends the model everything emitted so far is a
/// response boundary. The same request sent again is a boundary in its own
/// right (ADR 0002), read exactly as the first. A request
/// to compact the conversation is no boundary, and is read as nothing.
#[test]
fn a_response_boundary() {
    for provider in Provider::ALL {
        let boundary = if provider.capabilities().response_boundary {
            Expect::Event(Who::Main, EventKind::ResponseBoundary)
        } else {
            Expect::NotSent
        };
        check(provider, Step::ResponseBoundary, boundary);
        check(
            provider,
            Step::RetriedRequest,
            Expect::IfSent(Who::Main, EventKind::ResponseBoundary),
        );
        check(provider, Step::CompactionRequest, Expect::Nothing);
        // It names the receipt a call of the response it answers has.
        let receipts = |step| {
            let payload = (provider.contract().payload)(step)?
                .replace("{CWD}", CWD)
                .replace("{HOME}", HOME);
            match provider.parse(payload.as_bytes()) {
                Parsed::Event { event, .. } => Some(event.receipts),
                _ => None,
            }
        };
        let call = receipts(Step::Tool(Call::Write("/work/project/a"))).expect("a tool call");
        assert_eq!(call.len(), 1, "{provider:?}: a call's own receipt");
        assert_eq!(receipts(Step::ResponseBoundary), Some(call), "{provider:?}");
    }
}

/// A finished response is read for the agent that gave it, the main agent
/// or a subagent.
#[test]
fn a_response_finishes() {
    for provider in Provider::ALL {
        check(
            provider,
            Step::ResponseFinished(Who::Main),
            Expect::Event(Who::Main, EventKind::ResponseFinished),
        );
        check(
            provider,
            Step::ResponseFinished(Who::Subagent),
            Expect::Event(Who::Subagent, EventKind::ResponseFinished),
        );
    }
}

/// Compaction starting and finished are read for the agent whose
/// conversation it is, the main agent or a subagent, where the provider
/// signals compaction.
#[test]
fn compaction_starts_and_finishes_for_the_main_agent_and_a_subagent() {
    for provider in Provider::ALL {
        let signalled = |who, kind| {
            if provider.capabilities().compaction_signals {
                Expect::Event(who, kind)
            } else {
                Expect::NotSent
            }
        };
        for who in [Who::Main, Who::Subagent] {
            check(
                provider,
                Step::CompactionStarting(who),
                signalled(who, EventKind::CompactionStarting),
            );
            check(
                provider,
                Step::CompactionFinished(who),
                signalled(who, EventKind::CompactionFinished),
            );
        }
    }
}

/// The end of a session is read as the main agent's.
#[test]
fn a_session_ends() {
    for provider in Provider::ALL {
        check(
            provider,
            Step::SessionEnd,
            Expect::Event(Who::Main, EventKind::SessionEnded),
        );
    }
}

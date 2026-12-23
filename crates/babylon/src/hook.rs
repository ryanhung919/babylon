//! `babylon hook`: the one command every hook registration runs.
//!
//! The provider is named on the command line, `babylon hook <provider>`,
//! and writes a payload to standard input. Its adapter turns the payload
//! into Babylon's own [`Event`]. This file holds the order of the steps
//! from there: scope is decided before any other fallible work, and the
//! complete response is serialized before anything is written (ADR 0005,
//! 0011).
//!
//! What a failure does depends on the event's kind. An enforcement hook
//! fails closed: it blocks the operation, with a reason for the agent. A
//! lifecycle hook fails open, in silence. How either is said to the
//! provider is the adapter's business. A payload that cannot be read well
//! enough to say which event it is counts as enforcement, because an
//! enforcement event let through would run unguarded. On some lifecycle
//! events, such as a finished response, the provider acts on a block too,
//! so once the event is known such a hook never blocks (`docs/hooks.md`).

use std::env;
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::checkout::{self, Located};
use crate::health;
use crate::policy;
use crate::project_index;
use crate::projects::{Resolver, Roots, SnapshotUse, Source};
use crate::provider::{Ending, Parsed, Provider, Reading};
use crate::resolver::{Decision, DecisionClass, Event, EventKind, Record, Tool};

mod agent_state;
mod call_paths;

use agent_state::AgentState;
use call_paths::CallPaths;

/// Whether a hook's failure must stop the operation it guards (ADR 0005).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookKind {
    /// Guards an operation, so a failure blocks it: fails closed.
    Enforcement,
    /// Only tracks state or adds a notice, so a failure leaves the agent
    /// working: fails open.
    Lifecycle,
}

/// Runs `babylon hook` with the arguments after `hook`, and returns the exit
/// status.
pub fn main(args: &[OsString]) -> ExitCode {
    let started = Instant::now();
    let Ended { ending, record } = run(args);
    let exit = ending.exit();
    if let Some(record) = record
        && exit.written
        && started.elapsed() < RECORD_WITHIN
    {
        // Not recorded, it is emitted again.
        let _ = record.commit();
    }
    exit.status
}

/// How long after a hook started it still records what it emitted. The
/// provider discards the answer of a hook that runs past its timeout of 5
/// seconds, and one that ends close to that may have lost its answer.
const RECORD_WITHIN: Duration = Duration::from_secs(4);

/// How a hook ends, and what to record once all of it is written.
struct Ended {
    ending: Ending,
    record: Option<Record>,
}

impl From<Ending> for Ended {
    fn from(ending: Ending) -> Ended {
        Ended {
            ending,
            record: None,
        }
    }
}

/// How `babylon hook` with the arguments after `hook` ends.
fn run(args: &[OsString]) -> Ended {
    let provider = match provider(args) {
        Ok(provider) => provider,
        Err(problem) => {
            return Ending::Status {
                status: 2,
                stderr: format!("babylon: {problem}\n{}\n", crate::USAGE),
            }
            .into();
        }
    };

    let mut input = Vec::new();
    if let Err(error) = io::stdin().lock().read_to_end(&mut input) {
        return fail(
            provider,
            None,
            &format!("cannot read the hook payload from standard input: {error}"),
        )
        .into();
    }
    let received = match provider.parse(&input) {
        Parsed::Event { event, reading } => Received {
            provider,
            event,
            reading,
        },
        Parsed::Unread => return provider.silent().into(),
        Parsed::Malformed { kind, problem } => {
            return fail(
                provider,
                kind,
                &format!("cannot read the hook payload: {problem}"),
            )
            .into();
        }
    };
    // The input buffer can be large (a `Write` of a big file); nothing
    // after this needs it.
    drop(input);

    let agent_state = AgentState::of(&received.event);
    if only_recorded(&received.event, agent_state.as_ref()) {
        return provider.silent().into();
    }
    // Before anything that can fail or take time, and wherever the new
    // epoch begins: what the last one held is not held in it.
    let started = agent_state
        .as_ref()
        .and_then(|state| state.start_epoch(&received.event));
    // Any hook run is activity of its session, wherever it is and whatever
    // comes of it.
    if let Some(agent_state) = &agent_state {
        agent_state.seen();
    }
    let (epoch, mut unrecorded) = match started {
        Some(Ok(epoch)) => (Some(epoch), None),
        Some(Err(problem)) => (None, Some(problem)),
        None => (None, None),
    };

    // Scope first: an operation that touches no place Babylon governs is
    // none of its business, and nothing else is tried.
    let installation = match read_installation() {
        Ok(installation) => installation,
        // Every tool call in every directory is blocked now, so a session
        // start says so, wherever it is: silence would only withhold why.
        // It still lets the session start.
        Err(problem) if matches!(received.event.kind, EventKind::SessionStarted { .. }) => {
            let home = crate::home().ok();
            let notice = Decision::Notice(health::broken_notice(&problem, home.as_deref()));
            let decision = received.with_unrecorded(notice, unrecorded);
            return received.answer(&decision).into();
        }
        Err(problem) => {
            let problem = format!("cannot tell whether this operation is in a project: {problem}");
            return received.fail(&problem).into();
        }
    };
    let looking = Instant::now();
    let paths = CallPaths::of(
        &received.event,
        &installation.home,
        &installation.resolver,
        || looking.elapsed(),
    );
    if !paths.in_scope(&installation.resolver) {
        // An epoch start that could not be recorded is Babylon's business
        // wherever it is: the record it could not replace is still there.
        // The project index is for every session, wherever it starts.
        let decision = received.with_unrecorded(Decision::Allow, unrecorded);
        return match received.with_index(decision, &installation.resolver) {
            Decision::Allow => provider.silent(),
            decision => received.answer(&decision),
        }
        .into();
    }
    if let EventKind::ToolUse { tool } = &received.event.kind {
        return received.decide_call(tool, paths, &installation, agent_state.as_ref());
    }
    if let Some(agent_state) = &agent_state {
        let tracked = agent_state.track(&received, &installation, epoch);
        unrecorded = unrecorded.or(tracked.err());
    }

    let Installation {
        home,
        installed,
        resolver,
    } = installation;
    let decision = health_notice(&received.event, home, installed, resolver.source());
    let decision = received.with_unrecorded(decision, unrecorded);
    let decision = received.with_index(decision, &resolver);
    received.answer(&decision).into()
}

/// Whether `event` is one whose only effect is on the agent's state, which
/// is then brought up to date: a response boundary, a finished response or
/// the end of a session. Wherever it happens, and whatever state Babylon is
/// in: an agent can work in a project from a folder outside every one, and
/// a boundary lost to a broken registry would leave it refused.
fn only_recorded(event: &Event, agent_state: Option<&AgentState>) -> bool {
    match event.kind {
        EventKind::SessionEnded => {
            if let Some(agent_state) = agent_state {
                agent_state.end_session();
            }
        }
        EventKind::ResponseBoundary | EventKind::ResponseFinished => {
            if let Some(agent_state) = agent_state {
                agent_state.advance(event);
            }
        }
        _ => return false,
    }
    true
}

/// An event as its provider sent it, with the row of the adapter's reading
/// table that read it, which its answer is written by.
struct Received {
    provider: Provider,
    event: Event,
    reading: &'static Reading,
}

impl Received {
    /// How the hook ends on the event, a call of `tool` at `paths` that is
    /// in scope. Whatever decides a call does so here, in order: command
    /// policy, then the gate. Policy needs no agent and records nothing, so
    /// a command it refuses gets the correction alone, and the retry gets
    /// what the gate says.
    fn decide_call(
        &self,
        tool: &Tool,
        paths: CallPaths,
        installation: &Installation,
        agent_state: Option<&AgentState>,
    ) -> Ended {
        if let Tool::Shell { command } = tool {
            let resolver = &installation.resolver;
            // Where the command runs decides, whatever other paths it names.
            let is_policed = |folder: &Path| resolver.polices(&resolver.resolve(folder));
            let declared = |folder: &Path, ecosystem| {
                let there = resolver.resolve(folder);
                let is_policed = resolver.polices(&there);
                is_policed.then(|| resolver.declared(&there, ecosystem))?
            };
            let is_top = |folder: &Path| resolver.is_top(&resolver.resolve(folder));
            let greenfield = |path: &Path| resolver.started_in(&resolver.resolve(path));
            let start = policy::Start {
                cwd: &self.event.cwd,
                home: &installation.home,
                has_cdpath: env::var_os("CDPATH").is_some_and(|folders| !folders.is_empty()),
                is_top: &is_top,
            };
            if let Some(reason) = policy::refusal(command, start, is_policed, declared, greenfield)
            {
                return self.answer(&Decision::Refuse(reason)).into();
            }
        }
        if matches!(tool, Tool::Write { .. })
            && let Some((folder, manifest)) = paths.starts_project(&installation.resolver)
        {
            let reason = policy::write_refusal(&folder, manifest);
            return self.answer(&Decision::Refuse(reason)).into();
        }
        let Some(agent_state) = agent_state else {
            return self
                .fail("it cannot tell which agent makes the call")
                .into();
        };
        let (decision, record) = agent_state.gate(self, tool, paths, installation);
        match self.written(&decision) {
            Ok(ending) => Ended { ending, record },
            // Nothing of the decision is said, so nothing is recorded.
            Err(problem) => self.fail(&problem).into(),
        }
    }

    /// `decision` on the event, an epoch start, which also says that the
    /// start could not be recorded because of `unrecorded`, if that is given
    /// and the event can carry a notice.
    fn with_unrecorded(&self, decision: Decision, unrecorded: Option<String>) -> Decision {
        let Some(problem) = unrecorded.filter(|_| self.can_carry_notice()) else {
            return decision;
        };
        let unrecorded = health::unrecorded_notice(&problem);
        match decision {
            Decision::Notice(notice) => Decision::Notice(format!("{notice} {unrecorded}")),
            Decision::Allow => Decision::Notice(unrecorded),
            other => other,
        }
    }

    /// `decision` on the event, with the command that creates a project and
    /// the project index after its notice when the event is a session start
    /// that can carry one. Together they stay within the provider's limit,
    /// and the notice is never what gives way.
    fn with_index(&self, decision: Decision, resolver: &Resolver) -> Decision {
        let due =
            matches!(self.event.kind, EventKind::SessionStarted { .. }) && self.can_carry_notice();
        let notice = match &decision {
            Decision::Allow if due => "",
            Decision::Notice(notice) if due => notice,
            _ => return decision,
        };
        let limit = self.provider.capabilities().context_limit;
        match project_index::after(notice, &resolver.projects(), limit) {
            Some(text) => Decision::Notice(text),
            None => decision,
        }
    }

    fn can_carry_notice(&self) -> bool {
        self.provider
            .capabilities()
            .can_carry(self.event.kind.class(), DecisionClass::Notice)
    }

    /// Ends the hook with `decision`. One the event cannot carry is a
    /// failure, as any other (ADR 0022).
    fn answer(&self, decision: &Decision) -> Ending {
        self.written(decision)
            .unwrap_or_else(|problem| self.fail(&problem))
    }

    /// `decision` as the provider reads it, or what is wrong when the event
    /// cannot carry it.
    fn written(&self, decision: &Decision) -> Result<Ending, String> {
        self.provider
            .answer(decision, self.event.kind.class(), self.reading)
            .map_err(|problem| format!("cannot write its answer: {problem}"))
    }

    /// Ends the hook on a failure, as the event's kind says.
    fn fail(&self, problem: &str) -> Ending {
        fail(self.provider, Some(self.reading.kind), problem)
    }
}

/// The provider the arguments after `hook` name. Every managed command
/// string names one (ADR 0021).
///
/// With no argument it is Claude Code. That is no default provider: it is
/// the former managed command string, which Claude Code's entries held
/// before ADR 0021. Settings written by an older release hold it until
/// install replaces it, a session started before that install keeps
/// running it, and a rollback leaves the settings as they are (ADR 0008).
/// A usage error there would block every tool call of that session, so it
/// stays answered.
///
/// A provider Babylon registers no hook with has nothing to answer, so
/// naming it is a usage error too.
fn provider(args: &[OsString]) -> Result<Provider, String> {
    let provider = match args {
        [] => Provider::Claude,
        [name] => name
            .to_str()
            .and_then(Provider::named)
            .ok_or_else(|| unexpected(name))?,
        [_, extra, ..] => return Err(unexpected(extra)),
    };
    if provider.hooks().is_empty() {
        return Err(format!(
            "Babylon registers no hooks with `{name}` yet, so `babylon hook {name}` has nothing \
             to answer",
            name = provider.name()
        ));
    }
    Ok(provider)
}

/// The usage error for an argument `hook` does not take.
fn unexpected(arg: &OsString) -> String {
    format!("unexpected argument `{}` for hook", arg.to_string_lossy())
}

/// The Babylon installation a hook runs under, as it reads it before it
/// can decide scope: the home directory, the install record and the
/// registry.
struct Installation {
    home: PathBuf,
    installed: Located,
    resolver: Resolver,
}

/// Reads the registry, found through the install record only: hooks never
/// honour the development override (ADR 0009).
///
/// A valid live registry that differs from the last-known-good snapshot
/// replaces it. While the live registry is invalid or unreadable, a
/// compatible snapshot answers instead. When neither can be used this
/// fails, whatever the targets: without a registry nothing says where the
/// projects root is or which repositories are listed, so no target can be
/// shown to be outside every project.
fn read_installation() -> Result<Installation, String> {
    let home = crate::home()?;
    let installed = checkout::locate_installation(&home)?;
    let roots = Roots {
        checkout: &installed.checkout,
        home: &home,
    };
    let resolver = Resolver::load(
        roots,
        SnapshotUse::for_hook(installed.installation_id.as_ref()),
    )
    .map_err(|problem| match installed.installation_id {
        Some(_) => problem,
        // A snapshot is tagged with an installation identity, and is this
        // hook's to use only under an identity that names the release the
        // hook runs from. A record that names none, or another release's
        // (an install killed before it rewrote the record leaves that),
        // gives it nothing to fall back on. Without this the reason would
        // not say why.
        None => format!(
            "{problem}; and no last-known-good snapshot was consulted, because the install \
             record {} {}",
            checkout::record_path(&home).display(),
            checkout::why_untrusted(&installed)
        ),
    })?;
    Ok(Installation {
        home,
        installed,
        resolver,
    })
}

/// The notice of a session start that something is wrong with Babylon, if
/// anything is: only the checks cheap enough for a hook run (ADR 0016,
/// 0017). Any other event is allowed.
fn health_notice(event: &Event, home: PathBuf, installed: Located, registry: &Source) -> Decision {
    match event.kind {
        EventKind::SessionStarted { .. } => {
            let context = health::hook_context(home, installed, registry);
            match health::notice(&health::run(&context, health::Checks::SessionStart)) {
                Some(notice) => Decision::Notice(notice),
                None => Decision::Allow,
            }
        }
        _ => Decision::Allow,
    }
}

/// The outcome of a failure: an enforcement event, or one whose kind is
/// unknown, is blocked with `problem` as the reason; a lifecycle event is
/// let through in silence.
fn fail(provider: Provider, kind: Option<HookKind>, problem: &str) -> Ending {
    match kind {
        Some(HookKind::Lifecycle) => provider.silent(),
        Some(HookKind::Enforcement) | None => provider.block(&format!(
            "Babylon blocked this operation because its hook failed: {problem}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `provider` reads from `payload`.
    fn read(provider: Provider, payload: &str) -> Received {
        match provider.parse(payload.as_bytes()) {
            Parsed::Event { event, reading } => Received {
                provider,
                event,
                reading,
            },
            _ => panic!("{provider:?} does not read {payload}"),
        }
    }

    /// A tool call, which every provider reads the same way: an MCP tool,
    /// whose input is not read.
    const TOOL_CALL: &str = r#"{"session_id":"s","hook_event_name":"PreToolUse","cwd":"/","tool_name":"mcp__s__t","tool_input":{}}"#;

    const SESSION_START: &str = r#"{"hook_event_name":"SessionStart","cwd":"/"}"#;

    #[test]
    fn a_refused_tool_call_exits_2_with_the_reason_on_standard_error() {
        for provider in Provider::ALL {
            let received = read(provider, TOOL_CALL);
            let decision = Decision::Refuse("not in this project".to_string());
            assert_eq!(
                received.answer(&decision),
                Ending::Status {
                    status: 2,
                    stderr: "babylon hook: not in this project\n".to_string(),
                },
                "{provider:?}"
            );
        }
    }

    /// A decision the event cannot carry is a hook failure: on a tool call,
    /// an enforcement event, it blocks; on a session start, a lifecycle
    /// event, it is silent.
    #[test]
    fn a_decision_the_event_cannot_carry_blocks_a_tool_call_and_is_silent_on_a_session_start() {
        for provider in Provider::ALL {
            let received = read(provider, TOOL_CALL);
            assert_eq!(
                received.answer(&Decision::Notice("hi".to_string())),
                Ending::Status {
                    status: 2,
                    stderr: "babylon hook: Babylon blocked this operation because its hook \
                             failed: cannot write its answer: it was asked to answer a tool \
                             call with a notice, which that event cannot carry\n"
                        .to_string(),
                },
                "{provider:?}: a notice on a tool call"
            );

            let received = read(provider, SESSION_START);
            assert_eq!(
                received.answer(&Decision::Refuse("no".to_string())),
                Ending::Status {
                    status: 0,
                    stderr: String::new(),
                },
                "{provider:?}: a refusal on a session start"
            );
        }
    }
}

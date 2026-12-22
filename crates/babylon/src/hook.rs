//! `babylon hook`: the one command every hook registration runs.
//!
//! The provider is named on the command line, `babylon hook <provider>`,
//! and none is the default. `babylon hook` alone is the string Claude
//! Code's entries held before ADR 0021, still answered as Claude Code's. The provider writes a
//! payload to standard input, and the event is read from it. Its adapter,
//! reached only through [`Provider`], turns the payload into Babylon's own
//! [`Event`] (the resolver core's, ADR 0022), the dispatcher decides scope
//! before any other fallible work, and the complete response is serialized
//! before anything is written (ADR 0005, 0011).
//!
//! What a failure does depends on the event's kind. An enforcement hook
//! fails closed: it blocks the operation, with a reason for the agent. A
//! lifecycle hook fails open, in silence. How either is said to the
//! provider is the adapter's business. A payload that cannot be read well
//! enough to say which event it is counts as enforcement, because an
//! enforcement event let through would run unguarded. On some lifecycle
//! events, such as a finished response, the provider acts on a block too,
//! so once the event is known such a hook never blocks (`docs/hooks.md`).

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::checkout::{self, Located};
use crate::health;
use crate::project_index;
use crate::projects::{Resolution, Resolver, Roots, SnapshotUse, Source};
use crate::provider::{Ending, Parsed, Provider, Reading};
use crate::resolver::{
    self, Agent, Decision, DecisionClass, Epoch, Event, EventKind, Kept, Place, Record, Store,
    Tool, ToolClass, Touched, VersionId,
};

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

/// How long the words of one call are looked up on disk. A word takes 2 to
/// 60 microseconds, so this is some thousands of them; below a folder that
/// macOS mounts on demand (`/home`) one lookup takes 18 ms.
const WORDS_WITHIN: Duration = Duration::from_millis(200);

/// How long the chains of what a call touches are worked out, at about 3 ms
/// for each folder. With [`WORDS_WITHIN`] it stays far from
/// [`RECORD_WITHIN`]. A file write is not bounded: 1,000 folders take 0.2 s.
const CHAINS_WITHIN: Duration = Duration::from_secs(1);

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
        // A usage error, as for every command.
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
    let (event, reading) = match provider.parse(&input) {
        Parsed::Event { event, reading } => (event, reading),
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

    let agent_state = AgentState::of(&event);
    if only_recorded(&event, agent_state.as_ref()) {
        return provider.silent().into();
    }
    // Before anything that can fail or take time, and wherever the new
    // epoch begins: what the last one held is not held in it.
    let started = agent_state
        .as_ref()
        .filter(|state| state.begins_epoch(&event))
        .map(|state| state.store.start_epoch(&state.agent));
    // Any hook run is activity of its session, wherever it is and whatever
    // comes of it.
    if let Some(agent_state) = &agent_state {
        agent_state.store.seen(&agent_state.agent);
    }
    let (epoch, mut unrecorded) = match started {
        Some(Ok(epoch)) => (Some(epoch), None),
        Some(Err(problem)) => (None, Some(problem)),
        None => (None, None),
    };

    // Scope first: an operation that touches no project or greenfield
    // directory is none of Babylon's business, and nothing else is tried.
    let installation = match read_installation() {
        Ok(installation) => installation,
        // Every tool call in every directory is blocked now, so a session
        // start says so, wherever it is: silence would only withhold why.
        // It still lets the session start.
        Err(problem) if matches!(event.kind, EventKind::SessionStarted { .. }) => {
            let home = crate::home().ok();
            let notice = Decision::Notice(health::broken_notice(&problem, home.as_deref()));
            let decision = with_unrecorded(provider, &event, notice, unrecorded);
            return answer(provider, &decision, &event, reading).into();
        }
        Err(problem) => {
            return fail(
                provider,
                Some(reading.kind),
                &format!("cannot tell whether this operation is in a project: {problem}"),
            )
            .into();
        }
    };
    let looking = Instant::now();
    let touches = Touches::of(&event, &installation.home, &installation.resolver, || {
        looking.elapsed()
    });
    if !touches.in_scope(&installation.resolver) {
        // An epoch start that could not be recorded is Babylon's business
        // wherever it is: the record it could not replace is still there.
        // The project index is for every session, wherever it starts.
        let decision = with_unrecorded(provider, &event, Decision::Allow, unrecorded);
        return match with_index(provider, &event, decision, &installation.resolver) {
            Decision::Allow => provider.silent(),
            decision => answer(provider, &decision, &event, reading),
        }
        .into();
    }
    if let EventKind::ToolUse { tool } = &event.kind {
        return gated(
            provider,
            tool,
            (&event, touches),
            reading,
            &installation,
            agent_state.as_ref(),
        );
    }
    if let Some(agent_state) = &agent_state {
        let tracked = agent_state.track(provider, &event, &installation, epoch);
        unrecorded = unrecorded.or(tracked.err());
    }

    let Installation {
        home,
        installed,
        resolver,
    } = installation;
    let decision = decide(&event, home, installed, resolver.source());
    let decision = with_unrecorded(provider, &event, decision, unrecorded);
    let decision = with_index(provider, &event, decision, &resolver);
    answer(provider, &decision, &event, reading).into()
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
                let _ = agent_state.store.end_session(&agent_state.agent);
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

/// How the hook ends on `event`, a call of `tool` that is in scope, once
/// the gate has decided it.
fn gated(
    provider: Provider,
    tool: &Tool,
    (event, touches): (&Event, Touches),
    reading: &Reading,
    installation: &Installation,
    agent_state: Option<&AgentState>,
) -> Ended {
    let Some(agent_state) = agent_state else {
        let problem = "it cannot tell which agent makes the call";
        return fail(provider, Some(reading.kind), problem).into();
    };
    let (decision, record) = agent_state.gate(provider, (event, tool), touches, installation);
    match provider.answer(&decision, event.kind.class(), reading) {
        Ok(ending) => Ended { ending, record },
        // Nothing of the decision is said, so nothing is recorded.
        Err(_) => answer(provider, &decision, event, reading).into(),
    }
}

/// `decision` on `event`, an epoch start, which also says that the start
/// could not be recorded because of `unrecorded`, if that is given and the
/// event can carry a notice.
fn with_unrecorded(
    provider: Provider,
    event: &Event,
    decision: Decision,
    unrecorded: Option<String>,
) -> Decision {
    let carried = provider
        .capabilities()
        .can_carry(event.kind.class(), DecisionClass::Notice);
    let Some(problem) = unrecorded.filter(|_| carried) else {
        return decision;
    };
    let unrecorded = health::unrecorded_notice(&problem);
    match decision {
        Decision::Notice(notice) => Decision::Notice(format!("{notice} {unrecorded}")),
        Decision::Allow => Decision::Notice(unrecorded),
        other => other,
    }
}

/// `decision` on `event`, with the project index after its notice when the
/// event is a session start that can carry one. The two together stay
/// within the provider's limit, and the notice is never what gives way.
fn with_index(
    provider: Provider,
    event: &Event,
    decision: Decision,
    resolver: &Resolver,
) -> Decision {
    let capabilities = provider.capabilities();
    let due = matches!(event.kind, EventKind::SessionStarted { .. })
        && capabilities.can_carry(event.kind.class(), DecisionClass::Notice);
    let notice = match &decision {
        Decision::Allow if due => "",
        Decision::Notice(notice) if due => notice,
        _ => return decision,
    };
    match project_index::after(notice, &resolver.projects(), capabilities.context_limit) {
        Some(text) => Decision::Notice(text),
        None => decision,
    }
}

/// Where the state of an event's agent is kept.
///
/// A state that is missing, or of an epoch before the one its agent
/// is in, holds nothing, so all a problem with writing one can cost is an
/// instruction delivered again. An epoch start that cannot be marked could
/// cost more, an instruction withheld on credit from before it, so
/// [`Store::read`] trusts no state while that lasts. A start says in its
/// notice when it could not be recorded.
struct AgentState {
    store: Store,
    home: PathBuf,
    agent: Agent,
}

impl AgentState {
    /// `None` when `event` does not say its agent, or there is no home
    /// directory to keep state in.
    fn of(event: &Event) -> Option<AgentState> {
        let agent = event.agent.clone()?;
        let home = crate::home().ok()?;
        Some(AgentState {
            store: Store::new(&home),
            home,
            agent,
        })
    }

    /// Records `event`, a response boundary or a finished response. Best
    /// effort: a lost one costs up to two more refusals.
    fn advance(&self, event: &Event) {
        let _ = match event.kind {
            EventKind::ResponseBoundary => self.store.boundary(&self.agent, &event.receipts),
            _ => self.store.finished(&self.agent),
        };
        self.store.seen(&self.agent);
    }

    /// Whether `event` begins a context epoch of the agent. A subagent's
    /// start that does not name the subagent does not: the agent it seems to
    /// come from is the main agent, whose epoch goes on.
    fn begins_epoch(&self, event: &Event) -> bool {
        match event.kind {
            EventKind::SessionStarted { .. } => true,
            EventKind::SubagentStarted => self.agent.subagent().is_some(),
            _ => false,
        }
    }

    /// Brings the agent's state up to date with `event`, which is in scope.
    /// An event that started `epoch` credits what `provider` loaded by
    /// itself. State is
    /// tagged with the installation's identity, so without a trusted one
    /// none is written. The error says why the start of an epoch could not
    /// be recorded.
    fn track(
        &self,
        provider: Provider,
        event: &Event,
        installation: &Installation,
        epoch: Option<Epoch>,
    ) -> Result<(), String> {
        let Some(id) = &installation.installed.installation_id else {
            return Ok(());
        };
        if let Some(epoch) = epoch {
            let held = self.native_held(provider, event, &installation.resolver);
            let credited = self.store.credit(id, &self.agent, epoch, held);
            self.store.prune(&self.agent);
            return credited;
        }
        Ok(())
    }

    /// Decides `event`, a call of `tool` that touches `touches`, which is in scope,
    /// where the provider is governed. A call that no instructions apply to
    /// only brings the agent's state up to date, and the next one tries
    /// again if that fails.
    fn gate(
        &self,
        provider: Provider,
        (event, tool): (&Event, &Tool),
        touches: Touches,
        installation: &Installation,
    ) -> (Decision, Option<Record>) {
        let id = installation.installed.installation_id.as_ref();
        let touched = if provider.capabilities().governed() {
            let started = Instant::now();
            let resolver = &installation.resolver;
            self.touched(provider, tool, touches, resolver, || started.elapsed())
        } else {
            Vec::new()
        };
        if touched.iter().all(|touched| touched.chain.is_empty()) {
            if let Some(id) = id {
                let _ = self.store.ensure(id, &self.agent);
            }
            return (Decision::Allow, None);
        }
        let kept = match id {
            Some(installation) => Ok(Kept {
                store: &self.store,
                installation,
                agent: &self.agent,
                receipt: event.receipts.first().map(String::as_str),
            }),
            None => Err(format!(
                "the install record {} {}",
                checkout::record_path(&self.home).display(),
                checkout::why_untrusted(&installation.installed)
            )),
        };
        resolver::decide(provider.capabilities(), tool.class(), &touched, kept)
    }

    /// What a call of `tool` that touches `touches` touches in each project,
    /// in order, each chain of a worktree once. A search takes the chain of
    /// the worktree's top folder alone. The first is always worked out, and
    /// the rest while `elapsed` is within [`CHAINS_WITHIN`], except that a
    /// file write waits for all of them: one left out would let it through.
    fn touched(
        &self,
        provider: Provider,
        tool: &Tool,
        touches: Touches,
        resolver: &Resolver,
        elapsed: impl Fn() -> Duration,
    ) -> Vec<Touched> {
        let mut chains = Chains {
            provider,
            home: &self.home,
            folders: HashMap::new(),
            touched: Vec::new(),
        };
        let at_top = tool.class() == ToolClass::Search;
        let cwd = touches.cwd_is_target.then_some(touches.cwd);
        let mut there = cwd.into_iter().chain(touches.named);
        for first in there.by_ref().take(1) {
            chains.add(first, at_top);
        }
        let go_on = || tool.class() == ToolClass::Write || elapsed() < CHAINS_WITHIN;
        for there in there.take_while(|_| go_on()) {
            chains.add(there, at_top);
        }
        // They are new places in the folder the call works in, so its chain
        // is theirs unless instructions there apply by path.
        if chains.folders.values().any(|by_path| *by_path) {
            for path in touches.new.iter().take_while(|_| go_on()) {
                chains.add(resolver.resolve(path), at_top);
            }
        }
        chains.touched
    }

    /// The versions the agent holds natively in the epoch `event` begins in
    /// its working directory. None when that is in no project.
    fn native_held(
        &self,
        provider: Provider,
        event: &Event,
        resolver: &Resolver,
    ) -> Vec<VersionId> {
        let here = resolver.resolve(&event.cwd);
        let Some(project) = &here.project else {
            return Vec::new();
        };
        let place = Place {
            worktree: &project.worktree,
            target: &here.path,
            home: &self.home,
        };
        let dialect = provider.dialect(&self.home, &place);
        resolver::native_held(
            &event.kind,
            &self.agent,
            &dialect,
            &place,
            &project.repository,
        )
    }
}

/// Where an event happened and what its tool call touches.
struct Touches {
    cwd: Resolution,
    cwd_is_target: bool,
    named: Vec<Resolution>,
    /// Paths in the working directory that name nothing yet.
    new: Vec<PathBuf>,
}

impl Touches {
    /// The working directory comes first and is always looked at; the words
    /// of the call are while `elapsed` is within [`WORDS_WITHIN`].
    fn of(
        event: &Event,
        home: &Path,
        resolver: &Resolver,
        elapsed: impl Fn() -> Duration,
    ) -> Touches {
        let cwd = resolver.resolve(&event.cwd);
        let mut named = Vec::new();
        let new = event.paths(
            home,
            |path| named.push(resolver.resolve(&path)),
            || elapsed() < WORDS_WITHIN,
        );
        Touches {
            cwd,
            cwd_is_target: event.works_in_cwd(),
            named,
            new,
        }
    }

    /// Whether any of it is in a project or a greenfield directory, or in
    /// the Babylon checkout.
    fn in_scope(&self, resolver: &Resolver) -> bool {
        std::iter::once(&self.cwd).chain(&self.named).any(|there| {
            there.project.is_some()
                || resolver.greenfield_of(there).is_some()
                || resolver.in_checkout(there)
        })
    }
}

/// The chains of the targets of one call, worked out as they are met.
struct Chains<'a> {
    provider: Provider,
    home: &'a Path,
    /// Each folder whose chain is known, with whether instructions there
    /// apply by path. Where none do, one chain is right for the folder and
    /// everything directly in it: a command that names a thousand files of
    /// one folder reads its instructions once.
    folders: HashMap<PathBuf, bool>,
    touched: Vec<Touched>,
}

impl Chains<'_> {
    /// Adds the chain that applies at `there`, or at the top of its
    /// worktree, unless it is there already or `there` is in no project.
    fn add(&mut self, there: Resolution, at_top: bool) {
        let Some(project) = there.project else {
            return;
        };
        let target = if at_top {
            project.worktree.clone()
        } else {
            there.path
        };
        let folder = match target.parent() {
            Some(parent) if !target.is_dir() => parent,
            _ => &target,
        };
        if self.folders.get(folder) == Some(&false) {
            return;
        }
        let place = Place {
            worktree: &project.worktree,
            target: &target,
            home: self.home,
        };
        let found = resolver::find(&self.provider.dialect(self.home, &place), &place);
        self.folders.insert(folder.to_path_buf(), found.by_path);
        let chain: Vec<_> = found
            .chain
            .into_iter()
            .map(|version| (VersionId::new(&project.repository, &version), version))
            .collect();
        let known = self.touched.iter().any(|touched| {
            let ids = touched.chain.iter().map(|(id, _)| id);
            touched.worktree == project.worktree && ids.eq(chain.iter().map(|(id, _)| id))
        });
        if !known {
            self.touched.push(Touched {
                project: project.id,
                worktree: project.worktree,
                chain,
            });
        }
    }
}

/// Ends the hook with `decision` on `event`, read by `reading`. A decision
/// the event cannot carry is a failure, as any other (ADR 0022).
fn answer(provider: Provider, decision: &Decision, event: &Event, reading: &Reading) -> Ending {
    match provider.answer(decision, event.kind.class(), reading) {
        Ok(ending) => ending,
        Err(problem) => fail(
            provider,
            Some(reading.kind),
            &format!("cannot write its answer: {problem}"),
        ),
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
        // The former managed command string of Claude Code's entries.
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

/// Babylon's decision for an in-scope event. A session start says, in
/// one line, what is wrong with Babylon, if anything: only the checks cheap
/// enough for a hook run (ADR 0016, 0017). Nothing else is decided yet.
fn decide(event: &Event, home: PathBuf, installed: Located, registry: &Source) -> Decision {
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
    use std::cell::Cell;

    use super::*;
    use crate::testing::Temp;

    /// A clock on which each look at the time finds that `step` has passed
    /// since the last: a slow disk, as the bounds see one.
    fn slow(step: Duration) -> impl Fn() -> Duration {
        let now = Cell::new(Duration::ZERO);
        move || now.replace(now.get() + step)
    }

    /// A home with a project `shop` that has `folders` folders, each with
    /// instructions, and what a shell command of `words` in `cwd` touches
    /// when each word takes 20 ms.
    fn touched_slowly(folders: usize, cwd: &str, words: &str) -> (Temp, Resolver, Touches) {
        let temp = Temp::new();
        temp.write(
            "babylon/config/projects.toml",
            "projects_root = \"~/Projects\"\n",
        );
        temp.write("Projects/shop/.git/HEAD", "ref: refs/heads/main\n");
        temp.write("Elsewhere/a.txt", "");
        for number in 0..folders {
            temp.write(&format!("Projects/shop/f{number}/CLAUDE.md"), "Rule.\n");
            temp.write(&format!("Projects/shop/f{number}/AGENTS.md"), "Rule.\n");
        }
        let checkout = temp.join("babylon");
        let roots = Roots {
            checkout: &checkout,
            home: temp.path(),
        };
        let resolver = Resolver::load(roots, SnapshotUse::LiveOnly).expect("registry");
        let event = Event {
            agent: None,
            receipts: Vec::new(),
            cwd: temp.join(cwd),
            kind: EventKind::ToolUse {
                tool: Tool::Shell {
                    command: words.to_string(),
                },
            },
        };
        let touches = Touches::of(
            &event,
            temp.path(),
            &resolver,
            slow(Duration::from_millis(20)),
        );
        (temp, resolver, touches)
    }

    /// Where every lookup is slow, the words are looked at for 200 ms, ten
    /// of them here, and the call is judged on those and on its working
    /// directory.
    #[test]
    fn words_are_looked_up_for_a_bounded_time_and_the_working_directory_always() {
        let missing: String = (0..500).map(|n| format!(" /no-such/{n}")).collect();
        let project = "~/Projects/shop/a";
        let named = |cwd: &str, command: &str| {
            let (_temp, resolver, touches) = touched_slowly(0, cwd, command);
            let count = touches.named.len();
            (count, touches.in_scope(&resolver))
        };
        assert_eq!(
            named("Elsewhere", &format!("{project}{missing}")),
            (10, true)
        );
        assert_eq!(
            named("Elsewhere", &format!("{missing} {project}")),
            (10, false)
        );
        assert_eq!(named("Projects/shop", &missing), (10, true));
    }

    /// A call that names nine folders of a project it works in: the chain of
    /// the working directory is always worked out, and those of the folders
    /// for a second, however long each takes. A file write is not cut short.
    #[test]
    fn chains_are_worked_out_for_a_bounded_time() {
        let words: String = (0..9).map(|n| format!("f{n}/a ")).collect();
        for provider in Provider::ALL {
            for (step, expected) in [(100, 10), (300, 5), (5_000, 2)] {
                let (temp, resolver, touches) = touched_slowly(9, "Projects/shop", &words);
                let state = AgentState {
                    store: Store::new(temp.path()),
                    home: temp.path().to_path_buf(),
                    agent: Agent::new(provider.name(), "s".to_string(), None).expect("an agent"),
                };
                let tool = Tool::Shell {
                    command: String::new(),
                };
                let clock = slow(Duration::from_millis(step));
                let touched = state.touched(provider, &tool, touches, &resolver, clock);
                assert_eq!(touched.len(), expected, "{provider:?} {step}");

                let (_same, resolver, touches) = touched_slowly(9, "Projects/shop", &words);
                let tool = Tool::Write { paths: Vec::new() };
                let clock = slow(Duration::from_millis(step));
                let touched = state.touched(provider, &tool, touches, &resolver, clock);
                assert_eq!(touched.len(), 10, "{provider:?} {step}: a write");
            }
        }
    }

    /// The event and reading `provider` reads from `payload`.
    fn read(provider: Provider, payload: &str) -> (Event, &'static Reading) {
        match provider.parse(payload.as_bytes()) {
            Parsed::Event { event, reading } => (event, reading),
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
            let (event, reading) = read(provider, TOOL_CALL);
            let decision = Decision::Refuse("not in this project".to_string());
            assert_eq!(
                answer(provider, &decision, &event, reading),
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
            let (event, reading) = read(provider, TOOL_CALL);
            assert_eq!(
                answer(
                    provider,
                    &Decision::Notice("hi".to_string()),
                    &event,
                    reading
                ),
                Ending::Status {
                    status: 2,
                    stderr: "babylon hook: Babylon blocked this operation because its hook \
                             failed: cannot write its answer: it was asked to answer a tool \
                             call with a notice, which that event cannot carry\n"
                        .to_string(),
                },
                "{provider:?}: a notice on a tool call"
            );

            let (event, reading) = read(provider, SESSION_START);
            assert_eq!(
                answer(
                    provider,
                    &Decision::Refuse("no".to_string()),
                    &event,
                    reading
                ),
                Ending::Status {
                    status: 0,
                    stderr: String::new(),
                },
                "{provider:?}: a refusal on a session start"
            );
        }
    }
}

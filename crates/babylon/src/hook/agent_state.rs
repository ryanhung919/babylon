//! The state of the agent an event comes from: what the event does to it,
//! and the gate, which decides a tool call by it.

use std::path::PathBuf;
use std::time::Instant;

use super::{CallPaths, Installation};
use crate::checkout;
use crate::projects::Resolver;
use crate::provider::Provider;
use crate::resolver::{
    self, Agent, Decision, Epoch, Event, EventKind, Kept, Place, Record, Store, Tool, VersionId,
};

/// Where the state of an event's agent is kept.
///
/// A state that is missing, or of an epoch before the one its agent
/// is in, holds nothing, so all a problem with writing one can cost is an
/// instruction delivered again. An epoch start that cannot be marked could
/// cost more, an instruction withheld on credit from before it, so
/// [`Store::read`] trusts no state while that lasts. A start says in its
/// notice when it could not be recorded.
pub(super) struct AgentState {
    store: Store,
    home: PathBuf,
    agent: Agent,
}

impl AgentState {
    /// `None` when `event` does not say its agent, or there is no home
    /// directory to keep state in.
    pub(super) fn of(event: &Event) -> Option<AgentState> {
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
    pub(super) fn advance(&self, event: &Event) {
        let _ = match event.kind {
            EventKind::ResponseBoundary => self.store.boundary(&self.agent, &event.receipts),
            _ => self.store.finished(&self.agent),
        };
        self.store.seen(&self.agent);
    }

    /// Starts a new context epoch of the agent, if `event` begins one. The
    /// error says why it could not be recorded.
    pub(super) fn start_epoch(&self, event: &Event) -> Option<Result<Epoch, String>> {
        self.begins_epoch(event)
            .then(|| self.store.start_epoch(&self.agent))
    }

    /// Records activity of the agent's session, best effort.
    pub(super) fn seen(&self) {
        self.store.seen(&self.agent);
    }

    /// Records the end of the agent's session, best effort.
    pub(super) fn end_session(&self) {
        let _ = self.store.end_session(&self.agent);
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
    pub(super) fn track(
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

    /// Decides `event`, a call of `tool` at `paths`, which is in scope, where
    /// the provider is governed. A call that no instructions apply to
    /// only brings the agent's state up to date, and the next one tries
    /// again if that fails.
    pub(super) fn gate(
        &self,
        provider: Provider,
        (event, tool): (&Event, &Tool),
        paths: CallPaths,
        installation: &Installation,
    ) -> (Decision, Option<Record>) {
        let id = installation.installed.installation_id.as_ref();
        let chains = if provider.capabilities().governed() {
            let started = Instant::now();
            let resolver = &installation.resolver;
            paths.project_chains(provider, &self.home, tool, resolver, || started.elapsed())
        } else {
            Vec::new()
        };
        if chains.iter().all(|project| project.chain.is_empty()) {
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
        resolver::decide(provider.capabilities(), tool.class(), &chains, kept)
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
            path: &here.path,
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

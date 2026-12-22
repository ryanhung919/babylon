//! What Babylon remembers about each agent between hook runs (ADR 0006):
//! which instruction versions the agent holds in its context.
//!
//! ```text
//! ~/.local/state/babylon/agents/
//!   locks/session-<00 to 3f>.lock, agent-<00 to 3f>.lock
//!                                             empty lock files, never deleted
//!   sessions/<namespace>/<session id>/
//!     main.json, main.epoch                     the main agent's state and epoch mark
//!     agent-<agent id>.json, agent-<agent id>.epoch     a subagent's
//! ```
//!
//! The rules:
//!
//! - **A state file is replaced by an atomic rename**, so a hook killed at
//!   any instant leaves the whole old state or the whole new one.
//! - **A state file is changed with two locks held**: the agent's, so that
//!   one hook of it at a time does, and the session's, shared, so that the
//!   session is not removed meanwhile. Removing a session takes its lock
//!   exclusively. So the agents of one session, whose hooks often run at
//!   once, never wait for each other. A lock is one of a fixed set of files
//!   chosen by the id, separate from the state, so it is never replaced or
//!   deleted with it; two that share a file only wait for each other for a
//!   moment. The session's is always taken first, and the two sets have no
//!   file in common, so no two hooks can each wait for the other. A read
//!   takes no lock.
//! - **An epoch start overwrites the agent's epoch mark, without the lock.**
//!   The mark names the epoch the agent is in, by a number and a nonce no
//!   other epoch has. A state names the epoch it was written in, and is
//!   trusted only while the mark names the same one. So from the instant the
//!   old mark is gone no earlier credit counts: not when the start never
//!   gets the lock, not when it is killed before it writes the new state,
//!   and not when a hook that read the old state writes it back afterwards.
//! - **State that cannot be trusted is no state**: of another epoch than the
//!   mark's, damaged, too large, of another schema, written under another
//!   installation identity, or another agent's (on a volume that ignores
//!   case, two ids can name one file). It is replaced by the next change.
//!   Nothing is held then, so the worst that follows is that an instruction
//!   is delivered again.
//! - **A mark that cannot be written is no mark.** Where a start cannot
//!   write one it cannot end the old epoch, and says so in its notice. A
//!   reader therefore opens the mark for writing too, and trusts no state
//!   when it cannot. The gate (#28) must take that as an agent that holds
//!   nothing, and must not look for the state another way.
//! - **A version is emitted, then delivered** (ADR 0002). An emission is
//!   recorded after it was written to the provider. A response boundary
//!   marks it, and the agent's next tool call or finished response, which
//!   only a later response can bring, makes it delivered.
//! - **A boundary covers the emissions it names.** A model that was
//!   interrupted never sees the answer of the call it was making, so where
//!   the provider says which calls a boundary answers, an emission of
//!   another call is lost: nothing is held, and it is emitted again. A
//!   version is lost once in an epoch at most. Its next emission is covered
//!   by any boundary, or a provider that never named a call would have it
//!   refused for ever.
//! - **A hook that changes nothing writes nothing.** The modification time
//!   of a session's folder says when the session was last seen, so a hook of
//!   any of its agents that finds it a day old brings it up to date.
//! - **A session is stale** when no hook of it was seen for [`STALE`]. A
//!   session start removes a bounded number of those.

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use babylon_shared::{Longer, read_small_file};
use serde::{Deserialize, Serialize};

use super::discovery::Version;
use super::event::Agent;
use crate::checkout::InstallationId;
use crate::files::{self, Lock, Prepared, Untaken, fnv1a64};
use crate::nonce::nonce;

#[cfg(test)]
mod tests;

/// The folder of all agents' state, inside the home directory.
const FOLDER: &str = ".local/state/babylon/agents";

/// The format of a state file. It goes up when the format changes in a way
/// an older or newer build would read differently, and when a build credits
/// by other rules: during an install, a hook of the older build can write a
/// state under the newer one's identity (`checkout::running_release`).
const SCHEMA: u32 = 3;

/// The largest state file read. A version takes about 200 bytes, so this
/// holds thousands.
const LIMIT: u64 = 1024 * 1024;

/// The largest epoch mark read; one takes about 50 bytes.
const MARK_LIMIT: u64 = 256;

/// How many lock files sessions share, and how many agents do.
const LOCKS: u64 = 64;

/// How long a hook waits for a lock. A holder needs a few milliseconds, so
/// a wait this long means it is stuck. A hook makes one change, for which it
/// takes two locks, so it waits well under the hooks' timeout of 5 seconds.
const LOCK_WAIT: Duration = Duration::from_secs(1);

/// How long ago a session was last seen before a hook of it records that it
/// was seen again.
const SEEN_AGAIN: Duration = Duration::from_secs(24 * 60 * 60);

/// How long after its last hook a session's state is removed. Far longer
/// than [`SEEN_AGAIN`], and than a session is left open between two uses.
const STALE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How many sessions one session start looks at for stale ones.
const PRUNE_AT_ONCE: usize = 64;

/// One instruction version, whichever worktree it was read in: the
/// repository's identity, the path from the worktree's top folder and the
/// content hash (ADR 0006).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionId {
    /// The git common directory, with symlinks resolved.
    repository: String,
    path: String,
    hash: String,
}

impl VersionId {
    pub fn new(repository: &Path, version: &Version) -> VersionId {
        VersionId {
            repository: repository.to_string_lossy().into_owned(),
            path: version.path.clone(),
            hash: version.hash.to_string(),
        }
    }
}

/// How an agent stands to an instruction version in its current epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holding {
    /// The provider loaded it when the epoch began.
    NativeHeld,
    /// Babylon delivered it.
    Delivered,
    /// Babylon produced it, and nothing shows yet that the model saw it.
    Emitted,
    /// Neither: as far as Babylon knows, it is not in the agent's context.
    NotHeld,
}

/// One context epoch of one agent, as its mark and its state name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Epoch {
    /// Counted from 1, for people. It starts again when the mark was lost.
    number: u64,
    /// What tells the epoch from every other, whatever their numbers.
    nonce: u64,
}

/// One agent's state, as its file holds it.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    schema: u32,
    installation: String,
    namespace: String,
    session: String,
    subagent: Option<String>,
    epoch: Epoch,
    native_held: Vec<VersionId>,
    delivered: Vec<VersionId>,
    emitted: Vec<Emission>,
    /// The versions whose emission was lost once.
    lost: Vec<VersionId>,
}

/// A version produced for the agent and not delivered yet (ADR 0002).
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Emission {
    version: VersionId,
    /// Whether a response boundary came after it: the model's next request
    /// has it, so the next event of a response to that request proves it.
    boundary_passed: bool,
    /// The receipt of the call it was emitted on. `None` when that is not
    /// known, or when the version was lost before: any boundary covers it.
    receipt: Option<String>,
}

impl State {
    /// The state of `agent` in its epoch `epoch`, holding only
    /// `native_held`.
    fn new(
        installation: &InstallationId,
        agent: &Agent,
        epoch: Epoch,
        native_held: Vec<VersionId>,
    ) -> State {
        State {
            schema: SCHEMA,
            installation: installation.as_str().to_string(),
            namespace: agent.namespace().to_string(),
            session: agent.session().to_string(),
            subagent: agent.subagent().map(str::to_string),
            epoch,
            native_held,
            delivered: Vec::new(),
            emitted: Vec::new(),
            lost: Vec::new(),
        }
    }

    /// The number of the agent's context epoch, counted from 1.
    pub fn epoch(&self) -> u64 {
        self.epoch.number
    }

    /// How the agent stands to `version`.
    pub fn holding(&self, version: &VersionId) -> Holding {
        if self.native_held.contains(version) {
            Holding::NativeHeld
        } else if self.delivered.contains(version) {
            Holding::Delivered
        } else if self.emitted.iter().any(|one| one.version == *version) {
            Holding::Emitted
        } else {
            Holding::NotHeld
        }
    }

    /// Takes in an event of a model response: every emission a boundary
    /// came after is delivered. Returns whether there was one.
    pub fn confirm(&mut self) -> bool {
        let (proven, waiting) = std::mem::take(&mut self.emitted)
            .into_iter()
            .partition(|one: &Emission| one.boundary_passed);
        self.emitted = waiting;
        let proven: Vec<Emission> = proven;
        self.delivered
            .extend(proven.iter().map(|one| one.version.clone()));
        !proven.is_empty()
    }

    /// Adds `version` as emitted on the call with `receipt`, with no
    /// boundary after it yet.
    pub fn emit(&mut self, version: VersionId, receipt: Option<&str>) {
        let receipt = receipt.filter(|_| !self.lost.contains(&version));
        self.emitted.push(Emission {
            version,
            boundary_passed: false,
            receipt: receipt.map(str::to_string),
        });
    }

    /// Takes in a response boundary that answers the calls with `receipts`,
    /// none when it does not say which. Returns whether an emission waited.
    fn pass_boundary(&mut self, receipts: &[String]) -> bool {
        let mut waited = false;
        let lost = &mut self.lost;
        self.emitted.retain_mut(|one| {
            if one.boundary_passed {
                return true;
            }
            waited = true;
            one.boundary_passed = receipts.is_empty()
                || one
                    .receipt
                    .as_ref()
                    .is_none_or(|own| receipts.contains(own));
            if !one.boundary_passed {
                lost.push(one.version.clone());
            }
            one.boundary_passed
        });
        waited
    }
}

/// An agent's state with its locks held: no other hook changes it.
pub struct Held<'s> {
    store: &'s Store,
    agent: &'s Agent,
    pub state: State,
    locks: [Lock; 2],
}

impl Held<'_> {
    /// Makes the state ready to be recorded, without recording it. An error
    /// means it cannot be.
    pub fn prepare(self) -> Result<Record, String> {
        Ok(Record {
            file: self.store.prepare(self.agent, &self.state)?,
            _locks: self.locks,
        })
    }
}

/// A state ready to be recorded, its agent's locks still held. Dropping it
/// records nothing.
///
/// What a hook emits is recorded after its answer is written. The other way
/// round, a hook killed in between would leave credit for instructions the
/// model never saw.
pub struct Record {
    // Dropped before the locks, as it removes the temporary file.
    file: Prepared,
    _locks: [Lock; 2],
}

impl Record {
    pub fn commit(self) -> Result<(), String> {
        self.file.commit()
    }
}

/// Every agent's state in one home directory.
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(home: &Path) -> Store {
        Store {
            folder: home.join(FOLDER),
        }
    }

    /// The folder everything here is in.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The state of `agent`, if there is one `installation` can trust.
    pub fn read(&self, installation: &InstallationId, agent: &Agent) -> Option<State> {
        let state = self.intact(agent)?;
        // The mark is read after the state. The other way round, an epoch
        // could start in between, and the old state still match.
        (state.installation == installation.as_str() && self.mark(agent) == Some(state.epoch))
            .then_some(state)
    }

    /// Starts an epoch of `agent`, which ends the one it was in: from here
    /// on it holds nothing, until [`Store::credit`] gives the new epoch its
    /// state. An error means the old epoch may not have ended.
    ///
    /// It takes no lock, because it may not fail for want of one, and needs
    /// nothing but the agent, so that it can come before anything else.
    pub fn start_epoch(&self, agent: &Agent) -> Result<Epoch, String> {
        let number = self
            .mark(agent)
            .map_or(1, |epoch| epoch.number.saturating_add(1));
        self.write_mark(agent, number)
    }

    /// Records what `agent` holds natively as `epoch` starts. Nothing is
    /// recorded when the agent is no longer in that epoch: another start
    /// came after, and what it credits is what counts.
    pub fn credit(
        &self,
        installation: &InstallationId,
        agent: &Agent,
        epoch: Epoch,
        native_held: Vec<VersionId>,
    ) -> Result<(), String> {
        let _locks = self.lock(agent)?;
        if self.mark(agent) != Some(epoch) {
            return Ok(());
        }
        self.write(agent, &State::new(installation, agent, epoch, native_held))
    }

    /// Makes sure `agent`, which made a tool call, has state `installation`
    /// can trust: an agent not seen before, or whose state is damaged or of
    /// an earlier epoch, gets one that holds nothing. The call also confirms
    /// what a boundary came after.
    pub fn ensure(&self, installation: &InstallationId, agent: &Agent) -> Result<(), String> {
        let current = self.read(installation, agent);
        if current.is_some_and(|mut state| !state.confirm()) {
            return Ok(());
        }
        self.hold(installation, agent)?.prepare()?.commit()
    }

    /// Takes the locks of `agent`, which made a tool call, and its state as
    /// it is then, with what a boundary came after confirmed: the trusted
    /// one, or one that holds nothing.
    pub fn hold<'s>(
        &'s self,
        installation: &InstallationId,
        agent: &'s Agent,
    ) -> Result<Held<'s>, String> {
        let locks = self.lock(agent)?;
        let state = match self.read(installation, agent) {
            Some(mut state) => {
                state.confirm();
                state
            }
            None => {
                let epoch = match self.mark(agent) {
                    Some(epoch) => epoch,
                    None => self.write_mark(agent, 1)?,
                };
                State::new(installation, agent, epoch, Vec::new())
            }
        };
        Ok(Held {
            store: self,
            agent,
            state,
            locks,
        })
    }

    /// Records a response boundary of `agent` that answers the calls with
    /// `receipts`, none when it does not say which.
    pub fn boundary(&self, agent: &Agent, receipts: &[String]) -> Result<(), String> {
        self.advance(agent, |state| state.pass_boundary(receipts))
    }

    /// Records that `agent` finished a response, which confirms what a
    /// boundary came after.
    pub fn finished(&self, agent: &Agent) -> Result<(), String> {
        self.advance(agent, State::confirm)
    }

    /// Changes the state of `agent`'s epoch with `change`, which says
    /// whether it changed anything. With no such state, or no change, it
    /// takes no lock and writes nothing. The state keeps the installation
    /// it names, so this needs none, and works while Babylon's own
    /// installation cannot be read.
    fn advance(&self, agent: &Agent, change: impl Fn(&mut State) -> bool) -> Result<(), String> {
        let changed = || {
            let mut state = self.intact(agent)?;
            (self.mark(agent) == Some(state.epoch) && change(&mut state)).then_some(state)
        };
        if changed().is_none() {
            return Ok(());
        }
        let _locks = self.lock(agent)?;
        match changed() {
            Some(state) => self.write(agent, &state),
            None => Ok(()),
        }
    }

    /// Records that `agent`'s session, if anything is kept about it, was
    /// seen now, unless that was recorded in the last day. Best effort.
    ///
    /// It takes no lock. A prune that found the session stale before this
    /// removes it, as it would have with a lock; one that looks after leaves
    /// it.
    pub fn seen(&self, agent: &Agent) {
        let session = self.session(agent);
        if age(&session).is_some_and(|age| age >= SEEN_AGAIN) && session.is_dir() {
            let _ =
                fs::File::open(&session).and_then(|folder| folder.set_modified(SystemTime::now()));
        }
    }

    /// Removes what is kept about the session `agent` ended: every agent of
    /// it, or that one subagent when the event is a subagent's.
    pub fn end_session(&self, agent: &Agent) -> Result<(), String> {
        let gone = match agent.subagent() {
            None => vec![self.session(agent)],
            Some(_) => vec![self.mark_file(agent), self.file(agent)],
        };
        if gone.iter().all(|path| is_missing(path)) {
            return Ok(());
        }
        let _locks = match agent.subagent() {
            None => vec![self.lock_session(&gone[0], LOCK_WAIT)?],
            Some(_) => Vec::from(self.lock(agent)?),
        };
        gone.iter().try_for_each(|path| remove(path))
    }

    /// Removes the state of stale sessions, looking at no more than
    /// [`PRUNE_AT_ONCE`] of them. Which ones depends on `current`, the agent
    /// whose session started, so that later starts look at others. Best
    /// effort: a session whose lock is taken is in use, and is left.
    ///
    /// The caller holds no lock of this store.
    pub fn prune(&self, current: &Agent) {
        let mut sessions: Vec<PathBuf> = folders_in(&self.folder.join("sessions"))
            .iter()
            .flat_map(|namespace| folders_in(namespace))
            .collect();
        if sessions.is_empty() {
            return;
        }
        let start = fnv1a64(current.session().as_bytes()) % sessions.len() as u64;
        sessions.rotate_left(start as usize);
        let own = self.session(current);
        for session in sessions.into_iter().take(PRUNE_AT_ONCE) {
            if session == own || !is_stale(&session) {
                continue;
            }
            let Ok(_lock) = self.lock_session(&session, Duration::ZERO) else {
                continue;
            };
            // A hook of the session may have run since it was looked at.
            if is_stale(&session) {
                let _ = remove(&session);
            }
        }
    }

    /// The state in `agent`'s file, whichever installation wrote it, unless
    /// it is damaged, of another schema or another agent's.
    fn intact(&self, agent: &Agent) -> Option<State> {
        let bytes = read_small_file(&self.file(agent), LIMIT, Longer::Refused)?;
        let state: State = serde_json::from_slice(&bytes).ok()?;
        (state.schema == SCHEMA
            && state.namespace == agent.namespace()
            && state.session == agent.session()
            && state.subagent.as_deref() == agent.subagent())
        .then_some(state)
    }

    /// The epoch `agent` is in. `None` when there is no mark, or one that is
    /// damaged or cannot be written: the next start could not end that
    /// epoch, and the last one may not have.
    fn mark(&self, agent: &Agent) -> Option<Epoch> {
        let path = self.mark_file(agent);
        // Only a regular file is opened: reading a named pipe would wait
        // for ever.
        if !fs::metadata(&path).ok()?.is_file() {
            return None;
        }
        let mut text = Vec::new();
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .ok()?
            .take(MARK_LIMIT)
            .read_to_end(&mut text)
            .ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// Marks `agent` as in a new epoch, number `number`.
    ///
    /// The mark is overwritten where it is, not replaced by a rename. That
    /// is sound because a mark cut short names no epoch, so the old one is
    /// over from the instant its mark is emptied, and because each mark is
    /// written once: nothing can bring an old one back. It leaves no
    /// temporary file to clear, which only the lock would make safe, and it
    /// still ends the old epoch on a full disk.
    fn write_mark(&self, agent: &Agent, number: u64) -> Result<Epoch, String> {
        let epoch = Epoch {
            number,
            nonce: nonce(),
        };
        let text = serde_json::to_vec(&epoch)
            .map_err(|error| format!("cannot write an epoch as JSON: {error}"))?;
        let path = self.mark_file(agent);
        if self.overwrite(agent, &path, &text).is_err() {
            // Something that is no file may be in the way, or a file that
            // may not be written, or the folder was just pruned.
            remove(&path)?;
            self.overwrite(agent, &path, &text)?;
        }
        Ok(epoch)
    }

    /// Makes the file at `path`, in the folder of `agent`'s session, hold
    /// `text`, writing it in place.
    fn overwrite(&self, agent: &Agent, path: &Path, text: &[u8]) -> Result<(), String> {
        files::create_folder(&self.session(agent), 0o700)?;
        // Opening a named pipe would wait for ever.
        if fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_file()) {
            return Err(format!("{} is not a regular file", path.display()));
        }
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| file.write_all(text))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }

    /// Writes `state` as `agent`'s. The caller holds the agent's lock.
    fn write(&self, agent: &Agent, state: &State) -> Result<(), String> {
        self.prepare(agent, state)?.commit()
    }

    /// Makes `state` ready to be `agent`'s. The caller holds the agent's
    /// lock. Whatever would stop the commit is found, or cleared, here.
    fn prepare(&self, agent: &Agent, state: &State) -> Result<Prepared, String> {
        let path = self.file(agent);
        let text = serde_json::to_vec(state)
            .map_err(|error| format!("cannot write an agent's state as JSON: {error}"))?;
        files::create_folder(&self.session(agent), 0o700)?;
        let prepared = Prepared::in_memory(&path, &text, 0o600)?;
        let replaceable = fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file())
            && fs::OpenOptions::new().write(true).open(&path).is_ok();
        if !replaceable {
            // Nothing, something that is no file, or one the system may
            // refuse to replace.
            remove(&path)?;
        }
        Ok(prepared)
    }

    /// The folder of `agent`'s session.
    fn session(&self, agent: &Agent) -> PathBuf {
        self.folder
            .join("sessions")
            .join(agent.namespace())
            .join(agent.session())
    }

    /// `agent`'s state file.
    fn file(&self, agent: &Agent) -> PathBuf {
        self.named(agent, "json")
    }

    /// `agent`'s epoch mark.
    fn mark_file(&self, agent: &Agent) -> PathBuf {
        self.named(agent, "epoch")
    }

    /// The file of `agent` that ends in `.` and `ending`. A subagent's name
    /// starts with `agent-`, so one whose id is `main` is not taken for the
    /// main agent.
    fn named(&self, agent: &Agent, ending: &str) -> PathBuf {
        self.session(agent).join(match agent.subagent() {
            None => format!("main.{ending}"),
            Some(id) => format!("agent-{id}.{ending}"),
        })
    }

    /// Takes the locks a change of `agent`'s state needs.
    fn lock(&self, agent: &Agent) -> Result<[Lock; 2], String> {
        self.lock_within(agent, LOCK_WAIT)
    }

    /// As [`Store::lock`], waiting up to `wait` for each.
    fn lock_within(&self, agent: &Agent, wait: Duration) -> Result<[Lock; 2], String> {
        let session = self.session(agent);
        let session = self.lock_named("session", &session, wait, Lock::wait_file_shared)?;
        let agent = self.lock_named("agent", &self.file(agent), wait, Lock::wait_file)?;
        Ok([session, agent])
    }

    /// Takes the lock of the session whose folder is `session` for removing
    /// it, waiting up to `wait` for every agent's change to end.
    fn lock_session(&self, session: &Path, wait: Duration) -> Result<Lock, String> {
        self.lock_named("session", session, wait, Lock::wait_file)
    }

    /// Takes with `take` the lock of kind `kind` that `path` falls on.
    fn lock_named(
        &self,
        kind: &str,
        path: &Path,
        wait: Duration,
        take: fn(&Path, Duration) -> Result<Lock, Untaken>,
    ) -> Result<Lock, String> {
        let folder = self.folder.join("locks");
        files::create_folder(&folder, 0o700)?;
        // Two ids that differ only in case can name one file, so they must
        // take one lock.
        let name = path.to_string_lossy().to_ascii_lowercase();
        let number = fnv1a64(name.as_bytes()) % LOCKS;
        let path = folder.join(format!("{kind}-{number:02x}.lock"));
        take(&path, wait).map_err(|untaken| match untaken {
            Untaken::Held => format!("another process holds the lock {}", path.display()),
            Untaken::Open(error) | Untaken::Refused(error) => {
                format!("cannot lock {}: {error}", path.display())
            }
        })
    }
}

/// Whether there is nothing at `path`.
fn is_missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// Removes whatever is at `path`: a file, a symlink or a folder with all it
/// holds. Nothing there is fine.
fn remove(path: &Path) -> Result<(), String> {
    let removed = fs::symlink_metadata(path).and_then(|metadata| {
        if metadata.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
    });
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {error}", path.display()))
        }
        _ => Ok(()),
    }
}

/// The folders directly inside `folder`, none when it cannot be read.
fn folders_in(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect()
}

/// Whether no hook of the session whose folder is `session` was seen for
/// [`STALE`] ([`Store::seen`]).
fn is_stale(session: &Path) -> bool {
    age(session).is_some_and(|age| age > STALE)
}

/// How long ago what is at `path` was modified: `None` when that cannot be
/// told, zero for a time in the future.
fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.elapsed().unwrap_or_default())
}

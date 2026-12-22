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
use crate::files::{self, Lock, Untaken, fnv1a64};
use crate::nonce::nonce;

/// The folder of all agents' state, inside the home directory.
const FOLDER: &str = ".local/state/babylon/agents";

/// The format of a state file. It goes up when the format changes in a way
/// an older or newer build would read differently, and when a build credits
/// by other rules: during an install, a hook of the older build can write a
/// state under the newer one's identity (`checkout::running_release`).
const SCHEMA: u32 = 1;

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
    /// Filled by the gate (#28); nothing is delivered yet.
    delivered: Vec<VersionId>,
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
        } else {
            Holding::NotHeld
        }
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

    /// Makes sure `agent` has state `installation` can trust: an agent not
    /// seen before, or whose state is damaged or of an earlier epoch, gets
    /// one that holds nothing.
    pub fn ensure(&self, installation: &InstallationId, agent: &Agent) -> Result<(), String> {
        if self.read(installation, agent).is_some() {
            return Ok(());
        }
        let _locks = self.lock(agent)?;
        // Another hook of this agent may have written it meanwhile.
        if self.read(installation, agent).is_some() {
            return Ok(());
        }
        let epoch = match self.mark(agent) {
            Some(epoch) => epoch,
            None => self.write_mark(agent, 1)?,
        };
        self.write(agent, &State::new(installation, agent, epoch, Vec::new()))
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
        let path = self.file(agent);
        let text = serde_json::to_vec(state)
            .map_err(|error| format!("cannot write an agent's state as JSON: {error}"))?;
        files::create_folder(&self.session(agent), 0o700)?;
        let written = files::put_in_memory(&path, &text, 0o600);
        if written.is_err() {
            // Something that is no file may be in the way, such as a
            // folder. Either way what is there is out of date.
            remove(&path)?;
            files::put_in_memory(&path, &text, 0o600)?;
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    use super::*;
    use crate::testing::Temp;

    fn installation() -> InstallationId {
        InstallationId::new("0.1.0-test", 7)
    }

    fn agent(session: &str) -> Agent {
        Agent::new("stand-in", session.to_string(), None).expect("an agent")
    }

    fn version(path: &str) -> VersionId {
        VersionId {
            repository: "/repo/.git".to_string(),
            path: path.to_string(),
            hash: "00".to_string(),
        }
    }

    /// Starts an epoch of `agent` that holds `held`, as a hook does.
    fn begin(store: &Store, agent: &Agent, held: &[&str]) -> Epoch {
        let epoch = store.start_epoch(agent).expect("start");
        let held = held.iter().map(|path| version(path)).collect();
        store
            .credit(&installation(), agent, epoch, held)
            .expect("credit");
        epoch
    }

    /// How `agent` stands to the version `a`, if it has trusted state.
    fn holds_a(store: &Store, agent: &Agent) -> Option<Holding> {
        store
            .read(&installation(), agent)
            .map(|state| state.holding(&version("a")))
    }

    /// Makes `session` look unused for 31 days.
    fn make_stale(store: &Store, session: &str) {
        fs::File::open(store.session(&agent(session)))
            .and_then(|folder| {
                folder.set_modified(SystemTime::now() - Duration::from_secs(31 * 86_400))
            })
            .expect("set the time");
    }

    fn sessions(temp: &Temp) -> usize {
        temp.names(&format!("{FOLDER}/sessions/stand-in")).len()
    }

    #[test]
    fn a_delivered_version_is_told_from_a_native_held_one() {
        let epoch = Epoch {
            number: 1,
            nonce: 0,
        };
        let mut state = State::new(&installation(), &agent("s"), epoch, vec![version("a")]);
        state.delivered.push(version("b"));
        assert_eq!(state.holding(&version("a")), Holding::NativeHeld);
        assert_eq!(state.holding(&version("b")), Holding::Delivered);
        assert_eq!(state.holding(&version("c")), Holding::NotHeld);
    }

    /// A start killed at any step after it has emptied the old mark leaves
    /// no credit from the old epoch, and the next hook goes on from there.
    #[test]
    fn a_start_killed_part_way_leaves_no_credit() {
        let whole = r#"{"number":2,"nonce":7}"#;
        for written in 0..=whole.len() {
            let temp = Temp::new();
            let (store, agent) = (Store::new(temp.path()), agent("s"));
            begin(&store, &agent, &["a"]);
            assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
            fs::write(store.mark_file(&agent), &whole[..written]).expect("the mark");
            assert_eq!(holds_a(&store, &agent), None, "{written} bytes");
            store.ensure(&installation(), &agent).expect("a tool call");
            assert_eq!(
                holds_a(&store, &agent),
                Some(Holding::NotHeld),
                "{written} bytes"
            );
            begin(&store, &agent, &["a"]);
            assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
        }
    }

    /// A hook that read the old state with the lock held writes it back
    /// after the next epoch started, in every order that can come in: before
    /// the new epoch's credit, after it, and where the start never credits.
    #[test]
    fn an_old_state_written_back_after_a_start_is_not_trusted() {
        let temp = Temp::new();
        let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
        begin(&store, &agent, &["a"]);
        let lock = store.lock(&agent).expect("the hook's lock");
        let old = store.read(&id, &agent).expect("the old state");
        // The start does not wait for the hook.
        let epoch = store.start_epoch(&agent).expect("start");
        assert_eq!(holds_a(&store, &agent), None);
        store.write(&agent, &old).expect("write it back");
        assert_eq!(holds_a(&store, &agent), None);
        drop(lock);
        store
            .credit(&id, &agent, epoch, Vec::new())
            .expect("credit");
        assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld));
        store.write(&agent, &old).expect("write it back again");
        assert_eq!(holds_a(&store, &agent), None);
        store.ensure(&id, &agent).expect("a tool call");
        assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld));
    }

    /// Of two starts that overlap, the later one's credit counts, whichever
    /// is recorded last.
    #[test]
    fn an_earlier_start_that_credits_late_changes_nothing() {
        let temp = Temp::new();
        let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
        let earlier = store.start_epoch(&agent).expect("start");
        begin(&store, &agent, &[]);
        store
            .credit(&id, &agent, earlier, vec![version("a")])
            .expect("a late credit");
        let state = store.read(&id, &agent).expect("the later epoch's state");
        assert_eq!(state.holding(&version("a")), Holding::NotHeld);
        assert_eq!(state.epoch(), 2);
    }

    /// Whatever is in the mark's place, a start puts a mark there.
    #[test]
    fn a_start_replaces_whatever_is_where_its_mark_goes() {
        let temp = Temp::new();
        let (store, agent) = (Store::new(temp.path()), agent("s"));
        let mark = store.mark_file(&agent);
        begin(&store, &agent, &["a"]);
        for make in ["mkdir", "mkfifo"] {
            remove(&mark).expect("remove the mark");
            let made = std::process::Command::new(make).arg(&mark).status();
            assert!(made.expect("run it").success());
            assert_eq!(holds_a(&store, &agent), None, "{make}");
            begin(&store, &agent, &[]);
            assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld), "{make}");
        }
        // A symlink is replaced, and what it leads to is left alone.
        let target = temp.write("target", "mine");
        remove(&mark).expect("remove the mark");
        std::os::unix::fs::symlink(&target, &mark).expect("symlink");
        begin(&store, &agent, &[]);
        assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld));
        assert_eq!(fs::read_to_string(target).expect("the target"), "mine");
    }

    /// A hook killed while it wrote leaves a half-written temporary file
    /// beside the old state, which still counts. The next write clears it.
    #[test]
    fn a_write_cut_short_leaves_the_old_state() {
        let temp = Temp::new();
        let (store, agent) = (Store::new(temp.path()), agent("s"));
        begin(&store, &agent, &["a"]);
        let folder = format!("{FOLDER}/sessions/stand-in/s");
        fs::write(
            temp.join(&format!("{folder}/.main.json.babylon-999999.tmp")),
            "{\"schema\":1,",
        )
        .expect("the leftover");
        assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
        begin(&store, &agent, &[]);
        assert_eq!(temp.names(&folder), ["main.epoch", "main.json"]);
    }

    /// Hooks that write one agent's state at once: a reader finds one of the
    /// whole states every time, and nothing is left behind. The writers wait
    /// for the lock as long as it takes, since how long one may wait is not
    /// what this shows.
    #[test]
    fn a_reader_racing_writers_always_finds_a_whole_state() {
        let temp = Temp::new();
        let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
        let epoch = begin(&store, &agent, &["a"]);
        let write = |held: usize| {
            let held = (0..held).map(|n| version(&n.to_string())).collect();
            let _locks = store.lock_within(&agent, Duration::MAX)?;
            store.write(&agent, &State::new(&id, &agent, epoch, held))
        };
        let done = AtomicBool::new(false);
        thread::scope(|scope| {
            let writers: Vec<_> = (1..=4)
                .map(|n| scope.spawn(move || (0..50).try_for_each(|_| write(n * 100))))
                .collect();
            let reader = scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let state = store.read(&id, &agent).expect("a whole state");
                    let held = state.native_held.len();
                    assert!(held == 1 || held % 100 == 0, "{held}");
                }
            });
            let written: Vec<_> = writers.into_iter().map(|writer| writer.join()).collect();
            done.store(true, Ordering::Relaxed);
            for one in written {
                assert_eq!(one.expect("a writer"), Ok(()));
            }
            reader.join().expect("the reader");
        });
        let folder = format!("{FOLDER}/sessions/stand-in/s");
        assert_eq!(temp.names(&folder), ["main.epoch", "main.json"]);
    }

    /// Starts and tool calls of one agent at once. As soon as a start is
    /// made, nothing an earlier one credited is trusted.
    #[test]
    fn starts_racing_each_other_and_tool_calls_leave_no_earlier_credit() {
        let temp = Temp::new();
        let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
        thread::scope(|scope| {
            for thread in 0..4 {
                let (store, id, agent) = (&store, &id, &agent);
                scope.spawn(move || {
                    for turn in 0..25 {
                        let epoch = store.start_epoch(agent).expect("start");
                        if let Some(state) = store.read(id, agent) {
                            for earlier in 0..turn {
                                let version = version(&format!("{thread}-{earlier}"));
                                assert_eq!(state.holding(&version), Holding::NotHeld);
                            }
                        }
                        // Not getting the lock is allowed; it costs credit.
                        let held = vec![version(&format!("{thread}-{turn}"))];
                        let _ = store.credit(id, agent, epoch, held);
                        if thread % 2 == 0 {
                            let _ = store.ensure(id, agent);
                        }
                    }
                });
            }
        });
        begin(&store, &agent, &["a"]);
        assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
    }

    /// One start looks at no more than 64 sessions, and later starts reach
    /// the rest.
    #[test]
    fn a_prune_is_bounded_and_later_ones_reach_every_stale_session() {
        let temp = Temp::new();
        let (store, id) = (Store::new(temp.path()), installation());
        // As many in use, so that one start's share can hold no stale one.
        for n in 0..100 {
            store
                .ensure(&id, &agent(&format!("new-{n}")))
                .expect("state");
        }
        for n in 0..150 {
            let session = format!("old-{n}");
            store.ensure(&id, &agent(&session)).expect("state");
            make_stale(&store, &session);
        }
        store.prune(&agent("first"));
        assert!(sessions(&temp) >= 250 - 64);
        for n in 0..100 {
            store.prune(&agent(&format!("later-{n}")));
        }
        assert_eq!(sessions(&temp), 100);
    }

    /// Whoever holds a stale session's lock is using it: a prune leaves it,
    /// and any other change waits, then gives up without making it.
    #[test]
    fn a_session_whose_lock_is_held_is_not_pruned_or_changed() {
        let temp = Temp::new();
        let (store, id) = (Store::new(temp.path()), installation());
        store.ensure(&id, &agent("s")).expect("state");
        make_stale(&store, "s");
        let lock = store.lock(&agent("s")).expect("the lock");
        store.prune(&agent("other"));
        assert!(store.read(&id, &agent("s")).is_some());
        assert!(store.end_session(&agent("s")).is_err());
        assert!(store.read(&id, &agent("s")).is_some());
        // Being seen needs no lock.
        store.seen(&agent("s"));
        assert!(!is_stale(&store.session(&agent("s"))));
        make_stale(&store, "s");
        drop(lock);
        store.prune(&agent("other"));
        assert_eq!(store.read(&id, &agent("s")), None);
    }
}

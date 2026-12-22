//! What Babylon remembers about each agent between hook runs (ADR 0006):
//! which instruction versions the agent holds in its context.
//!
//! ```text
//! ~/.local/state/babylon/agents/
//!   locks/<00 to 3f>.lock                       empty lock files, never deleted
//!   sessions/<namespace>/<session id>/
//!     main.json                                 the main agent's state
//!     agent-<agent id>.json                     a subagent's state
//! ```
//!
//! The rules:
//!
//! - **A state file is replaced by an atomic rename**, so a hook killed at
//!   any instant leaves the whole old state or the whole new one.
//! - **Every change is made with the session's lock held**: one of a fixed
//!   set of files, chosen by the session's id. The lock file is separate
//!   from the state, so it is never replaced or deleted with it. Sessions
//!   that share one only wait for each other for a moment. A read takes no
//!   lock.
//! - **State that cannot be trusted is no state**: damaged, too large, of
//!   another schema, written under another installation identity, or another
//!   agent's (on a volume that ignores case, two ids can name one file). It
//!   is replaced by the next change. Nothing is held then, so the worst that
//!   follows is that an instruction is delivered again.
//! - **A hook that changes nothing writes nothing.** The state file's
//!   modification time also says when the session was last seen, so a hook
//!   that finds it a day old brings it up to date, and only that.
//! - **A session is stale** when no hook of any of its agents was seen for
//!   [`STALE`]. A session start removes a bounded number of those.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use babylon_shared::{Longer, read_small_file};
use serde::{Deserialize, Serialize};

use super::discovery::Version;
use super::event::Agent;
use crate::checkout::InstallationId;
use crate::files::{self, Lock, Untaken, fnv1a64};

/// The folder of all agents' state, inside the home directory.
const FOLDER: &str = ".local/state/babylon/agents";

/// The format of a state file. It goes up when the format changes in a way
/// an older or newer build would read differently.
const SCHEMA: u32 = 1;

/// The largest state file read. A version takes about 200 bytes, so this
/// holds thousands.
const LIMIT: u64 = 1024 * 1024;

/// How many lock files sessions share.
const LOCKS: u64 = 64;

/// How long a hook waits for its session's lock. A holder needs a few
/// milliseconds, so a wait this long means it is stuck. Well under the
/// hooks' timeout of 5 seconds, even when a hook waits twice.
const LOCK_WAIT: Duration = Duration::from_secs(1);

/// How old a state file's modification time gets before a hook of its
/// agent brings it up to date.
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

/// One agent's state, as its file holds it.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    schema: u32,
    installation: String,
    namespace: String,
    session: String,
    subagent: Option<String>,
    epoch: u64,
    native_held: Vec<VersionId>,
    /// Filled by the gate (#28); nothing is delivered yet.
    delivered: Vec<VersionId>,
}

impl State {
    /// The state of `agent` in its epoch number `epoch`, holding only
    /// `native_held`.
    fn new(
        installation: &InstallationId,
        agent: &Agent,
        epoch: u64,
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

    /// The agent's context epoch, counted from 1.
    pub fn epoch(&self) -> u64 {
        self.epoch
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
        self.intact(agent)
            .filter(|state| state.installation == installation.as_str())
    }

    /// Ends the epoch `agent` is in: from here it holds nothing. Returns
    /// the state it had, for [`Store::begin_epoch`].
    ///
    /// Separate from beginning the next one so that it can come first, and
    /// needs nothing but the agent: a hook killed while it works out what
    /// the next epoch holds, or that cannot, leaves no credit from the last.
    pub fn end_epoch(&self, agent: &Agent) -> Result<Option<State>, String> {
        if is_missing(&self.file(agent)) {
            return Ok(None);
        }
        let _lock = self.lock(agent)?;
        let ended = self.intact(agent);
        remove(&self.file(agent))?;
        Ok(ended)
    }

    /// Begins an epoch of `agent` that holds `native_held`, after `ended`.
    pub fn begin_epoch(
        &self,
        installation: &InstallationId,
        agent: &Agent,
        ended: Option<State>,
        native_held: Vec<VersionId>,
    ) -> Result<(), String> {
        let epoch = ended
            .filter(|state| state.installation == installation.as_str())
            .map_or(1, |state| state.epoch.saturating_add(1));
        let _lock = self.lock(agent)?;
        self.write(agent, &State::new(installation, agent, epoch, native_held))
    }

    /// Makes sure `agent` has state `installation` can trust: an agent not
    /// seen before, or whose state is damaged, gets one that holds nothing.
    pub fn ensure(&self, installation: &InstallationId, agent: &Agent) -> Result<(), String> {
        if self.read(installation, agent).is_some() {
            return self.seen(agent);
        }
        let _lock = self.lock(agent)?;
        // Another hook of this agent may have written it meanwhile.
        if self.read(installation, agent).is_some() {
            return Ok(());
        }
        self.write(agent, &State::new(installation, agent, 1, Vec::new()))
    }

    /// Records that `agent`, if it has state, was seen now, unless that was
    /// recorded in the last day. The state itself is not rewritten.
    pub fn seen(&self, agent: &Agent) -> Result<(), String> {
        let path = self.file(agent);
        if age(&path).is_none_or(|age| age < SEEN_AGAIN) {
            return Ok(());
        }
        // Without the lock this could mark a file a prune is deleting.
        let _lock = self.lock(agent)?;
        // Only a regular file is opened: a named pipe would wait for ever.
        if !fs::metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
            return Ok(());
        }
        fs::File::open(&path)
            .and_then(|file| file.set_modified(SystemTime::now()))
            .map_err(|error| format!("cannot mark {} as used: {error}", path.display()))
    }

    /// Removes what is kept about the session `agent` ended: every agent of
    /// it, or that one subagent when the event is a subagent's.
    pub fn end_session(&self, agent: &Agent) -> Result<(), String> {
        let gone = match agent.subagent() {
            None => self.session(agent),
            Some(_) => self.file(agent),
        };
        if is_missing(&gone) {
            return Ok(());
        }
        let _lock = self.lock(agent)?;
        remove(&gone)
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

    /// Writes `state` as `agent`'s. The caller holds the session's lock.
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

    /// `agent`'s state file. A subagent's name starts with `agent-`, so one
    /// whose id is `main` is not taken for the main agent.
    fn file(&self, agent: &Agent) -> PathBuf {
        self.session(agent).join(match agent.subagent() {
            None => "main.json".to_string(),
            Some(id) => format!("agent-{id}.json"),
        })
    }

    /// Takes the lock of `agent`'s session.
    fn lock(&self, agent: &Agent) -> Result<Lock, String> {
        self.lock_session(&self.session(agent), LOCK_WAIT)
    }

    /// Takes the lock of the session whose folder is `session`, waiting up
    /// to `wait`.
    fn lock_session(&self, session: &Path, wait: Duration) -> Result<Lock, String> {
        let folder = self.folder.join("locks");
        files::create_folder(&folder, 0o700)?;
        // Two ids that differ only in case can name one folder, so they
        // must take one lock.
        let name = session.to_string_lossy().to_ascii_lowercase();
        let path = folder.join(format!("{:02x}.lock", fnv1a64(name.as_bytes()) % LOCKS));
        Lock::wait_file(&path, wait).map_err(|untaken| match untaken {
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
/// [`STALE`]. Its folder counts too: it changes when a file in it is
/// replaced.
fn is_stale(session: &Path) -> bool {
    let old = |path: &Path| age(path).is_some_and(|age| age > STALE);
    let Ok(entries) = fs::read_dir(session) else {
        return false;
    };
    old(session)
        && entries
            .into_iter()
            .all(|entry| entry.is_ok_and(|entry| old(&entry.path())))
}

/// How long ago what is at `path` was modified: `None` when that cannot be
/// told, zero for a time in the future.
fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.elapsed().unwrap_or_default())
}

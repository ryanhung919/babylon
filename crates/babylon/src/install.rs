//! `babylon install`, `babylon uninstall` and `babylon rollback` (ADR 0008).
//!
//! Install puts a build of Babylon where Claude Code's hooks can rely on
//! it, outside any checkout, and registers the hooks:
//!
//! ```text
//! ~/.local/share/babylon/releases/<release>/babylon      the binaries of one build
//! ~/.local/share/babylon/releases/<release>/statusline
//! ~/.local/share/babylon/releases/<release>/install.toml where its checkout is
//! ~/.local/bin/babylon          -> the release's babylon      the stable symlinks
//! ~/.local/bin/statusline       -> the release's statusline
//! ~/.local/bin/babylon-previous -> the babylon of the release active before
//! ~/.local/state/babylon/install.toml                     the install record
//! ~/.local/state/babylon/registry-snapshot.toml           the last-known-good registry
//! ~/.local/state/babylon/claude-settings.backup.json      the settings before the last change
//! ~/.local/state/babylon/self-test/                       scratch, only while install runs
//! ~/.claude/settings.json                                 gains the managed hook entries
//! ```
//!
//! These places are fixed under the home directory; no environment variable
//! moves them. When `CLAUDE_CONFIG_DIR` says Claude Code keeps its settings
//! somewhere else, both commands refuse instead of following it. A
//! release's name is the version plus a fingerprint of its binaries, so
//! installing the same build twice finds everything in place and writes
//! nothing, while a new build gets a new folder and never overwrites the
//! one in use.
//!
//! The order matters. Install registers the hooks last, when the binary and
//! the install record they need are in place. Uninstall removes the hook
//! entries first, and stops if it cannot: a hook entry naming a binary that
//! is gone would block every tool call (ADR 0005). For the same reason it
//! takes the managed hook entries out of the projects' own settings files
//! too, and removes nothing when one of those files cannot be edited.
//!
//! A broken `babylon` blocks every tool call too, so a new build becomes
//! the active release only in a way that can be undone by one command:
//!
//! 1. The candidate is put in its release folder and self-tested there
//!    (see `self_test`). A candidate that fails is removed again and
//!    nothing else changes.
//! 2. `babylon-previous` is pointed at the release that is active now, if
//!    that release still starts, so the way back exists before the way
//!    forward is taken. A release that does not start is nothing to go
//!    back to: `babylon-previous` then stays on the one before it.
//! 3. The stable symlinks move to the candidate, each in one atomic step.
//! 4. The activation is written down ([`record_activation`]): the registry
//!    snapshot and the install record, under a new installation identity.
//! 5. Releases that no stable symlink names, and that none named when the
//!    install began, are removed. A release this install moved a stable
//!    symlink off stays until the next one ([`Layout::prune`]).
//!
//! `babylon rollback` repeats steps 3 and 4 for the release
//! `babylon-previous` names. It leaves `babylon-previous` where it is, so
//! running it twice ends on the same release as running it once.
//!
//! An install or rollback can be killed between steps 3 and 4. The new
//! release then runs while the install record still carries the identity
//! of the old one. A hook notices, because that identity names a release
//! other than the one the hook runs from, and trusts no state tagged with
//! it (see `checkout::Located`).

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::checkout::{self, InstallationId};
use crate::claude::settings;
use crate::files::{self, Lock};
use crate::projects::{self, FirstSnapshot, Projects, Roots, SnapshotUse};
use crate::self_test;

/// The binaries of a release, which are also the stable symlinks' names.
const BINARIES: [&str; 2] = ["babylon", "statusline"];

/// The stable symlink that keeps the previous release reachable: it names
/// the `babylon` of the release that was active before the last install.
const PREVIOUS: &str = "babylon-previous";

/// Every stable symlink Babylon owns in `~/.local/bin`.
const STABLE_SYMLINKS: [&str; 3] = [BINARIES[0], BINARIES[1], PREVIOUS];

/// A file in the install record's format kept inside each release folder,
/// naming the checkout the release was installed from. Rollback reads the
/// checkout from it when the install record itself is missing or damaged.
/// Its `installation_id` is the release's bare name, which is not an
/// installation identity: no state is ever trusted under it.
const RELEASE_RECORD: &str = "install.toml";

/// The version of the build that is running, which install records.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The command that recovers from a broken current binary when a previous
/// release is kept. It is written with the `~`, like the managed hook
/// command, so it can be pasted into a shell on any machine.
pub const RECOVER_BY_ROLLBACK: &str = "~/.local/bin/babylon-previous rollback";

/// The command that takes the managed hook entries out when there is no previous
/// release to go back to.
pub const RECOVER_BY_UNINSTALL: &str = "~/.local/bin/babylon uninstall";

/// The environment variable that makes Claude Code keep its settings in a
/// folder other than `~/.claude`.
const CLAUDE_CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// Refuses to run while Claude Code is told to read its settings from
/// another folder. Babylon manages `~/.claude/settings.json` only (ADR
/// 0008). It does not follow the variable, and editing the usual file
/// would register hooks Claude Code never sees. The variable is read for
/// this refusal and nothing else.
fn check_settings_location(home: &Path) -> Result<(), String> {
    if std::env::var_os(CLAUDE_CONFIG_DIR).is_none() {
        return Ok(());
    }
    Err(format!(
        "{CLAUDE_CONFIG_DIR} is set, so Claude Code reads its settings from that folder and not \
         from {}, which is the only settings file Babylon manages; nothing was changed. Run \
         this command without {CLAUDE_CONFIG_DIR}",
        settings::user_settings(home).display()
    ))
}

/// Where everything installed lives, under one home directory.
struct Layout {
    /// `~/.local/bin`, the stable symlinks' folder.
    bin: PathBuf,
    /// `~/.local/share/babylon`.
    share: PathBuf,
    /// `~/.local/share/babylon/releases`.
    releases: PathBuf,
    /// `~/.local/state/babylon`, which is also the folder locked.
    state: PathBuf,
    /// The copy of Claude's settings kept before each change to them.
    settings_backup: PathBuf,
    /// The scratch folder of the self-test. It exists only while an install
    /// runs, or after one was killed.
    self_test: PathBuf,
}

impl Layout {
    fn new(home: &Path) -> Layout {
        let share = home.join(".local/share/babylon");
        let state = home.join(".local/state/babylon");
        Layout {
            bin: home.join(".local/bin"),
            releases: share.join("releases"),
            share,
            settings_backup: state.join("claude-settings.backup.json"),
            self_test: state.join("self-test"),
            state,
        }
    }

    /// Where the copy of a project's settings file is kept before
    /// uninstall takes a managed hook entry out of it: one name for each
    /// file, made from a checksum of its path.
    fn project_settings_backup(&self, settings: &Path) -> PathBuf {
        let checksum = files::fnv1a64(settings.as_os_str().as_encoded_bytes());
        self.state
            .join(format!("claude-settings.backup.{checksum:016x}.json"))
    }

    /// What stands at a stable symlink's path.
    fn stable_symlink(&self, name: &str) -> Result<Standing, String> {
        let link = self.bin.join(name);
        match fs::symlink_metadata(&link) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Standing::Nothing),
            Err(error) => Err(format!("cannot read {}: {error}", link.display())),
            Ok(metadata) => {
                // Babylon's own is a symlink into the releases folder.
                let ours = metadata.is_symlink()
                    && fs::read_link(&link).is_ok_and(|target| target.starts_with(&self.releases));
                Ok(if ours {
                    Standing::Ours
                } else {
                    Standing::Foreign
                })
            }
        }
    }

    /// Refuses when something that is not Babylon's stands where the stable
    /// symlink `name` goes. `outcome` ends the sentence: what was not done.
    fn check_not_foreign(&self, name: &str, outcome: &str) -> Result<(), String> {
        if self.stable_symlink(name)? == Standing::Foreign {
            return Err(format!(
                "{} exists and is not Babylon's symlink, so {outcome}",
                self.bin.join(name).display()
            ));
        }
        Ok(())
    }

    /// The path, below the releases folder, that the stable symlink `name`
    /// leads to: `<release>/<binary>` for one install made. `None` when
    /// nothing of Babylon's is at the symlink's path.
    fn leads_to(&self, name: &str) -> Result<Option<PathBuf>, String> {
        if self.stable_symlink(name)? != Standing::Ours {
            return Ok(None);
        }
        let link = self.bin.join(name);
        let target = fs::read_link(&link)
            .map_err(|error| format!("cannot read {}: {error}", link.display()))?;
        Ok(target
            .strip_prefix(&self.releases)
            .ok()
            .map(Path::to_path_buf))
    }

    /// The release whose `babylon` the stable symlink `name` leads to, for
    /// `babylon` and `babylon-previous`. `None` when the symlink is not
    /// there, is not Babylon's, or does not name a release's `babylon`.
    fn release_at(&self, name: &str) -> Result<Option<String>, String> {
        let Some(below) = self.leads_to(name)? else {
            return Ok(None);
        };
        let mut parts = below.iter();
        // Exactly two parts: the release's folder, then the binary.
        let (Some(release), Some(binary), None) = (parts.next(), parts.next(), parts.next()) else {
            return Ok(None);
        };
        Ok((binary == BINARIES[0])
            .then(|| release.to_str().map(str::to_string))
            .flatten())
    }

    /// The first file missing from the release's folder, if any. A release
    /// is complete when both binaries are there as regular files.
    fn missing_from(&self, release: &str) -> Option<PathBuf> {
        BINARIES
            .iter()
            .map(|name| self.releases.join(release).join(name))
            .find(|path| !fs::symlink_metadata(path).is_ok_and(|file| file.is_file()))
    }

    /// The folders, below the releases folder, of the releases the stable
    /// symlinks name at this moment. The caller holds Babylon's lock, so no
    /// symlink moves meanwhile.
    fn named_releases(&self) -> Result<Vec<OsString>, String> {
        let mut named = Vec::new();
        for name in STABLE_SYMLINKS {
            // Whatever the symlink names below a release's folder, that
            // folder counts.
            if let Some(below) = self.leads_to(name)? {
                named.extend(below.iter().next().map(|part| part.to_os_string()));
            }
        }
        Ok(named)
    }

    /// Removes every release that no stable symlink names now and none
    /// named when this run began (`named_before`): with one install after
    /// another, everything older than the current and the previous release,
    /// and any folder an install killed part-way left. Returns whether
    /// anything was removed, and a warning for each thing that went wrong;
    /// none of them undoes the install. The caller holds Babylon's lock, so
    /// no symlink moves meanwhile.
    ///
    /// A release this run moved a stable symlink off is left for a later
    /// run. A program that runs `~/.local/bin/babylon` reaches the file in
    /// two steps: it reads the name the symlink holds, then looks that name
    /// up. One that read the old name an instant before the symlink moved
    /// is still on its way to the old release, and install cannot see it.
    /// Were the folder removed now, that program would find nothing, and a
    /// hook that cannot be run blocks the tool call (ADR 0005).
    ///
    /// So a later run removes the folder, at the earliest. That does not
    /// close the gap for good, and nothing can while releases are removed
    /// at all: a program that the operating system holds up between its two
    /// steps until a whole later `babylon install` has run still finds
    /// nothing. It only makes the wait that long.
    fn prune(&self, named_before: &[OsString]) -> Pruned {
        let nothing = |warning: String| Pruned {
            removed: false,
            warnings: vec![warning],
        };
        let mut kept = match self.named_releases() {
            Ok(named) => named,
            // What the symlinks name cannot be told, so no release is safe
            // to remove.
            Err(problem) => return nothing(format!("no older release was removed: {problem}")),
        };
        kept.extend_from_slice(named_before);
        let mut pruned = Pruned {
            removed: false,
            warnings: Vec::new(),
        };
        let entries = match fs::read_dir(&self.releases) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return pruned,
            Err(error) => {
                return nothing(format!(
                    "no older release was removed: cannot read {}: {error}",
                    self.releases.display()
                ));
            }
        };
        for entry in entries.flatten() {
            // `file_type` describes a symlink itself, so one is never
            // followed out of the releases folder.
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if !is_folder || kept.contains(&entry.file_name()) {
                continue;
            }
            match fs::remove_dir_all(entry.path()) {
                Ok(()) => pruned.removed = true,
                Err(error) => pruned.warnings.push(format!(
                    "cannot remove the older release {}: {error}",
                    entry.path().display()
                )),
            }
        }
        pruned
    }

    /// [`Layout::prune`], with its warnings printed. Returns whether
    /// anything was removed.
    fn prune_and_warn(&self, named_before: &[OsString]) -> bool {
        let pruned = self.prune(named_before);
        for warning in pruned.warnings {
            eprintln!("babylon: warning: {warning}");
        }
        pruned.removed
    }

    /// The lines install prints after its result: the one command that
    /// recovers from a broken current binary. `release` is the release
    /// that is active.
    fn recovery(&self, release: &str) -> String {
        let previous = self.release_at(PREVIOUS).ok().flatten();
        match previous {
            Some(previous) if previous != release && self.missing_from(&previous).is_none() => {
                format!(
                    "if this release breaks your agent's tools, go back to the previous one \
                     with:\n  {RECOVER_BY_ROLLBACK}\n"
                )
            }
            _ => format!(
                "there is no previous release to go back to; if this release breaks your \
                 agent's tools, remove Babylon's managed hook entries with:\n  {RECOVER_BY_UNINSTALL}\nthat \
                 works only while ~/.local/bin/babylon can start; if it cannot, see \"Recovering \
                 from a broken Babylon\" in the README\n"
            ),
        }
    }
}

/// What [`Layout::prune`] did.
struct Pruned {
    removed: bool,
    warnings: Vec<String>,
}

/// One activation: a release that the stable symlinks now lead to.
struct Activation<'a> {
    /// The canonical checkout, which holds the registry.
    checkout: &'a Path,
    release: &'a str,
    version: &'a str,
    /// Whether this run changed what the stable symlinks run: it moved
    /// one, or wrote a byte of the release they lead to.
    moved: bool,
    /// The checkout's registry, validated, to keep as the activation's
    /// first snapshot. `None` when it could not be validated.
    snapshot: Option<&'a FirstSnapshot>,
    /// The commit the release was built from, and for a rollback the
    /// release it moved away from.
    provenance: &'a checkout::Provenance,
}

/// What [`record_activation`] did.
struct Recorded {
    /// Whether the snapshot or the install record was written.
    changed: bool,
    /// Why the first snapshot could not be written, if it could not. The
    /// install record was written all the same.
    snapshot_problem: Option<String>,
}

/// Writes down which release is active: the registry snapshot, then the
/// install record. Install and rollback both call this, and nothing else
/// does, right after the stable symlinks have moved.
///
/// This is the one place where state that may not fit the newly active
/// binary is invalidated. State kept between runs is tagged with the
/// installation identity (ADR 0009), the `installation_id` in the install
/// record. An activation that changed anything gets a new identity, made
/// of the release's name and a nonce (`InstallationId`), so everything
/// written before it is incompatible in one step: state of another
/// release, and also state this same release wrote the last time it was
/// active, before another release ran in between. The registry snapshot is
/// written here for the new identity, first, so the identity never names
/// an installation whose snapshot is still to come. State that must be
/// dropped outright, and not only left unreadable, is dropped here as well.
///
/// Only a run that moved nothing, and finds the install record already as
/// it would write it, keeps the identity recorded: running install or
/// rollback a second time writes nothing.
fn record_activation(home: &Path, activation: &Activation) -> Result<Recorded, String> {
    let path = checkout::record_path(home);
    let recorded = if activation.moved {
        None
    } else {
        checkout::recorded_installation_id_in(&path).filter(|installation_id| {
            installation_id.is_of(activation.release)
                && checkout::recorded_in(&path).as_deref() == Some(activation.checkout)
        })
    };
    let installation_id =
        recorded.unwrap_or_else(|| InstallationId::new(activation.release, nonce()));
    let record = checkout::record_text(
        activation.checkout,
        &installation_id,
        activation.version,
        activation.provenance,
    )?;
    let (snapshot_written, snapshot_problem) = match activation.snapshot {
        None => (false, None),
        Some(snapshot) => match snapshot.write(&installation_id) {
            Ok(written) => (written, None),
            Err(problem) => (false, Some(problem)),
        },
    };
    let record_written = files::put(&path, record.as_bytes(), 0o644)?;
    Ok(Recorded {
        changed: snapshot_written || record_written,
        snapshot_problem,
    })
}

/// A number no earlier activation used, for the installation identity.
/// It comes from the operating system's source of random numbers. Should
/// that be unreadable, the clock and this process's ID stand in: the value
/// only has to differ from the ones before it, not be secret.
fn nonce() -> u64 {
    let mut bytes = [0u8; 8];
    let random =
        fs::File::open("/dev/urandom").and_then(|mut source| source.read_exact(&mut bytes));
    if random.is_ok() {
        return u64::from_le_bytes(bytes);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    (now.as_secs() << 30) ^ u64::from(now.subsec_nanos()) ^ (u64::from(std::process::id()) << 44)
}

/// What is at a stable symlink's path.
#[derive(PartialEq)]
enum Standing {
    Nothing,
    /// A symlink into Babylon's releases folder.
    Ours,
    /// Something Babylon did not put there. It is never replaced or
    /// removed.
    Foreign,
}

/// The build `babylon install` was run from.
struct Build {
    /// Each binary's name and bytes, in the order of [`BINARIES`].
    binaries: Vec<(&'static str, Vec<u8>)>,
    /// The canonical checkout: the main checkout of the repository the
    /// build is in, even when it was built in a linked worktree.
    checkout: PathBuf,
    /// The commit `HEAD` names in the worktree the build is in, which may
    /// be a linked worktree and not the canonical checkout. Uncommitted
    /// changes are not seen: see [`checkout::Provenance`].
    commit: Option<String>,
}

impl Build {
    /// Install installs the very program that is running, and the
    /// `statusline` built beside it. The running code and the installed
    /// code are then one build, and its version is the one recorded.
    fn locate() -> Result<Build, String> {
        let program = std::env::current_exe()
            .and_then(fs::canonicalize)
            .map_err(|error| format!("cannot find the running babylon program: {error}"))?;
        let folder = program.parent().unwrap_or(Path::new("/"));
        let not_a_build = || {
            format!(
                "`babylon install` installs the build it is run from, and {} is not a build \
                 inside a Babylon checkout; build Babylon in its checkout and run the built \
                 `babylon install` there",
                program.display()
            )
        };
        if program.file_name().is_none_or(|name| name != BINARIES[0]) {
            return Err(not_a_build());
        }
        let checkout = projects::main_checkout_of(folder).ok_or_else(not_a_build)?;
        let mut binaries = Vec::new();
        for name in BINARIES {
            let path = folder.join(name);
            let bytes = files::read(&path)?.ok_or_else(|| {
                format!(
                    "the build is incomplete: there is no {}; build both binaries first",
                    path.display()
                )
            })?;
            binaries.push((name, bytes));
        }
        Ok(Build {
            binaries,
            checkout,
            commit: checkout::head_commit_above(folder),
        })
    }

    /// The release's name: the version, then a fingerprint of the binaries.
    /// The same binaries always give the same name.
    fn release(&self) -> String {
        // FNV-1a, a short and well-known hash. It only needs to tell
        // builds apart, not resist tampering.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for (name, bytes) in &self.binaries {
            feed(name.as_bytes());
            feed(&(bytes.len() as u64).to_le_bytes());
            feed(bytes);
        }
        format!("{VERSION}-{hash:016x}")
    }
}

/// Runs `babylon install` and returns what to print.
pub fn install(home: &Path) -> Result<String, String> {
    // First, everything that can refuse, with nothing changed yet.
    check_settings_location(home)?;
    install_build(home, &Build::locate()?)
}

/// Installs `build`. Apart from [`install`], only tests call this, to
/// install a build whose `babylon` misbehaves: `babylon install` itself can
/// only ever install the program that is running.
///
/// The steps run in this order, and a kill at any moment between them
/// leaves an installation that works or the way back to one: the checks
/// that change nothing, the candidate written into its release folder, its
/// self-test, the way back, the activation, the pruning and the warnings.
fn install_build(home: &Path, build: &Build) -> Result<String, String> {
    let layout = Layout::new(home);
    let checked = check_install(home, &layout, build)?;
    let release = &checked.release;

    // Then the changes, one Babylon command at a time.
    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // Read before any stable symlink moves: the releases a program may be
    // on its way to, which this run must not remove ([`Layout::prune`]).
    let named_before = layout.named_releases()?;
    let candidate = write_candidate(&layout, build, &checked)?;
    self_test_candidate(&layout, &checked, candidate.written, &named_before)?;
    for name in STABLE_SYMLINKS {
        layout.check_not_foreign(name, "it was not replaced and nothing was activated")?;
    }
    let kept_previous = keep_way_back(&layout, release)?;
    let activated = activate_candidate(home, &layout, build, &checked, candidate.written)?;
    // Last, the releases nothing names and nothing named when this run
    // began: older ones, and whatever an install killed part-way left.
    // Every install that succeeds does this, also one that found nothing
    // else to change.
    let pruned = layout.prune_and_warn(&named_before);

    warn_about_registrations(home, &build.checkout, &activated.registered);
    let changed = candidate.changed || kept_previous || activated.changed || pruned;
    let result = if changed {
        format!("installed babylon {VERSION} as release {release}\n")
    } else {
        format!("babylon {VERSION} is already installed as release {release}: nothing changed\n")
    };
    Ok(result + &layout.recovery(release))
}

/// What the checks before an install found, for the steps after them.
struct CheckedInstall {
    /// The name of the release `build` installs as.
    release: String,
    /// The checkout's registry, validated, to keep as the release's first
    /// snapshot.
    snapshot: FirstSnapshot,
    /// The commit the release was built from, and no rollback.
    provenance: checkout::Provenance,
    /// The text of the release's own record, kept in its folder.
    release_record: String,
}

/// Everything that can refuse an install with nothing changed yet.
fn check_install(home: &Path, layout: &Layout, build: &Build) -> Result<CheckedInstall, String> {
    let release = build.release();
    // An identity of the shape this install will record, to check with:
    // the one written is made at the activation point.
    let provisional = InstallationId::new(&release, 0);
    // The hooks read the registry from this checkout. If it cannot be read
    // now, enforcement hooks could fail closed the moment they are
    // registered: a snapshot belongs to the release that wrote it, so after
    // an upgrade or a rollback the one in place cannot stand in (ADR 0009).
    // Only a re-install of the same release could fall back on it, and
    // install refuses an unusable registry either way. The registry is read
    // again once the lock is held, and what is live then becomes the
    // release's first snapshot (`FirstSnapshot::write`).
    let roots = Roots {
        checkout: &build.checkout,
        home,
    };
    let snapshot = FirstSnapshot::prepare(roots, &provisional).map_err(|problem| {
        format!(
            "{} cannot serve as Babylon's checkout: {problem}",
            build.checkout.display()
        )
    })?;
    for name in STABLE_SYMLINKS {
        layout.check_not_foreign(
            name,
            "nothing was installed; move it away and run the command again",
        )?;
    }
    settings::check_registrable(home)?;
    // A successful install records no rollback, which clears one.
    let provenance = checkout::Provenance {
        commit: build.commit.clone(),
        rolled_back_from: None,
    };
    // That the checkout's path can be recorded at all.
    checkout::record_text(&build.checkout, &provisional, VERSION, &provenance)?;
    // The release keeps where it was installed from and its commit, for
    // rollback.
    let release_record = checkout::record_text(
        &build.checkout,
        &InstallationId::bare(&release),
        VERSION,
        &provenance,
    )?;
    Ok(CheckedInstall {
        release,
        snapshot,
        provenance,
        release_record,
    })
}

/// What [`write_candidate`] did.
struct Candidate {
    /// Whether a byte of the candidate's binaries was written.
    written: bool,
    /// Whether anything in its release folder was written.
    changed: bool,
}

/// Writes the candidate release into its folder: the binaries, then the
/// release's own record. The caller holds Babylon's lock.
fn write_candidate(
    layout: &Layout,
    build: &Build,
    checked: &CheckedInstall,
) -> Result<Candidate, String> {
    // An install killed during its self-test left the scratch folder.
    self_test::clear(&layout.self_test)?;
    let folder = layout.releases.join(&checked.release);
    files::create_folder(&folder, 0o755)?;
    files::create_folder(&layout.bin, 0o755)?;
    let mut written = false;
    for (name, bytes) in &build.binaries {
        written |= files::put(&folder.join(name), bytes, 0o755)?;
    }
    let record_written = files::put(
        &folder.join(RELEASE_RECORD),
        checked.release_record.as_bytes(),
        0o644,
    )?;
    Ok(Candidate {
        written,
        changed: written || record_written,
    })
}

/// The self-test: the candidate must answer as a hook should before
/// anything runs it. Only a release that is already active, with not one
/// byte of it written by this run (`candidate_written`), is taken as
/// tested. A candidate that fails has its folder pruned.
fn self_test_candidate(
    layout: &Layout,
    checked: &CheckedInstall,
    candidate_written: bool,
    named_before: &[OsString],
) -> Result<(), String> {
    let folder = layout.releases.join(&checked.release);
    let already_active = BINARIES.iter().all(|name| {
        fs::read_link(layout.bin.join(name)).is_ok_and(|target| target == folder.join(name))
    });
    if (candidate_written || !already_active)
        && let Err(problem) = self_test::run(
            &folder.join(BINARIES[0]),
            &layout.self_test,
            &checked.release,
            checked.snapshot.registry_text(),
        )
    {
        // The candidate's folder goes, unless a stable symlink names it.
        layout.prune_and_warn(named_before);
        return Err(format!(
            "{problem}; it was not activated, and the release that was active before, if any, \
             still is"
        ));
    }
    Ok(())
}

/// The way back, made before the candidate is activated: `babylon-previous`
/// names the release that is active now, so the recovery command works from
/// the first instant the candidate is active. Only a release that still
/// starts is worth going back to: when the current one is damaged, or does
/// not run (this install may be the fix for it), `babylon-previous` stays on
/// the release before it, and the current one is pruned later. Says
/// whether `babylon-previous` moved.
fn keep_way_back(layout: &Layout, release: &str) -> Result<bool, String> {
    let Some(current) = layout.release_at(BINARIES[0])? else {
        return Ok(false);
    };
    if current == release {
        return Ok(false);
    }
    let previous = layout.releases.join(&current).join(BINARIES[0]);
    let starts = match layout.missing_from(&current) {
        Some(missing) => Err(format!("there is no {}", missing.display())),
        None => self_test::starts(&previous, &layout.self_test),
    };
    match starts {
        Ok(()) => files::point_symlink(&layout.bin.join(PREVIOUS), &previous),
        Err(problem) => {
            eprintln!(
                "babylon: warning: the release active until now, {current}, was not kept as the \
                 previous release: {problem}"
            );
            Ok(false)
        }
    }
}

/// What [`activate_candidate`] did.
struct Activated {
    /// Whether a stable symlink moved, or the activation's record or the
    /// hook entries were written.
    changed: bool,
    /// What registering the hook entries did.
    registered: settings::Outcome,
}

/// Makes the candidate the active release: the stable symlinks move to it,
/// the activation is written down, then the hook entries are registered,
/// as what they run is now in place.
///
/// From the first step on the candidate is, or may be, the active release.
/// A failure must not leave the owner without the way back, so the error
/// carries the recovery command.
fn activate_candidate(
    home: &Path,
    layout: &Layout,
    build: &Build,
    checked: &CheckedInstall,
    candidate_written: bool,
) -> Result<Activated, String> {
    let release = &checked.release;
    let folder = layout.releases.join(release);
    let activated = (|| {
        // Each stable symlink moves to the new release in one atomic step,
        // so it always names a complete binary.
        let mut moved = candidate_written;
        for name in BINARIES {
            moved |= files::point_symlink(&layout.bin.join(name), &folder.join(name))?;
        }
        let recorded = record_activation(
            home,
            &Activation {
                checkout: &build.checkout,
                release,
                version: VERSION,
                moved,
                snapshot: Some(&checked.snapshot),
                provenance: &checked.provenance,
            },
        )?;
        if let Some(problem) = recorded.snapshot_problem {
            return Err(problem);
        }
        let registered = settings::register(home, &layout.settings_backup)?;
        Ok(Activated {
            changed: moved || recorded.changed || registered.rewritten,
            registered,
        })
    })();
    activated.map_err(|problem: String| {
        format!(
            "{problem}\ninstall stopped after it began to make release {release} the active \
             one; put that right and run `babylon install` again. Meanwhile, {}",
            layout.recovery(release).trim_end()
        )
    })
}

/// Warns about managed hook entries an install found more than once: the
/// surplus copies it took out of the user-level settings, and entries a
/// project's settings also hold, which it leaves for the owner to remove.
fn warn_about_registrations(home: &Path, checkout: &Path, registered: &settings::Outcome) {
    let user = settings::user_settings(home);
    if registered.duplicates > 0 {
        eprintln!(
            "babylon: warning: {} held a managed hook entry more than once; {}",
            user.display(),
            match registered.duplicates {
                1 => "1 surplus entry was removed".to_string(),
                count => format!("{count} surplus entries were removed"),
            }
        );
    }
    let roots = Roots { checkout, home };
    for elsewhere in settings::registered_elsewhere(home, &project_folders(roots)) {
        eprintln!(
            "babylon: warning: duplicate registration: {} also holds a managed hook entry \
             ({}), which {} already does; remove it from {}",
            elsewhere.path.display(),
            elsewhere.events.join(", "),
            user.display(),
            elsewhere.path.display()
        );
    }
}

/// Runs `babylon rollback` and returns what to print.
///
/// This is the command the owner runs from a terminal when the current
/// binary is broken, through the previous release's own symlink
/// (`~/.local/bin/babylon-previous rollback`), so it is kept small: it
/// moves the stable symlinks back and writes the activation down, as install
/// does ([`record_activation`]). It does not touch Claude's settings, whose
/// hook entries name the stable symlink and so follow it.
pub fn rollback(home: &Path) -> Result<String, String> {
    let layout = Layout::new(home);
    // Everything that can refuse comes first, before even the state folder
    // is created.
    previous_release(&layout)?;
    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // Read again under the lock: an install that finished in the meantime
    // may have moved `babylon-previous`.
    let previous = previous_release(&layout)?;
    let PreviousRelease { release, version } = &previous;
    for name in BINARIES {
        layout.check_not_foreign(name, "it was not replaced and nothing was rolled back")?;
    }
    // Read before the stable symlinks move: it names the release they lead
    // to now.
    let provenance = rollback_provenance(home, &layout, release);
    let folder = layout.releases.join(release);
    let mut moved = false;
    for name in BINARIES {
        moved |= files::point_symlink(&layout.bin.join(name), &folder.join(name))?;
    }
    let rolled_back =
        record_rollback(home, &layout, &previous, moved, &provenance).map_err(|problem| {
            format!(
                "release {release} is active again, but the install record {} could not be \
                 repaired ({problem}), so Babylon's hooks will block until Babylon is installed \
                 again from its checkout; to remove Babylon's managed hook entries instead, run \
                 `{RECOVER_BY_UNINSTALL}`",
                checkout::record_path(home).display()
            )
        })?;
    if let Some(warning) = rollback_warning(
        release,
        &rolled_back.checkout,
        rolled_back.broken,
        rolled_back.recorded.snapshot_problem,
    ) {
        eprintln!("babylon: warning: {warning}");
    }
    let result = if moved || rolled_back.recorded.changed {
        format!("rolled back to babylon {version}, release {release}\n")
    } else {
        format!("babylon {version}, release {release}, is already active: nothing changed\n")
    };
    Ok(format!(
        "{result}if Babylon still blocks your agent's tools, remove its managed hook entries with:\n  \
         {RECOVER_BY_UNINSTALL}\n"
    ))
}

/// The provenance a rollback to `release` records: the commit that release
/// was built from, and the release moved away from. That one is written
/// down until an install succeeds, so `doctor` can say the newer build is
/// not to be installed again as it is. A rollback that moves nothing keeps
/// what is there.
fn rollback_provenance(home: &Path, layout: &Layout, release: &str) -> checkout::Provenance {
    let active = layout.release_at(BINARIES[0]).ok().flatten();
    let folder = layout.releases.join(release);
    checkout::Provenance {
        commit: checkout::recorded_provenance_in(&folder.join(RELEASE_RECORD)).commit,
        rolled_back_from: active.filter(|active| active != release).or_else(|| {
            checkout::recorded_provenance_in(&checkout::record_path(home)).rolled_back_from
        }),
    }
}

/// What [`record_rollback`] did.
struct RecordedRollback {
    recorded: Recorded,
    /// The checkout the install record now names.
    checkout: PathBuf,
    /// Why the live registry could not serve the activation, if it could
    /// not.
    broken: Option<BrokenRegistry>,
}

/// Why the live registry could not give a rollback's activation its first
/// snapshot.
struct BrokenRegistry {
    /// What is wrong with the live registry.
    live_problem: String,
    /// Why the snapshot in place could not be carried over to the release
    /// rolled back to, or `None` when it was.
    not_carried: Option<String>,
}

/// Writes down the activation of the release rolled back to, after the
/// stable symlinks have moved (`moved` says whether one did).
///
/// The install record names the release that is active and the checkout
/// that holds the registry. The checkout is the one recorded now, or, when
/// the record is missing or damaged, the one this release was installed
/// from.
fn record_rollback(
    home: &Path,
    layout: &Layout,
    previous: &PreviousRelease,
    moved: bool,
    provenance: &checkout::Provenance,
) -> Result<RecordedRollback, String> {
    let folder = layout.releases.join(&previous.release);
    let checkout = checkout::recorded_in(&checkout::record_path(home))
        .or_else(|| checkout::recorded_in(&folder.join(RELEASE_RECORD)))
        .ok_or_else(|| "it does not say where Babylon's checkout is".to_string())?;
    // The snapshot of the release that ran until now is not this
    // activation's. A registry that is valid now becomes its first
    // snapshot. When it is not, the snapshot in place is carried over if
    // this release accepts the registry it holds, so the hooks answer from
    // it instead of blocking the agent's tools, the repair included.
    let provisional = InstallationId::new(&previous.release, 0);
    let roots = Roots {
        checkout: &checkout,
        home,
    };
    let (snapshot, broken) = match FirstSnapshot::prepare(roots, &provisional) {
        Ok(snapshot) => (Some(snapshot), None),
        Err(live_problem) => match FirstSnapshot::carry_over(roots, &provisional) {
            Ok(snapshot) => (
                Some(snapshot),
                Some(BrokenRegistry {
                    live_problem,
                    not_carried: None,
                }),
            ),
            Err(why) => (
                None,
                Some(BrokenRegistry {
                    live_problem,
                    not_carried: Some(why),
                }),
            ),
        },
    };
    let recorded = record_activation(
        home,
        &Activation {
            checkout: &checkout,
            release: &previous.release,
            version: &previous.version,
            moved,
            snapshot: snapshot.as_ref(),
            provenance,
        },
    )?;
    Ok(RecordedRollback {
        recorded,
        checkout,
        broken,
    })
}

/// The one-line warning rollback prints about the registry, if any.
///
/// `broken` is set when the live registry of `checkout` could not be used.
/// `snapshot_problem` is why the activation's first snapshot could not be
/// written, if it could not. When the hooks will block, the warning names
/// the two ways out: neither can be done by the agent, whose own tools the
/// hooks block.
fn rollback_warning(
    release: &str,
    checkout: &Path,
    broken: Option<BrokenRegistry>,
    snapshot_problem: Option<String>,
) -> Option<String> {
    let Some(BrokenRegistry {
        live_problem,
        not_carried,
    }) = broken
    else {
        // The live registry serves the hooks; only a later breakage would
        // find no snapshot.
        return snapshot_problem.map(|problem| {
            format!(
                "{problem}; this release has no last-known-good registry snapshot to fall back \
                 on, so while the registry cannot be used Babylon's hooks block"
            )
        });
    };
    match not_carried.or(snapshot_problem) {
        None => Some(format!(
            "{live_problem}; the last-known-good registry snapshot was carried over to release \
             {release}, so Babylon's hooks use it until the registry is repaired"
        )),
        Some(why) => Some(format!(
            "{live_problem}; and the last-known-good registry snapshot could not be carried over \
             to release {release}: {why}; so Babylon's hooks block until the registry is \
             repaired: repair {} in {} from a terminal outside your agent, or remove Babylon's \
             hooks with `{RECOVER_BY_UNINSTALL}`",
            projects::REGISTRY_PATH,
            checkout.display()
        )),
    }
}

/// The release `babylon-previous` names.
struct PreviousRelease {
    /// The release's name: its version, a hyphen and the fingerprint.
    release: String,
    /// The version part of that name.
    version: String,
}

/// The release `babylon-previous` names, or why there is nothing to roll
/// back to. Nothing is changed.
fn previous_release(layout: &Layout) -> Result<PreviousRelease, String> {
    let link = layout.bin.join(PREVIOUS);
    let instead = format!(
        "so nothing was changed; to remove Babylon's managed hook entries instead, run `{RECOVER_BY_UNINSTALL}`"
    );
    match layout.stable_symlink(PREVIOUS)? {
        Standing::Nothing => {
            return Err(format!(
                "there is no previous release to roll back to ({} does not exist), {instead}",
                link.display()
            ));
        }
        Standing::Foreign => {
            return Err(format!(
                "{} is not Babylon's symlink, {instead}",
                link.display()
            ));
        }
        Standing::Ours => {}
    }
    // A release's name is its version, a hyphen and the fingerprint.
    let named = layout.release_at(PREVIOUS)?.and_then(|release| {
        let (version, _) = release.rsplit_once('-')?;
        Some((release.clone(), version.to_string()))
    });
    let Some((release, version)) = named else {
        return Err(format!(
            "{} does not name a release's babylon, {instead}",
            link.display()
        ));
    };
    if let Some(missing) = layout.missing_from(&release) {
        return Err(format!(
            "the previous release is incomplete: there is no {}, {instead}",
            missing.display()
        ));
    }
    Ok(PreviousRelease { release, version })
}

/// Runs `babylon uninstall` and returns what to print: a line for each
/// project settings file it took a managed hook entry out of, then the
/// result.
pub fn uninstall(home: &Path) -> Result<String, String> {
    check_settings_location(home)?;
    let layout = Layout::new(home);
    let user = settings::user_settings(home);
    let record = checkout::record_path(home);

    let mut installed = !settings::registered_events(&user).is_empty()
        || fs::symlink_metadata(&layout.share).is_ok()
        || fs::symlink_metadata(&record).is_ok()
        || fs::symlink_metadata(projects::snapshot_path(home)).is_ok();
    for name in STABLE_SYMLINKS {
        installed |= layout.stable_symlink(name)? == Standing::Ours;
    }
    if !installed {
        return Ok("babylon is not installed: nothing to remove\n".to_string());
    }
    // A project's own settings file that holds a managed hook entry would
    // be left naming a program that is gone, and Claude Code blocks a tool
    // call when an enforcement hook's program is missing (ADR 0005). A
    // handler whose command is exactly the managed one is Babylon's
    // wherever it stands (ADR 0008), so uninstall takes it out of those
    // files too. First it checks that every file can be edited: one that
    // cannot stops uninstall here, before anything is changed.
    let search = Search::run(home, &layout);
    settings::check_unregistrable(home)?;
    let elsewhere = settings::removable_elsewhere(home, &search.folders).map_err(|problem| {
        format!(
            "{problem}; nothing was uninstalled. That file may hold a managed hook entry, and \
             Claude Code blocks tool calls on a hook entry whose program is gone: put the file \
             right or delete it, then run `babylon uninstall` again"
        )
    })?;
    for warning in &search.unsearched {
        eprintln!("babylon: warning: {warning}");
    }

    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // The hook entries go first, the projects' before the user-level ones.
    // If any cannot be removed, the binaries they run stay.
    let mut report = String::new();
    for file in &elsewhere {
        let backup = layout.project_settings_backup(&file.path);
        let outcome = settings::unregister_at(&file.path, &backup)
            .map_err(|problem| stopped_after(problem, &report))?;
        // Another program may have taken the entry out since the check.
        if outcome.rewritten {
            report.push_str(&format!(
                "removed the managed hook entry from {} ({}); the file as it was is kept at {}\n",
                file.path.display(),
                file.events.join(", "),
                backup.display()
            ));
        }
    }
    settings::unregister(home, &layout.settings_backup)
        .map_err(|problem| stopped_after(problem, &report))?;
    for name in STABLE_SYMLINKS {
        let link = layout.bin.join(name);
        match layout.stable_symlink(name)? {
            Standing::Ours => removed(&link, fs::remove_file(&link))?,
            Standing::Foreign => eprintln!(
                "babylon: warning: {} is not Babylon's symlink and was left in place",
                link.display()
            ),
            Standing::Nothing => {}
        }
    }
    removed(&layout.share, fs::remove_dir_all(&layout.share))?;
    // What an install killed during its self-test left.
    self_test::clear(&layout.self_test)?;
    removed(&record, fs::remove_file(&record))?;
    let snapshot = projects::snapshot_path(home);
    removed(&snapshot, fs::remove_file(&snapshot))?;
    // A handler that runs Babylon under another spelling is not a managed
    // hook entry, so it stays, naming a program that is gone.
    for handler in settings::other_forms(home, &search.folders) {
        eprintln!(
            "babylon: warning: {} has a {} handler that runs Babylon as `{}`, which is not \
             Babylon's managed hook entry and was left in place; it will fail now that Babylon \
             is gone, so delete it by hand",
            handler.path.display(),
            handler.event,
            handler.command
        );
    }
    Ok(report + "uninstalled babylon\n")
}

/// The error of an uninstall that could not take the hook entries out of
/// a settings file after `report` says it had edited others. The check
/// before the first edit makes this rare: the file changed in between.
fn stopped_after(problem: String, report: &str) -> String {
    if report.is_empty() {
        return problem;
    }
    format!(
        "{problem}\nuninstall stopped there, with Babylon still installed. Before that it:\n\
         {report}run `babylon uninstall` again once that file is put right"
    )
}

/// Where `babylon uninstall` looks for project settings files that hold a
/// managed hook entry.
struct Search {
    /// The folders to look in: Babylon's checkout and every project.
    folders: Vec<PathBuf>,
    /// What could not be searched, one warning each. Uninstall goes on
    /// without it: it is the command that recovers a broken machine, so a
    /// damaged install record or registry must not stop it.
    unsearched: Vec<String>,
}

impl Search {
    /// Finds the folders with what is still readable. The install record
    /// names the checkout; when it cannot be read, each release's own copy
    /// of it does. The checkout's registry says where the projects are;
    /// when it cannot be used, the last-known-good snapshot does (ADR
    /// 0009).
    fn run(home: &Path, layout: &Layout) -> Search {
        let by_hand = format!(
            "if a project's .claude/settings.json or .claude/settings.local.json runs `{}`, \
             remove that entry by hand",
            settings::MANAGED_COMMAND
        );
        let record = checkout::record_path(home);
        let mut checkouts: Vec<PathBuf> = checkout::recorded_in(&record).into_iter().collect();
        if checkouts.is_empty() {
            let mut releases: Vec<PathBuf> = fs::read_dir(&layout.releases)
                .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
                .unwrap_or_default();
            releases.sort();
            for release in releases {
                if let Some(checkout) = checkout::recorded_in(&release.join(RELEASE_RECORD))
                    && !checkouts.contains(&checkout)
                {
                    checkouts.push(checkout);
                }
            }
        }
        let mut search = Search {
            folders: Vec::new(),
            unsearched: Vec::new(),
        };
        if checkouts.is_empty() {
            search.unsearched.push(format!(
                "Babylon's checkout could not be found (there is no usable install record at \
                 {}, and no release holds a copy of one), so no project's settings file was \
                 searched for a managed hook entry; {by_hand}",
                record.display()
            ));
        }
        // The identity as written is enough here: a snapshot only adds
        // folders to look in, it decides nothing.
        let installation_id = checkout::recorded_installation_id_in(&record);
        for checkout in checkouts {
            search.folders.push(checkout.clone());
            let roots = Roots {
                checkout: &checkout,
                home,
            };
            match Projects::load(roots, SnapshotUse::for_command(installation_id.as_ref())) {
                Ok(projects) => search
                    .folders
                    .extend(projects.projects.into_iter().map(|project| project.path)),
                Err(problem) => search.unsearched.push(format!(
                    "the projects could not be found ({problem}), so only {} was searched for \
                     settings files that hold a managed hook entry; {by_hand}",
                    checkout.display()
                )),
            }
        }
        search
    }
}

/// Turns the result of removing `path` into this module's error. Already
/// gone is fine.
fn removed(path: &Path, result: io::Result<()>) -> Result<(), String> {
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove {}: {error}", path.display())),
    }
}

/// The release `~/.local/bin/babylon` runs: the one the hooks run. `None`
/// when that symlink is missing, is not Babylon's or names no release.
pub fn active_release(home: &Path) -> Option<String> {
    Layout::new(home).release_at(BINARIES[0]).ok().flatten()
}

/// [`active_release`], only when that release is complete: both binaries
/// are there. A symlink into a release folder that is gone is the symlinks
/// check's to report, and names no release that runs.
pub fn active_complete_release(home: &Path) -> Option<String> {
    let layout = Layout::new(home);
    layout
        .release_at(BINARIES[0])
        .ok()
        .flatten()
        .filter(|release| layout.missing_from(release).is_none())
}

/// The command the owner runs from a terminal to recover from a broken
/// Babylon: rollback when `babylon-previous` leads to a complete release
/// other than the active one, uninstall otherwise. A few `lstat` and
/// `readlink` calls.
pub fn recovery_command(home: &Path) -> &'static str {
    let layout = Layout::new(home);
    let previous = layout.release_at(PREVIOUS).ok().flatten();
    let active = layout.release_at(BINARIES[0]).ok().flatten();
    match previous {
        Some(previous)
            if Some(&previous) != active.as_ref() && layout.missing_from(&previous).is_none() =>
        {
            RECOVER_BY_ROLLBACK
        }
        _ => RECOVER_BY_UNINSTALL,
    }
}

/// One thing wrong with the stable symlinks.
pub struct SymlinkProblem {
    pub problem: String,
    pub fix: SymlinkFix,
}

/// What puts a [`SymlinkProblem`] right.
pub enum SymlinkFix {
    /// Installing the checkout's build again, even the same build, puts
    /// the symlink back.
    Install,
    /// `babylon-previous` leads to no complete release. An install of the
    /// same build leaves it as it is, so it is removed: with nothing
    /// there, there is simply no previous release.
    Remove(PathBuf),
    /// Something that is not Babylon's stands where a stable symlink goes.
    /// Babylon never replaces or removes it, and install refuses while it
    /// is there, so the owner moves it away; `then_install` says whether
    /// an install is needed afterwards to put Babylon's symlink there.
    MoveAway { path: PathBuf, then_install: bool },
}

/// What is wrong with the stable symlinks, for `babylon doctor` and the
/// session-start notice. `babylon` and `statusline` must lead into one
/// complete release. `babylon-previous` may be missing (a first install has
/// nothing to go back to), but if it is there it must lead to a complete
/// release, or the recovery command install printed does not work. A few
/// `lstat` and `readlink` calls; nothing is opened.
pub fn symlink_problems(home: &Path) -> Vec<SymlinkProblem> {
    let layout = Layout::new(home);
    let mut problems = Vec::new();
    let path = |name: &str| layout.bin.join(name).display().to_string();
    let install = |problem: String| SymlinkProblem {
        problem,
        fix: SymlinkFix::Install,
    };
    let foreign = |name: &str, then_install: bool| SymlinkProblem {
        problem: format!(
            "{} is not Babylon's symlink: something else put it there, and `babylon install` \
             refuses to replace it",
            path(name)
        ),
        fix: SymlinkFix::MoveAway {
            path: layout.bin.join(name),
            then_install,
        },
    };
    let active = layout.release_at(BINARIES[0]).ok().flatten();
    match &active {
        Some(release) => {
            if let Some(missing) = layout.missing_from(release) {
                problems.push(install(format!(
                    "{} leads to release {release}, which is incomplete: {} is missing",
                    path(BINARIES[0]),
                    missing.display()
                )));
            }
        }
        None => problems.push(match layout.stable_symlink(BINARIES[0]) {
            Ok(Standing::Nothing) => install(format!("{} does not exist", path(BINARIES[0]))),
            Ok(Standing::Foreign) => foreign(BINARIES[0], true),
            Ok(Standing::Ours) => install(format!(
                "{} does not lead to the babylon of a release in {}",
                path(BINARIES[0]),
                layout.releases.display()
            )),
            Err(problem) => install(problem),
        }),
    }
    if let Some(release) = &active {
        let wanted = Path::new(release).join(BINARIES[1]);
        if layout.stable_symlink(BINARIES[1]).ok() == Some(Standing::Foreign) {
            problems.push(foreign(BINARIES[1], true));
        } else if layout.leads_to(BINARIES[1]).ok().flatten().as_deref() != Some(wanted.as_path()) {
            problems.push(install(format!(
                "{} does not lead to the statusline of release {release}, which {} runs",
                path(BINARIES[1]),
                path(BINARIES[0])
            )));
        }
    }
    match layout.stable_symlink(PREVIOUS) {
        Ok(Standing::Nothing) => {}
        Ok(Standing::Ours) => {
            let previous = layout.release_at(PREVIOUS).ok().flatten();
            if previous.is_none_or(|previous| layout.missing_from(&previous).is_some()) {
                problems.push(SymlinkProblem {
                    problem: format!(
                        "{} does not lead to a complete release, so `{RECOVER_BY_ROLLBACK}` \
                         would not recover a broken release",
                        path(PREVIOUS)
                    ),
                    fix: SymlinkFix::Remove(layout.bin.join(PREVIOUS)),
                });
            }
        }
        Ok(Standing::Foreign) => problems.push(foreign(PREVIOUS, false)),
        Err(problem) => problems.push(install(problem)),
    }
    problems
}

/// The folders whose own Claude settings could hold a managed hook entry
/// as well: the checkout and every project. Best effort: with an
/// unreadable registry only the checkout is looked at.
pub fn project_folders(roots: Roots) -> Vec<PathBuf> {
    let mut folders = vec![roots.checkout.to_path_buf()];
    if let Ok(projects) = Projects::load(roots, SnapshotUse::LiveOnly) {
        folders.extend(projects.projects.into_iter().map(|project| project.path));
    }
    folders
}

#[cfg(test)]
mod tests {
    //! What install does with a candidate that misbehaves. `babylon install`
    //! only ever installs the program that is running, so a bad candidate
    //! cannot be handed to it from outside. These tests call the body of
    //! install with a build whose `babylon` is a shell script, in a real
    //! temporary home, and the real self-test runs it.

    use super::*;
    use crate::testing::{ANSWERS_AS_A_HOOK_SHOULD, Temp, script};

    const RELEASES: &str = ".local/share/babylon/releases";

    /// A temporary home holding a Babylon checkout with a registry.
    fn home() -> (Temp, PathBuf) {
        let home = Temp::new();
        home.write(
            "Projects/babylon/config/projects.toml",
            "projects_root = \"~/Projects\"\n",
        );
        let checkout = home.join("Projects/babylon");
        (home, checkout)
    }

    /// A build whose `babylon` is a shell script running `body`.
    fn build(checkout: &Path, body: &str) -> Build {
        Build {
            binaries: vec![
                ("babylon", script(body)),
                ("statusline", b"statusline\n".to_vec()),
            ],
            checkout: checkout.to_path_buf(),
            commit: None,
        }
    }

    #[test]
    fn a_first_install_whose_candidate_fails_its_self_test_installs_nothing() {
        let (home, checkout) = home();
        let candidate = build(&checkout, "echo 'no registry' >&2; exit 2");

        let result = install_build(home.path(), &candidate);

        let file = home.join(&format!("{RELEASES}/{}/babylon", candidate.release()));
        assert_eq!(
            result,
            Err(format!(
                "the candidate {} failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it exited with status 2, where a hook with no objection \
                 exits with status 0; it wrote `no registry` to standard error; it was not \
                 activated, and the release that was active before, if any, still is",
                file.display()
            ))
        );
        // No release, no stable symlink, no install record, no hook entry,
        // no scratch folder.
        assert_eq!(home.names(RELEASES), Vec::<String>::new());
        assert_eq!(home.names(".local/bin"), Vec::<String>::new());
        assert_eq!(home.names(".local/state/babylon"), Vec::<String>::new());
        assert!(!home.join(".claude").exists());
    }

    /// Each way a candidate can be bad, tried as an upgrade over a release
    /// that works: the working release stays active, with its install
    /// record and the settings byte for byte as they were.
    #[test]
    fn an_upgrade_whose_candidate_fails_its_self_test_leaves_the_current_release_active() {
        let bad = [
            ("blocks what it should allow", "echo no >&2; exit 2"),
            ("fails", "exit 1"),
            ("answers on standard output", "echo '{}'; exit 0"),
            ("crashes", "kill -SEGV $$"),
            ("lets a malformed payload through", "exit 0"),
        ];
        for (case, body) in bad {
            let (home, checkout) = home();
            let good = build(&checkout, ANSWERS_AS_A_HOOK_SHOULD);
            let installed = install_build(home.path(), &good).expect("the good build installs");
            assert!(installed.starts_with("installed babylon "), "{installed}");
            let files = [".local/state/babylon/install.toml", ".claude/settings.json"];
            let before = files.map(|file| fs::read(home.join(file)).expect("read"));
            let candidate = build(&checkout, body);

            let result = install_build(home.path(), &candidate);

            let problem = result.expect_err(case);
            assert!(
                problem.contains(" failed its self-test on "),
                "{case}: {problem}"
            );
            let active = home.join(&format!("{RELEASES}/{}", good.release()));
            for name in BINARIES {
                assert_eq!(
                    fs::read_link(home.join(".local/bin").join(name)).expect("a symlink"),
                    active.join(name),
                    "{case}"
                );
            }
            assert_eq!(
                home.names(".local/bin"),
                ["babylon", "statusline"],
                "{case}"
            );
            assert_eq!(home.names(RELEASES), [good.release()], "{case}");
            let after = files.map(|file| fs::read(home.join(file)).expect("read"));
            assert_eq!(after, before, "{case}");
            assert!(
                !home.join(".local/state/babylon/self-test").exists(),
                "{case}"
            );

            // A build that works installs over it afterwards.
            let fixed = build(&checkout, &format!("{ANSWERS_AS_A_HOOK_SHOULD}\n# fixed"));
            install_build(home.path(), &fixed).expect("the fixed build installs");
            assert_eq!(
                fs::read_link(home.join(".local/bin/babylon-previous")).expect("a symlink"),
                active.join("babylon"),
                "{case}"
            );
        }
    }
}

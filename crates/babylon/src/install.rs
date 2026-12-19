//! `babylon install`, `babylon uninstall` and `babylon rollback` (ADR 0008).
//!
//! Install puts a build of Babylon where Claude Code's hooks can rely on
//! it, outside any checkout, and registers the hooks:
//!
//! ```text
//! ~/.local/share/babylon/releases/<release>/babylon      the binaries of one build
//! ~/.local/share/babylon/releases/<release>/statusline
//! ~/.local/share/babylon/releases/<release>/install.toml a copy of its install record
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
//! removes nothing while a project's own settings still register the hook.
//!
//! A broken `babylon` blocks every tool call too, so a new build becomes
//! the active release only in a way that can be undone by one command:
//!
//! 1. The candidate is put in its release folder and self-tested there
//!    (see `self_test`). A candidate that fails is removed again and
//!    nothing else changes.
//! 2. `babylon-previous` is pointed at the release that is active now, so
//!    the way back exists before the way forward is taken.
//! 3. The stable symlinks move to the candidate, each in one atomic step.
//! 4. The install record is rewritten ([`record_activation`]).
//! 5. Releases no stable symlink names are removed.
//!
//! `babylon rollback` repeats steps 3 and 4 for the release
//! `babylon-previous` names. It leaves `babylon-previous` where it is, so
//! running it twice ends on the same release as running it once.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::checkout;
use crate::claude::settings;
use crate::files::{self, Lock};
use crate::projects::{self, FirstSnapshot, Projects, SnapshotUse};
use crate::self_test;

/// The binaries of a release, which are also the stable symlinks' names.
const BINARIES: [&str; 2] = ["babylon", "statusline"];

/// The stable symlink that keeps the previous release reachable: it names
/// the `babylon` of the release that was active before the last install.
const PREVIOUS: &str = "babylon-previous";

/// Every stable symlink Babylon owns in `~/.local/bin`.
const STABLE_SYMLINKS: [&str; 3] = [BINARIES[0], BINARIES[1], PREVIOUS];

/// The copy of the install record kept inside each release folder. Rollback
/// reads it when the install record itself is missing or damaged.
const RELEASE_RECORD: &str = "install.toml";

/// The command that recovers from a broken current binary when a previous
/// release is kept. It is written with the `~`, like the managed hook
/// command, so it can be pasted into a shell on any machine.
const RECOVER_BY_ROLLBACK: &str = "~/.local/bin/babylon-previous rollback";

/// The command that takes Babylon's hooks out when there is no previous
/// release to go back to.
const RECOVER_BY_UNINSTALL: &str = "~/.local/bin/babylon uninstall";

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

    /// Removes every release that no stable symlink names: with one install
    /// after another, everything older than the current and the previous
    /// release. Returns a warning for each thing that went wrong; none of
    /// them undoes the install. The caller holds Babylon's lock, so no
    /// symlink moves meanwhile.
    fn prune(&self) -> Vec<String> {
        let mut kept = Vec::new();
        for name in STABLE_SYMLINKS {
            match self.leads_to(name) {
                // Whatever the symlink names below a release's folder, that
                // folder stays.
                Ok(Some(below)) => kept.extend(below.iter().next().map(|part| part.to_os_string())),
                Ok(None) => {}
                // What it names cannot be told, so no release is safe to
                // remove.
                Err(problem) => return vec![format!("no older release was removed: {problem}")],
            }
        }
        let entries = match fs::read_dir(&self.releases) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => {
                return vec![format!(
                    "no older release was removed: cannot read {}: {error}",
                    self.releases.display()
                )];
            }
        };
        let mut warnings = Vec::new();
        for entry in entries.flatten() {
            // `file_type` describes a symlink itself, so one is never
            // followed out of the releases folder.
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if is_folder
                && !kept.contains(&entry.file_name())
                && let Err(error) = fs::remove_dir_all(entry.path())
            {
                warnings.push(format!(
                    "cannot remove the older release {}: {error}",
                    entry.path().display()
                ));
            }
        }
        warnings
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
                 agent's tools, remove Babylon's hooks with:\n  {RECOVER_BY_UNINSTALL}\nthat \
                 works only while ~/.local/bin/babylon can start; if it cannot, see \"Recovering \
                 from a broken Babylon\" in the README\n"
            ),
        }
    }
}

/// Writes down which release is active. Install and rollback both call
/// this, and nothing else does, right after the stable symlinks have moved.
///
/// This is the one place where state that may not fit the newly active
/// binary is invalidated. State kept between runs is tagged with the
/// installation identity (ADR 0009), which is the `installation_id` in the
/// install record: the name of the active release. Rewriting the record
/// with the new release's name therefore makes everything written under
/// another release incompatible in one step. State that must be dropped
/// outright, and not only left unreadable, is dropped here as well.
fn record_activation(home: &Path, record: &str) -> Result<bool, String> {
    files::put(&checkout::record_path(home), record.as_bytes(), 0o644)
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
        Ok(Build { binaries, checkout })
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
        format!("{}-{hash:016x}", env!("CARGO_PKG_VERSION"))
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
fn install_build(home: &Path, build: &Build) -> Result<String, String> {
    let layout = Layout::new(home);
    let version = env!("CARGO_PKG_VERSION");

    // More that can refuse with nothing changed yet.
    let release = build.release();
    // The hooks read the registry from this checkout. If it cannot be read
    // now, enforcement hooks could fail closed the moment they are
    // registered: a snapshot belongs to the release that wrote it, so after
    // an upgrade or a rollback the one in place cannot stand in (ADR 0009).
    // Only a re-install of the same release could fall back on it, and
    // install refuses an unusable registry either way. The registry is read
    // again once the lock is held, and what is live then becomes the
    // release's first snapshot (`FirstSnapshot::write`).
    let snapshot = FirstSnapshot::prepare(&build.checkout, home, &release).map_err(|problem| {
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
    let record = checkout::record_text(&build.checkout, &release, version)?;

    // Then the changes, one Babylon command at a time.
    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // An install killed during its self-test left the scratch folder.
    self_test::clear(&layout.self_test)?;
    let folder = layout.releases.join(&release);
    files::create_folder(&folder, 0o755)?;
    files::create_folder(&layout.bin, 0o755)?;
    let mut candidate_written = false;
    for (name, bytes) in &build.binaries {
        candidate_written |= files::put(&folder.join(name), bytes, 0o755)?;
    }
    let mut changed = candidate_written;
    changed |= files::put(&folder.join(RELEASE_RECORD), record.as_bytes(), 0o644)?;

    // The self-test: the candidate must answer as a hook should before
    // anything runs it. Only a release that is already active, with not one
    // byte of it written by this run, is taken as tested.
    let already_active = BINARIES.iter().all(|name| {
        fs::read_link(layout.bin.join(name)).is_ok_and(|target| target == folder.join(name))
    });
    if (candidate_written || !already_active)
        && let Err(problem) = self_test::run(&folder.join(BINARIES[0]), &layout.self_test, &release)
    {
        // The candidate's folder goes, unless a stable symlink names it.
        for warning in layout.prune() {
            eprintln!("babylon: warning: {warning}");
        }
        return Err(format!(
            "{problem}; it was not activated, and the release that was active before, if any, \
             still is"
        ));
    }

    for name in STABLE_SYMLINKS {
        layout.check_not_foreign(name, "it was not replaced and nothing was activated")?;
    }
    // The way back first: `babylon-previous` names the release that is
    // active now, so the recovery command works from the first instant the
    // candidate is active. A current release that is damaged is not worth
    // going back to; `babylon-previous` then stays where it was.
    if let Some(current) = layout.release_at(BINARIES[0])?
        && current != release
        && layout.missing_from(&current).is_none()
    {
        let previous = layout.releases.join(&current).join(BINARIES[0]);
        changed |= files::point_symlink(&layout.bin.join(PREVIOUS), &previous)?;
    }
    // Activation: each stable symlink moves to the new release in one
    // atomic step, so it always names a complete binary.
    for name in BINARIES {
        changed |= files::point_symlink(&layout.bin.join(name), &folder.join(name))?;
    }
    changed |= snapshot.write()?;
    changed |= record_activation(home, &record)?;
    // The hook entries: what they run is now in place.
    let registered = settings::register(home, &layout.settings_backup)?;
    changed |= registered.rewritten;
    // Last, the releases nothing names any more. An install that changed
    // nothing removes nothing either.
    if changed {
        for warning in layout.prune() {
            eprintln!("babylon: warning: {warning}");
        }
    }

    let user = settings::user_settings(home);
    if registered.duplicates > 0 {
        eprintln!(
            "babylon: warning: {} registered Babylon's hook more than once; \
             {} surplus registration(s) removed",
            user.display(),
            registered.duplicates
        );
    }
    for elsewhere in settings::registered_elsewhere(home, &project_folders(&build.checkout, home)) {
        eprintln!(
            "babylon: warning: duplicate registration: {} also registers Babylon's hook \
             ({}), which {} already does; remove it from {}",
            elsewhere.path.display(),
            elsewhere.events.join(", "),
            user.display(),
            elsewhere.path.display()
        );
    }
    let result = if changed {
        format!("installed babylon {version} as release {release}\n")
    } else {
        format!("babylon {version} is already installed as release {release}: nothing changed\n")
    };
    Ok(result + &layout.recovery(&release))
}

/// Runs `babylon rollback` and returns what to print.
///
/// This is the command the owner runs from a terminal when the current
/// binary is broken, through the previous release's own symlink
/// (`~/.local/bin/babylon-previous rollback`), so it is kept small: it
/// moves the stable symlinks back and rewrites the install record. It does
/// not touch Claude's settings, whose hook entries name the stable symlink
/// and so follow it.
pub fn rollback(home: &Path) -> Result<String, String> {
    let layout = Layout::new(home);
    // Everything that can refuse comes first, before even the state folder
    // is created.
    previous_release(&layout)?;
    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // Read again under the lock: an install that finished in the meantime
    // may have moved `babylon-previous`.
    let (release, version) = previous_release(&layout)?;
    for name in BINARIES {
        layout.check_not_foreign(name, "it was not replaced and nothing was rolled back")?;
    }
    let folder = layout.releases.join(&release);
    let mut changed = false;
    for name in BINARIES {
        changed |= files::point_symlink(&layout.bin.join(name), &folder.join(name))?;
    }
    // The install record names the release that is active and the checkout
    // that holds the registry. The checkout is the one recorded now, or,
    // when the record is missing or damaged, the one this release was
    // installed with.
    let checkout = checkout::recorded_in(&checkout::record_path(home))
        .or_else(|| checkout::recorded_in(&folder.join(RELEASE_RECORD)));
    let record = checkout
        .ok_or_else(|| "it does not say where Babylon's checkout is".to_string())
        .and_then(|checkout| checkout::record_text(&checkout, &release, &version))
        .and_then(|record| record_activation(home, &record));
    match record {
        Ok(rewritten) => changed |= rewritten,
        Err(problem) => {
            return Err(format!(
                "release {release} is active again, but the install record {} could not be \
                 repaired ({problem}), so Babylon's hooks will block until Babylon is installed \
                 again from its checkout; to remove the hooks instead, run \
                 `{RECOVER_BY_UNINSTALL}`",
                checkout::record_path(home).display()
            ));
        }
    }
    let result = if changed {
        format!("rolled back to babylon {version}, release {release}\n")
    } else {
        format!("babylon {version}, release {release}, is already active: nothing changed\n")
    };
    Ok(format!(
        "{result}if Babylon still blocks your agent's tools, remove its hooks with:\n  \
         {RECOVER_BY_UNINSTALL}\n"
    ))
}

/// The release `babylon-previous` names and its version, or why there is
/// nothing to roll back to. Nothing is changed.
fn previous_release(layout: &Layout) -> Result<(String, String), String> {
    let link = layout.bin.join(PREVIOUS);
    let instead = format!(
        "so nothing was changed; to remove Babylon's hooks instead, run `{RECOVER_BY_UNINSTALL}`"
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
    Ok((release, version))
}

/// Runs `babylon uninstall` and returns the line to print.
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
    // Another settings file that registers the hook would be left naming a
    // program that is gone, and Claude Code blocks a tool call when an
    // enforcement hook's program is missing (ADR 0005). Babylon edits only
    // the user-level file, so it stops here, before anything is changed.
    // The install record names the checkout that says where the projects
    // are; when it is unreadable there is nowhere to look.
    let folders = checkout::locate_installed(home)
        .map(|checkout| project_folders(&checkout, home))
        .unwrap_or_default();
    let elsewhere = settings::registered_elsewhere(home, &folders);
    if !elsewhere.is_empty() {
        let mut problem = "nothing was uninstalled, because these settings files still register \
                           Babylon's hook, and Claude Code blocks tool calls on a hook entry \
                           whose program is gone:\n"
            .to_string();
        for file in &elsewhere {
            problem.push_str(&format!(
                "  {} ({})\n",
                file.path.display(),
                file.events.join(", ")
            ));
        }
        problem.push_str("remove the entry from each, then run `babylon uninstall` again");
        return Err(problem);
    }

    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // The hook entries go first. If they cannot be removed, the binaries
    // they run stay.
    settings::unregister(home, &layout.settings_backup)?;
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
    Ok("uninstalled babylon\n".to_string())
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

/// The folders whose own Claude settings could register Babylon's hook a
/// second time: the checkout and every project. Best effort: with an
/// unreadable registry only the checkout is looked at.
fn project_folders(checkout: &Path, home: &Path) -> Vec<PathBuf> {
    let mut folders = vec![checkout.to_path_buf()];
    if let Ok(projects) = Projects::load(checkout, home, SnapshotUse::LiveOnly) {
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

//! `babylon install` itself: locating the running build, writing and
//! self-testing the candidate release, activating it, and writing the
//! activation down for install and rollback alike.

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::layout::Layout;
use super::status::project_folders;
use super::upkeep_job;
use super::{
    BABYLON, BINARIES, Options, PREVIOUS, RELEASE_RECORD, STABLE_SYMLINKS, STATUSLINE, VERSION,
    check_settings_location,
};
use crate::checkout::{self, InstallationId};
use crate::files::{self, Lock};
use crate::projects::{self, FirstSnapshot, Roots};
use crate::provider::{Provider, Registered};
use crate::self_test;
use crate::statusline_slot;

/// One activation: a release that the stable symlinks now lead to.
pub(super) struct Activation<'a> {
    /// The canonical checkout, which holds the registry.
    pub(super) checkout: &'a Path,
    pub(super) release: &'a str,
    pub(super) version: &'a str,
    /// Whether this run changed what the stable symlinks run: it moved
    /// one, or wrote a byte of the release they lead to.
    pub(super) moved: bool,
    /// The checkout's registry, validated, to keep as the activation's
    /// first snapshot. `None` when it could not be validated.
    pub(super) snapshot: Option<&'a FirstSnapshot>,
    /// The commit the release was built from, and for a rollback the
    /// release it moved away from.
    pub(super) provenance: &'a checkout::Provenance,
}

/// What [`record_activation`] did.
pub(super) struct Recorded {
    /// Whether the snapshot or the install record was written.
    pub(super) changed: bool,
    /// Why the first snapshot could not be written, if it could not. The
    /// install record was written all the same.
    pub(super) snapshot_problem: Option<String>,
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
pub(super) fn record_activation(home: &Path, activation: &Activation) -> Result<Recorded, String> {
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
        if program.file_name().is_none_or(|name| name != BABYLON) {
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

/// Runs `babylon install` and returns what to print. `options` are the
/// flags it was given.
pub fn install(home: &Path, options: Options) -> Result<String, String> {
    // First, everything that can refuse, with nothing changed yet.
    check_settings_location(home)?;
    install_build(home, &Build::locate()?, options)
}

/// Installs `build`. Apart from [`install`], only tests call this, to
/// install a build whose `babylon` misbehaves: `babylon install` itself can
/// only ever install the program that is running.
///
/// The steps run in this order, and a kill at any moment between them
/// leaves an installation that works or the way back to one: the checks
/// that change nothing, the candidate written into its release folder, its
/// self-test, the way back, the activation, the upkeep job file, the
/// pruning and the warnings. Last, with the lock released and only when
/// `options.launchd` says so, launchd is told about the job.
fn install_build(home: &Path, build: &Build, options: Options) -> Result<String, String> {
    let layout = Layout::new(home);
    let checked = check_install(home, &layout, build, options)?;
    let release = &checked.release;

    // Then the changes, one Babylon command at a time.
    files::create_folder(&layout.state, 0o700)?;
    let lock = Lock::take(&layout.state)?;
    // Read before any stable symlink moves: the releases a program may be
    // on its way to, which this run must not remove ([`Layout::prune`]).
    let named_before = layout.named_releases()?;
    let candidate = write_candidate(&layout, build, &checked)?;
    self_test_candidate(&layout, &checked, candidate.written, &named_before)?;
    for name in STABLE_SYMLINKS {
        layout.check_not_foreign(name, "it was not replaced and nothing was activated")?;
    }
    let kept_previous = keep_way_back(&layout, release)?;
    let activated = activate_candidate(home, &layout, build, &checked, candidate.written, options)?;
    // The hooks are registered and what they run is in place: from here on
    // nothing fails the install. A job file that cannot be written is a
    // warning.
    let job = upkeep_job::write(home, &build.checkout);
    // Last, the releases nothing names and nothing named when this run
    // began: older ones, and whatever an install killed part-way left.
    // Every install that succeeds does this, also one that found nothing
    // else to change.
    let pruned = layout.prune_and_warn(&named_before);

    warn_about_registrations(home, &build.checkout, &activated.providers);
    let changed = candidate.changed || kept_previous || activated.changed || pruned || job.changed;
    let result = if changed {
        format!("installed babylon {VERSION} as release {release}\n")
    } else {
        format!("babylon {VERSION} is already installed as release {release}: nothing changed\n")
    };
    // `drop` ends the lock's life here, which releases it. `launchctl` can
    // take many seconds, and other Babylon commands must not wait on it.
    drop(lock);
    let loaded = if options.launchd {
        job.load(home)
    } else {
        String::new()
    };
    // A line for each provider: what was done about its statusline, or
    // that it is not installed. The first provider's comes before the
    // upkeep job's lines and the others' after them.
    let mut statuslines =
        activated
            .providers
            .iter()
            .map(|(provider, registered)| match registered {
                Some(registered) => statusline_slot::install_report(
                    &registered.statusline,
                    &provider.configuration_file(home),
                    &layout.saved_statusline(*provider),
                ),
                None => provider
                    .not_installed_line()
                    .unwrap_or_default()
                    .to_string(),
            });
    let first = statuslines.next().unwrap_or_default();
    let others: String = statuslines.collect();
    // What a provider says is owed before it runs the entries just
    // written: the provider's own words, so no provider is named here.
    let approvals: String = activated
        .providers
        .iter()
        .filter_map(|(_, registered)| registered.as_ref()?.approval.as_deref())
        .collect();
    Ok(
        result
            + &first
            + &job.report()
            + &loaded
            + &others
            + &approvals
            + &layout.recovery(release),
    )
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
fn check_install(
    home: &Path,
    layout: &Layout,
    build: &Build,
    options: Options,
) -> Result<CheckedInstall, String> {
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
    for provider in Provider::ALL {
        if provider.is_installed(home) {
            let saved = layout.saved_statusline(provider);
            provider.check_registrable(home, &options.slot(&saved))?;
        }
    }
    check_recordable(home, layout, &release)?;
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

/// Checks, without changing anything, that [`record_activation`] will be
/// able to write the registry snapshot and the install record. It runs
/// right after the stable symlinks have moved, so a failure there leaves
/// a release active that nothing recorded.
///
/// Both files are in Babylon's state folder and are replaced by a new
/// file renamed into place, so the folder must take a new file and each
/// file that is there must be replaceable. Trying is the only way to
/// know ([`files::check_folder_writable`]). A state folder that is not
/// there yet is made before anything else, and that fails with nothing
/// changed.
///
/// Nothing is tried when `release` is the active one already: no stable
/// symlink moves then, and an install that finds nothing to do must
/// leave the folder untouched.
///
/// This runs before Babylon's lock is taken, as every check that can
/// refuse with nothing changed does: the lock is a change itself, and
/// its folder may not exist yet. So a `babylon uninstall` that holds the
/// lock may remove either file at any moment, also between the look at
/// it here and the try. A file that is gone passes
/// ([`files::check_writable`]): it is written as a new file, which the
/// folder's check covers.
fn check_recordable(home: &Path, layout: &Layout, release: &str) -> Result<(), String> {
    if already_active(layout, release) || !layout.state.is_dir() {
        return Ok(());
    }
    let record = checkout::record_path(home);
    let checked = [&record, &projects::snapshot_path(home)]
        .into_iter()
        .filter(|file| file.is_file())
        .try_for_each(|file| files::check_writable(file).map(drop))
        .and_then(|()| files::check_folder_writable(&record));
    checked.map_err(|problem| {
        format!("cannot record which release is active: {problem}; nothing was installed")
    })
}

/// Whether the stable symlink of every binary names `release` already.
fn already_active(layout: &Layout, release: &str) -> bool {
    let folder = layout.releases.join(release);
    BINARIES.iter().all(|name| {
        fs::read_link(layout.bin.join(name)).is_ok_and(|target| target == folder.join(name))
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

/// The self-test: the candidate must answer as a hook should, and its
/// statusline render for each provider, before anything runs it. Only a release that is already active, with not one
/// byte of it written by this run (`candidate_written`), is taken as
/// tested. A candidate that fails has its folder pruned.
fn self_test_candidate(
    layout: &Layout,
    checked: &CheckedInstall,
    candidate_written: bool,
    named_before: &[OsString],
) -> Result<(), String> {
    let folder = layout.releases.join(&checked.release);
    if (candidate_written || !already_active(layout, &checked.release))
        && let Err(problem) = self_test::run(
            &folder.join(BABYLON),
            &layout.self_test,
            &checked.release,
            checked.snapshot.registry_text(),
        )
        .and_then(|()| self_test::run_statusline(&folder.join(STATUSLINE), &layout.self_test))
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
    let Some(current) = layout.release_at(BABYLON)? else {
        return Ok(false);
    };
    if current == release {
        return Ok(false);
    }
    let previous = layout.releases.join(&current).join(BABYLON);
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
    /// Every provider, in the order of [`Provider::ALL`], with what
    /// registering the hook entries and the statusline with it did. `None`
    /// for a provider that is not installed.
    providers: Vec<(Provider, Option<Registered>)>,
}

/// Makes the candidate the active release: the stable symlinks move to it,
/// the activation is written down, then the hook entries and the statusline
/// are registered, as what they run is now in place.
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
    options: Options,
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
        let mut providers = Vec::new();
        let mut rewritten = false;
        for provider in Provider::ALL {
            // Only where the provider is installed: nothing is created
            // for one that is not.
            let registered = if provider.is_installed(home) {
                let saved = layout.saved_statusline(provider);
                let registered = provider.register(
                    home,
                    &layout.configuration_backup(provider),
                    &options.slot(&saved),
                )?;
                rewritten |= registered.rewritten;
                Some(registered)
            } else {
                None
            };
            providers.push((provider, registered));
        }
        Ok(Activated {
            changed: moved || recorded.changed || rewritten,
            providers,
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

/// Warns about managed hook entries an install found more than once, for
/// each provider it registered with: the surplus copies it took out of the
/// user-level file, and entries a project's own file also holds, which it
/// leaves for the owner to remove.
fn warn_about_registrations(
    home: &Path,
    checkout: &Path,
    providers: &[(Provider, Option<Registered>)],
) {
    let folders = project_folders(Roots { checkout, home });
    for (provider, registered) in providers {
        let Some(registered) = registered else {
            continue;
        };
        warn_about_duplicates(*provider, home, registered);
        let user = provider.hook_entries_file(home);
        for elsewhere in provider.registered_elsewhere(home, &folders) {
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
}

/// Warns about the surplus copies of a managed hook entry that registering
/// with `provider` took out of its user-level file.
fn warn_about_duplicates(provider: Provider, home: &Path, registered: &Registered) {
    if registered.duplicates > 0 {
        eprintln!(
            "babylon: warning: {} held a managed hook entry more than once; {}",
            provider.hook_entries_file(home).display(),
            match registered.duplicates {
                1 => "1 surplus entry was removed".to_string(),
                count => format!("{count} surplus entries were removed"),
            }
        );
    }
}

#[cfg(test)]
mod tests {
    //! What install does with a candidate that misbehaves. `babylon install`
    //! only ever installs the program that is running, so a bad candidate
    //! cannot be handed to it from outside. These tests call the body of
    //! install with a build whose `babylon` is a shell script, in a real
    //! temporary home, and the real self-test runs it.

    use super::*;
    use crate::testing::{ANSWERS_AS_A_HOOK_SHOULD, ANSWERS_AS_A_STATUSLINE_SHOULD, Temp, script};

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

    /// A build whose `babylon` is a shell script running `body`, with a
    /// statusline that answers as it should.
    fn build(checkout: &Path, body: &str) -> Build {
        with_statusline(checkout, body, ANSWERS_AS_A_STATUSLINE_SHOULD)
    }

    /// A build whose `babylon` runs `body` and whose `statusline` runs
    /// `statusline`.
    fn with_statusline(checkout: &Path, body: &str, statusline: &str) -> Build {
        Build {
            binaries: vec![
                ("babylon", script(body)),
                ("statusline", script(statusline)),
            ],
            checkout: checkout.to_path_buf(),
            commit: None,
        }
    }

    #[test]
    fn a_first_install_whose_candidate_fails_its_self_test_installs_nothing() {
        let (home, checkout) = home();
        let candidate = build(&checkout, "echo 'no registry' >&2; exit 2");

        let result = install_build(home.path(), &candidate, Options::default());

        let file = home.join(&format!("{RELEASES}/{}/babylon", candidate.release()));
        assert_eq!(
            result,
            Err(format!(
                "the candidate {} failed its self-test as Claude Code's hook, on the recorded \
                 payload `pre-tool-use-bash`: it exited with status 2, where a hook with no \
                 objection exits with status 0; it wrote `no registry` to standard error; it was \
                 not activated, and the release that was active before, if any, still is",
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
            (
                "blocks what it should allow",
                "echo no >&2; exit 2".to_string(),
            ),
            ("fails", "exit 1".to_string()),
            (
                "answers on standard output",
                "echo '{}'; exit 0".to_string(),
            ),
            ("crashes", "kill -SEGV $$".to_string()),
            ("lets a malformed payload through", "exit 0".to_string()),
            (
                "fails only as Codex's hook",
                format!("[ \"$2\" = codex ] && exit 1\n{ANSWERS_AS_A_HOOK_SHOULD}"),
            ),
        ];
        for (case, body) in bad {
            let (home, checkout) = home();
            let good = build(&checkout, ANSWERS_AS_A_HOOK_SHOULD);
            let installed = install_build(home.path(), &good, Options::default())
                .expect("the good build installs");
            assert!(installed.starts_with("installed babylon "), "{installed}");
            let files = [".local/state/babylon/install.toml", ".claude/settings.json"];
            let before = files.map(|file| fs::read(home.join(file)).expect("read"));
            let candidate = build(&checkout, &body);

            let result = install_build(home.path(), &candidate, Options::default());

            let problem = result.expect_err(case);
            assert!(
                problem.contains(" failed its self-test as "),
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
            install_build(home.path(), &fixed, Options::default())
                .expect("the fixed build installs");
            assert_eq!(
                fs::read_link(home.join(".local/bin/babylon-previous")).expect("a symlink"),
                active.join("babylon"),
                "{case}"
            );
        }
    }

    /// A candidate whose `babylon` answers as a hook should but whose
    /// `statusline` fails for one provider is not activated either, on a
    /// first install or over a release that works.
    #[test]
    fn a_candidate_whose_statusline_fails_its_self_test_is_not_activated() {
        let bad = [
            (
                "Claude Code",
                format!("[ \"$1\" = claude ] && exit 1\n{ANSWERS_AS_A_STATUSLINE_SHOULD}"),
            ),
            (
                "Codex",
                format!("[ \"$1\" = codex ] && exit 1\n{ANSWERS_AS_A_STATUSLINE_SHOULD}"),
            ),
        ];
        for (provider, statusline) in bad {
            // A first install.
            let (home, checkout) = home();
            let candidate = with_statusline(&checkout, ANSWERS_AS_A_HOOK_SHOULD, &statusline);

            let result = install_build(home.path(), &candidate, Options::default());

            let file = home.join(&format!("{RELEASES}/{}/statusline", candidate.release()));
            let problem = result.expect_err(provider);
            assert!(
                problem.starts_with(&format!(
                    "the candidate {} failed its self-test as {provider}'s statusline",
                    file.display()
                )) && problem.ends_with(
                    "; it was not activated, and the release that was active before, if \
                     any, still is"
                ),
                "{provider}: {problem}"
            );
            assert_eq!(home.names(RELEASES), Vec::<String>::new(), "{provider}");
            assert_eq!(home.names(".local/bin"), Vec::<String>::new(), "{provider}");
            assert!(!home.join(".claude").exists(), "{provider}");

            // An upgrade over a release that works.
            let good = build(&checkout, ANSWERS_AS_A_HOOK_SHOULD);
            install_build(home.path(), &good, Options::default()).expect("the good build installs");
            let settings = fs::read(home.join(".claude/settings.json")).expect("read");

            let result = install_build(home.path(), &candidate, Options::default());

            assert!(result.is_err(), "{provider}");
            let active = home.join(&format!("{RELEASES}/{}", good.release()));
            for name in BINARIES {
                assert_eq!(
                    fs::read_link(home.join(".local/bin").join(name)).expect("a symlink"),
                    active.join(name),
                    "{provider}"
                );
            }
            assert_eq!(home.names(RELEASES), [good.release()], "{provider}");
            assert_eq!(
                fs::read(home.join(".claude/settings.json")).expect("read"),
                settings,
                "{provider}"
            );
        }
    }
}

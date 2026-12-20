//! `babylon rollback`: moving the stable symlinks back to the release
//! `babylon-previous` names.

use std::path::{Path, PathBuf};

use super::layout::{Layout, Standing};
use super::{BABYLON, BINARIES, PREVIOUS, RECOVER_BY_UNINSTALL, RELEASE_RECORD};
use crate::checkout::{self, InstallationId};
use crate::files::{self, Lock};
use crate::projects::{self, FirstSnapshot, Roots};

use super::activation::{Activation, Recorded, record_activation};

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
    let active = layout.release_at(BABYLON).ok().flatten();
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

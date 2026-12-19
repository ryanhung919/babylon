//! What other commands ask of an installation: the active release, the
//! recovery command, problems at the stable symlinks, and the folders whose
//! own settings could hold a managed hook entry.

use std::path::{Path, PathBuf};

use super::layout::{Layout, Standing};
use super::{BINARIES, PREVIOUS, RECOVER_BY_ROLLBACK, RECOVER_BY_UNINSTALL};
use crate::projects::{Projects, Roots, SnapshotUse};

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

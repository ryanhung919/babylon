//! The step that runs the stack's official initializer.
//!
//! An initializer that is stopped part-way leaves some of its files, and
//! most refuse a folder that holds a manifest. So it runs in a scratch
//! folder, from which its files are moved into the project, the manifest
//! last: a manifest in the project says that all of them are there.
//!
//! They are staged from the scratch folder too. No other step knows which
//! files they are, and one the machine ignores would not be committed. The
//! overlay step gives the project its files in the same way.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::Project;
use super::pipeline::{Step, run};
use super::repository::git;

/// What a profile says about its stack's initializer.
pub struct Initializer {
    /// What it does, as a dry run prints it: one line.
    pub line: &'static str,
    /// The manifest it writes at the top of the project.
    pub manifest: &'static str,
    /// The command, which is run in an empty folder.
    pub command: fn(&Project) -> Result<Command, String>,
}

pub const STEP: Step = Step {
    name: "initializer",
    line: |project| project.profile.initializer().line.to_string(),
    done: |project| {
        let manifest = project.profile.initializer().manifest;
        Ok(project.folder.join(manifest).is_file())
    },
    act: |project| {
        let initializer = project.profile.initializer();
        let scratch = new_scratch(project)?;
        run((initializer.command)(project)?.current_dir(&scratch))?;
        // Without the machine's ignore file, but with the initializer's own
        // `.gitignore`.
        let add = ["-c", "core.excludesFile=/dev/null", "add"];
        give(project, &add, initializer.manifest)?;
        Ok(())
    },
};

/// The scratch folder, empty.
pub fn new_scratch(project: &Project) -> Result<PathBuf, String> {
    let scratch = scratch(project);
    clear_scratch(project)?;
    fs::create_dir(&scratch)
        .map_err(|error| format!("cannot create {}: {error}", scratch.display()))?;
    Ok(scratch)
}

/// Gives the project what the scratch folder holds: stages all of it with
/// the git command `add`, and only then moves it, the entry named `last`
/// after all others. So a file of a stopped run that is in the project is
/// staged. What else the owner has staged is kept.
pub fn give(project: &Project, add: &[&str], last: &str) -> Result<(), String> {
    let scratch = scratch(project);
    run(git(project)
        .current_dir(&scratch)
        .env("GIT_WORK_TREE", &scratch)
        .args(add)
        .args(["--ignore-removal", "."]))?;
    move_files(&scratch, &project.folder, last)?;
    clear_scratch(project)
}

/// The scratch folder, inside `.git`, so that git never sees it and a move
/// is a rename.
fn scratch(project: &Project) -> PathBuf {
    project.folder.join(".git/babylon-init")
}

/// Removes the scratch folder with everything in it, if it is there.
pub fn clear_scratch(project: &Project) -> Result<(), String> {
    let scratch = scratch(project);
    match fs::remove_dir_all(&scratch) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {error}", scratch.display()))
        }
        _ => Ok(()),
    }
}

/// Moves what `from` holds into the folder `to`, the entry named `last`
/// after all others. A folder that is in both is merged, and any other
/// entry that `to` already has is kept.
fn move_files(from: &Path, to: &Path, last: &str) -> Result<(), String> {
    let mut names = fs::read_dir(from)
        .and_then(|entries| {
            entries
                .map(|entry| Ok(entry?.file_name()))
                .collect::<io::Result<Vec<_>>>()
        })
        .map_err(|error| format!("cannot read {}: {error}", from.display()))?;
    names.sort_by_key(|name| name == OsStr::new(last));
    for name in names {
        let (source, target) = (from.join(&name), to.join(&name));
        // Of the entry itself: a symlink is kept, wherever it leads.
        match fs::symlink_metadata(&target) {
            Ok(there) if there.is_dir() && source.is_dir() => move_files(&source, &target, last)?,
            Ok(_) => {}
            Err(_) => fs::rename(&source, &target).map_err(|error| {
                format!(
                    "cannot move {} to {}: {error}",
                    source.display(),
                    target.display()
                )
            })?,
        }
    }
    Ok(())
}

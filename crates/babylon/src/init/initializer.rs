//! The step that runs the stack's official initializer.
//!
//! An initializer that is stopped part-way leaves some of its files, and
//! most refuse a folder that holds a manifest. So it runs in a scratch
//! folder, from which its files are moved into the project, the manifest
//! last: a manifest in the project says that all of them are there.
//!
//! They are staged from the scratch folder too. No other step knows which
//! files they are, and one the machine ignores would not be committed.
//!
//! A file the owner has is kept in place of the initializer's. Only
//! `.gitignore` gains the lines it lacks, before anything is staged.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::process::Command;

use super::pipeline::{Step, run};
use super::repository::git;
use super::{Project, overlay};

/// What a profile says about its stack's initializer.
pub struct Initializer {
    /// What it does, as a dry run prints it: one line.
    pub line: &'static str,
    /// The manifest it writes at the top of the project.
    pub manifest: &'static str,
    /// The commands, run one after the other in a folder that starts empty.
    pub commands: fn(&Project) -> Result<Vec<Command>, String>,
}

pub const STEP: Step = Step {
    name: "initializer",
    line: |project| project.initializer().line.to_string(),
    done: |project| {
        let manifest = project.initializer().manifest;
        Ok(project.folder.join(manifest).is_file())
    },
    act: |project| {
        let initializer = project.initializer();
        // Inside `.git`, so that git never sees it and a move is a rename.
        let scratch = project.folder.join(".git/babylon-init");
        clear(&scratch)?;
        fs::create_dir(&scratch)
            .map_err(|error| format!("cannot create {}: {error}", scratch.display()))?;
        for mut command in (initializer.commands)(project)? {
            run(command.current_dir(&scratch))?;
        }
        overlay::add_ignored(project, &scratch)?;
        // Without the machine's ignore file, but with the initializer's own
        // `.gitignore`. What the owner has staged is kept.
        run(git(project)
            .current_dir(&scratch)
            .env("GIT_WORK_TREE", &scratch)
            .args(["-c", "core.excludesFile=/dev/null"])
            .args(["add", "--ignore-removal", "."]))?;
        move_files(&scratch, &project.folder, initializer.manifest)?;
        clear(&scratch)?;
        Ok(())
    },
};

/// Removes `folder` with everything in it, if it is there.
fn clear(folder: &Path) -> Result<(), String> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {error}", folder.display()))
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

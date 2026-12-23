//! The step that runs the stack's official initializer.
//!
//! An initializer that is stopped part-way leaves some of its files, and
//! most refuse a folder that holds a manifest. So it runs in a scratch
//! folder, from which its files are moved into the project, the manifest
//! last: a manifest in the project says that all of them are there.
//!
//! No other step knows which files they are, and the commit takes in no
//! ignored file. So each file that was moved is staged, and only such a one:
//! at a path where the owner has something, that stays in place and is the
//! owner's alone. Only `.gitignore` gains the lines it lacks, before
//! anything is staged. The files are listed beside the scratch folder first,
//! for the run after one that is stopped on the way ([`LEFTOVERS`]). The
//! overlay step gives the project its files in the same way.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::pipeline::{Step, read, run};
use super::repository::{git, own};
use super::{Project, gitignore};
use crate::files;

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
        let scratch = new_scratch(project)?;
        for mut command in (initializer.commands)(project)? {
            run(command.current_dir(&scratch))?;
        }
        let made = made(project, &scratch)?;
        gitignore::add_ignored(project, &scratch)?;
        give(project, &made, initializer.manifest)?;
        Ok(())
    },
};

/// Takes up what a stopped run left half given: stages the files it had
/// moved, and forgets the others, which their step makes again. A file the
/// owner has put at the path of one of those since is not the run's.
pub const LEFTOVERS: Step = Step {
    name: "leftovers",
    line: |_| "stage what a stopped run had moved into it, and remove the rest".to_string(),
    done: |project| Ok(!scratch(project).exists() && !given(project).exists()),
    act: |project| Ok(settle(project)?),
};

/// The files the initializer made in `scratch`, without those that its own
/// `.gitignore` lists. No other ignore file counts, and neither does what is
/// staged already: git is given an index that is not there.
fn made(project: &Project, scratch: &Path) -> Result<Vec<String>, String> {
    let listed = read(
        git(project)
            .current_dir(scratch)
            .env("GIT_WORK_TREE", scratch)
            .env("GIT_INDEX_FILE", own(project, "no-index"))
            .args(["ls-files", "--others", "-z"])
            .arg("--exclude-per-directory=.gitignore"),
        "",
    )?;
    Ok(paths(&listed))
}

/// The paths in `list`, each of which ends in a NUL.
fn paths(list: &str) -> Vec<String> {
    let paths = list.split('\0').filter(|path| !path.is_empty());
    paths.map(str::to_string).collect()
}

/// The scratch folder, empty.
pub fn new_scratch(project: &Project) -> Result<PathBuf, String> {
    let scratch = scratch(project);
    clear_scratch(project)?;
    fs::create_dir(&scratch)
        .map_err(|error| format!("cannot create {}: {error}", scratch.display()))?;
    Ok(scratch)
}

/// Gives the project what the scratch folder holds, the entry named `last`
/// after all others, and stages those of its `files` that were moved.
pub fn give(project: &Project, files: &[String], last: &str) -> Result<(), String> {
    let list: String = files.iter().map(|file| format!("{file}\0")).collect();
    files::put(&given(project), list.as_bytes(), 0o644)?;
    move_files(&scratch(project), &project.folder, last)?;
    settle(project)
}

/// Stages the files listed as given that have left the scratch folder, also
/// where an ignore file lists them, and removes the list and the folder, in
/// that order: without the folder every file would seem to have been moved.
fn settle(project: &Project) -> Result<(), String> {
    let (scratch, given) = (scratch(project), given(project));
    let list = files::read(&given)?.unwrap_or_default();
    let mut moved = paths(&String::from_utf8_lossy(&list));
    let is_in = |folder: &Path, file: &str| fs::symlink_metadata(folder.join(file)).is_ok();
    moved.retain(|file| !is_in(&scratch, file) && is_in(&project.folder, file));
    if !moved.is_empty() {
        let add = [
            "--literal-pathspecs",
            "add",
            "--force",
            "--pathspec-from-file=-",
        ];
        read(
            git(project).args(add).arg("--pathspec-file-nul"),
            &moved.join("\0"),
        )?;
    }
    remove_if_there(&given)?;
    clear_scratch(project)
}

/// Removes the file `path`, which may be gone already.
pub fn remove_if_there(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(format!("cannot remove {}: {error}", path.display()))
        }
        _ => Ok(()),
    }
}

/// The list of the files being given.
fn given(project: &Project) -> PathBuf {
    own(project, "given")
}

/// The scratch folder, inside `.git`, so that git never sees it and a move
/// is a rename.
fn scratch(project: &Project) -> PathBuf {
    own(project, "init")
}

/// Removes the scratch folder with everything in it, if it is there.
fn clear_scratch(project: &Project) -> Result<(), String> {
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

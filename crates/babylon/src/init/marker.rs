//! The marker of an unfinished run: a file in the project's `.git` folder,
//! where git never sees it, and which goes where the project goes. It is
//! written before the project has a manifest and removed by the last step.
//! A manifest without it is therefore not this command's to finish.
//!
//! It records what the run was asked for, and only that is resumed: another
//! profile would put a second stack in the folder.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use serde::Deserialize;

use super::pipeline::Step;
use super::repository::is_committed;
use super::{Profile, Project, github};
use crate::files::{self, Lock};

/// The marker as written, in TOML. A key it does not know is an error: a
/// later Babylon wrote it, for something this one cannot finish.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Started {
    /// The profile, by [`word`].
    profile: String,
}

/// How the marker spells `profile`: its flag without the dashes.
fn word(profile: Profile) -> &'static str {
    profile.flag().trim_start_matches('-')
}

/// The line of the marker that records `profile`.
fn line(profile: Profile) -> String {
    format!("profile = \"{}\"", word(profile))
}

/// The first step once there is a `.git` folder. A project that was finished
/// without GitHub is marked again for the steps there.
pub const START: Step = Step {
    name: "start",
    line: |_| "mark the project as unfinished, in its .git folder".to_string(),
    done: |project| {
        Ok(is_there(project) || is_committed(project)? && github::needs_no_marker(project)?)
    },
    act: |project| {
        let text = format!(
            "# `babylon init` has not finished this project: run the same command again.\n{}\n",
            line(project.profile)
        );
        files::put(&path(project), text.as_bytes(), 0o644)?;
        Ok(())
    },
};

/// The last step of every run. Nothing may follow it: a run stopped after it
/// is not resumed.
pub const FINISH: Step = Step {
    name: "finish",
    line: |_| "remove that mark".to_string(),
    done: |project| {
        Ok(!is_there(project) && is_committed(project)? && github::needs_no_marker(project)?)
    },
    act: |project| {
        let path = path(project);
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(format!("cannot remove {}: {error}", path.display()).into())
            }
            _ => Ok(()),
        }
    },
};

/// Takes the lock on the project's folder that a run holds to its end, or
/// says that another run has it. It goes with the process that holds it, and
/// a program the run started does not inherit it, so a killed run is resumed
/// whatever it left running.
pub fn lock(project: &Project) -> Result<Lock, String> {
    let folder = &project.folder;
    Lock::try_take(folder)?.ok_or_else(|| {
        format!(
            "another run of init is at work on {}, so this one has changed nothing",
            folder.display()
        )
    })
}

/// Refuses to resume a run that was started for another profile, or for one
/// that cannot be told.
pub fn check(project: &Project) -> Result<(), String> {
    if !is_there(project) {
        return Ok(());
    }
    let path = path(project);
    let text = files::read(&path)?.unwrap_or_default();
    let started = str::from_utf8(&text)
        .ok()
        .and_then(|text| toml::from_str::<Started>(text).ok())
        .and_then(|started| {
            Profile::ALL
                .into_iter()
                .find(|profile| word(*profile) == started.profile)
        });
    match started {
        Some(started) if started == project.profile => Ok(()),
        Some(started) => Err(format!(
            "{} holds an unfinished project that was started with `{started}`, not with \
             `{asked}`, and init puts one stack in a project: run the command with `{started}`",
            project.folder.display(),
            started = started.flag(),
            asked = project.profile.flag(),
        )),
        None => Err(format!(
            "{} was left by an unfinished run, and init cannot tell from it which one: write in \
             it the profile that run was started with, as the line {}, and nothing else",
            path.display(),
            Profile::ALL
                .map(|profile| format!("`{}`", line(profile)))
                .join(" or ")
        )),
    }
}

pub fn is_there(project: &Project) -> bool {
    path(project).is_file()
}

fn path(project: &Project) -> PathBuf {
    project.folder.join(".git/babylon-unfinished")
}

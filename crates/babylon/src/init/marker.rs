//! The marker of an unfinished run: a file in the project's `.git` folder,
//! where git never sees it, and which goes where the project goes. It is
//! written before the project has a manifest and removed by the last step.
//! A manifest without it is therefore not this command's to finish.
//!
//! It records what the run was asked for, and only that is resumed: another
//! profile or framework would put a second stack in the folder.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use serde::Deserialize;

use super::pipeline::Step;
use super::repository::is_committed;
use super::{Framework, Profile, Project, github};
use crate::files::{self, Lock};

/// The marker as written, in TOML. A key it does not know is an error: a
/// later Babylon wrote it, for something this one cannot finish.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Started {
    /// Its flag without the dashes, and so is the framework.
    profile: String,
    framework: Option<String>,
}

/// The line of the marker that records what `flag` asks for, as `key`.
fn line(key: &str, flag: &str) -> String {
    format!("{key} = \"{}\"", flag.trim_start_matches('-'))
}

/// What the marker's `text` records, or `None` where that is no profile, or
/// a framework that does not go with it.
fn started(text: &str) -> Option<(Profile, Option<Framework>)> {
    let started: Started = toml::from_str(text).ok()?;
    let is = |flag: &str, word: &str| flag.trim_start_matches('-') == word;
    let profile = Profile::ALL
        .into_iter()
        .find(|profile| is(profile.flag(), &started.profile))?;
    let Some(word) = started.framework else {
        return Some((profile, None));
    };
    let framework = Framework::ALL
        .into_iter()
        .find(|framework| framework.profile() == profile && is(framework.flag(), &word))?;
    Some((profile, Some(framework)))
}

/// The flags that ask for the two, as typed.
fn flags((profile, framework): (Profile, Option<Framework>)) -> String {
    let framework = framework.map(|framework| format!(" {}", framework.flag()));
    format!("{}{}", profile.flag(), framework.unwrap_or_default())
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
        let framework = project.framework.map(Framework::flag);
        let text = format!(
            "# `babylon init` has not finished this project: run the same command again.\n{}\n{}",
            line("profile", project.profile.flag()),
            framework.map_or_else(String::new, |flag| line("framework", flag) + "\n")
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

/// Refuses to resume a run that was started for another profile or framework,
/// or for one that cannot be told.
pub fn check(project: &Project) -> Result<(), String> {
    if !is_there(project) {
        return Ok(());
    }
    let path = path(project);
    let text = files::read(&path)?.unwrap_or_default();
    let asked = (project.profile, project.framework);
    match str::from_utf8(&text).ok().and_then(started) {
        Some(started) if started == asked => Ok(()),
        Some(started) => Err(format!(
            "{} holds an unfinished project that was started with `{started}`, not with \
             `{asked}`, and init puts one stack in a project: run the command with `{started}`",
            project.folder.display(),
            started = flags(started),
            asked = flags(asked),
        )),
        None => Err(format!(
            "{} was left by an unfinished run, and init cannot tell from it which one: write in \
             it the profile that run was started with, as the line {}, under it the framework, \
             if it was started with one, as the line {}, and nothing else",
            path.display(),
            Profile::ALL
                .map(|profile| format!("`{}`", line("profile", profile.flag())))
                .join(" or "),
            Framework::ALL
                .map(|framework| format!("`{}`", line("framework", framework.flag())))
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

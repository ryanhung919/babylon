//! The marker of an unfinished run: a file in the project's `.git` folder,
//! where git never sees it, and which goes where the project goes. It is
//! written before the project has a manifest and removed by the last step.
//! Without it, a project with a manifest is worked on only where all of its
//! local steps are done and it is not on GitHub yet.
//!
//! It records what the run was asked for, and only that is resumed: another
//! profile or framework would put a second stack in the folder. Once the first
//! commit is made it records that too: from then on the project is the
//! owner's to change, and only what follows the commit is left to a run. A
//! project that the owner has committed before that is not worked on.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use serde::Deserialize;

use super::pipeline::Step;
use super::repository;
use super::{Framework, Profile, Project, finish};
use crate::files::{self, Lock};

/// The marker as written, in TOML. A key it does not know is an error: a
/// later Babylon wrote it, for something this one cannot finish.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Started {
    /// Its flag without the dashes, and so is the framework.
    profile: String,
    framework: Option<String>,
    /// Whether the first commit is made.
    #[serde(default)]
    committed: bool,
}

/// The line of the marker that records what `flag` asks for, as `key`.
fn line(key: &str, flag: &str) -> String {
    format!("{key} = \"{}\"", flag.trim_start_matches('-'))
}

/// What the marker records, where it is one.
fn read(project: &Project) -> Result<Option<Started>, String> {
    let text = files::read(&path(project))?.unwrap_or_default();
    let text = str::from_utf8(&text).ok();
    Ok(text.and_then(|text| toml::from_str(text).ok()))
}

/// What the run was started for, or `None` where that is no profile, or a
/// framework that does not go with it.
fn asked(started: Started) -> Option<(Profile, Option<Framework>)> {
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

/// The first step once there is a `.git` folder, and the first of a run that
/// takes a project to GitHub which was finished without it.
pub const START: Step = Step {
    name: "start",
    line: |_| "mark the project as unfinished, in its .git folder".to_string(),
    done: |project| Ok(is_there(project)),
    act: |project| Ok(write(project, repository::is_committed(project)?)?),
};

/// Records the first commit, for the steps after it.
pub const COMMITTED: Step = Step {
    name: "committed",
    line: |_| "note in that mark that the project is committed".to_string(),
    done: |project| {
        if is_there(project) {
            Ok(read(project)?.is_some_and(|started| started.committed))
        } else {
            // Starting records it.
            repository::is_committed(project)
        }
    },
    act: |project| Ok(write(project, true)?),
};

fn write(project: &Project, committed: bool) -> Result<(), String> {
    let mut text = format!(
        "# `babylon init` has not finished this project: run the same command again.\n{}\n",
        line("profile", project.profile.flag())
    );
    if let Some(framework) = project.framework {
        text += &(line("framework", framework.flag()) + "\n");
    }
    if committed {
        text += "committed = true\n";
    }
    files::put(&path(project), text.as_bytes(), 0o644).map(|_| ())
}

/// Whose commit the project of an unfinished run is in, if it is in one.
#[derive(PartialEq)]
pub enum Commit {
    None,
    /// The one the run made, of a project that passed its check.
    Inits,
    /// One of the owner's, made while local steps were left: on `main`, or on
    /// what is checked out.
    Owners(&'static str),
}

/// Tells whose commit it is by the marker, or, where the run was stopped
/// before it could record its own, by git.
pub fn commit(project: &Project) -> Result<Commit, String> {
    if !is_there(project) {
        return Ok(Commit::None);
    }
    if read(project)?.is_some_and(|started| started.committed) {
        return Ok(Commit::Inits);
    }
    Ok(match repository::committed_on(project)? {
        None => Commit::None,
        Some((place, _)) if finish::is_committed_by_init(project, place)? => Commit::Inits,
        Some((place, _)) => Commit::Owners(place),
    })
}

/// The last step of every run. Nothing may follow it: a run stopped after it
/// is not resumed.
pub const FINISH: Step = Step {
    name: "finish",
    line: |_| "remove that mark".to_string(),
    done: |project| Ok(project.finished.get()),
    act: |project| {
        let path = path(project);
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(format!("cannot remove {}: {error}", path.display()).into())
            }
            _ => {
                project.finished.set(true);
                Ok(())
            }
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
    let asked = (project.profile, project.framework);
    match read(project)?.and_then(self::asked) {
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

//! The marker of an unfinished run: a file in the project's `.git` folder,
//! where git never sees it, and which goes where the project goes. It is
//! written before the project has a manifest and removed by the last step.
//! A manifest without it is therefore not this command's to finish.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use super::pipeline::Step;
use super::repository::is_committed;
use super::{Project, initializer};
use crate::files;

const TEXT: &str = "`babylon init` has not finished this project: run the same command again.\n";

/// The first step once there is a `.git` folder.
pub const START: Step = Step {
    name: "start",
    line: |_| "mark the project as unfinished, in its .git folder".to_string(),
    done: |project| Ok(is_there(project) || is_committed(project)?),
    act: |project| {
        files::put(&path(project), TEXT.as_bytes(), 0o644)?;
        Ok(())
    },
};

/// The last step of every run. Nothing may follow it: a run stopped after it
/// is not resumed.
pub const FINISH: Step = Step {
    name: "finish",
    line: |_| "remove that mark".to_string(),
    done: |project| Ok(!is_there(project) && is_committed(project)?),
    act: |project| {
        // Left by a run stopped just before its initializer step ended.
        initializer::clear_scratch(project)?;
        let path = path(project);
        match fs::remove_file(&path) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                Err(format!("cannot remove {}: {error}", path.display()).into())
            }
            _ => Ok(()),
        }
    },
};

pub fn is_there(project: &Project) -> bool {
    path(project).is_file()
}

fn path(project: &Project) -> PathBuf {
    project.folder.join(".git/babylon-unfinished")
}

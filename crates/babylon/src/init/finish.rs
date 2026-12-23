//! The steps that make a project of the files: its own `just setup`, its own
//! check, and the first commit, which is made of a project that passed.

use std::cell::Cell;
use std::process::Command;

use super::Project;
use super::pipeline::{Step, run};
use super::repository::{git, in_its_own_repository, is_committed};

/// The title of the first commit. The project's own hook checks it.
const TITLE: &str = "chore: scaffold the project";

/// Which of the project's recipes passed in this run. An earlier run's pass
/// says nothing about the files as they are now.
#[derive(Default)]
pub struct Passed {
    setup: Cell<bool>,
    check: Cell<bool>,
}

/// It installs only what is missing, so an interrupted one is run again.
pub const SETUP: Step = Step {
    name: "setup",
    line: |_| {
        "run `just setup` in it, for the tools it lacks, its dependencies and the Git hooks"
            .to_string()
    },
    done: |project| Ok(project.passed.setup.get() || is_committed(project)?),
    act: |project| {
        run(&mut just(project, "setup"))?;
        project.passed.setup.set(true);
        Ok(())
    },
};

pub const CHECK: Step = Step {
    name: "check",
    line: |_| "run `just check` in it".to_string(),
    done: |project| Ok(project.passed.check.get() || is_committed(project)?),
    act: |project| {
        run(&mut just(project, "check"))?;
        project.passed.check.set(true);
        Ok(())
    },
};

/// Commits as the owner would: with the identity, the signing and the hooks
/// git finds for the project. What comes after this commit is the owner's
/// work, so nothing is committed once it is there.
pub const COMMIT: Step = Step {
    name: "commit",
    line: |_| format!("commit everything in it as `{TITLE}`"),
    done: is_committed,
    act: |project| {
        run(git(project).args(["add", "--all"]))?;
        run(git(project).args(["commit", "--quiet", "--message", TITLE]))?;
        Ok(())
    },
};

/// The project's recipe `recipe`, as a contributor runs it.
fn just(project: &Project, recipe: &str) -> Command {
    let mut command = Command::new("just");
    in_its_own_repository(command.current_dir(&project.folder)).arg(recipe);
    command
}

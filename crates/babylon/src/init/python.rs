//! The Python profile.

use std::process::Command;

use super::pipeline::{Step, run};

/// `uv`'s own initializer. It makes a package, with its code under `src/`,
/// so that tests can import it. It creates no repository, which the step
/// before did, and does not add the project as a member to a package in a
/// folder above, which would change a file outside the project.
pub const INITIALIZER: Step = Step {
    name: "initializer",
    line: |_| "run `uv init` in it, for a package with a source directory".to_string(),
    done: |project| {
        let folder = &project.folder;
        Ok(folder.join("pyproject.toml").is_file() && folder.join("src").is_dir())
    },
    act: |project| {
        run(Command::new("uv")
            .args(["init", "--app", "--package", "--vcs", "none"])
            .args(["--no-workspace", "--name", &project.name])
            .current_dir(&project.folder))
    },
};

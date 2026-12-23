//! The Python profile.

use std::process::Command;

use super::initializer::Initializer;

/// `uv`'s own initializer. It makes a package, with its code under `src/`,
/// so that tests can import it. It creates no repository, which the step
/// before did, and does not add the project as a member to a package in a
/// folder above, which would change a file outside the project.
pub const INITIALIZER: Initializer = Initializer {
    line: "run `uv init` in it, for a package with a source directory",
    manifest: "pyproject.toml",
    command: |project| {
        let mut command = Command::new("uv");
        command
            .args(["init", "--app", "--package", "--vcs", "none"])
            .args(["--no-workspace", "--name", &project.name]);
        command
    },
};

//! The project's Git repository: on `main`, and pushing a new branch to the
//! remote without being told where.

use std::path::PathBuf;
use std::process::Command;

use super::Project;
use super::pipeline::{Step, ask, run, succeeds};

const PUSH_SETTING: &str = "push.autoSetupRemote";

pub const STEP: Step = Step {
    name: "repository",
    line: |_| format!("create a Git repository in it, on main, with {PUSH_SETTING} set"),
    done: |project| Ok(created(project)? && on_main(project)? && push_is_set(project)?),
    act: |project| {
        if !created(project)? {
            // Safe to repeat: it adds only what is missing.
            run(git(project).args(["init", "--quiet", "--initial-branch=main"]))?;
        }
        if !on_main(project)? {
            run(git(project).args(["branch", "-m", "main"]))?;
        }
        run(git(project).args(["config", "--local", PUSH_SETTING, "true"]))?;
        Ok(())
    },
};

/// Whether git accepts the project's folder as the main checkout of a
/// repository, which it does not after a `git init` stopped part-way. A
/// worktree or a submodule is an error: its branches and settings are those
/// of another repository.
fn created(project: &Project) -> Result<bool, String> {
    let git_folder = git_folder(project);
    if git_folder.is_file() {
        return Err(format!(
            "{} is not a folder, so the repository is another one's worktree or submodule",
            git_folder.display()
        ));
    }
    Ok(git_folder.is_dir() && succeeds(git(project).args(["rev-parse", "--git-dir"]))?)
}

/// Whether the repository has the branch `main` or, before the first commit,
/// will have it. Another branch may be checked out later on.
fn on_main(project: &Project) -> Result<bool, String> {
    let main = "refs/heads/main";
    let head = ask(git(project).args(["symbolic-ref", "--quiet", "HEAD"]))?;
    Ok(head.as_deref() == Some(main)
        || ask(git(project).args(["show-ref", "--verify", "--quiet", main]))?.is_some())
}

fn push_is_set(project: &Project) -> Result<bool, String> {
    let value =
        ask(git(project).args(["config", "--local", "--type=bool", "--get", PUSH_SETTING]))?;
    Ok(value.as_deref() == Some("true"))
}

fn git_folder(project: &Project) -> PathBuf {
    project.folder.join(".git")
}

/// Git on the project's own repository, whatever repository surrounds the
/// folder or is named in the environment.
pub fn git(project: &Project) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(&project.folder)
        .env("GIT_DIR", git_folder(project))
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR");
    command
}

//! The project's Git repository: on `main`, and pushing a new branch to the
//! remote without being told where.

use std::path::PathBuf;
use std::process::Command;

use super::Project;
use super::pipeline::{Step, ask, read, run, succeeds};
use crate::projects::MANIFESTS;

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
    exists(project)
}

/// Whether the project's folder is the main checkout of a repository.
pub fn exists(project: &Project) -> Result<bool, String> {
    Ok(git_folder(project).is_dir() && succeeds(git(project).args(["rev-parse", "--git-dir"]))?)
}

/// The branch a project is made on and pushed from.
pub const MAIN: &str = "refs/heads/main";

/// Where a manifest is committed, and which, which says that the first commit
/// was made, by whomever: on `main`, which is what is pushed, or else on what
/// is checked out. The owner may have switched from one to the other.
pub fn committed_on(project: &Project) -> Result<Option<(&'static str, String)>, String> {
    if exists(project)? {
        for place in [MAIN, "HEAD"] {
            if commit_at(project, place)?.is_some()
                && let Some(manifest) = manifest_in(project, place)?
            {
                return Ok(Some((place, manifest)));
            }
        }
    }
    Ok(None)
}

/// A manifest, of whatever stack, anywhere among the files of `commit`.
pub fn manifest_in(project: &Project, commit: &str) -> Result<Option<String>, String> {
    manifest_among(project, &["ls-tree", "-r", "-z", "--name-only", commit])
}

/// The same among the files the repository tracks.
pub fn tracked_manifest(project: &Project) -> Result<Option<String>, String> {
    manifest_among(project, &["ls-files", "-z"])
}

fn manifest_among(project: &Project, list: &[&str]) -> Result<Option<String>, String> {
    let paths = read(git(project).args(list), "")?;
    let is_manifest = |path: &&str| {
        let name = path.rsplit('/').next().unwrap_or(path);
        MANIFESTS.contains(&name)
    };
    Ok(paths.split('\0').find(is_manifest).map(str::to_string))
}

pub fn is_committed(project: &Project) -> Result<bool, String> {
    Ok(committed_on(project)?.is_some())
}

/// Whether `commit` is one the repository has, with the project's manifest
/// where its initializer puts it.
pub fn has_manifest(project: &Project, commit: &str) -> Result<bool, String> {
    let manifest = format!("{commit}:{}", project.initializer().manifest);
    Ok(exists(project)? && succeeds(git(project).args(["cat-file", "-e", &manifest]))?)
}

/// Asks for the owner's identity where preflight could not tell. By now a
/// missing one is an error, so there is never anything to do.
pub const IDENTITY: Step = Step {
    name: "identity",
    line: |_| "check that Git has a name and email address for the first commit there".to_string(),
    done: finds_identity,
    act: |_| Ok(()),
};

/// Whether git has an identity for the first commit, if that is still to be
/// made. A missing one is an error. `false` says that only the repository,
/// which is not there yet, can tell: git reads a conditional include
/// (`includeIf "gitdir:~/work/"`) in the repositories it is for.
pub fn finds_identity(project: &Project) -> Result<bool, String> {
    if is_committed(project)? || has_identity(project)? {
        return Ok(true);
    }
    let conditional = ["config", "--get-regexp", r"^includeif\."];
    if !exists(project)? && ask(outside().args(conditional))?.is_some() {
        return Ok(false);
    }
    Err(
        "git has no name and email address for the first commit: they are the settings \
         `user.name` and `user.email`"
            .to_string(),
    )
}

/// Whether git was given a name and an email address to commit under. It
/// would otherwise make them up from the machine's own names.
fn has_identity(project: &Project) -> Result<bool, String> {
    for who in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
        let mut git = if exists(project)? {
            git(project)
        } else {
            outside()
        };
        if !succeeds(git.args(["-c", "user.useConfigOnly=true", "var", who]))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Git in no repository. The one `babylon` was called from may have settings
/// of its own.
fn outside() -> Command {
    let mut git = Command::new("git");
    in_its_own_repository(git.current_dir("/"));
    git
}

/// Whether the repository has the branch `main` or, before the first commit,
/// will have it. Another branch may be checked out later on.
fn on_main(project: &Project) -> Result<bool, String> {
    let head = ask(git(project).args(["symbolic-ref", "--quiet", "HEAD"]))?;
    Ok(head.as_deref() == Some(MAIN)
        || ask(git(project).args(["show-ref", "--verify", "--quiet", MAIN]))?.is_some())
}

fn push_is_set(project: &Project) -> Result<bool, String> {
    let value =
        ask(git(project).args(["config", "--local", "--type=bool", "--get", PUSH_SETTING]))?;
    Ok(value.as_deref() == Some("true"))
}

fn git_folder(project: &Project) -> PathBuf {
    project.folder.join(".git")
}

/// Asks git for commits, the last one first. Not by `git log`: the owner's
/// settings for that change what it leaves out and how it prints the rest.
pub fn rev_list(project: &Project, args: &[&str]) -> Result<String, String> {
    read(git(project).arg("rev-list").args(args), "")
}

/// What `init` itself keeps in the project's `.git` folder under `name`, where
/// git never sees it.
pub fn own(project: &Project, name: &str) -> PathBuf {
    git_folder(project).join(format!("babylon-{name}"))
}

/// Git on the project's own repository, whatever repository surrounds the
/// folder or is named in the environment.
pub fn git(project: &Project) -> Command {
    let mut command = Command::new("git");
    in_its_own_repository(command.current_dir(&project.folder)).env("GIT_DIR", git_folder(project));
    command
}

/// The commit that `name` leads to, where the repository has it.
pub fn commit_at(project: &Project, name: &str) -> Result<Option<String>, String> {
    let commit = format!("{name}^{{commit}}");
    ask(git(project).args(["rev-parse", "--verify", "--quiet", &commit]))
}

/// [`git`] for a command that talks to a remote: what would be a question, for
/// a login, a passphrase or an unknown host, is an error. `ssh` is told by
/// variables, as a command of its own would replace the one the owner has
/// set: it asks the program `false`, which has no answer.
pub fn git_online(project: &Project) -> Command {
    let mut command = git(project);
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("SSH_ASKPASS", "false");
    command
}

/// Takes from `command`'s environment what names another repository, as git
/// does for a hook it starts.
pub fn in_its_own_repository(command: &mut Command) -> &mut Command {
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_PREFIX",
    ] {
        command.env_remove(name);
    }
    command
}

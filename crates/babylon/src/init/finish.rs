//! The steps that make a project of the files: its own `just setup`, its own
//! check, and the first commit, which is made of a project that passed.

use std::cell::Cell;
use std::process::Command;

use super::marker::{self, Commit};
use super::pipeline::{Step, read, run};
use super::repository::{
    commit_at, exists, git, has_manifest, in_its_own_repository, is_committed,
};
use super::{Project, refusal};

/// The title of the first commit. The project's own hook checks it.
const TITLE: &str = "chore: scaffold the project";

/// What git's reflog, its record of who moved a branch, calls that commit's
/// maker. The owner may give a commit of their own the same title.
const MAKER: &str = "babylon init";

/// Which of the project's recipes passed in this run, and whether it made the
/// commit. An earlier run's pass says nothing about the files as they are now.
#[derive(Default)]
pub struct Passed {
    setup: Cell<bool>,
    check: Cell<bool>,
    commit: Cell<bool>,
}

/// How a line starts by which a project's `scripts/setup.sh` says what it
/// went on without.
const WARNING: &str = "setup: warning: ";

/// Stages the lockfile before a later step writes it, as an empty file: the
/// commit takes in what a staged file holds by then, also where the machine
/// ignores it. One that is there already is the owner's own, or was staged by
/// a stopped run.
pub const LOCKFILE: Step = Step {
    name: "lockfile",
    line: |project| {
        format!(
            "stage {} for the first commit, also where this machine ignores it",
            project.profile.lockfile()
        )
    },
    done: |project| {
        let lockfile = project.folder.join(project.profile.lockfile());
        Ok(lockfile.exists() || lockfile_is_staged(project)?)
    },
    act: |project| {
        let empty = read(git(project).args(["hash-object", "-w", "--stdin"]), "")?;
        let entry = format!("100644,{},{}", empty.trim(), project.profile.lockfile());
        run(git(project).args(["update-index", "--add", "--cacheinfo", &entry]))?;
        Ok(())
    },
};

fn lockfile_is_staged(project: &Project) -> Result<bool, String> {
    let listed = ["ls-files", "--", project.profile.lockfile()];
    Ok(exists(project)? && !read(git(project).args(listed), "")?.is_empty())
}

/// It installs only what is missing, so an interrupted one is run again. Of
/// what a successful one said, the owner is told the warnings.
pub const SETUP: Step = Step {
    name: "setup",
    line: |_| {
        "run `just setup` in it, for the tools it lacks, its dependencies and the Git hooks"
            .to_string()
    },
    done: |project| Ok(project.passed.setup.get() || is_past_commit(project)?),
    act: |project| {
        let said = read(&mut just(project, "setup"), "")?;
        for line in said.lines().filter(|line| line.starts_with(WARNING)) {
            eprintln!("{line}");
        }
        project.passed.setup.set(true);
        Ok(())
    },
};

pub const CHECK: Step = Step {
    name: "check",
    line: |_| "run `just check` in it".to_string(),
    done: |project| Ok(project.passed.check.get() || is_past_commit(project)?),
    act: |project| {
        run(&mut just(project, "check"))?;
        project.passed.check.set(true);
        Ok(())
    },
};

/// Commits as the owner would: with the identity, the signing and the hooks
/// git finds for the project. What comes after this commit is the owner's
/// work, so nothing is committed once it is there.
///
/// Each file the project was given was staged by a step before, one that is
/// ignored too. Every other ignored file is the owner's own, and
/// stays out.
pub const COMMIT: Step = Step {
    name: "commit",
    line: |_| format!("commit everything in it as `{TITLE}`"),
    done: |project| Ok(project.passed.commit.get() || is_past_commit(project)?),
    act: |project| {
        run(git(project).args(["add", "--all"]))?;
        let commit = ["commit", "--quiet", "--message", TITLE];
        run(git(project).env("GIT_REFLOG_ACTION", MAKER).args(commit))?;
        project.passed.commit.set(true);
        Ok(())
    },
};

/// Whether the project is committed, so that nothing up to [`COMMIT`] is left.
/// An error where the owner did that meanwhile: only `init`'s own commit is
/// one of a project that passed.
fn is_past_commit(project: &Project) -> Result<bool, String> {
    match marker::commit(project)? {
        // Without a marker it is a finished project's.
        Commit::None => is_committed(project),
        Commit::Inits => Ok(true),
        Commit::Owners => Err(refusal::committed_by_owner(project)),
    }
}

/// Whether the project came to `branch`, which has it, by the commit that
/// [`COMMIT`] made. Where git keeps no reflog, none is known to be that one.
pub fn is_committed_by_init(project: &Project, branch: &str) -> Result<bool, String> {
    let made = format!("--grep-reflog=^{MAKER}: ");
    let made = rev_list(
        project,
        &["--walk-reflogs", "--basic-regexp", &made, "--all", "--"],
    )?;
    let adding = adding(project, branch)?;
    Ok(made.lines().any(|commit| Some(commit) == adding.as_deref()))
}

/// The scaffold commit on `branch`: by its title, or, where the owner has
/// reworded it, the one that added the manifest. The last such one, and along
/// first parents, so that no commit of another project stands in for it that
/// was merged, or that this one was put on top of.
pub fn scaffold(project: &Project, branch: &str) -> Result<Option<String>, String> {
    if !exists(project)? || commit_at(project, branch)?.is_none() {
        return Ok(None);
    }
    let titles = ["--no-commit-header", "--encoding=UTF-8", "--format=%H %s"];
    let titles = [&titles[..], &["--first-parent", branch, "--"]].concat();
    for line in rev_list(project, &titles)?.lines() {
        if let Some((commit, TITLE)) = line.split_once(' ')
            && has_manifest(project, commit)?
        {
            return Ok(Some(commit.to_string()));
        }
    }
    adding(project, branch)
}

/// The commit that added the manifest to `branch`, the last such one.
fn adding(project: &Project, branch: &str) -> Result<Option<String>, String> {
    let manifest = project.initializer().manifest;
    let changed = rev_list(project, &["--first-parent", branch, "--", manifest])?;
    let mut added = None;
    for commit in changed.lines() {
        if has_manifest(project, commit)? {
            added = Some(commit.to_string());
        } else if added.is_some() {
            break;
        }
    }
    Ok(added)
}

/// Asks git for commits, the last one first. Not by `git log`: the owner's
/// settings for that change what it leaves out and how it prints the rest.
fn rev_list(project: &Project, args: &[&str]) -> Result<String, String> {
    read(git(project).arg("rev-list").args(args), "")
}

/// The project's recipe `recipe`, as a contributor runs it.
fn just(project: &Project, recipe: &str) -> Command {
    let mut command = Command::new("just");
    in_its_own_repository(command.current_dir(&project.folder)).arg(recipe);
    command
}

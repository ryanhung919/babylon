//! The steps that make a project of the files: its own `just setup`, its own
//! check, and the first commit, which is made of a project that passed.

use std::cell::Cell;
use std::process::Command;

use super::Project;
use super::pipeline::{Step, read, run};
use super::repository::{
    commit_at, exists, git, has_manifest, in_its_own_repository, is_committed,
};

/// The title of the first commit. The project's own hook checks it.
const TITLE: &str = "chore: scaffold the project";

/// Which of the project's recipes passed in this run. An earlier run's pass
/// says nothing about the files as they are now.
#[derive(Default)]
pub struct Passed {
    setup: Cell<bool>,
    check: Cell<bool>,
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
        Ok(lockfile.exists() || is_committed(project)? || lockfile_is_staged(project)?)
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
    done: |project| Ok(project.passed.setup.get() || is_committed(project)?),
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
///
/// Each file the project was given was staged by a step before, one that is
/// ignored too. Every other ignored file is the owner's own, and
/// stays out.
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

/// The scaffold commit on `branch`: by its title, or, where the owner has
/// reworded it, the one that added the manifest. The last such one, and along
/// first parents, so that no commit of another project stands in for it that
/// was merged, or that this one was put on top of.
pub fn scaffold(project: &Project, branch: &str) -> Result<Option<String>, String> {
    if !exists(project)? || commit_at(project, branch)?.is_none() {
        return Ok(None);
    }
    if let Some(commit) = titled(project, branch)? {
        return Ok(Some(commit));
    }
    let manifest = project.initializer().manifest;
    let added = ["--diff-filter=A", "--max-count=1", "--", manifest];
    let added = log(project, branch, &added)?;
    Ok(added.split_once(' ').map(|(commit, _)| commit.to_string()))
}

/// The last commit on `branch` that has the title of the scaffold commit and
/// the project's manifest.
pub fn titled(project: &Project, branch: &str) -> Result<Option<String>, String> {
    let commits = log(project, branch, &["--"])?;
    let commits = commits.lines().filter_map(|line| line.split_once(' '));
    for (commit, _) in commits.filter(|(_, title)| *title == TITLE) {
        if has_manifest(project, commit)? {
            return Ok(Some(commit.to_string()));
        }
    }
    Ok(None)
}

/// The commits on `branch` along first parents, the last one first: a line
/// for each, of its hash and its title. `more` ends the command line.
fn log(project: &Project, branch: &str, more: &[&str]) -> Result<String, String> {
    // Settings of the owner's that would change what it prints.
    let settings = ["-c", "log.showSignature=false", "-c", "log.follow=false"];
    let log = ["log", "--first-parent", "--format=%H %s", branch];
    read(git(project).args(settings).args(log).args(more), "")
}

/// The project's recipe `recipe`, as a contributor runs it.
fn just(project: &Project, recipe: &str) -> Command {
    let mut command = Command::new("just");
    in_its_own_repository(command.current_dir(&project.folder)).arg(recipe);
    command
}

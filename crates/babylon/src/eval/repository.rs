//! The two repositories of a replay: the clone the agent works in, which
//! holds nothing of the real fix, and the judge's, which the agent cannot
//! reach.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::init::in_its_own_repository;

/// The full ID of the commit `name` names in the repository at `source`.
pub fn commit(source: &Path, name: &str) -> Result<String, String> {
    let wanted = format!("{name}^{{commit}}");
    text(git(source).args(["rev-parse", "--verify", "--end-of-options", &wanted]))
        .map_err(|_| format!("{} has no commit `{name}`", source.display()))
}

/// Makes a repository at `clone` with the commit `start` and its history,
/// checked out, and no remote. An error when anything of the fix is in it.
pub fn clone_without(
    source: &Path,
    start: &str,
    fix: &str,
    tests: &[String],
    clone: &Path,
) -> Result<(), String> {
    fetch(source, clone, &[start])?;
    text(git(clone).args(["checkout", "--quiet", "-b", "work", start]))?;
    // It names the folder the commit came from.
    let _ = std::fs::remove_file(clone.join(".git/FETCH_HEAD"));
    let holds = |object: &str| text(git(clone).args(["cat-file", "-e", object])).is_ok();
    if holds(fix) {
        return Err("the fix is in the history of the starting state".to_string());
    }
    let listed = text(
        git(source)
            .args([
                "diff",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                start,
                fix,
                "--",
            ])
            .args(tests),
    )?;
    // `:<mode> <mode> <object before> <object after> <status>\t<path>`
    for line in listed.lines() {
        let (Some(object), Some((_, path))) = (line.split(' ').nth(3), line.split_once('\t'))
        else {
            continue;
        };
        if holds(object) {
            return Err(format!(
                "the history of the starting state already holds {path} as the fix has it"
            ));
        }
    }
    Ok(())
}

/// Makes a repository at `to` that holds `commits` of the one at `source`,
/// with their history and nothing else.
fn fetch(source: &Path, to: &Path, commits: &[&str]) -> Result<(), String> {
    crate::files::create_folder(to, 0o700)?;
    text(git(to).args(["init", "--quiet", "--template="]))?;
    text(
        git(to)
            .args(["fetch", "--quiet", "--no-tags", "--"])
            .arg(source)
            .args(commits),
    )
    .map(|_| ())
}

/// What the judge's worktree is to hold.
pub enum State<'a> {
    /// The starting state, with the hidden tests.
    Start,
    /// The real fix.
    Fix,
    /// What the agent left in its clone, still without the hidden tests.
    Change(&'a Path),
}

/// The repository the hidden tests run in.
pub struct Judge {
    worktree: PathBuf,
    start: String,
    fix: String,
    tests: Vec<String>,
}

impl Judge {
    pub fn new(
        source: &Path,
        start: &str,
        fix: &str,
        tests: &[String],
        worktree: PathBuf,
    ) -> Result<Judge, String> {
        fetch(source, &worktree, &[start, fix])?;
        Ok(Judge {
            worktree,
            start: start.to_string(),
            fix: fix.to_string(),
            tests: tests.to_vec(),
        })
    }

    pub fn worktree(&self) -> &Path {
        &self.worktree
    }

    /// Makes the worktree hold `state`. What git ignores stays, so a build
    /// is used again.
    pub fn show(&self, state: State) -> Result<(), String> {
        let commit = match state {
            State::Fix => &self.fix,
            State::Start | State::Change(_) => &self.start,
        };
        self.git(&["checkout", "--quiet", "--force", "--detach", commit])?;
        self.git(&["clean", "--quiet", "--force", "-d"])?;
        match state {
            State::Start => self.show_tests(),
            State::Fix => Ok(()),
            State::Change(clone) => {
                // The clone's own git folder is the agent's to change, so
                // the files are read with this repository's.
                text(
                    git(&self.worktree)
                        .arg("--git-dir")
                        .arg(self.worktree.join(".git"))
                        .arg("--work-tree")
                        .arg(clone)
                        .current_dir(clone)
                        .args(["add", "--all"]),
                )?;
                self.git(&["checkout-index", "--all", "--force", "--quiet"])?;
                self.git(&["clean", "--quiet", "--force", "-d"])
            }
        }
    }

    /// Puts the tests that came with the fix over whatever is there.
    pub fn show_tests(&self) -> Result<(), String> {
        text(
            git(&self.worktree)
                .args(["checkout", "--quiet", "--force", &self.fix, "--"])
                .args(&self.tests),
        )
        .map(|_| ())
    }

    /// What the agent changed, as a patch on the starting state. Asked for
    /// after [`State::Change`] and before the tests are put in.
    pub fn change(&self) -> Result<Vec<u8>, String> {
        output(git(&self.worktree).args(["diff", "--cached", "--binary", &self.start]))
    }

    fn git(&self, args: &[&str]) -> Result<(), String> {
        text(git(&self.worktree).args(args)).map(|_| ())
    }
}

/// Git in `folder`, with none of the owner's configuration, whose hooks and
/// filters must not run here.
fn git(folder: &Path) -> Command {
    let mut git = Command::new("git");
    in_its_own_repository(&mut git)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(folder);
    git
}

fn text(command: &mut Command) -> Result<String, String> {
    output(command).map(|said| String::from_utf8_lossy(&said).trim_end().to_string())
}

fn output(command: &mut Command) -> Result<Vec<u8>, String> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run `git`: {error}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_string_lossy())
        .collect();
    Err(format!(
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

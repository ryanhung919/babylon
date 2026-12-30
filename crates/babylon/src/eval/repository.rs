//! The two repositories of a replay: the clone the agent works in, which
//! holds nothing of the real fix, and the judge's, which the agent cannot
//! reach.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::scratch;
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
    // Whether the clone has `object`, unless it is empty: every empty file is
    // the same object, and says nothing.
    let holds = |object: &str| {
        text(git(clone).args(["cat-file", "-s", object])).is_ok_and(|size| size != "0")
    };
    if holds(fix) {
        return Err("the fix is in the history of the starting state".to_string());
    }
    if tests.is_empty() {
        return Ok(());
    }
    let listed = text(
        git(source)
            .args(["diff", "--raw", "--no-abbrev", "--no-renames"])
            .args([start, fix, "--"])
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

/// Every folder with the commits of the repository at `source`: its worktree
/// and, for a linked worktree, the git folder it shares.
pub fn folders(source: &Path) -> Result<Vec<PathBuf>, String> {
    let shared =
        text(git(source).args(["rev-parse", "--path-format=absolute", "--git-common-dir"]))?;
    Ok(vec![source.to_path_buf(), PathBuf::from(shared)])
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
    /// The real fix, with the task's own tests.
    fix: String,
    tests: Vec<String>,
}

impl Judge {
    pub fn new(
        source: &Path,
        start: &str,
        fix: &str,
        tests: &[String],
        own_tests: &[(String, Vec<u8>)],
        worktree: PathBuf,
    ) -> Result<Judge, String> {
        fetch(source, &worktree, &[start, fix])?;
        let mut judge = Judge {
            worktree,
            start: start.to_string(),
            fix: fix.to_string(),
            tests: tests.to_vec(),
        };
        if !own_tests.is_empty() {
            judge.add_to_fix(own_tests)?;
        }
        Ok(judge)
    }

    /// Makes `own_tests` part of the fix, so that they are put in and taken
    /// away like those that came with it.
    fn add_to_fix(&mut self, own_tests: &[(String, Vec<u8>)]) -> Result<(), String> {
        self.git(&["checkout", "--quiet", "--detach", &self.fix])?;
        for (place, content) in own_tests {
            let file = self.worktree.join(place);
            crate::files::create_folder(file.parent().unwrap_or(&self.worktree), 0o755)?;
            crate::files::put(&file, content, 0o644)?;
            self.git(&["add", "--force", "--", place])?;
            self.tests.push(place.clone());
        }
        let tree = text(git(&self.worktree).arg("write-tree"))?;
        self.fix = text(
            git(&self.worktree)
                .args(["commit-tree", "-p", &self.fix, "-m", "own tests", &tree])
                .env("GIT_AUTHOR_NAME", "babylon")
                .env("GIT_AUTHOR_EMAIL", "babylon@localhost")
                .env("GIT_COMMITTER_NAME", "babylon")
                .env("GIT_COMMITTER_EMAIL", "babylon@localhost"),
        )?;
        Ok(())
    }

    /// The place of one of `own_tests` that the repository at `clone` holds as
    /// it is, if any. An empty one says nothing.
    pub fn own_test_in(&self, clone: &Path, own_tests: &[(String, Vec<u8>)]) -> Option<String> {
        let is_held = |place: &str| {
            let object = text(git(&self.worktree).args([
                "rev-parse",
                "--verify",
                &format!("{}:{place}", self.fix),
            ]));
            object.is_ok_and(|object| {
                text(git(clone).args(["cat-file", "-s", &object])).is_ok_and(|size| size != "0")
            })
        };
        let mut places = own_tests.iter().map(|(place, _)| place);
        places.find(|place| is_held(place)).cloned()
    }

    /// The hidden tests' places in the repository.
    pub fn tests(&self) -> &[String] {
        &self.tests
    }

    pub fn worktree(&self) -> &Path {
        &self.worktree
    }

    /// Makes the worktree hold `state` and nothing else: what the tests left
    /// there for another state must not count for this one. Gives what git
    /// could not read of a [`State::Change`], if anything; the rest is there.
    pub fn show(&self, state: State) -> Result<Option<String>, String> {
        scratch::open(&self.worktree);
        let commit = match state {
            State::Fix => &self.fix,
            State::Start | State::Change(_) => &self.start,
        };
        self.git(&["checkout", "--quiet", "--force", "--detach", commit])?;
        self.clean()?;
        match state {
            // A test that neither state has is a mistake in the task.
            State::Start => self.put_tests(&self.tests).map(|()| None),
            State::Fix => Ok(None),
            State::Change(clone) => {
                // The clone's own git folder is the agent's to change, so
                // the files are read with this repository's. One further
                // down can name a program too, which git would run.
                scratch::open(clone);
                remove_repositories(clone)?;
                let read = text(
                    git(&self.worktree)
                        .arg("--git-dir")
                        .arg(self.worktree.join(".git"))
                        .arg("--work-tree")
                        .arg(clone)
                        .current_dir(clone)
                        .args(["add", "--all", "--ignore-errors"]),
                );
                self.git(&["checkout-index", "--all", "--force", "--quiet"])?;
                self.clean()?;
                Ok(read.err())
            }
        }
    }

    /// Twice `--force`, so that a repository inside it goes too.
    fn clean(&self) -> Result<(), String> {
        self.git(&["clean", "--quiet", "--force", "--force", "-d", "-x"])
    }

    /// Makes the files and folders of the tests what they are in the fix:
    /// one that the fix does not have goes.
    pub fn show_tests(&self) -> Result<(), String> {
        let mut there = Vec::new();
        for test in &self.tests {
            // The fix may have removed it, and the agent too.
            let with_fix = format!("--with-tree={}", self.fix);
            let mut list = git(&self.worktree);
            if !text(list.args(["ls-files", &with_fix, "--", test]))?.is_empty() {
                there.push(test.clone());
            }
        }
        match there.is_empty() {
            true => Ok(()),
            false => self.put_tests(&there),
        }
    }

    fn put_tests(&self, tests: &[String]) -> Result<(), String> {
        text(
            git(&self.worktree)
                .args(["checkout", "--quiet", "--force", "--no-overlay"])
                .args([&self.fix, "--"])
                .args(tests),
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

/// Deletes what makes `folder`, or a folder below it, a repository.
fn remove_repositories(folder: &Path) -> Result<(), String> {
    let cannot = |error| format!("cannot read {}: {error}", folder.display());
    let git = folder.join(".git");
    if git.symlink_metadata().is_ok() {
        scratch::remove(&git).map_err(cannot)?;
    }
    for entry in std::fs::read_dir(folder).map_err(cannot)? {
        let entry = entry.map_err(cannot)?;
        if entry.file_type().map_err(cannot)?.is_dir() {
            remove_repositories(&entry.path())?;
        }
    }
    Ok(())
}

/// Git in `folder`, with none of the owner's configuration: its hooks and
/// filters must not run here, nor its ignored files be left out. The files
/// for those have a place of their own, which no configuration names.
fn git(folder: &Path) -> Command {
    let mut git = Command::new("git");
    in_its_own_repository(&mut git)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "core.excludesFile=/dev/null"])
        .args(["-c", "core.attributesFile=/dev/null"])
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

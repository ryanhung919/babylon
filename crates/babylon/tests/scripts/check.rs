//! `just check` and `just checked` (`scripts/check.sh`), with a stand-in
//! `just` that passes, fails or edits a file, in a scratch repository.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Output, Stdio};
use std::time::Duration;

use super::support::Home;
use super::{run_script, stand_in, stderr, stdout};

/// A repository with one commit, in a home with a stand-in `just` that
/// runs the shell `body`.
fn repository(body: &str) -> (Home, PathBuf) {
    let home = Home::new();
    let repo = home.git_repo("repo");
    home.write("repo/code.rs", "one\n");
    home.commit_all(&repo);
    stand_in_just(&home, body);
    (home, repo)
}

/// Writes the stand-in `just`: it runs the shell `body` when asked for the
/// three checks. Asked for the end-to-end tests, it writes so to `~/e2e`,
/// and fails when that is there already.
fn stand_in_just(home: &Home, body: &str) {
    let asked = "[ \"$*\" != e2e ] || { mkdir \"$HOME/e2e\"; exit; }\n\
                 [ \"$*\" = 'fmt-check lint test' ] || exit 9\n";
    stand_in(&home.folder("bin"), "just", &format!("{asked}{body}\n"));
}

fn check(home: &Home, repo: &Path, args: &[&str]) -> Output {
    run_script("check.sh", home.path(), &home.join("bin"), repo)
        .args(args)
        .output()
        .expect("run scripts/check.sh")
}

fn passed(home: &Home, repo: &Path) -> bool {
    let out = check(home, repo, &["--passed"]);
    match out.status.code() {
        Some(0) => assert!(stdout(&out).contains("passed on the code of")),
        Some(1) => assert!(stderr(&out).contains("has not passed on this code")),
        _ => panic!("{out:?}"),
    }
    out.status.success()
}

#[test]
fn a_pass_holds_for_the_code_of_the_commit_checked_in_any_worktree() {
    let (home, repo) = repository("exit 0");
    assert!(!passed(&home, &repo));
    assert_eq!(check(&home, &repo, &[]).status.code(), Some(0));
    assert!(passed(&home, &repo));
    home.git(
        &repo,
        ["worktree", "add", "--quiet", "--detach", "../other"],
    );
    assert!(passed(&home, &home.join("other")));

    // An edit, a file Git does not know yet, and a commit of other code.
    fs::write(repo.join("code.rs"), "two\n").expect("edit");
    assert!(!passed(&home, &repo));
    fs::write(repo.join("code.rs"), "one\n").expect("undo");
    assert!(passed(&home, &repo));
    fs::write(repo.join("new.rs"), "new\n").expect("add a file");
    assert!(!passed(&home, &repo));
    home.commit_all(&repo);
    assert!(!passed(&home, &repo));
}

/// Checks that read tracked files alone never saw the new file.
#[test]
fn a_pass_with_a_file_uncommitted_does_not_hold_once_it_is_committed() {
    let (home, repo) = repository("exit 0");
    fs::write(repo.join("new.rs"), "new\n").expect("add a file");
    assert_eq!(check(&home, &repo, &[]).status.code(), Some(0));
    home.commit_all(&repo);
    assert!(!passed(&home, &repo));
}

#[test]
fn a_failed_check_and_code_committed_during_one_are_not_recorded() {
    let (home, repo) = repository("exit 3");
    assert_eq!(check(&home, &repo, &[]).status.code(), Some(3));
    assert!(!passed(&home, &repo));

    stand_in_just(
        &home,
        "echo two > code.rs; git -c user.name=t -c user.email=t@t commit --quiet -am two",
    );
    assert_eq!(check(&home, &repo, &[]).status.code(), Some(0));
    assert!(!passed(&home, &repo));
    home.git(&repo, ["checkout", "--quiet", "HEAD~1"]);
    assert!(!passed(&home, &repo));
}

#[test]
fn a_pass_that_cannot_be_recorded_is_still_a_pass() {
    let (home, repo) = repository("exit 0");
    // A file where the folder of notes would go.
    home.write("repo/.git/babylon-checked", "");
    let out = check(&home, &repo, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(stderr(&out).contains("could not be recorded"), "{out:?}");
    assert!(!passed(&home, &repo));
}

#[test]
fn the_end_to_end_tests_run_in_ci_and_are_said_to_be_left_out_elsewhere() {
    let (home, repo) = repository("exit 0");
    let left_out = "left out: the end-to-end tests of `babylon init`, which `just e2e` runs and \
                    CI always does\n";

    let out = check(&home, &repo, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(stdout(&out), left_out);
    assert!(!home.join("e2e").exists());

    let in_ci = || {
        run_script("check.sh", home.path(), &home.join("bin"), &repo)
            .env("CI", "true")
            .output()
            .expect("run scripts/check.sh")
    };
    let out = in_ci();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(stdout(&out), "");
    assert!(home.join("e2e").exists());

    // They fail the second time, and with them the check.
    assert_eq!(in_ci().status.code(), Some(1));

    // Where others fail they run all the same, and the check fails.
    fs::remove_dir(home.join("e2e")).expect("forget the runs");
    stand_in_just(&home, "exit 3");
    assert_eq!(in_ci().status.code(), Some(3));
    assert!(home.join("e2e").exists());
}

/// The shell body of stand-in checks that write `~/started`, then go on
/// until `~/go` is there.
const HELD: &str = "touch \"$HOME/started\"\nuntil [ -e \"$HOME/go\" ]; do sleep 0.02; done";

/// Starts `just check` in `dir`.
fn start(home: &Home, dir: &Path) -> Child {
    run_script("check.sh", home.path(), &home.join("bin"), dir)
        .stdout(Stdio::piped())
        .spawn()
        .expect("start scripts/check.sh")
}

fn wait_for(path: &Path) {
    while !path.exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The first line `check` prints, and its output, to be kept while it runs:
/// a script that prints to a closed pipe is killed.
fn first_line(check: &mut Child) -> (String, BufReader<ChildStdout>) {
    let mut output = BufReader::new(check.stdout.take().expect("its output"));
    let mut line = String::new();
    output.read_line(&mut line).expect("read its first line");
    (line, output)
}

/// What the second checks is what is there once its turn has come: a commit
/// made while it waited counts.
#[test]
fn a_second_check_in_another_worktree_waits_for_the_first_to_end() {
    let (home, repo) = repository(&format!(
        "mkdir \"$HOME/running\" || exit 8\n{HELD}\nrmdir \"$HOME/running\""
    ));
    home.git(
        &repo,
        ["worktree", "add", "--quiet", "--detach", "../other"],
    );
    let other = home.join("other");

    let first = start(&home, &repo);
    wait_for(&home.join("started"));
    let mut second = start(&home, &other);
    let (said, _output) = first_line(&mut second);
    home.write("other/code.rs", "two\n");
    home.commit_all(&other);
    home.write("go", "");

    let first = first.wait_with_output().expect("the first ends");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    assert!(!stdout(&first).contains("waiting"), "{first:?}");
    assert_eq!(
        said,
        "waiting for the `just check` of another checkout to end\n"
    );
    assert_eq!(second.wait().expect("the second ends").code(), Some(0));
    assert!(passed(&home, &other));
}

#[test]
fn a_killed_check_holds_up_no_other_though_its_tests_still_run() {
    // The second's own checks end at once.
    let (home, repo) = repository(&format!("[ ! -e \"$HOME/started\" ] || exit 0\n{HELD}"));
    let mut first = start(&home, &repo);
    wait_for(&home.join("started"));
    first.kill().expect("kill the first");
    first.wait().expect("it has ended");

    let mut second = start(&home, &repo);
    let (said, _output) = first_line(&mut second);
    // Before the assertions, so that a failure leaves nothing running.
    home.write("go", "");
    assert!(said.starts_with("left out: "), "{said}");
    assert_eq!(second.wait().expect("the second ends").code(), Some(0));
}

#[test]
fn a_lock_that_cannot_be_made_stops_no_check() {
    let (home, repo) = repository("exit 0");
    // A folder where the lock's file would go.
    home.folder("repo/.git/babylon-check.lock");
    let out = check(&home, &repo, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(stderr(&out).contains("no lock could be made"), "{out:?}");
    assert!(passed(&home, &repo));
}

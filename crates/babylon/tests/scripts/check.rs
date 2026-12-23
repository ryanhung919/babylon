//! `just check` and `just checked` (`scripts/check.sh`), with a stand-in
//! `just` that passes, fails or edits a file, in a scratch repository.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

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
}

//! `just check` and `just checked` (`scripts/check.sh`), with a stand-in
//! `just` that passes, fails or edits a file, in a scratch repository.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use super::support::Home;
use super::{run_script, stand_in, stderr, stdout};

/// A repository holding one file, in a home with a stand-in `just` that
/// runs the shell `body`.
fn repository(body: &str) -> (Home, PathBuf) {
    let home = Home::new();
    let repo = home.git_repo("repo");
    home.write("repo/code.rs", "one\n");
    git(&repo, &["add", "code.rs"]);
    checks(&home, body);
    (home, repo)
}

fn checks(home: &Home, body: &str) {
    let asked = "[ \"$*\" = 'fmt-check lint test' ] || exit 9\n";
    stand_in(&home.folder("bin"), "just", &format!("{asked}{body}\n"));
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .expect("run git");
    assert!(out.status.success(), "{out:?}");
    stdout(&out)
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
        Some(0) => assert!(stdout(&out).contains("passed on exactly this code")),
        Some(1) => assert!(stderr(&out).contains("has not passed on exactly this code")),
        _ => panic!("{out:?}"),
    }
    out.status.success()
}

#[test]
fn a_pass_holds_for_exactly_the_code_that_was_checked() {
    let (home, repo) = repository("exit 0");
    assert!(!passed(&home, &repo));

    let staged = git(&repo, &["status", "--porcelain"]);
    assert_eq!(check(&home, &repo, &[]).status.code(), Some(0));
    assert!(passed(&home, &repo));
    assert_eq!(git(&repo, &["status", "--porcelain"]), staged);

    // An edit, and a new file Git does not know yet, are other code.
    fs::write(repo.join("code.rs"), "two\n").expect("edit");
    assert!(!passed(&home, &repo));
    fs::write(repo.join("code.rs"), "one\n").expect("undo");
    assert!(passed(&home, &repo));
    fs::write(repo.join("new.rs"), "new\n").expect("add a file");
    assert!(!passed(&home, &repo));
}

#[test]
fn a_pass_holds_in_another_worktree_at_the_same_commit() {
    let (home, repo) = repository("exit 0");
    let who = ["-c", "user.name=t", "-c", "user.email=t@t"];
    git(
        &repo,
        &[&who[..], &["commit", "--quiet", "-m", "one"]].concat(),
    );
    assert_eq!(check(&home, &repo, &[]).status.code(), Some(0));

    git(
        &repo,
        &["worktree", "add", "--quiet", "--detach", "../other"],
    );
    assert!(passed(&home, &home.join("other")));
}

#[test]
fn a_failed_check_and_code_edited_during_one_are_not_recorded() {
    let (home, repo) = repository("exit 3");
    assert_eq!(check(&home, &repo, &[]).status.code(), Some(3));
    assert!(!passed(&home, &repo));

    checks(&home, "echo two > code.rs");
    let out = check(&home, &repo, &[]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("changed while it was checked"));
    assert!(!passed(&home, &repo));
}

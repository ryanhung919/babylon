//! The end-to-end runs of `just e2e`: a project made with the machine's own
//! tools and GitHub, and judged as a contributor would.

use std::path::Path;
use std::process::Output;

use crate::machine::Machine;
use crate::overlays::{fails, said, succeeds};

/// The recipe's `PATH`, behind stand-ins for the installers: a tool that is
/// missing on the machine fails the test and installs nothing.
fn path(machine: &Machine) -> String {
    for program in ["curl", "brew", "sudo"] {
        machine.stand_in(
            &format!("no-installer/{program}"),
            &format!("echo \"{program} $*\" >> \"$HOME/installers\"; exit 9"),
        );
    }
    let recipe = std::env::var("PATH").expect("a PATH");
    let first = machine.home.join("no-installer");
    format!("{}:{recipe}", first.display())
}

#[test]
#[ignore = "slow and needs the network: `just e2e` runs it"]
fn a_python_project_is_complete_checked_and_committed() {
    let machine = Machine::new();
    let path = path(&machine);
    is_complete_checked_and_committed(&machine, &path, &["--python"], crate::overlays::FILES);
}

#[test]
#[ignore = "slow and needs the network: `just e2e` runs it"]
fn a_typescript_project_is_complete_checked_and_committed() {
    let (machine, _) = Machine::with_node();
    let path = path(&machine);
    is_complete_checked_and_committed(&machine, &path, &["--typescript"], crate::typescript::FILES);
}

#[test]
#[ignore = "slow and needs the network: `just e2e` runs it"]
fn a_nextjs_project_is_complete_checked_and_committed() {
    let (machine, _) = Machine::with_node();
    let path = path(&machine);
    let flags = ["--typescript", "--nextjs"];
    is_complete_checked_and_committed(&machine, &path, &flags, crate::nextjs::FILES);
}

#[test]
#[ignore = "slow and needs the network: `just e2e` runs it"]
fn a_fastapi_project_is_complete_checked_and_committed() {
    let machine = Machine::new();
    let path = path(&machine);
    is_complete_checked_and_committed(
        &machine,
        &path,
        &["--python", "--fastapi"],
        crate::fastapi::FILES,
    );
}

/// The latest stable release is Babylon's own Rust here, which is installed.
#[test]
#[ignore = "slow and needs the network: `just e2e` runs it"]
fn a_rust_project_is_complete_checked_and_committed() {
    let machine = Machine::new();
    let path = path(&machine);
    machine.stand_in_for_rust_downloads("no-installer");
    is_complete_checked_and_committed(&machine, &path, &["--rust"], crate::rust::FILES);
}

/// Rust's own channel file is read, and nothing is installed or created.
#[test]
#[ignore = "slow and needs the network: `just e2e` runs it"]
fn the_rust_that_is_asked_for_is_the_latest_stable_release() {
    let machine = Machine::new();
    let path = path(&machine);
    machine.stand_in("no-installer/curl", "exec /usr/bin/curl \"$@\"");
    machine.stand_in("no-installer/rustup", "echo \"$*\" > \"$HOME/log\"; exit 9");
    let url = "https://static.rust-lang.org/dist/channel-rust-stable.toml";
    let file = machine.in_project(machine.home.path(), "/usr/bin/curl", &["-sSfL", url]);
    let file = String::from_utf8(file.stdout).expect("UTF-8");
    let (_, latest) = file
        .split_once("[pkg.rust]\nversion = \"")
        .expect("the version");
    let latest = latest.split(' ').next().expect("a version");

    let out = machine.babylon_with(&path, &["init", "demo", "--rust", "--local"]);

    assert_eq!(out.code, Some(1), "{out:?}");
    let asked = machine.home.read("log");
    let install = format!("toolchain install {latest} ");
    assert!(asked.starts_with(&install), "{asked}");
    assert!(!machine.home.join("Projects/demo").exists());
}

#[track_caller]
fn is_complete_checked_and_committed(machine: &Machine, path: &str, flags: &[&str], files: &str) {
    let run = |program: &str, args: &[&str]| -> Output {
        machine.run_in(Path::new(&machine.demo()), path, &[], program, args)
    };

    let out = machine
        .prepared(path, &[&["init", "demo", "--local"], flags].concat())
        // GitHub itself, not the test's stand-in for it.
        .env("GIT_CONFIG_COUNT", "0")
        .run();

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(out.stdout, format!("created demo\t{}\n", machine.demo()));
    assert!(!machine.home.join("installers").exists());

    // The files, and the first commit on `main`, which holds them all.
    assert_eq!(
        machine.git_says(&["ls-tree", "-r", "--name-only", "main"]),
        files
    );
    assert_eq!(
        machine.git_says(&["log", "main", "--format=%s|%an <%ae>"]),
        "chore: scaffold the project|Test <test@example.com>"
    );
    assert_eq!(
        machine.git_says(&["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");

    let check = run("just", &["check"]);
    succeeds(&check);
    assert!(said(&check).contains("1 passed"), "{}", said(&check));

    // The hooks are active.
    machine.home.write("Projects/demo/notes.txt", "notes\n");
    succeeds(&run("git", &["add", "--all"]));
    let commit = |message: &str| run("git", &["commit", "--message", message]);
    fails(&commit("Added notes"), "is not a Conventional Commit");
    fails(
        &commit("docs: add notes\n\nCo-Authored-By: Claude <noreply@anthropic.com>"),
        "credits an AI",
    );
    succeeds(&commit(
        "docs: add notes\n\nCo-Authored-By: Ada <ada@example.com>",
    ));
    assert_eq!(
        machine.git_says(&["log", "--format=%s"]),
        "docs: add notes\nchore: scaffold the project"
    );
}

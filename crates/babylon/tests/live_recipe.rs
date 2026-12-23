//! `just live [provider]` (`scripts/live.sh`): which providers' live cases
//! it runs, on which versions, run against stand-in `claude`, `codex` and
//! `cargo` on `PATH`. No real provider is started.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use support::Home;

/// Writes an executable stand-in named `name` into `bin`.
fn stand_in(bin: &Path, name: &str, body: &str) {
    let path = bin.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write the stand-in");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("make it executable");
}

/// Runs the script in the home, which is no repository, with `args`, a `PATH` of `bin` and the system's
/// folders, and `env`. The stand-in `cargo` writes its arguments and the
/// two version variables to `cargo.log` in the home.
fn live(home: &Home, bin: &Path, args: &[&str], env: &[(&str, &str)]) -> (Output, String) {
    live_in(home.path(), home, bin, args, env)
}

/// The same, in the folder `dir`.
fn live_in(
    dir: &Path,
    home: &Home,
    bin: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> (Output, String) {
    let log = home.join("cargo.log");
    let _ = fs::remove_file(&log);
    stand_in(
        bin,
        "cargo",
        &format!(
            "printf '%s\\n' \"$*\" \"claude=${{BABYLON_LIVE_CLAUDE_VERSION:-unset}}\" \
             \"codex=${{BABYLON_LIVE_CODEX_VERSION:-unset}}\" > '{}'\n",
            log.display()
        ),
    );
    let out = Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/live.sh"))
        .args(args)
        .current_dir(dir)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HOME", home.path())
        .envs(env.iter().copied())
        .output()
        .expect("run scripts/live.sh");
    (out, fs::read_to_string(log).unwrap_or_default())
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

const NEXTEST: &str = "nextest run --color never -p babylon --locked --test live --run-ignored only \
                       --no-fail-fast --success-output immediate --failure-output immediate -E";

#[test]
fn every_installed_provider_runs_on_the_version_it_reports() {
    let home = Home::new();
    let bin = home.folder("bin");
    stand_in(&bin, "claude", "echo '2.1.353 (Claude Code)'\n");
    stand_in(&bin, "codex", "echo 'codex-cli 0.179.0'\n");

    let (out, cargo) = live(&home, &bin, &[], &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        stdout(&out),
        "live suite: Claude Code 2.1.353\nlive suite: Codex 0.179.0\n"
    );
    assert_eq!(
        cargo,
        format!("{NEXTEST} test(/^claude::/) | test(/^codex::/)\nclaude=2.1.353\ncodex=0.179.0\n")
    );
}

#[test]
fn a_named_provider_runs_alone_on_the_version_it_was_given() {
    let home = Home::new();
    let bin = home.folder("bin");
    stand_in(&bin, "claude", "echo '2.1.353 (Claude Code)'\n");
    stand_in(&bin, "codex", "exit 1\n");

    let (out, cargo) = live(
        &home,
        &bin,
        &["codex"],
        &[("BABYLON_LIVE_CODEX_VERSION", "0.180.0")],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "live suite: Codex 0.180.0\n");
    assert_eq!(
        cargo,
        format!("{NEXTEST} test(/^codex::/)\nclaude=unset\ncodex=0.180.0\n")
    );
}

#[test]
fn a_provider_that_is_not_installed_is_skipped_with_one_line() {
    let home = Home::new();
    let bin = home.folder("bin");
    stand_in(&bin, "claude", "echo '2.1.353 (Claude Code)'\n");

    let (out, cargo) = live(&home, &bin, &[], &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        stdout(&out),
        "live suite: Claude Code 2.1.353\nlive suite: Codex is not installed (no `codex` on PATH); \
         its cases are skipped\n"
    );
    assert_eq!(
        cargo,
        format!("{NEXTEST} test(/^claude::/)\nclaude=2.1.353\ncodex=unset\n")
    );

    // Named, it is a failure: upkeep must not read a run of no case as a
    // pass.
    let (out, cargo) = live(&home, &bin, &["codex"], &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(stdout(&out), "");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "error: Codex is not installed (no `codex` on PATH), so none of its cases ran\n"
    );
    assert_eq!(cargo, "", "nothing is left to run");
}

#[test]
fn a_provider_name_that_is_not_one_is_refused() {
    let home = Home::new();
    let bin = home.folder("bin");
    let (out, cargo) = live(&home, &bin, &["gemini"], &[]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "error: no provider is named `gemini`; name claude or codex, or none for every \
         installed one\n"
    );
    assert_eq!(cargo, "");
}

/// The health check compares the build with the main checkout, so on
/// another commit its cases would fail whatever the build does.
#[test]
fn a_worktree_on_another_commit_than_the_main_checkout_starts_no_case() {
    let home = Home::new();
    let bin = home.folder("bin");
    stand_in(&bin, "claude", "echo '2.1.353 (Claude Code)'\n");
    let main = home.git_repo("repo");
    home.write("repo/code.rs", "one\n");
    home.commit_all(&main);
    home.git(
        &main,
        ["worktree", "add", "--quiet", "--detach", "../other"],
    );
    let other = home.join("other");

    let (out, cargo) = live_in(&other, &home, &bin, &["claude"], &[]);
    assert!(out.status.success(), "{out:?}");
    assert_ne!(cargo, "", "the same commit is tested from anywhere");

    home.write("other/code.rs", "two\n");
    home.commit_all(&other);
    let (out, cargo) = live_in(&other, &home, &bin, &["claude"], &[]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        said.contains(&format!("the main checkout, {}, at ", main.display())),
        "{said}"
    );
    assert_eq!(cargo, "");
    // `just live` asks this before it builds.
    let (out, _) = live_in(&other, &home, &bin, &[], &[("BABYLON_LIVE_WHERE", "1")]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let (out, cargo) = live_in(&main, &home, &bin, &[], &[("BABYLON_LIVE_WHERE", "1")]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(cargo, "", "it only asks");

    let (out, _) = live_in(&main, &home, &bin, &["claude"], &[]);
    assert!(out.status.success(), "{out:?}");
}

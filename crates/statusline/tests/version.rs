//! Runs the built `statusline` binary as a separate process and checks what it
//! prints and how it exits.

use std::process::Command;

fn statusline() -> Command {
    Command::new(env!("CARGO_BIN_EXE_statusline"))
}

#[test]
fn version_flag_prints_the_version() {
    let output = statusline()
        .arg("--version")
        .output()
        .expect("statusline runs");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "statusline 0.1.0\n"
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

#[test]
fn unknown_argument_is_a_usage_error() {
    let output = statusline()
        .arg("--no-such-flag")
        .output()
        .expect("statusline runs");

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "usage: statusline claude | statusline codex | statusline --version\n"
    );
}

#[test]
fn no_argument_is_a_usage_error() {
    let output = statusline().output().expect("statusline runs");

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "usage: statusline claude | statusline codex | statusline --version\n"
    );
}

#[test]
fn statusline_does_not_depend_on_the_babylon_crate() {
    // A broken harness build must not break the statusline (ADR 0013).
    let manifest = include_str!("../Cargo.toml");
    let dependencies = manifest
        .split("[dependencies]")
        .nth(1)
        .expect("the manifest has a [dependencies] table");
    let dependencies = dependencies.split("\n[").next().unwrap_or_default();
    let names: Vec<&str> = dependencies
        .lines()
        .filter_map(|line| line.split(['.', '=', ' ']).next())
        .filter(|name| !name.is_empty() && !name.starts_with('#'))
        .collect();
    assert_eq!(
        names,
        ["babylon-shared", "jiff", "serde_json", "unicode-width"]
    );
}

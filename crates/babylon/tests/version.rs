//! Runs the built `babylon` binary as a separate process and checks what it
//! prints and how it exits.

use std::process::Command;

fn babylon() -> Command {
    Command::new(env!("CARGO_BIN_EXE_babylon"))
}

#[test]
fn version_flag_prints_the_version() {
    let output = babylon().arg("--version").output().expect("babylon runs");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "babylon 0.1.0\n");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

#[test]
fn unknown_argument_is_a_usage_error() {
    let output = babylon()
        .arg("--no-such-flag")
        .output()
        .expect("babylon runs");

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "usage: babylon --version\n"
    );
}

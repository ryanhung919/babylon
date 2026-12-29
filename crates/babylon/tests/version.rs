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
fn asking_for_help_prints_the_commands_and_succeeds() {
    for spelling in ["--help", "-h", "help"] {
        let output = babylon().arg(spelling).output().expect("babylon runs");

        assert_eq!(output.status.code(), Some(0), "{spelling}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.starts_with("usage: babylon <command>\n"), "{stdout}");
        assert!(stdout.contains("\n  doctor [--json] "), "{stdout}");
        assert!(stdout.ends_with("standard input\n"), "{stdout}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    }
}

#[test]
fn unknown_argument_is_a_usage_error() {
    let output = babylon()
        .arg("--no-such-flag")
        .output()
        .expect("babylon runs");

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    // The first line names the problem; the usage text follows it.
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("babylon: unknown command `--no-such-flag`\nusage: babylon <command>\n"),
        "{stderr}"
    );
}

#[test]
fn no_command_is_a_usage_error() {
    let output = babylon().output().expect("babylon runs");

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("babylon: no command given\nusage: babylon <command>\n"),
        "{stderr}"
    );
}

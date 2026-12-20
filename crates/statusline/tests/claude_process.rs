//! Runs the built `statusline claude` as Claude Code does: a payload on
//! standard input, two lines on standard output, exit status 0.

use std::io::Write;
use std::process::{Command, Output, Stdio};

const FULL: &str = include_str!("fixtures/claude-code/2.1.353/full.json");

/// Runs `statusline claude` with `input` on standard input, `tz` as the
/// `TZ` environment variable and no `COLUMNS`.
fn statusline_claude(input: &str, tz: &str) -> Output {
    statusline_claude_with(input, tz, None)
}

/// As [`statusline_claude`], with `COLUMNS` set to `columns` if given.
fn statusline_claude_with(input: &str, tz: &str, columns: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_statusline"));
    // The terminal running the tests may have exported its own width.
    command.env_remove("COLUMNS");
    if let Some(columns) = columns {
        command.env("COLUMNS", columns);
    }
    let mut child = command
        .arg("claude")
        .env("TZ", tz)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("statusline starts");
    child
        .stdin
        .take()
        .expect("standard input is piped")
        .write_all(input.as_bytes())
        .expect("payload is written");
    child.wait_with_output().expect("statusline finishes")
}

#[test]
fn a_fixture_prints_two_lines_and_exits_0() {
    let output = statusline_claude(FULL, "UTC");

    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{stdout}");
    assert_eq!(lines[0], "Opus 5.5 │ Medium │ capture-remote");
    // The rest of line 2 depends on the time this runs.
    assert!(lines[1].starts_with("ctx 89% │ "), "{stdout}");
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

#[test]
fn garbage_prints_placeholders_and_exits_0() {
    let output = statusline_claude("not json \u{1b}[31m at all", "UTC");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "—\nctx — │ — │ — │ cache —\n"
    );
}

#[test]
fn empty_input_prints_placeholders_and_exits_0() {
    let output = statusline_claude("", "UTC");

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "—\nctx — │ — │ — │ cache —\n"
    );
}

#[test]
fn reset_times_follow_the_tz_environment_variable() {
    // 2100-01-01 00:00 UTC, a Friday: far enough ahead never to have passed.
    let payload =
        r#"{"rate_limits": {"five_hour": {"used_percentage": 15, "resets_at": 4102444800}}}"#;

    let utc = statusline_claude(payload, "UTC");
    let tokyo = statusline_claude(payload, "Asia/Tokyo");
    let new_york = statusline_claude(payload, "America/New_York");

    // The time left depends on the time this runs; the reset time does not.
    let line_2_ending = |output: &Output| {
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let (_, ending) = stdout.split_once(" · ").expect("a reset time");
        ending.to_owned()
    };
    assert_eq!(line_2_ending(&utc), "Fri 00:00 │ — │ cache —\n");
    assert_eq!(line_2_ending(&tokyo), "Fri 09:00 │ — │ cache —\n");
    assert_eq!(line_2_ending(&new_york), "Thu 19:00 │ — │ cache —\n");
}

#[test]
fn width_comes_from_the_columns_environment_variable() {
    let payload = r#"{
        "model": {"display_name": "Opus 5.5"},
        "effort": {"level": "medium"},
        "workspace": {"repo": {"name": "capture-remote"}}
    }"#;

    let full = statusline_claude_with(payload, "UTC", None);
    let narrow = statusline_claude_with(payload, "UTC", Some("25"));

    assert_eq!(
        String::from_utf8_lossy(&full.stdout),
        "Opus 5.5 │ Medium │ capture-remote\nctx — │ — │ — │ cache —\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&narrow.stdout),
        "Opus 5.5 │ capture-remote\nctx — │ — │ — │ cache —\n"
    );
}

#[test]
fn an_extra_argument_after_claude_is_a_usage_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_statusline"))
        .args(["claude", "extra"])
        .stdin(Stdio::null())
        .output()
        .expect("statusline runs");

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "usage: statusline claude | statusline codex | statusline --version\n"
    );
}

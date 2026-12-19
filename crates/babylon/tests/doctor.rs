//! `babylon doctor` and the session-start health notice (ADR 0016): one set
//! of checks; `doctor` runs them all, session start only the cheap ones.
//!
//! `Home::babylon` clears the environment, `PATH` included, so every test
//! sets `PATH` to a folder of stand-in programs it made: the real `claude`
//! or `cargo` can never answer.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use support::{Home, Outcome};

const REGISTRY: &str = "projects_root = \"~/Projects\"\n";

/// The tools `doctor` looks for besides `claude`, written out by hand.
const TOOLS: &[&str] = &[
    "git",
    "just",
    "rustup",
    "cargo",
    "cargo-nextest",
    "lefthook",
    "hyperfine",
];

const DEADLINE: Duration = Duration::from_secs(30);

/// A healthy home: Babylon installed, its hooks registered, the registry
/// valid, the checkout's last verified Claude Code version 2.1.352, and a
/// stand-in folder holding every tool and a `claude` that is 2.1.352.
fn healthy() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    home.write(
        "Projects/babylon/config/claude-code-verified.txt",
        "# a comment\n2.1.352\n",
    );
    home.healthy_install(&checkout);
    home.git_repo("Projects/dragunov");
    for tool in TOOLS {
        stub(&home, tool, "exit 0");
    }
    stub(&home, "claude", "echo '2.1.352 (Claude Code)'");
    (home, checkout)
}

/// A stand-in program `name` in `~/stubs` running the shell `body`.
fn stub(home: &Home, name: &str, body: &str) {
    let path = home.write(&format!("stubs/{name}"), &format!("#!/bin/sh\n{body}\n"));
    home.set_mode(&format!("stubs/{name}"), 0o755);
    drop(path);
}

fn doctor(home: &Home, args: &[&str]) -> Outcome {
    let mut all = vec!["doctor"];
    all.extend_from_slice(args);
    home.babylon(all)
        .env("PATH", home.join("stubs"))
        .run_within(DEADLINE)
}

/// The session-start hook, in a project, with the same `PATH`.
fn session_start(home: &Home, cwd: &Path) -> Outcome {
    let payload = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude-code/2.1.352/session-start.json"
    ))
    .expect("read fixture")
    .replace("{CWD}", cwd.to_str().expect("UTF-8"))
    .replace("{HOME}", home.path().to_str().expect("UTF-8"));
    home.babylon(["hook"])
        .env("PATH", home.join("stubs"))
        .stdin(payload)
        .run_within(DEADLINE)
}

/// The text `doctor` printed for the check `name`: its status line and the
/// lines under it.
fn section(out: &Outcome, name: &str) -> String {
    let mut lines = out
        .stdout
        .lines()
        .skip_while(|line| !line.ends_with(&format!("  {name}")));
    let mut text = lines.next().unwrap_or_default().to_string();
    for line in lines.take_while(|line| line.starts_with("      ")) {
        text.push('\n');
        text.push_str(line);
    }
    text
}

#[track_caller]
fn assert_fails(out: &Outcome, name: &str, needles: &[&str]) {
    assert_eq!(out.code, Some(1), "{out:?}");
    let text = section(out, name);
    assert!(
        text.starts_with("FAIL"),
        "{name} did not fail: {}",
        out.stdout
    );
    for needle in needles {
        assert!(text.contains(needle), "{name} lacks {needle:?}: {text}");
    }
}

#[track_caller]
fn assert_session_start_silent(home: &Home) {
    let out = session_start(home, &home.join("Projects/dragunov"));
    assert_eq!(
        (out.code, out.stdout.as_str(), out.stderr.as_str()),
        (Some(0), "", "")
    );
}

#[test]
fn a_healthy_installation_passes_every_check_and_session_start_says_nothing() {
    let (home, _) = healthy();

    let out = doctor(&home, &[]);

    assert_eq!(
        out.stdout,
        "ok    install-record\nok    symlinks\nok    hooks\nok    registry\n\
         ok    installed-build\nok    project-settings\nok    tools\n\
         ok    claude-code-version\nhealthy: all 8 checks passed\n"
    );
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    let json: Value = serde_json::from_str(&doctor(&home, &["--json"]).stdout).expect("JSON");
    assert_eq!(json["healthy"], true);
    assert_eq!(json["checks"].as_array().map(Vec::len), Some(8));
    assert_session_start_silent(&home);
}

#[test]
fn an_unknown_argument_is_a_usage_error() {
    let (home, _) = healthy();
    assert_eq!(doctor(&home, &["--fix"]).code, Some(2));
}

#[test]
fn not_installed_is_reported_without_advice_to_set_the_development_override() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    fs::create_dir_all(home.join("stubs")).expect("stubs");

    let out = home
        .babylon(["doctor"])
        .env("PATH", home.join("stubs"))
        .dev_override(&checkout)
        .run_within(DEADLINE);

    assert_fails(
        &out,
        "install-record",
        &["Babylon is not installed", "just install"],
    );
    // The development override found the checkout, so its registry is read.
    assert!(
        section(&out, "registry").starts_with("ok"),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("BABYLON_ROOT"), "{}", out.stdout);
}

#[test]
fn hook_registrations_missing_repeated_misshapen_or_in_another_spelling_fail_hooks() {
    let (home, checkout) = healthy();
    let absolute = format!("{}/.local/bin/babylon hook", home.path().display());
    home.claude_settings(&format!(
        r#"{{"hooks": {{
          "PreToolUse": [
            {{"matcher": "*", "hooks": [{{"type": "command", "command": "~/.local/bin/babylon hook", "timeout": 5, "onFailure": "block"}}]}},
            {{"matcher": "*", "hooks": [{{"type": "command", "command": "~/.local/bin/babylon hook", "timeout": 5, "onFailure": "block"}}]}}
          ],
          "Stop": [{{"hooks": [{{"type": "command", "command": "{absolute}"}}]}}]
        }}}}"#
    ));

    let out = doctor(&home, &[]);

    assert_fails(
        &out,
        "hooks",
        &[
            "registers Babylon's `PreToolUse` hook 2 times",
            "has no Babylon hook entry for `SessionStart`",
            &format!("runs Babylon's hook for `Stop` as `{absolute}`"),
            "delete that handler",
            &format!("cd {} && just install", checkout.display()),
        ],
    );

    // A managed entry whose shape differs from the hook table.
    home.claude_settings(&support::MANAGED_HOOKS.replace(", \"onFailure\": \"block\"", ""));
    assert_fails(
        &doctor(&home, &[]),
        "hooks",
        &["`PreToolUse` hook with another matcher"],
    );

    // Session start sees it too, in one line.
    let start = session_start(&home, &home.join("Projects/dragunov"));
    assert_eq!((start.code, start.stderr.as_str()), (Some(0), ""));
    let notice: Value = serde_json::from_str(&start.stdout).expect("one JSON line");
    let context = notice["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext");
    assert!(
        context.starts_with("Babylon is unhealthy (hooks): ")
            && context
                .ends_with("`~/.local/bin/babylon doctor` says what is wrong and what fixes it."),
        "{context}"
    );
    assert_eq!(
        notice["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    assert_eq!(start.stdout.lines().count(), 1);
}

#[test]
fn a_project_registering_the_hook_again_fails_doctor_but_not_session_start() {
    let (home, _) = healthy();
    let shared = home.write(
        "Projects/dragunov/.claude/settings.json",
        r#"{"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "~/.local/bin/babylon hook"}]}]}}"#,
    );

    assert_fails(
        &doctor(&home, &[]),
        "project-settings",
        &[
            &format!(
                "{} also registers Babylon's hook (SessionStart)",
                shared.display()
            ),
            "delete Babylon's hook entries from",
        ],
    );
    assert_session_start_silent(&home);
}

#[test]
fn missing_tools_and_an_unverified_claude_code_fail_doctor_but_not_session_start() {
    let (home, _) = healthy();
    fs::remove_file(home.join("stubs/lefthook")).expect("remove lefthook");
    fs::remove_file(home.join("stubs/just")).expect("remove just");
    stub(&home, "claude", "echo '2.1.400 (Claude Code)'");

    let out = doctor(&home, &[]);

    assert_fails(
        &out,
        "tools",
        &[
            "just, lefthook",
            "only the owner can act: install just",
            "just setup",
        ],
    );
    assert_fails(
        &out,
        "claude-code-version",
        &[
            "Claude Code 2.1.400 is installed, and Babylon was last verified against 2.1.352",
            "only the owner can act",
        ],
    );
    assert_session_start_silent(&home);

    fs::remove_file(home.join("stubs/claude")).expect("remove claude");
    assert_fails(
        &doctor(&home, &[]),
        "claude-code-version",
        &["is not on PATH"],
    );
}

#[test]
fn broken_symlinks_fail() {
    let (home, _) = healthy();
    fs::remove_file(home.join(".local/bin/statusline")).expect("remove statusline");

    assert_fails(
        &doctor(&home, &[]),
        "symlinks",
        &["statusline does not lead to the statusline of release"],
    );
}

#[test]
fn a_newer_build_in_the_checkout_than_the_installed_one_fails_installed_build() {
    let (home, checkout) = healthy();
    // Written after the install, so newer, and not the installed bytes.
    std::thread::sleep(Duration::from_millis(20));
    home.write("Projects/babylon/target/release/babylon", "a newer build\n");

    let out = doctor(&home, &[]);

    assert_fails(
        &out,
        "installed-build",
        &[
            "is older than the build in the checkout",
            &format!("cd {} && just install", checkout.display()),
        ],
    );
    let json: Value = serde_json::from_str(&doctor(&home, &["--json"]).stdout).expect("JSON");
    assert_eq!(json["healthy"], false);
    let check = &json["checks"][4];
    assert_eq!(
        (&check["name"], &check["passed"]),
        (&"installed-build".into(), &false.into())
    );
    assert!(
        check["problems"][0]["fix"]
            .as_str()
            .is_some_and(|fix| fix.contains("just install"))
    );
}

#[test]
fn degraded_mode_fails_registry() {
    let (home, checkout) = healthy();
    // A hook run from the installed release writes the first snapshot.
    let read = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude-code/2.1.352/pre-tool-use-read.json"
    ))
    .expect("fixture")
    .replace(
        "{CWD}",
        home.join("Projects/dragunov").to_str().expect("UTF-8"),
    )
    .replace("{HOME}", home.path().to_str().expect("UTF-8"));
    let first = home
        .installed_babylon(["hook"])
        .stdin(read)
        .run_within(DEADLINE);
    assert_eq!(first.code, Some(0), "{first:?}");
    home.registry(&checkout, "projects_root = [not toml\n");

    assert_fails(
        &doctor(&home, &[]),
        "registry",
        &["degraded mode", "last-known-good snapshot", "repair"],
    );
}

//! `babylon hook claude`: Claude Code's payload in on standard input, a silent
//! answer out, with scope decided first and failures closed for enforcement
//! events and open for lifecycle events (ADR 0005, 0011).
//!
//! Payloads come from `tests/fixtures/claude-code/`, recorded from a real
//! Claude Code session. Every run has a deadline, so a hang fails the test
//! instead of stalling the suite.
//!
//! This file holds the shared helpers and Claude Code's tests; `codex.rs`
//! holds `babylon hook codex`'s, on Codex's recorded payloads.

// The shared harness lives beside this folder, in tests/support/.
#[path = "../support/mod.rs"]
mod support;

mod agent_state;
mod codex;
mod concurrency;
mod gate;
mod project_index;
mod targets;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{Home, Outcome};

/// The Claude Code version the fixtures were recorded from.
const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-code/2.1.352"
);

/// Every recorded payload, by file name without `.json`.
const ALL_FIXTURES: &[&str] = &[
    "session-start",
    "pre-tool-use-read",
    "pre-tool-use-write",
    "pre-tool-use-edit",
    "pre-tool-use-notebook-edit",
    "pre-tool-use-glob",
    "pre-tool-use-grep",
    "pre-tool-use-bash",
    "pre-tool-use-mcp",
    "pre-tool-use-unknown-tool",
];

/// The recorded `PreToolUse` payloads, one per tool kind.
const TOOL_FIXTURES: &[&str] = &[
    "pre-tool-use-read",
    "pre-tool-use-write",
    "pre-tool-use-edit",
    "pre-tool-use-notebook-edit",
    "pre-tool-use-glob",
    "pre-tool-use-grep",
    "pre-tool-use-bash",
    "pre-tool-use-mcp",
    "pre-tool-use-unknown-tool",
];

/// Generous next to the 5-second hook timeout, because tests run debug
/// builds on a loaded machine. It only has to catch a hang.
const DEADLINE: Duration = Duration::from_secs(30);

const REGISTRY: &str = r#"
projects_root = "~/Projects"
ignore = ["dragunov-archive"]

[[project]]
id = "nodal"
path = "~/SMU/x-men"
"#;

/// A home where Babylon is installed: the install record names the checkout
/// at `~/Projects/babylon`, which holds [`REGISTRY`]. `dragunov` is a
/// project under the projects root, `nodal` a listed one outside it,
/// `~/Projects/scratch` a greenfield directory and `~/Elsewhere/unrelated` a
/// repository that is no project.
fn installed() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    home.healthy_install(&checkout);
    home.git_repo("Projects/dragunov");
    home.write("Projects/dragunov/package.json", "{}\n");
    home.git_repo("SMU/x-men");
    home.folder("Projects/scratch");
    home.git_repo("Elsewhere/unrelated");
    (home, checkout)
}

/// The recorded payload `name`, with its working directory (and the paths
/// recorded inside it) moved to `cwd`.
fn fixture(home: &Home, name: &str, cwd: &Path) -> String {
    let text = fs::read_to_string(format!("{FIXTURES}/{name}.json")).expect("read fixture");
    text.replace("{CWD}", cwd.to_str().expect("UTF-8 path"))
        .replace("{HOME}", home.path().to_str().expect("UTF-8 path"))
}

/// The recorded payload `name` as JSON, to change one field.
fn fixture_json(home: &Home, name: &str, cwd: &Path) -> Value {
    serde_json::from_str(&fixture(home, name, cwd)).expect("fixture is JSON")
}

/// Runs `babylon hook claude`, the command Claude Code's managed hook
/// entries run, with `payload` on standard input.
fn hook(home: &Home, payload: impl Into<Vec<u8>>) -> Outcome {
    home.babylon(["hook", "claude"])
        .stdin(payload)
        .run_within(DEADLINE)
}

/// Exit status 0 with nothing on standard output or standard error: no
/// objection, and nothing for Claude to show.
#[track_caller]
fn assert_silent(out: &Outcome, case: &str) {
    assert_eq!(out.stdout, "", "{case}: stdout");
    assert_eq!(out.stderr, "", "{case}: stderr");
    assert_eq!(out.code, Some(0), "{case}: exit status");
}

/// A non-zero exit, which blocks an enforcement event, with a reason on
/// standard error and nothing on standard output.
#[track_caller]
fn assert_blocks(out: &Outcome, case: &str) {
    assert_eq!(out.stdout, "", "{case}: stdout");
    assert!(!out.stderr.is_empty(), "{case}: no reason on stderr");
    assert_eq!(out.code, Some(2), "{case}: exit status");
}

// Scope.

#[test]
fn every_recorded_payload_outside_any_project_exits_0_with_no_output() {
    let (home, _) = installed();
    let unrelated = home.join("Elsewhere/unrelated");

    for name in ALL_FIXTURES {
        let out = hook(&home, fixture(&home, name, &unrelated)).without_index();
        assert_silent(&out, name);
    }
}

#[test]
fn every_recorded_payload_in_a_project_or_greenfield_directory_is_allowed_with_no_output() {
    let (home, _) = installed();

    for dir in ["Projects/dragunov", "SMU/x-men", "Projects/scratch"] {
        let cwd = home.join(dir);
        for name in ALL_FIXTURES {
            let out = hook(&home, fixture(&home, name, &cwd)).without_index();
            assert_silent(&out, &format!("{name} in {dir}"));
        }
    }
}

#[test]
fn a_file_tool_naming_a_project_from_an_unrelated_directory_is_allowed_with_no_output() {
    let (home, _) = installed();
    let mut payload = fixture_json(
        &home,
        "pre-tool-use-write",
        &home.join("Elsewhere/unrelated"),
    );
    payload["tool_input"]["file_path"] = json!(home.join("Projects/dragunov/new.txt"));

    let out = hook(&home, payload.to_string());

    assert_silent(&out, "write into a project");
}

#[test]
fn a_search_without_a_path_and_a_relative_file_path_are_answered() {
    let (home, _) = installed();
    let cwd = home.join("Projects/dragunov");
    let mut glob = fixture_json(&home, "pre-tool-use-glob", &cwd);
    glob["tool_input"]
        .as_object_mut()
        .expect("object")
        .remove("path");
    let mut read = fixture_json(
        &home,
        "pre-tool-use-read",
        &home.join("Elsewhere/unrelated"),
    );
    read["tool_input"]["file_path"] = json!("../../Projects/dragunov/a.txt");

    assert_silent(&hook(&home, glob.to_string()), "glob without a path");
    assert_silent(&hook(&home, read.to_string()), "relative file path");
}

/// ADR 0009: the canonical checkout is in scope even outside the projects
/// root and unlisted. Nothing a hook does yet depends on scope, so this only
/// shows such a checkout and its worktrees are answered; the resolver's
/// unit tests show they are in scope.
#[test]
fn the_canonical_checkout_outside_the_root_and_its_worktrees_are_answered() {
    let home = Home::new();
    let checkout = home.git_repo("Dev/babylon");
    home.registry(&checkout, REGISTRY);
    home.healthy_install(&checkout);
    let worktree = home.worktree(&checkout, "Trees/babylon-wt");

    for cwd in [&checkout, &worktree] {
        for name in ALL_FIXTURES {
            let out = hook(&home, fixture(&home, name, cwd));
            assert_silent(&out, &format!("{name} in {}", cwd.display()));
        }
    }
}

// The install record, never the development override (ADR 0009).

#[test]
fn without_an_install_record_an_enforcement_event_blocks_and_a_lifecycle_event_stays_silent() {
    let home = Home::new();
    let cwd = home.folder("anywhere");
    let h = home.path().display();
    // No advice to set the development override: hooks never honour it.
    let reason = format!(
        "babylon hook: Babylon blocked this operation because its hook failed: \
         cannot tell whether this operation is in a project: \
         Babylon is not installed: there is no install record at \
         {h}/.local/state/babylon/install.toml.\n"
    );

    for name in TOOL_FIXTURES {
        let out = hook(&home, fixture(&home, name, &cwd));
        assert_blocks(&out, name);
        assert_eq!(out.stderr, reason, "{name}");
    }
    // Session start says Babylon is broken, and why, and lets it start.
    let out = hook(&home, fixture(&home, "session-start", &cwd));
    assert_eq!(
        support::assert_broken_notice(&out, support::BROKEN_UNINSTALL),
        format!(
            "Babylon is broken: Babylon is not installed: there is no install record at \
             {h}/.local/state/babylon/install.toml. {}",
            support::BROKEN_UNINSTALL
        )
    );
}

#[test]
fn without_an_install_record_the_development_override_changes_nothing() {
    let (home, checkout) = installed();
    fs::remove_file(home.join(support::INSTALL_RECORD)).expect("remove the install record");
    let cwd = home.join("Projects/dragunov");

    for name in ALL_FIXTURES {
        let payload = fixture(&home, name, &cwd);
        let plain = hook(&home, payload.clone());
        let overridden = home
            .babylon(["hook", "claude"])
            .dev_override(&checkout)
            .stdin(payload)
            .run_within(DEADLINE);

        assert_eq!(overridden.code, plain.code, "{name}: exit status");
        assert_eq!(overridden.stdout, plain.stdout, "{name}: stdout");
        assert_eq!(overridden.stderr, plain.stderr, "{name}: stderr");
    }
}

#[test]
fn the_install_record_is_followed_when_the_override_names_a_checkout_with_an_invalid_registry() {
    let (home, _) = installed();
    let other = home.git_repo("Dev/babylon-copy");
    home.registry(&other, "projects_root = [not toml\n");
    let cwd = home.join("Projects/dragunov");

    for name in ALL_FIXTURES {
        let out = home
            .babylon(["hook", "claude"])
            .dev_override(&other)
            .stdin(fixture(&home, name, &cwd))
            .run_within(DEADLINE)
            .without_index();
        assert_silent(&out, name);
    }
}

#[test]
fn the_install_record_is_followed_when_its_registry_is_invalid_and_the_override_is_valid() {
    let (home, checkout) = installed();
    let other = home.git_repo("Dev/babylon-copy");
    home.registry(&other, REGISTRY);
    let broken = home.registry(&checkout, "projects_root = [not toml\n");
    let cwd = home.join("Projects/dragunov");

    let out = home
        .babylon(["hook", "claude"])
        .dev_override(&other)
        .stdin(fixture(&home, "pre-tool-use-read", &cwd))
        .run_within(DEADLINE);

    assert_blocks(&out, "read");
    assert!(
        out.stderr.contains(broken.to_str().expect("UTF-8 path")),
        "names the install record's registry: {}",
        out.stderr
    );
}

/// ADR 0009: with neither a valid registry nor a compatible snapshot (here,
/// none at all), every enforcement hook fails closed, in every directory.
/// Without a registry nothing says where the projects root is or which
/// repositories are listed, so not even an unrelated repository can be shown
/// to be outside every project. Session start is a lifecycle hook and stays
/// silent. `tests/snapshot.rs` covers the snapshot standing in.
#[test]
fn with_neither_a_valid_registry_nor_a_snapshot_every_tool_blocks_everywhere() {
    let (home, checkout) = installed();
    home.registry(&checkout, "projects_root = [not toml\n");

    for dir in [
        "Elsewhere/unrelated",
        "Projects/dragunov",
        "SMU/x-men",
        "Projects/scratch",
        "Projects/babylon",
    ] {
        let cwd = home.join(dir);
        for name in TOOL_FIXTURES {
            let out = hook(&home, fixture(&home, name, &cwd));
            assert_blocks(&out, &format!("{name} in {dir}"));
            assert!(
                out.stderr.contains("registry") && out.stderr.contains("snapshot"),
                "{name} in {dir}: {}",
                out.stderr
            );
        }
        let start = hook(&home, fixture(&home, "session-start", &cwd));
        let notice = support::assert_broken_notice(&start, support::BROKEN_UNINSTALL);
        assert!(notice.contains("snapshot"), "{dir}: {notice}");
    }
}

// Payloads that cannot be read (ADR 0005: no input may crash the hook into
// the wrong outcome).

#[test]
fn a_payload_that_is_not_a_json_object_blocks() {
    let (home, _) = installed();

    for (case, payload) in [
        ("empty", ""),
        ("only whitespace", " \n"),
        ("malformed", "{bad"),
        ("an array", "[]"),
        ("an array of fields", r#"["SessionStart", "/"]"#),
        ("null", "null"),
        ("a string", "\"PreToolUse\""),
        ("two objects", "{} {}"),
    ] {
        assert_blocks(&hook(&home, payload), case);
    }
}

#[test]
fn a_truncated_payload_blocks_because_it_names_no_event_that_can_be_trusted() {
    let (home, _) = installed();
    let cwd = home.join("Elsewhere/unrelated");

    for name in ALL_FIXTURES {
        let payload = fixture(&home, name, &cwd);
        for cut in [1, payload.len() / 2, payload.len() - 2] {
            let out = hook(&home, &payload.as_bytes()[..cut]);
            assert_blocks(&out, &format!("{name} cut at {cut}"));
        }
    }
}

#[test]
fn a_payload_that_is_not_utf8_blocks() {
    let (home, _) = installed();
    let cwd = home.join("Elsewhere/unrelated");

    for name in ["pre-tool-use-read", "session-start"] {
        let payload = fixture(&home, name, &cwd);
        // A byte that never appears in UTF-8, inside the working directory.
        let at = payload.find("Elsewhere").expect("cwd in payload");
        let mut bytes = payload.into_bytes();
        bytes.insert(at, 0xFF);
        assert_blocks(&hook(&home, bytes), name);
    }
}

/// Far beyond any pipe buffer and any payload Claude sends in practice.
const HUGE: usize = 8 * 1024 * 1024;

#[test]
fn a_huge_payload_is_read_whole() {
    let (home, _) = installed();
    let content = format!("\"content\":\"{}\"", "x".repeat(HUGE));

    for dir in ["Elsewhere/unrelated", "Projects/dragunov"] {
        let recorded = fixture(&home, "pre-tool-use-write", &home.join(dir));
        assert!(recorded.contains("\"content\":\"x\""));
        let payload = recorded.replace("\"content\":\"x\"", &content);
        assert_silent(&hook(&home, payload), dir);
    }
}

#[test]
fn a_huge_malformed_payload_blocks() {
    let (home, _) = installed();
    let start = r#"{"hook_event_name":"PreToolUse","tool_input":"#;

    for (case, payload) in [
        ("deeply nested", format!("{start}{}", "[".repeat(HUGE))),
        (
            "an endless string",
            format!("{start}\"{}", "x".repeat(HUGE)),
        ),
    ] {
        assert_blocks(&hook(&home, payload), case);
    }
}

#[test]
fn a_tool_call_missing_what_babylon_needs_blocks() {
    let (home, _) = installed();
    let cwd = home.join("Elsewhere/unrelated");
    let read = fixture_json(&home, "pre-tool-use-read", &cwd);
    let bash = fixture_json(&home, "pre-tool-use-bash", &cwd);
    let notebook = fixture_json(&home, "pre-tool-use-notebook-edit", &cwd);
    let grep = fixture_json(&home, "pre-tool-use-grep", &cwd);

    let cases: Vec<(&str, Value)> = vec![
        ("no event name", without(&read, &["hook_event_name"])),
        (
            "event name not a string",
            with(&read, "hook_event_name", json!(7)),
        ),
        ("no cwd", without(&read, &["cwd"])),
        ("null cwd", with(&read, "cwd", Value::Null)),
        (
            "relative cwd",
            with(&read, "cwd", json!("Elsewhere/unrelated")),
        ),
        ("cwd not a string", with(&read, "cwd", json!(["/"]))),
        ("no tool name", without(&read, &["tool_name"])),
        (
            "tool name not a string",
            with(&read, "tool_name", json!({})),
        ),
        ("no tool input", without(&read, &["tool_input"])),
        (
            "tool input not an object",
            with(&read, "tool_input", json!("a.txt")),
        ),
        (
            "read without file_path",
            with(&read, "tool_input", json!({})),
        ),
        (
            "file_path not a string",
            with(&read, "tool_input", json!({"file_path": 1})),
        ),
        (
            "notebook without notebook_path",
            with(&notebook, "tool_input", json!({"cell_id": "c1"})),
        ),
        (
            "grep path not a string",
            with(&grep, "tool_input", json!({"pattern": "x", "path": 1})),
        ),
        (
            "bash without command",
            with(&bash, "tool_input", json!({"description": "x"})),
        ),
    ];
    for (case, payload) in cases {
        assert_blocks(&hook(&home, payload.to_string()), case);
    }
}

#[test]
fn a_malformed_session_start_that_names_its_event_exits_0_silently() {
    let (home, _) = installed();
    let start = fixture_json(&home, "session-start", &home.join("Projects/dragunov"));

    for (case, payload) in [
        ("no cwd", without(&start, &["cwd"])),
        (
            "relative cwd",
            with(&start, "cwd", json!("Projects/dragunov")),
        ),
        ("cwd not a string", with(&start, "cwd", json!(42))),
    ] {
        assert_silent(&hook(&home, payload.to_string()), case);
    }
}

/// `payload` with its `source`, `session_id` or `agent_id` given a value
/// that cannot be used, or with no `session_id`.
fn of_the_wrong_type(payload: &Value) -> Vec<(&'static str, Value)> {
    vec![
        ("source 5", with(payload, "source", json!(5))),
        ("session_id 7", with(payload, "session_id", json!(7))),
        ("agent_id a list", with(payload, "agent_id", json!(["a"]))),
        ("no session_id", without(payload, &["session_id"])),
        (
            "session_id a path",
            with(payload, "session_id", json!("../../s")),
        ),
        ("agent_id a path", with(payload, "agent_id", json!("/a"))),
        ("agent_id empty", with(payload, "agent_id", json!(""))),
    ]
}

/// Asserts that `out` is byte for byte `expected`.
#[track_caller]
fn assert_same_answer(out: &Outcome, expected: &Outcome, case: &str) {
    assert_eq!(
        (out.code, out.stdout.as_str(), out.stderr.as_str()),
        (
            expected.code,
            expected.stdout.as_str(),
            expected.stderr.as_str()
        ),
        "{case}"
    );
}

/// Asserts the answer to a tool call whose payload is wrong as `case` says.
/// One whose agent cannot be told cannot be decided, so it is blocked,
/// wherever it is; anything else wrong is read as unknown.
#[track_caller]
fn assert_blocks_without_an_agent(out: &Outcome, case: &str) {
    if case.contains("_id") {
        assert_blocks(out, case);
    } else {
        assert_silent(out, case);
    }
}

/// A payload that does not say its agent, by a `session_id` or `agent_id`
/// that is missing, of the wrong type or not usable in a path, blocks a
/// tool call. A session start is a lifecycle event, so it still gets its
/// notice, and a `source` of the wrong type is only unknown.
#[test]
fn a_payload_that_does_not_say_its_agent_blocks_a_tool_call_only() {
    let home = Home::new();
    let start = fixture_json(&home, "session-start", &home.folder("anywhere"));
    let expected = hook(&home, start.to_string());
    support::assert_broken_notice(&expected, support::BROKEN_UNINSTALL);
    for (case, payload) in of_the_wrong_type(&start) {
        assert_same_answer(&hook(&home, payload.to_string()), &expected, case);
    }

    let (home, _) = installed();
    for dir in ["Elsewhere/unrelated", "Projects/dragunov"] {
        let read = fixture_json(&home, "pre-tool-use-read", &home.join(dir));
        for (case, payload) in of_the_wrong_type(&read) {
            assert_blocks_without_an_agent(
                &hook(&home, payload.to_string()),
                &format!("{case} in {dir}"),
            );
        }
    }
}

/// `payload`'s text with `key` sent twice, first as `first` and then as
/// `second`, which a JSON value cannot hold.
fn repeated(payload: &Value, key: &str, first: Value, second: Value) -> String {
    let rest = without(payload, &[key]).to_string();
    let rest = rest.strip_prefix('{').expect("a JSON object");
    format!("{{\"{key}\":{first},\"{key}\":{second},{rest}")
}

/// `payload` with each field read on its own (the identity fields, a
/// session start's `source` and a model request's `kind`) sent twice.
fn with_a_repeated_identity(payload: &Value) -> Vec<(&'static str, String)> {
    vec![
        (
            "two kinds",
            repeated(payload, "kind", json!("sampling"), json!("sampling")),
        ),
        (
            "two sources",
            repeated(payload, "source", json!("startup"), json!("resume")),
        ),
        (
            "two session_ids",
            repeated(payload, "session_id", json!("a"), json!("b")),
        ),
        (
            "two agent_ids",
            repeated(payload, "agent_id", json!("a"), json!("b")),
        ),
    ]
}

/// A `source` or `kind` sent twice is read as unknown, as one of the wrong
/// type is. A `session_id` or `agent_id` sent twice does not say the agent,
/// so it blocks a tool call; a session start still gets its notice. A `cwd`
/// sent twice is a payload that cannot be read.
#[test]
fn a_repeated_identity_blocks_a_tool_call_only() {
    let home = Home::new();
    let start = fixture_json(&home, "session-start", &home.folder("anywhere"));
    let expected = hook(&home, start.to_string());
    support::assert_broken_notice(&expected, support::BROKEN_UNINSTALL);
    for (case, payload) in with_a_repeated_identity(&start) {
        assert_same_answer(&hook(&home, payload), &expected, case);
    }

    let (home, _) = installed();
    for dir in ["Elsewhere/unrelated", "Projects/dragunov"] {
        let read = fixture_json(&home, "pre-tool-use-read", &home.join(dir));
        for (case, payload) in with_a_repeated_identity(&read) {
            assert_blocks_without_an_agent(&hook(&home, payload), &format!("{case} in {dir}"));
        }
        let cwd = json!(home.join(dir));
        assert_blocks(
            &hook(&home, repeated(&read, "cwd", cwd.clone(), cwd)),
            &format!("two cwds in {dir}"),
        );
    }
}

#[test]
fn an_unknown_event_exits_0_silently() {
    let (home, _) = installed();

    for payload in [
        json!({"hook_event_name": "Notification", "message": "hi"}),
        json!({"hook_event_name": "PostToolUse", "cwd": 3, "tool_name": "Read"}),
        json!({"hook_event_name": "pretooluse", "cwd": "/"}),
    ] {
        assert_silent(&hook(&home, payload.to_string()), &payload.to_string());
    }
}

/// Every payload of the contract folders, all of lifecycle events, is
/// answered with exit status 0 and nothing written, in a project, outside one, and without an install record.
#[test]
fn every_lifecycle_event_of_the_contract_exits_0_silently() {
    let (home, _) = installed();
    let bare = Home::new();
    for (provider, folder) in [
        ("claude", "claude-code/2.1.352"),
        ("codex", "codex/0.179.0"),
    ] {
        let contract = format!(
            "{}/tests/fixtures/{folder}/contract",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut names: Vec<PathBuf> = fs::read_dir(&contract)
            .expect("read the contract folder")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect();
        names.sort();
        assert!(names.len() >= 9, "{contract}");
        for path in names {
            let text = fs::read_to_string(&path).expect("read fixture");
            for (home, dir) in [
                (&home, "Projects/dragunov"),
                (&home, "Elsewhere/unrelated"),
                (&bare, "Projects/dragunov"),
            ] {
                let payload = text
                    .replace("{CWD}", home.join(dir).to_str().expect("UTF-8 path"))
                    .replace("{HOME}", home.path().to_str().expect("UTF-8 path"));
                let value: Value = serde_json::from_str(&payload).expect("a JSON fixture");
                let out = home
                    .babylon(["hook", provider])
                    .stdin(payload)
                    .run_within(DEADLINE);
                assert_silent(&out, &format!("{} in {dir}", path.display()));
                // A `kind` sent twice, read leniently, changes nothing.
                let twice = repeated(&value, "kind", json!("sampling"), json!("sampling"));
                let out = home
                    .babylon(["hook", provider])
                    .stdin(twice)
                    .run_within(DEADLINE);
                assert_silent(&out, &format!("{} with two kinds in {dir}", path.display()));
            }
        }
    }
}

// Output (ADR 0005: the whole response or nothing, and an output failure
// exits non-zero).

/// Starts `babylon` with `args` in `home`, with `payload` on standard input
/// and `stdout` as its standard output, and returns its exit status and
/// what it wrote to standard error.
fn hook_writing_to(
    home: &Home,
    args: &[&str],
    payload: &str,
    stdout: Stdio,
) -> (Option<i32>, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_babylon"))
        .env_clear()
        .env("HOME", home.path())
        .current_dir(home.path())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .expect("babylon runs");
    child
        .stdin
        .take()
        .expect("standard input is piped")
        .write_all(payload.as_bytes())
        .expect("write the payload");
    let started = Instant::now();
    while child.try_wait().expect("check on babylon").is_none() {
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            panic!("babylon did not finish within {DEADLINE:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().expect("collect babylon's output");
    (
        output.status.code(),
        String::from_utf8(output.stderr).expect("UTF-8 stderr"),
    )
}

/// A home with no install record: a session start there is due the
/// "Babylon is broken" notice, so the hook has a response to write.
fn home_due_a_notice() -> (Home, String) {
    let home = Home::new();
    let cwd = home.folder("anywhere");
    let payload = fixture(&home, "session-start", &cwd);
    // The notice is due: with a pipe to write to, it arrives.
    support::assert_broken_notice(&hook(&home, payload.clone()), support::BROKEN_UNINSTALL);
    (home, payload)
}

#[test]
fn a_notice_that_cannot_be_written_because_standard_output_is_closed_exits_1() {
    let (home, payload) = home_due_a_notice();

    // `exec >&-` closes the shell's standard output, and the hook the
    // shell then turns into starts without one.
    let out = home
        .babylon_after("exec >&-", ["hook", "claude"])
        .stdin(payload.clone())
        .run_within(DEADLINE);

    // Non-zero, so the missing answer is not taken for "nothing to say";
    // 1, not 2, because a lifecycle event never blocks.
    assert_eq!(out.code, Some(1), "{out:?}");
    assert_eq!(out.stdout, "", "{out:?}");
    assert_eq!(
        out.stderr,
        "babylon hook: cannot write the answer to standard output: it was closed when the hook \
         started\n"
    );

    // Discarding the answer on purpose is not a failure: the write works.
    let out = home
        .babylon_after("exec >/dev/null", ["hook", "claude"])
        .stdin(payload)
        .run_within(DEADLINE);
    assert_silent(&out, "standard output sent to /dev/null");
}

#[test]
fn a_notice_written_into_a_broken_pipe_exits_1() {
    let (home, payload) = home_due_a_notice();
    // A pipe nobody reads from any more: its reading end is closed before
    // the hook starts.
    let (reader, writer) = std::io::pipe().expect("a pipe");
    drop(reader);

    let (code, stderr) = hook_writing_to(&home, &["hook", "claude"], &payload, Stdio::from(writer));

    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr,
        "babylon hook: cannot write the answer to standard output: Broken pipe (os error 32)\n"
    );
}

#[test]
fn a_hook_with_nothing_to_say_does_not_mind_a_closed_standard_output() {
    let (home, _) = installed();
    let cwd = home.join("Projects/dragunov");

    for name in TOOL_FIXTURES {
        let out = home
            .babylon_after("exec >&-", ["hook", "claude"])
            .stdin(fixture(&home, name, &cwd))
            .run_within(DEADLINE);
        assert_silent(&out, name);
    }
}

/// Whether `text` is exactly one JSON document on one line.
fn is_one_json_line(text: &str) -> bool {
    let mut documents = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    matches!(documents.next(), Some(Ok(_)))
        && documents.next().is_none()
        && text.ends_with('\n')
        && text.lines().count() == 1
}

/// Whatever the payload and whatever state Babylon is in, standard output
/// holds nothing or one whole JSON document, and a document only ever
/// comes with exit status 0: never part of one, and never one from a hook
/// that failed.
#[test]
fn standard_output_is_always_empty_or_one_complete_json_document() {
    assert!(is_one_json_line("{\"a\":1}\n"));
    for partial in [
        "{\"a\":1",
        "{\"a\":1}",
        "{\"a\":1}\n{\"b\":2}\n",
        "{\"a\":\n1}\n",
        "x\n",
    ] {
        assert!(!is_one_json_line(partial), "{partial:?}");
    }

    let (healthy, checkout) = installed();
    let (broken, broken_checkout) = installed();
    broken.registry(&broken_checkout, "projects_root = [not toml\n");
    let never_installed = Home::new();
    never_installed.folder("Projects/dragunov");
    drop(checkout);

    let mut documents = 0;
    for (state, home) in [
        ("healthy", &healthy),
        ("broken registry", &broken),
        ("never installed", &never_installed),
    ] {
        let cwd = home.join("Projects/dragunov");
        let mut payloads: Vec<(String, Vec<u8>)> = ALL_FIXTURES
            .iter()
            .map(|name| (name.to_string(), fixture(home, name, &cwd).into_bytes()))
            .collect();
        let start = fixture(home, "session-start", &cwd);
        payloads.push(("truncated".to_string(), start.as_bytes()[..40].to_vec()));
        payloads.push(("empty".to_string(), Vec::new()));
        payloads.push(("not UTF-8".to_string(), vec![0xff, 0xfe, b'{']));
        for (name, payload) in payloads {
            let out = hook(home, payload);
            let case = format!("{name}, {state}: {out:?}");
            if out.stdout.is_empty() {
                continue;
            }
            assert!(is_one_json_line(&out.stdout), "{case}");
            assert_eq!(out.code, Some(0), "{case}");
            documents += 1;
        }
    }
    // Each session start gave one: the project index on a healthy Babylon,
    // and a notice on a broken one.
    assert_eq!(documents, 3);
}

#[test]
fn the_input_of_an_mcp_or_unknown_tool_is_not_read() {
    let (home, _) = installed();
    let cwd = home.join("Elsewhere/unrelated");

    for name in ["pre-tool-use-mcp", "pre-tool-use-unknown-tool"] {
        let payload = fixture_json(&home, name, &cwd);
        assert_silent(
            &hook(&home, with(&payload, "tool_input", json!(17)).to_string()),
            name,
        );
        assert_silent(
            &hook(&home, without(&payload, &["tool_input"]).to_string()),
            name,
        );
    }
}

#[test]
fn hook_refuses_an_argument_that_names_no_provider() {
    let (home, _) = installed();
    let payload = fixture(
        &home,
        "pre-tool-use-read",
        &home.join("Elsewhere/unrelated"),
    );

    let out = home
        .babylon(["hook", "PreToolUse"])
        .stdin(payload)
        .run_within(DEADLINE);

    assert_eq!(out.stdout, "");
    assert!(out.stderr.contains("usage"), "{}", out.stderr);
    assert_eq!(out.code, Some(2));
}

// The provider is named on the command line (ADR 0021).

/// Runs `babylon hook` with no provider, the former managed command, with
/// `payload` on standard input.
fn hook_alone(home: &Home, payload: impl Into<Vec<u8>>) -> Outcome {
    home.babylon(["hook"]).stdin(payload).run_within(DEADLINE)
}

/// `babylon hook` with no provider is not a default provider: it is the
/// exact string Claude Code's managed hook entries held before ADR 0021,
/// and it must stay answered as Claude Code's for as long as a settings
/// file can hold it:
///
/// - settings written by an older release hold it until `babylon install`
///   replaces it, and a Claude Code session started before that install
///   keeps running it;
/// - a rollback moves the symlinks and leaves the settings alone (ADR
///   0008), so after going back to a release that wrote the former string,
///   or restoring the settings it wrote, the entries name it again.
///
/// Refusing it would end each of those as a usage error on every tool
/// call, which Claude Code's `"onFailure": "block"` turns into a blocked
/// session. So it gets the same answer as `babylon hook claude`, byte for
/// byte, on whatever arrives.
#[test]
fn hook_with_no_provider_is_still_answered_as_claude_codes() {
    let (home, _) = installed();
    for dir in ["Projects/dragunov", "Elsewhere/unrelated"] {
        let cwd = home.join(dir);
        for name in ALL_FIXTURES {
            let out = hook_alone(&home, fixture(&home, name, &cwd)).without_index();
            assert_silent(&out, &format!("{name} in {dir}"));
        }
    }

    // An enforcement event it cannot read is blocked, as Claude Code's
    // adapter blocks it, and no input ends it any other way: never a usage
    // error, never a crash.
    let cwd = home.join("Projects/dragunov");
    let out = hook_alone(&home, "not JSON");
    assert_blocks(&out, "not JSON");
    assert!(
        out.stderr.starts_with(
            "babylon hook: Babylon blocked this operation because its hook failed: \
             cannot read the hook payload: "
        ),
        "{}",
        out.stderr
    );
    let mut wrong_type = fixture_json(&home, "pre-tool-use-bash", &cwd);
    wrong_type["tool_input"] = json!(7);
    let inputs: [Vec<u8>; 8] = [
        Vec::new(),
        b"not JSON".to_vec(),
        b"{".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        vec![0xff, 0xfe, 0x00],
        br#"{"hook_event_name":"PreToolUse"}"#.to_vec(),
        wrong_type.to_string().into_bytes(),
    ];
    for input in inputs {
        let case = String::from_utf8_lossy(&input).into_owned();
        let alone = hook_alone(&home, input.clone());
        assert_blocks(&alone, &case);
        assert!(
            alone.stderr.starts_with("babylon hook: Babylon blocked"),
            "{case}: {}",
            alone.stderr
        );
        let named = hook(&home, input);
        assert_eq!(
            (alone.code, alone.stdout, alone.stderr),
            (named.code, named.stdout, named.stderr),
            "{case}"
        );
    }

    // Without an install record: an enforcement event blocks with the same
    // reason, and a session start gives the same notice.
    let home = Home::new();
    let cwd = home.folder("anywhere");
    let h = home.path().display();
    let out = hook_alone(&home, fixture(&home, "pre-tool-use-bash", &cwd));
    assert_blocks(&out, "pre-tool-use-bash");
    assert_eq!(
        out.stderr,
        format!(
            "babylon hook: Babylon blocked this operation because its hook failed: \
             cannot tell whether this operation is in a project: \
             Babylon is not installed: there is no install record at \
             {h}/.local/state/babylon/install.toml.\n"
        )
    );
    let out = hook_alone(&home, fixture(&home, "session-start", &cwd));
    assert_eq!(
        support::assert_broken_notice(&out, support::BROKEN_UNINSTALL),
        format!(
            "Babylon is broken: Babylon is not installed: there is no install record at \
             {h}/.local/state/babylon/install.toml. {}",
            support::BROKEN_UNINSTALL
        )
    );
}

#[test]
fn hook_refuses_more_than_a_provider_and_a_provider_in_another_case() {
    let (home, _) = installed();
    let payload = fixture(&home, "pre-tool-use-read", &home.join("Projects/dragunov"));

    for args in [
        &["hook", "claude", "PreToolUse"][..],
        &["hook", "Claude"],
        &["hook", ""],
    ] {
        let out = home
            .babylon(args)
            .stdin(payload.clone())
            .run_within(DEADLINE);

        assert_eq!(out.stdout, "", "{args:?}");
        assert!(out.stderr.contains("usage"), "{args:?}: {}", out.stderr);
        assert_eq!(out.code, Some(2), "{args:?}");
    }
}

/// `payload` with `key` set to `value`.
fn with(payload: &Value, key: &str, value: Value) -> Value {
    let mut payload = payload.clone();
    payload[key] = value;
    payload
}

/// `payload` without `keys`.
fn without(payload: &Value, keys: &[&str]) -> Value {
    let mut payload = payload.clone();
    for key in keys {
        payload.as_object_mut().expect("object").remove(*key);
    }
    payload
}

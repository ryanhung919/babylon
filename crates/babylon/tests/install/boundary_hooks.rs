//! The response-boundary events, `PostToolBatch` or `PreModelRequest`, and
//! `Stop`: an upgrade from the release before they were registered, and
//! what their entries answer.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::codex_hooks::HOOKS;
use super::{DEADLINE, Machine, RECORD, SNAPSHOT, ok};

const SETTINGS: &str = ".claude/settings.json";

/// Each provider's hooks file, its managed command string and its response
/// boundary, written by hand.
const PROVIDERS: [(&str, &str, &str); 2] = [
    (
        SETTINGS,
        "~/.local/bin/babylon hook claude",
        "PostToolBatch",
    ),
    (HOOKS, "~/.local/bin/babylon hook codex", "PreModelRequest"),
];

/// The `hooks` of `file`.
fn hooks(machine: &Machine, file: &str) -> Value {
    let file: Value = serde_json::from_str(&machine.home.read(file)).expect("JSON");
    file["hooks"].clone()
}

/// The previous release registered `PreToolUse`, `SessionStart` and
/// `SessionEnd`. Install adds the two new entries after the owner's own on
/// the same events and touches nothing else, a second install writes
/// nothing, and uninstall leaves the owner's alone.
#[test]
fn an_upgrade_adds_the_boundary_entries_after_the_owners_and_uninstall_leaves_only_the_owners() {
    let machine = Machine::with_codex_hooks("{}");
    let home = &machine.home;
    let first = json!({ "hooks": [{ "type": "command", "command": "first" }] });
    let second = json!({ "hooks": [
        { "type": "command", "command": "second", "timeout": 9 },
        { "type": "command", "command": "third" }
    ] });
    for (file, command, boundary) in PROVIDERS {
        let lifecycle =
            json!({ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] });
        let previous = json!({ "hooks": {
            "PreToolUse": [{ "matcher": "*", "hooks": [
                { "type": "command", "command": command, "timeout": 5, "onFailure": "block" }
            ] }],
            "SessionStart": [lifecycle],
            "SessionEnd": [lifecycle],
            boundary: [first, second],
            "Stop": [second, first]
        } });
        home.write(file, &previous.to_string());
    }

    ok(machine.install());

    for (file, command, boundary) in PROVIDERS {
        let lifecycle =
            json!({ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] });
        assert_eq!(
            hooks(&machine, file),
            json!({
                "PreToolUse": [{ "matcher": "*", "hooks": [
                    { "type": "command", "command": command, "timeout": 5, "onFailure": "block" }
                ] }],
                "SessionStart": [lifecycle],
                "SessionEnd": [lifecycle],
                boundary: [first, second, lifecycle],
                "Stop": [second, first, lifecycle]
            }),
            "{file}"
        );
    }
    let installed = PROVIDERS.map(|(file, ..)| home.read(file));
    ok(machine.install());
    assert_eq!(PROVIDERS.map(|(file, ..)| home.read(file)), installed);

    ok(machine.uninstall());
    for (file, _, boundary) in PROVIDERS {
        assert_eq!(
            hooks(&machine, file),
            json!({ boundary: [first, second], "Stop": [second, first] }),
            "{file}"
        );
    }
}

/// Which entries Codex already trusts can stand in a folder or a profile
/// install does not read, so what it says is the same whatever the records
/// in `~/.codex/config.toml` hold. An install that changes nothing says
/// nothing.
#[test]
fn an_upgrade_says_approval_is_owed_in_the_same_words_whatever_codex_trusts() {
    let guard = "[hooks.state.\"HOOKS:pre_tool_use:0:0\"]\ntrusted_hash = \"sha256:11\"\n";
    let boundary = guard.replace("pre_tool_use", "pre_model_request");
    for (case, config) in [
        ("no record", String::new()),
        ("the guard on record", guard.to_string()),
        ("both on record", format!("{guard}{boundary}")),
        ("hooks off", format!("{guard}[features]\nhooks = false\n")),
    ] {
        let previous = json!({ "hooks": {
            "PreToolUse": [{ "matcher": "*", "hooks": [{
                "type": "command", "command": PROVIDERS[1].1, "timeout": 5, "onFailure": "block"
            }] }]
        } });
        let machine = Machine::with_codex_hooks(&previous.to_string());
        let home = &machine.home;
        let config = config.replace("HOOKS", &home.join(HOOKS).display().to_string());
        home.write(".codex/config.toml", &config);

        let stdout = ok(machine.install());

        let owed = machine.approval_owed();
        assert_eq!(stdout.matches(&owed).count(), 1, "{case}: {stdout}");
        let again = ok(machine.install());
        assert!(!again.contains("Until you approve"), "{case}: {again}");
    }
}

/// Exit status 2, or anything written, on one of these events would end the
/// turn, or send the agent back to work, or give the model text. So each
/// installed entry answers its own event, and a payload cut short after it
/// named it, with exit status 0 and nothing written: with Babylon
/// healthy, with its registry broken, and with no install record.
#[test]
fn a_boundary_entry_exits_0_silently_whatever_the_payload_and_the_state_of_babylon() {
    let machine = Machine::with_codex_hooks("{}");
    let home = &machine.home;
    ok(machine.install());
    let check = |state: &str| {
        for (file, _, boundary) in PROVIDERS {
            for event in [boundary, "Stop"] {
                let groups = hooks(&machine, file);
                let entry = &groups[event][0]["hooks"][0]["command"];
                let command = entry.as_str().expect("the installed command");
                let named = format!(
                    r#"{{"session_id":"s","cwd":"{}","hook_event_name":"{event}","kind":"sampling""#,
                    machine.checkout.display()
                );
                for (case, payload) in [
                    ("whole", format!("{named}}}")),
                    ("continuing", format!("{named},\"stop_hook_active\":true}}")),
                    ("no cwd", format!(r#"{{"hook_event_name":"{event}"}}"#)),
                    (
                        "session twice",
                        format!("{named},\"session_id\":7,\"agent_id\":[]}}"),
                    ),
                    (
                        "cut short in a large message",
                        format!(
                            "{named},\"last_assistant_message\":\"{}",
                            "x".repeat(1 << 20)
                        ),
                    ),
                ] {
                    let out = home
                        .run(Path::new("/bin/sh"), ["-c", command])
                        .stdin(payload)
                        .run_within(DEADLINE);
                    assert_eq!(
                        (out.code, out.stdout.as_str(), out.stderr.as_str()),
                        (Some(0), "", ""),
                        "{file}, {event}, {case}, {state}"
                    );
                }
            }
        }
    };
    check("healthy");
    let registry = machine.checkout.join("config/projects.toml");
    fs::write(&registry, "projects_root = [not toml\n").expect("break the registry");
    fs::remove_file(home.join(SNAPSHOT)).expect("remove the snapshot");
    check("broken registry");
    fs::remove_file(home.join(RECORD)).expect("remove the install record");
    check("no install record");
}

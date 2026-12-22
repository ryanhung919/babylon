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

/// What install says happens in Codex until the owner approves, from what
/// Codex's configuration holds. The previous release's entries stand at
/// their places; `PreModelRequest` and `Stop` are new.
#[test]
fn an_upgrade_says_whether_codex_is_unguarded_or_refused_until_the_owner_approves() {
    const UNGUARDED: &str = "Until then Codex runs unguarded\n";
    const REFUSED: &str = "Until then the `PreToolUse` entry you approved before runs without the \
                           `PreModelRequest` entry, so Babylon refuses Codex's file changes";
    const EITHER: &str = "Until then Codex runs unguarded; or, if a `PreToolUse` entry you \
                          approved before still runs without";
    let guard = "[hooks.state.\"HOOKS:pre_tool_use:0:0\"]\ntrusted_hash = \"sha256:11\"\n";
    let boundary = guard.replace("pre_tool_use", "pre_model_request");
    for (case, config, timeout, linked, says) in [
        ("approved before", guard.to_string(), 5, false, REFUSED),
        ("through a symlink", guard.to_string(), 5, true, REFUSED),
        ("never approved", String::new(), 5, false, UNGUARDED),
        (
            "switched off",
            format!("{guard}enabled = false\n"),
            5,
            false,
            UNGUARDED,
        ),
        (
            "hooks off",
            format!("{guard}[features]\nhooks = false\n"),
            5,
            false,
            UNGUARDED,
        ),
        (
            "rewritten by this install",
            guard.to_string(),
            60,
            false,
            EITHER,
        ),
        (
            "both on record",
            format!("{guard}{boundary}"),
            5,
            false,
            EITHER,
        ),
    ] {
        let command = PROVIDERS[1].1;
        let previous = json!({ "hooks": {
            "PreToolUse": [{ "matcher": "*", "hooks": [{
                "type": "command", "command": command, "timeout": timeout, "onFailure": "block"
            }] }]
        } });
        let machine = Machine::with_codex_hooks(&previous.to_string());
        let home = &machine.home;
        let mut file = home.join(HOOKS);
        if linked {
            home.write("dotfiles/hooks.json", &home.read(HOOKS));
            fs::remove_file(&file).expect("remove it");
            std::os::unix::fs::symlink(home.join("dotfiles/hooks.json"), &file).expect("link");
            file = fs::canonicalize(&file).expect("resolve it");
        }
        let config = config.replace("HOOKS", &file.display().to_string());
        home.write(".codex/config.toml", &config);

        let stdout = ok(machine.install());

        assert!(stdout.contains(says), "{case}: {stdout}");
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

//! What `babylon doctor` and the session-start check make of an entry that
//! runs `~/.local/bin/babylon hook claude`: the managed command string the
//! next release writes (ADR 0021), which this release owns and does not
//! write. A rollback from the next release leaves such entries in the
//! settings (ADR 0008).

use serde_json::Value;

use super::{assert_fails, doctor, healthy, section, session_start, support};

/// User-level settings holding Babylon's entries as the next release
/// writes them: the hook table's shape, the named command. Written by
/// hand.
const NAMED_HOOKS: &str = r#"{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "*",
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5, "onFailure": "block" }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5 }
        ]
      }
    ]
  }
}
"#;

#[test]
fn an_entry_running_the_named_command_is_one_written_another_way_that_install_fixes() {
    let (home, checkout) = healthy();
    let user = home.join(".claude/settings.json");
    let install = format!("fix: run `cd {} && just install`", checkout.display());
    home.claude_settings(NAMED_HOOKS);

    let out = doctor(&home, &[]);

    // One problem per event, each fixed by installing. It is Babylon's own
    // entry: not a spelling to delete by hand, not missing, and not a
    // duplicate.
    let text = section(&out, "hooks");
    assert_eq!(
        text,
        format!(
            "FAIL  hooks\n      \
             problem: the managed hook entry for `PreToolUse` in {user} runs \
             `~/.local/bin/babylon hook claude`, as another release of Babylon writes it; this \
             one writes `~/.local/bin/babylon hook`\n      {install}\n      \
             problem: the managed hook entry for `SessionStart` in {user} runs \
             `~/.local/bin/babylon hook claude`, as another release of Babylon writes it; this \
             one writes `~/.local/bin/babylon hook`\n      {install}",
            user = user.display()
        )
    );
    assert_eq!(out.code, Some(1));

    // One event in each form: still one entry per event, so the bare entry
    // under `SessionStart` is no second registration of the named one
    // under `PreToolUse`, and only the named one is reported.
    let mut mixed: Value = serde_json::from_str(NAMED_HOOKS).expect("JSON");
    mixed["hooks"]["SessionStart"][0]["hooks"][0]["command"] =
        serde_json::json!("~/.local/bin/babylon hook");
    home.claude_settings(&mixed.to_string());
    let text = section(&doctor(&home, &[]), "hooks");
    assert_eq!(text.matches("problem: ").count(), 1, "{text}");
    assert!(
        text.contains("problem: the managed hook entry for `PreToolUse` in"),
        "{text}"
    );
    assert!(!text.contains("managed hook entries for"), "{text}");

    // Session start says so too, in one line, and stops nothing.
    let start = session_start(&home, &home.join("Projects/dragunov"));
    assert_eq!((start.code, start.stderr.as_str()), (Some(0), ""));
    let notice: Value = serde_json::from_str(&start.stdout).expect("one JSON line");
    let context = notice["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext");
    assert!(
        context.starts_with(
            "Babylon is unhealthy (hooks): the managed hook entry for `PreToolUse` in"
        ),
        "{context}"
    );
    assert!(!context.contains("has no managed hook entry"), "{context}");
    assert!(!context.contains("a spelling no"), "{context}");
}

#[test]
fn both_forms_under_one_event_are_a_duplicate_and_a_named_entry_elsewhere_is_stale() {
    let (home, _) = healthy();
    let mut settings: Value = serde_json::from_str(support::MANAGED_HOOKS).expect("JSON");
    // Claude Code runs both `PreToolUse` entries: a real duplicate.
    let named: Value = serde_json::from_str(NAMED_HOOKS).expect("JSON");
    let group = named["hooks"]["PreToolUse"][0].clone();
    settings["hooks"]["PreToolUse"]
        .as_array_mut()
        .expect("groups")
        .push(group.clone());
    // And one under an event the hook table does not have.
    settings["hooks"]["Stop"] = serde_json::json!([group]);
    home.claude_settings(&settings.to_string());

    let text = section(&doctor(&home, &[]), "hooks");

    assert!(text.starts_with("FAIL"), "{text}");
    assert!(
        text.contains("holds 2 managed hook entries for `PreToolUse`"),
        "{text}"
    );
    assert!(
        text.contains("holds a managed hook entry for `Stop`, which Babylon no longer handles"),
        "{text}"
    );
    // Neither is a spelling for the owner to delete by hand.
    assert!(!text.contains("delete that handler"), "{text}");
    assert_eq!(text.matches("problem: ").count(), 2, "{text}");
}

#[test]
fn a_project_holding_the_named_command_registers_the_hook_again() {
    let (home, _) = healthy();
    let shared = home.write(
        "Projects/dragunov/.claude/settings.json",
        r#"{"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "~/.local/bin/babylon hook claude"}]}]}}"#,
    );

    let out = doctor(&home, &[]);

    assert_fails(
        &out,
        "project-settings",
        &[
            &format!(
                "{} also holds a managed hook entry (SessionStart)",
                shared.display()
            ),
            "delete the managed hook entries from",
        ],
    );
    let text = section(&out, "project-settings");
    assert_eq!(text.matches("problem: ").count(), 1, "{text}");
}

#[test]
fn a_command_that_only_resembles_the_named_one_is_still_a_spelling_nothing_recognises() {
    let (home, _) = healthy();
    // Each begins with one of the two owned strings, or ends as one does,
    // and is neither (ADR 0008: an exact match, never a prefix). `hook
    // codex` is Codex's command, which is not Claude Code's.
    let others = [
        "~/.local/bin/babylon hook claude ",
        "~/.local/bin/babylon hook  claude",
        "~/.local/bin/babylon hook claude --verbose",
        "~/.local/bin/babylon hook claude-code",
        "~/.local/bin/babylon hook codex",
        "/opt/tools/bin/babylon hook claude",
        "$HOME/.local/bin/babylon hook claude",
        "bash -c \"~/.local/bin/babylon hook claude\"",
    ];
    let mut settings: Value = serde_json::from_str(support::MANAGED_HOOKS).expect("JSON");
    let handlers: Vec<Value> = others
        .iter()
        .map(|command| serde_json::json!({"type": "command", "command": command}))
        .collect();
    settings["hooks"]["Notification"] = serde_json::json!([{ "hooks": handlers }]);
    home.claude_settings(&settings.to_string());

    let text = section(&doctor(&home, &[]), "hooks");

    for command in others {
        assert!(
            text.contains(&format!(
                "runs `babylon hook` for `Notification` as `{command}`, a spelling no `babylon \
                 install` or `uninstall` recognises"
            )),
            "{command}: {text}"
        );
    }
    assert_eq!(text.matches("problem: ").count(), others.len(), "{text}");
    // The fix names both strings that are Babylon's, so the owner can tell
    // why this one is not.
    assert!(
        text.contains(
            "Babylon only ever changes a handler whose command is exactly \
             `~/.local/bin/babylon hook` or `~/.local/bin/babylon hook claude`"
        ),
        "{text}"
    );
}

#[test]
fn session_start_and_doctor_never_crash_over_damaged_settings_that_hold_the_named_command() {
    let (home, _) = healthy();
    // Settings another program damaged or cut short, each holding the
    // named command somewhere a handler's command is not expected. A
    // failure at session start must never stop the session (ADR 0005).
    let named = "~/.local/bin/babylon hook claude";
    let damaged = [
        // Cut short inside the entry.
        format!(r#"{{"hooks": {{"PreToolUse": [{{"hooks": [{{"command": "{named}""#),
        // The command where a group, a handler or a list should be.
        format!(r#"{{"hooks": "{named}"}}"#),
        format!(r#"{{"hooks": {{"PreToolUse": "{named}", "SessionStart": ["{named}"]}}}}"#),
        format!(
            r#"{{"hooks": {{"PreToolUse": [{{"hooks": "{named}"}}, {{"hooks": ["{named}"]}}]}}}}"#
        ),
        // A command that is not a string, beside one that is.
        format!(
            r#"{{"hooks": {{"PreToolUse": [{{"hooks": [{{"command": ["{named}"]}}, {{"command": 7}}, {{"command": "{named}"}}]}}]}}}}"#
        ),
        // The named command as a key, and nested too deep to be a handler.
        format!(
            r#"{{"hooks": {{"{named}": [{{"hooks": [{{"hooks": [{{"command": "{named}"}}]}}]}}]}}}}"#
        ),
        // Not an object at all, bytes that are not UTF-8, and nothing.
        format!(r#"["{named}"]"#),
        format!("{{\"hooks\": \"{named}\u{0}\"}}"),
        String::new(),
    ];
    for settings in &damaged {
        home.claude_settings(settings);

        let start = session_start(&home, &home.join("Projects/dragunov"));
        assert_eq!(start.code, Some(0), "{settings}: {start:?}");
        assert_eq!(start.stderr, "", "{settings}");
        // What it says is one whole JSON line.
        serde_json::from_str::<Value>(&start.stdout)
            .unwrap_or_else(|error| panic!("{settings}: {error}: {}", start.stdout));

        let out = doctor(&home, &[]);
        assert_eq!(out.code, Some(1), "{settings}: {out:?}");
        assert!(!out.stderr.contains("panicked"), "{settings}: {out:?}");
        assert!(
            section(&out, "hooks").starts_with("FAIL"),
            "{settings}: {}",
            out.stdout
        );
    }
    // Bytes that are no text at all.
    std::fs::write(
        home.join(".claude/settings.json"),
        [
            b"{\"hooks\": \"".as_slice(),
            &[0xff, 0xfe],
            named.as_bytes(),
        ]
        .concat(),
    )
    .expect("write the settings");
    let start = session_start(&home, &home.join("Projects/dragunov"));
    assert_eq!(
        (start.code, start.stderr.as_str()),
        (Some(0), ""),
        "{start:?}"
    );
    assert_eq!(doctor(&home, &[]).code, Some(1));
}

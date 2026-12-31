//! The `claude-hooks` check: its name, and what `babylon doctor` makes of
//! an entry that still runs the former managed command, the one Claude
//! Code's entries held before they named their provider (ADR 0021).

use serde_json::Value;

use super::{assert_fails, doctor, healthy, section, session_start, support};

/// User-level settings holding Babylon's entries as a release before ADR
/// 0021 wrote them: the hook table's shape, the former command. Written by
/// hand.
const FORMER_HOOKS: &str = r#"{
  "attribution": { "commit": "", "pr": "" },
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "*",
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook", "timeout": 5, "onFailure": "block" }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook", "timeout": 5 }
        ]
      }
    ]
  }
}
"#;

#[test]
fn the_check_on_claude_codes_hook_entries_is_named_for_it_in_text_and_json() {
    let (home, _) = healthy();

    let out = doctor(&home, &[]);
    let names: Vec<&str> = out
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("ok    "))
        .collect();
    assert_eq!(names[2], "claude-hooks", "{}", out.stdout);
    // No check reports every provider's hooks under one name.
    assert!(!names.contains(&"hooks"), "{}", out.stdout);

    let json: Value = serde_json::from_str(&doctor(&home, &["--json"]).stdout).expect("JSON");
    let names: Vec<&str> = json["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .map(|check| check["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(
        names,
        [
            "install-record",
            "symlinks",
            "claude-hooks",
            "codex-hooks",
            "claude-statusline",
            "codex-statusline",
            "registry",
            "installed-build",
            "project-settings",
            "tools",
            "claude-code-version",
            "codex-version",
            "upkeep-job",
            "rule-links",
            "claude-attribution"
        ]
    );

    // A failing one carries the name too.
    home.claude_settings("{}");
    let json: Value = serde_json::from_str(&doctor(&home, &["--json"]).stdout).expect("JSON");
    assert_eq!(json["checks"][2]["name"], "claude-hooks");
    assert_eq!(json["checks"][2]["passed"], false);
}

#[test]
fn an_entry_still_running_the_former_command_is_one_written_another_way_that_install_fixes() {
    let (home, checkout) = healthy();
    let user = home.join(".claude/settings.json");
    let install = format!("fix: run `cd {} && just install`", checkout.display());
    home.claude_settings(FORMER_HOOKS);

    let out = doctor(&home, &[]);

    // One problem per event, each fixed by installing. It is Babylon's own
    // entry: not a spelling to delete by hand, not missing, and not a
    // duplicate.
    let text = section(&out, "claude-hooks");
    assert_eq!(
        text,
        format!(
            "FAIL  claude-hooks\n      \
             problem: the managed hook entry for `PreToolUse` in {user} runs \
             `~/.local/bin/babylon hook`, the command an older release wrote; it should run \
             `~/.local/bin/babylon hook claude`\n      {install}\n      \
             problem: the managed hook entry for `SessionStart` in {user} runs \
             `~/.local/bin/babylon hook`, the command an older release wrote; it should run \
             `~/.local/bin/babylon hook claude`\n      {install}\n      \
             problem: {user} has no managed hook entry for `SessionEnd`\n      {install}\n      \
             problem: {user} has no managed hook entry for `PostToolBatch`\n      {install}\n      \
             problem: {user} has no managed hook entry for `Stop`\n      {install}",
            user = user.display()
        )
    );
    assert_eq!(out.code, Some(1));

    // One event in each form: still one entry per event, so no duplicate,
    // and only the former one is reported.
    let mut mixed: Value = serde_json::from_str(FORMER_HOOKS).expect("JSON");
    mixed["hooks"]["SessionStart"][0]["hooks"][0]["command"] =
        serde_json::json!("~/.local/bin/babylon hook claude");
    for event in ["SessionEnd", "PostToolBatch", "Stop"] {
        mixed["hooks"][event] = mixed["hooks"]["SessionStart"].clone();
    }
    home.claude_settings(&mixed.to_string());
    let text = section(&doctor(&home, &[]), "claude-hooks");
    assert_eq!(text.matches("problem: ").count(), 1, "{text}");
    assert!(
        text.contains("problem: the managed hook entry for `PreToolUse` in"),
        "{text}"
    );
    assert!(!text.contains("managed hook entries for"), "{text}");

    // Session start says so too.
    let start = session_start(&home, &home.join("Projects/dragunov"));
    assert_eq!((start.code, start.stderr.as_str()), (Some(0), ""));
    let notice: Value = serde_json::from_str(&start.stdout).expect("one JSON line");
    let context = notice["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext");
    assert!(
        context.starts_with("Babylon is unhealthy (claude-hooks): the managed hook entry for"),
        "{context}"
    );
}

#[test]
fn both_forms_under_one_event_are_a_duplicate_and_a_former_entry_elsewhere_is_stale() {
    let (home, _) = healthy();
    let mut settings: Value = serde_json::from_str(support::MANAGED_HOOKS).expect("JSON");
    // Claude Code runs both `PreToolUse` entries: a real duplicate.
    let former: Value = serde_json::from_str(FORMER_HOOKS).expect("JSON");
    let group = former["hooks"]["PreToolUse"][0].clone();
    settings["hooks"]["PreToolUse"]
        .as_array_mut()
        .expect("groups")
        .push(group.clone());
    // And one under an event the hook table does not have.
    settings["hooks"]["Notification"] = serde_json::json!([group]);
    home.claude_settings(&settings.to_string());

    let text = section(&doctor(&home, &[]), "claude-hooks");

    assert!(text.starts_with("FAIL"), "{text}");
    assert!(
        text.contains("holds 2 managed hook entries for `PreToolUse`"),
        "{text}"
    );
    assert!(
        text.contains(
            "holds a managed hook entry for `Notification`, which Babylon no longer handles"
        ),
        "{text}"
    );
    // Neither is a spelling for the owner to delete by hand.
    assert!(!text.contains("delete that handler"), "{text}");
    assert_eq!(text.matches("problem: ").count(), 2, "{text}");
}

#[test]
fn a_project_holding_the_former_command_registers_the_hook_again() {
    let (home, _) = healthy();
    let shared = home.write(
        "Projects/dragunov/.claude/settings.json",
        r#"{"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "~/.local/bin/babylon hook"}]}]}}"#,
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
fn a_command_that_only_resembles_the_former_one_is_still_a_spelling_nothing_recognises() {
    let (home, _) = healthy();
    // Each begins with the former command or ends as it does, and is
    // neither of the two owned strings (ADR 0008: an exact match, never a
    // prefix). `hook codex` is Codex's command, which is not Claude Code's.
    let theirs = [
        "~/.local/bin/babylon hook ",
        "~/.local/bin/babylon  hook",
        "~/.local/bin/babylon hook --verbose",
        "~/.local/bin/babylon hook claude-code",
        "~/.local/bin/babylon hook codex",
        "/opt/tools/bin/babylon hook",
        "$HOME/.local/bin/babylon hook",
        "bash -c \"~/.local/bin/babylon hook\"",
    ];
    let mut settings: Value = serde_json::from_str(support::MANAGED_HOOKS).expect("JSON");
    let handlers: Vec<Value> = theirs
        .iter()
        .map(|command| serde_json::json!({"type": "command", "command": command}))
        .collect();
    settings["hooks"]["Notification"] = serde_json::json!([{ "hooks": handlers }]);
    home.claude_settings(&settings.to_string());

    let text = section(&doctor(&home, &[]), "claude-hooks");

    for command in theirs {
        assert!(
            text.contains(&format!(
                "runs `babylon hook` for `Notification` as `{command}`, a spelling no `babylon \
                 install` or `uninstall` recognises"
            )),
            "{command}: {text}"
        );
    }
    assert_eq!(text.matches("problem: ").count(), theirs.len(), "{text}");
    // The fix names both strings that are Babylon's, so the owner can tell
    // why this one is not.
    assert!(
        text.contains(
            "Babylon only ever changes a handler whose command is exactly \
             `~/.local/bin/babylon hook claude`, or `~/.local/bin/babylon hook` as an older \
             release wrote it"
        ),
        "{text}"
    );
}

#[test]
fn session_start_and_doctor_never_crash_over_damaged_settings_that_hold_the_former_command() {
    let (home, _) = healthy();
    // Settings another program damaged or cut short, each holding the
    // former command somewhere a handler's command is not expected. A
    // failure at session start must never stop the session (ADR 0005).
    let former = "~/.local/bin/babylon hook";
    let damaged = [
        // Cut short inside the entry.
        format!(r#"{{"hooks": {{"PreToolUse": [{{"hooks": [{{"command": "{former}""#),
        // The command where a group, a handler or a list should be.
        format!(r#"{{"hooks": "{former}"}}"#),
        format!(r#"{{"hooks": {{"PreToolUse": "{former}", "SessionStart": ["{former}"]}}}}"#),
        format!(
            r#"{{"hooks": {{"PreToolUse": [{{"hooks": "{former}"}}, {{"hooks": ["{former}"]}}]}}}}"#
        ),
        // A command that is not a string, beside one that is.
        format!(
            r#"{{"hooks": {{"PreToolUse": [{{"hooks": [{{"command": ["{former}"]}}, {{"command": 7}}, {{"command": "{former}"}}]}}]}}}}"#
        ),
        // The former command as a key, and nested too deep to be a handler.
        format!(
            r#"{{"hooks": {{"{former}": [{{"hooks": [{{"hooks": [{{"command": "{former}"}}]}}]}}]}}}}"#
        ),
        // Not an object at all, a NUL inside a string, and nothing.
        format!(r#"["{former}"]"#),
        format!("{{\"hooks\": \"{former}\u{0}\"}}"),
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
            section(&out, "claude-hooks").starts_with("FAIL"),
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
            former.as_bytes(),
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

/// The response-boundary entries are checked as any other: one that is
/// missing and one written another way each fail, by name.
#[test]
fn a_boundary_entry_missing_or_changed_fails() {
    let (home, _) = healthy();
    for event in ["PostToolBatch", "Stop"] {
        let managed: Value = serde_json::from_str(&support::managed_settings()).expect("JSON");
        let mut missing = managed.clone();
        missing["hooks"]
            .as_object_mut()
            .expect("events")
            .remove(event);
        let mut changed = managed;
        changed["hooks"][event][0]["hooks"][0]["onFailure"] = serde_json::json!("block");
        for (case, settings) in [("missing", missing), ("changed", changed)] {
            home.claude_settings(&settings.to_string());
            let text = section(&doctor(&home, &[]), "claude-hooks");
            assert!(text.starts_with("FAIL"), "{event}, {case}: {text}");
            assert_eq!(text.matches("problem: ").count(), 1, "{case}: {text}");
            assert!(text.contains(&format!("`{event}`")), "{case}: {text}");
        }
    }
}

/// `disableAllHooks` in a settings file that outranks the entries turns
/// them all off, and the statusline with them, though each is registered
/// as it should be. Claude Code takes the value of the highest file that
/// sets it, managed settings above the user's.
#[test]
fn hooks_claude_code_was_told_not_to_run_fail_the_check_with_the_file_that_says_so() {
    let (home, _) = healthy();
    let settings_with = |disabled: Value| {
        let mut settings: Value =
            serde_json::from_str(&home.read(".claude/settings.json")).expect("JSON");
        settings["disableAllHooks"] = disabled;
        settings.to_string()
    };
    let turned_off_in = |file: &std::path::Path| {
        format!(
            "FAIL  claude-hooks\n      \
             problem: {file} sets `disableAllHooks` to true, so Claude Code runs none of \
             Babylon's hooks and does not show its statusline\n      \
             fix: only the owner can act: delete `disableAllHooks` from {file}, or set it to false",
            file = file.display()
        )
    };

    let user = home.claude_settings(&settings_with(serde_json::json!(true)));
    let out = doctor(&home, &[]);
    assert_eq!(section(&out, "claude-hooks"), turned_off_in(&user));
    assert_eq!(out.code, Some(1));

    // Managed settings overrule the user's, either way.
    let managed = home.claude_managed_settings(r#"{"disableAllHooks": false}"#);
    assert_eq!(
        section(&doctor(&home, &[]), "claude-hooks"),
        "ok    claude-hooks"
    );
    home.claude_managed_settings(r#"{"disableAllHooks": true}"#);
    home.claude_settings(&settings_with(serde_json::json!(false)));
    assert_eq!(
        section(&doctor(&home, &[]), "claude-hooks"),
        turned_off_in(&managed)
    );

    // Not installed, there is nothing of Babylon's to turn off.
    std::fs::remove_file(home.join(support::INSTALL_RECORD)).expect("remove the record");
    assert!(!section(&doctor(&home, &[]), "claude-hooks").contains("disableAllHooks"));
}

/// A project's own settings can turn the hooks off for that project alone,
/// its local file above its shared one.
#[test]
fn a_project_that_turns_every_hook_off_fails_the_check_on_project_settings() {
    let (home, _) = healthy();
    let shared = home.write(
        "Projects/dragunov/.claude/settings.json",
        r#"{"disableAllHooks": true}"#,
    );

    assert_fails(
        &doctor(&home, &[]),
        "project-settings",
        &[
            &format!(
                "problem: {} sets `disableAllHooks` to true, so Claude Code runs none of \
                 Babylon's hooks and does not show its statusline in that project",
                shared.display()
            ),
            &format!(
                "fix: only the owner can act: delete `disableAllHooks` from {}, or set it to false",
                shared.display()
            ),
        ],
    );

    home.write(
        "Projects/dragunov/.claude/settings.local.json",
        r#"{"disableAllHooks": false}"#,
    );
    assert_eq!(
        section(&doctor(&home, &[]), "project-settings"),
        "ok    project-settings"
    );
}

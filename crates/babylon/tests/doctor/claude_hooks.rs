//! The `claude-hooks` check: its name, and what `babylon doctor` makes of
//! an entry that still runs the former managed command, the one Claude
//! Code's entries held before they named their provider (ADR 0021).

use serde_json::Value;

use super::{assert_fails, doctor, healthy, section, session_start, support};

/// User-level settings holding Babylon's entries as a release before ADR
/// 0021 wrote them: the hook table's shape, the former command. Written by
/// hand.
const FORMER_HOOKS: &str = r#"{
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
            "claude-statusline",
            "codex-statusline",
            "registry",
            "installed-build",
            "project-settings",
            "tools",
            "claude-code-version",
            "upkeep-job"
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
             `~/.local/bin/babylon hook claude`\n      {install}",
            user = user.display()
        )
    );
    assert_eq!(out.code, Some(1));

    // One event in each form: still one entry per event, so no duplicate,
    // and only the former one is reported.
    let mut mixed: Value = serde_json::from_str(FORMER_HOOKS).expect("JSON");
    mixed["hooks"]["SessionStart"][0]["hooks"][0]["command"] =
        serde_json::json!("~/.local/bin/babylon hook claude");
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
    settings["hooks"]["Stop"] = serde_json::json!([group]);
    home.claude_settings(&settings.to_string());

    let text = section(&doctor(&home, &[]), "claude-hooks");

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

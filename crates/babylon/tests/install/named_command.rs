//! Claude Code's managed command changes over two releases (ADR 0021).
//! This is the first: it still writes `~/.local/bin/babylon hook`, and it
//! already owns `~/.local/bin/babylon hook claude`, the string the next
//! release writes.
//!
//! Rollback moves the symlinks and leaves the settings alone (ADR 0008),
//! so after a rollback from the next release this one runs over settings
//! that hold the named string. It must treat those entries as Babylon's:
//! install rewrites them where they stand, and uninstall removes them
//! before the program they name. Ownership stays an exact match on the two
//! whole strings, never a prefix.

use std::fs;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::concurrency::{Finish, RACE_LOSSES, Race, Round, replace};
use super::{
    BACKUP, COMMAND, DEADLINE, Machine, OWNER, OWNER_INSTALLED, SETTINGS, assert_no_leftovers,
    assert_no_objection, assert_unchanged, failed, ok,
};
use crate::support::{Outcome, changes};

/// The managed command string the next release writes, written by hand.
const NAMED: &str = "~/.local/bin/babylon hook claude";

/// The owner-shaped settings file as the next release leaves it: the
/// installed fixture with each of its two managed hook entries running the
/// named command, and nothing else different.
fn owner_named() -> String {
    let bare = "\"command\": \"~/.local/bin/babylon hook\"";
    assert_eq!(OWNER_INSTALLED.matches(bare).count(), 2);
    OWNER_INSTALLED.replace(bare, "\"command\": \"~/.local/bin/babylon hook claude\"")
}

/// Settings in which Babylon's entries stand first, in the middle and in a
/// group shared with another program's handler, each running `command`.
/// Written by hand; the one text serves as the file the next release left
/// (the named command) and as the file after this one installs (the bare
/// one), so the two differ in the command and in nothing else.
fn placed(command: &str) -> String {
    format!(
        r#"{{
  "model": "opus",
  "hooks": {{
    "PreToolUse": [
      {{
        "matcher": "*",
        "hooks": [
          {{
            "type": "command",
            "command": "{command}",
            "timeout": 5,
            "onFailure": "block"
          }}
        ]
      }},
      {{ "matcher": "Bash",   "hooks": [ {{ "type": "command", "command": "guard" }} ] }}
    ],
    "SessionStart": [
      {{ "hooks": [ {{ "type": "command", "command": "first" }} ] }},
      {{
        "hooks": [
          {{ "type": "command", "command": "shares the group" }},
          {{
            "type": "command",
            "command": "{command}",
            "timeout": 5
          }}
        ]
      }},
      {{ "hooks": [ {{ "type": "command", "command": "last" }} ] }}
    ]
  }},
  "permissions": {{ "allow": [ "Bash(ls:*)" ] }}
}}
"#
    )
}

/// What Claude Code does before a tool call in the checkout with settings
/// that hold `command`: runs it through a shell with a `PreToolUse`
/// payload.
fn hook_as(machine: &Machine, command: &str) -> Outcome {
    let payload = format!(
        r#"{{"hook_event_name":"PreToolUse","cwd":"{cwd}","tool_name":"Read","tool_input":{{"file_path":"{cwd}/README.md"}}}}"#,
        cwd = machine.checkout.display()
    );
    machine
        .home
        .run(std::path::Path::new("/bin/sh"), ["-c", command])
        .stdin(payload)
        .run_within(DEADLINE)
}

/// Every command in the settings `text` that names Babylon's program, in
/// the order written.
fn babylon_commands(text: &str) -> Vec<String> {
    let settings: serde_json::Value = serde_json::from_str(text).expect("JSON");
    let mut found = Vec::new();
    for groups in settings["hooks"].as_object().into_iter().flatten() {
        for group in groups.1.as_array().into_iter().flatten() {
            for handler in group["hooks"].as_array().into_iter().flatten() {
                let command = handler["command"].as_str().unwrap_or_default();
                if command.contains("babylon") {
                    found.push(command.to_string());
                }
            }
        }
    }
    found
}

#[test]
fn install_over_named_entries_leaves_one_bare_entry_per_event_and_a_second_install_writes_nothing()
{
    let machine = Machine::new();
    let home = &machine.home;
    // The owner's shape of file, as the next release left it and a
    // rollback did not change.
    home.claude_settings(&owner_named());

    let outcome = machine.install();

    // The named entries are Babylon's own, so nothing is warned about:
    // neither a spelling it does not recognise nor a duplicate.
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stderr, "");
    // Each rewritten where it stood, and no second entry beside it.
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert_eq!(
        babylon_commands(&home.read(SETTINGS)),
        ["~/.local/bin/babylon hook", "~/.local/bin/babylon hook"]
    );
    // The file as the other release left it is kept.
    assert_eq!(home.read(BACKUP), owner_named());
    // A Claude Code session that started before this install still holds
    // the named command: both answer.
    assert_no_objection(&hook_as(&machine, NAMED));
    assert_no_objection(&hook_as(&machine, COMMAND));

    let before = home.files();
    ok(machine.install());
    let rewritten: Vec<String> = changes(&before, &home.files())
        .into_iter()
        .filter(|change| change.contains(".claude/") || change.contains(BACKUP))
        .collect();
    assert_eq!(rewritten, Vec::<String>::new());
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert_eq!(home.read(BACKUP), owner_named());
    assert_no_leftovers(&home.files());
}

#[test]
fn install_rewrites_each_named_entry_at_its_position_and_changes_nothing_else() {
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(&placed("~/.local/bin/babylon hook claude"));

    let outcome = machine.install();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stderr, "");
    // First in `PreToolUse`, and inside a shared group in the middle of
    // `SessionStart`: each where it was, the odd spacing of the other
    // programs' groups untouched. The statusline is install's other edit.
    let installed = home.read(SETTINGS);
    let expected = placed("~/.local/bin/babylon hook");
    let (hooks, _) = expected
        .split_once("  \"permissions\"")
        .expect("the hand-written text");
    assert!(
        installed.starts_with(hooks),
        "{installed}\n-- does not start with --\n{hooks}"
    );
    let mut parsed: serde_json::Value = serde_json::from_str(&installed).expect("JSON");
    parsed
        .as_object_mut()
        .expect("an object")
        .remove("statusLine");
    assert_eq!(
        parsed,
        serde_json::from_str::<serde_json::Value>(&expected).expect("JSON")
    );
}

#[test]
fn a_named_entry_written_another_way_becomes_the_bare_entry_as_the_hook_table_says() {
    let machine = Machine::new();
    let home = &machine.home;
    // Another timeout and no failure rule, and under an event the hook
    // table does not have.
    home.claude_settings(
        r#"{
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [ { "type": "command", "command": "guard" } ] },
      { "matcher": "*", "hooks": [ { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 60 } ] }
    ],
    "Stop": [
      { "hooks": [ { "type": "command", "command": "~/.local/bin/babylon hook claude" } ] }
    ]
  }
}
"#,
    );

    let outcome = machine.install();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stderr, "");
    let mut settings: serde_json::Value = serde_json::from_str(&home.read(SETTINGS)).expect("JSON");
    settings
        .as_object_mut()
        .expect("an object")
        .remove("statusLine");
    assert_eq!(
        settings,
        serde_json::json!({ "hooks": {
            "PreToolUse": [
                { "matcher": "Bash", "hooks": [{ "type": "command", "command": "guard" }] },
                { "matcher": "*", "hooks": [{
                    "type": "command",
                    "command": "~/.local/bin/babylon hook",
                    "timeout": 5,
                    "onFailure": "block"
                }] }
            ],
            "SessionStart": [{ "hooks": [{
                "type": "command",
                "command": "~/.local/bin/babylon hook",
                "timeout": 5
            }] }]
        } })
    );
}

#[test]
fn both_forms_under_one_event_leave_one_bare_entry_where_the_first_stood() {
    let machine = Machine::new();
    let home = &machine.home;
    let entry = |command: &str| {
        format!(
            r#"{{ "matcher": "*", "hooks": [ {{ "type": "command", "command": "{command}", "timeout": 5, "onFailure": "block" }} ] }}"#
        )
    };
    let named = entry("~/.local/bin/babylon hook claude");
    let bare = entry("~/.local/bin/babylon hook");
    let guard = r#"{ "matcher": "Bash", "hooks": [ { "type": "command", "command": "guard" } ] }"#;
    home.claude_settings(&format!(
        "{{\n  \"hooks\": {{\n    \"PreToolUse\": [\n      {named},\n      {guard},\n      {bare}\n    ]\n  }}\n}}\n"
    ));

    let outcome = machine.install();

    // Claude Code ran both, so this was a real duplicate: one is removed
    // and install says so.
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: {} held a managed hook entry more than once; \
             1 surplus entry was removed\n",
            home.join(SETTINGS).display()
        )
    );
    let settings: serde_json::Value = serde_json::from_str(&home.read(SETTINGS)).expect("JSON");
    assert_eq!(
        settings["hooks"]["PreToolUse"],
        serde_json::json!([
            { "matcher": "*", "hooks": [{
                "type": "command",
                "command": "~/.local/bin/babylon hook",
                "timeout": 5,
                "onFailure": "block"
            }] },
            { "matcher": "Bash", "hooks": [{ "type": "command", "command": "guard" }] }
        ])
    );
}

#[test]
fn uninstall_removes_entries_in_either_form_so_none_names_a_program_that_is_gone() {
    // The named form, in the owner's shape of file; the bare form; and one
    // event in each.
    let mixed_before = r#"{
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [ { "type": "command", "command": "guard" } ] },
      { "matcher": "*", "hooks": [ { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5, "onFailure": "block" } ] }
    ],
    "SessionStart": [
      { "hooks": [ { "type": "command", "command": "~/.local/bin/babylon hook", "timeout": 5 } ] }
    ]
  }
}
"#;
    let mixed_after = r#"{
  "hooks": {
    "PreToolUse": [
      { "matcher": "Bash", "hooks": [ { "type": "command", "command": "guard" } ] }
    ]
  }
}
"#;
    let named = owner_named();
    for (case, held, left) in [
        ("named", named.as_str(), OWNER),
        ("bare", OWNER_INSTALLED, OWNER),
        ("one event in each", mixed_before, mixed_after),
    ] {
        let machine = Machine::with_owner_settings();
        let home = &machine.home;
        ok(machine.install());
        // What another release, older or newer, left in the settings.
        home.claude_settings(held);

        let outcome = machine.uninstall();

        assert_eq!(outcome.code, Some(0), "{case}: {outcome:?}");
        assert_eq!(outcome.stderr, "", "{case}");
        assert_eq!(home.read(SETTINGS), left, "{case}");
        // The program is gone, and so is every entry that named it.
        assert!(!home.join(".local/bin/babylon").exists(), "{case}");
        assert_eq!(
            babylon_commands(&home.read(SETTINGS)),
            Vec::<String>::new(),
            "{case}"
        );
    }
}

#[test]
fn a_named_entry_in_a_projects_settings_is_babylons_to_report_and_to_remove() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    let held = r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"lint"},{"type":"command","command":"~/.local/bin/babylon hook claude"}]}]}}"#;
    let left = r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"lint"}]}]}}"#;
    let project = home.write("Projects/app/.claude/settings.json", held);

    // Install reports it as a second registration and leaves the file.
    let outcome = machine.install();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: duplicate registration: {project} also holds a managed hook entry \
             (PreToolUse), which {user} already does; remove it from {project}\n",
            project = project.display(),
            user = home.join(SETTINGS).display()
        )
    );
    assert_eq!(home.read("Projects/app/.claude/settings.json"), held);

    // Uninstall takes it out: left behind, it would name a program that is
    // gone, and Claude Code would block every tool call in that project.
    let stdout = ok(machine.uninstall());
    assert!(
        stdout.starts_with(&format!(
            "removed the managed hook entry from {} (PreToolUse); the file as it was is kept at ",
            project.display()
        )),
        "{stdout}"
    );
    assert_eq!(home.read("Projects/app/.claude/settings.json"), left);
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn a_command_that_only_resembles_either_form_is_not_babylons() {
    let machine = Machine::new();
    let home = &machine.home;
    // Each begins with one of the two owned strings, or ends as one does,
    // and is neither: ownership is an exact match, never a prefix test
    // (ADR 0008). `hook codex` is Codex's command, which is not Claude
    // Code's.
    let theirs = [
        "~/.local/bin/babylon hook ",
        "~/.local/bin/babylon hook  claude",
        "~/.local/bin/babylon hook claude ",
        "~/.local/bin/babylon hook claude --verbose",
        "~/.local/bin/babylon hook claude-code",
        "~/.local/bin/babylon hook codex",
        "/opt/tools/bin/babylon hook claude",
        "$HOME/.local/bin/babylon hook claude",
    ];
    let handlers: Vec<String> = theirs
        .iter()
        .map(|command| format!(r#"{{ "type": "command", "command": "{command}" }}"#))
        .collect();
    let settings = format!(
        "{{\n  \"hooks\": {{\n    \"PreToolUse\": [\n      {{\n        \"matcher\": \"*\",\n        \"hooks\": [\n          {}\n        ]\n      }}\n    ]\n  }}\n}}\n",
        handlers.join(",\n          ")
    );
    home.claude_settings(&settings);

    ok(machine.install());

    let installed = home.read(SETTINGS);
    for handler in &handlers {
        assert!(
            installed.contains(handler),
            "{handler} is gone from {installed}"
        );
    }
    // Babylon added one entry of its own to each event.
    assert_eq!(
        installed
            .matches("\"command\": \"~/.local/bin/babylon hook\"")
            .count(),
        2
    );

    // Uninstall leaves each one, and says so.
    let outcome = machine.uninstall();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    let user = home.join(SETTINGS);
    assert_eq!(
        outcome.stderr,
        theirs
            .iter()
            .map(|command| super::settings::left_in_place(&user, "PreToolUse", command))
            .collect::<String>()
    );
    assert_eq!(home.read(SETTINGS), settings);
}

// Failure and concurrency while the named entries are rewritten.

#[test]
fn settings_cut_short_inside_a_named_entry_are_refused_and_left_as_they_are() {
    // What a program that crashed while writing the file leaves: the text
    // ends inside the `SessionStart` entry, after the named command.
    let named = owner_named();
    let (cut, _) = named
        .rsplit_once("\"timeout\": 5")
        .expect("the SessionStart entry's timeout");
    assert!(cut.ends_with("\"command\": \"~/.local/bin/babylon hook claude\",\n            "));

    // Install: nothing is installed and the file is not touched.
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(cut);
    let before = home.files();
    let stderr = failed(machine.install());
    assert!(
        stderr.contains(&home.join(SETTINGS).display().to_string()),
        "{stderr}"
    );
    assert_unchanged(&before, home);

    // Uninstall: the entries cannot be taken out, so the program they name
    // stays.
    let machine = Machine::new();
    let home = &machine.home;
    ok(machine.install());
    home.claude_settings(cut);
    let before = home.files();
    let stderr = failed(machine.uninstall());
    assert!(
        stderr.contains(&home.join(SETTINGS).display().to_string()),
        "{stderr}"
    );
    assert_unchanged(&before, home);
    assert_no_objection(&hook_as(&machine, NAMED));
}

#[test]
fn several_installs_at_once_over_named_entries_all_succeed_and_leave_one_bare_registration() {
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(&owner_named());

    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..6).map(|_| scope.spawn(|| machine.install())).collect();
        for run in runs {
            let outcome = run.join().expect("install ran");
            assert_eq!(outcome.code, Some(0), "{outcome:?}");
            assert_eq!(outcome.stderr, "", "{outcome:?}");
        }
    });

    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert_no_leftovers(&home.files());
}

/// Another program keeps replacing the settings while `babylon install`
/// rewrites the named entries in them, as in
/// `an_install_racing_a_program_that_replaces_the_settings_never_loses_the_registration`,
/// whose claims these are:
///
/// - whenever anyone looks, the settings are one whole JSON text, and each
///   event of the hook table holds exactly one entry of Babylon's, in one
///   form or the other, so Claude Code never runs the hook twice or not at
///   all;
/// - an install that succeeds leaves the bare entries, each once, in the
///   other program's settings, and kept that program's last change;
/// - an install that gives up has not touched them.
#[test]
fn an_install_over_named_entries_racing_a_program_that_replaces_the_settings_never_loses_or_doubles_an_entry()
 {
    let machine = Machine::new();
    let home = &machine.home;
    let named = owner_named();
    home.claude_settings(&named);
    let path = home.join(SETTINGS);
    let installed: serde_json::Value =
        serde_json::from_str(OWNER_INSTALLED).expect("the fixture is JSON");
    let done = AtomicBool::new(false);
    let mut losses = 0;

    std::thread::scope(|scope| {
        let _finish = Finish(&done);
        let observer = scope.spawn(|| {
            let mut looks = 0u64;
            while !done.load(Ordering::Relaxed) {
                let text = fs::read_to_string(&path).expect("the settings file is always there");
                assert_one_entry_per_event(&text, &format!("look {looks}"));
                looks += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
        });

        // The other program counts its writes in the settings.
        let race = Race {
            machine: &machine,
            args: &["install"],
            path: &path,
            rewrite: &|text, writes| {
                let mut settings: serde_json::Value =
                    serde_json::from_str(text).expect("the settings are whole JSON");
                settings["otherProgramWrites"] = writes.into();
                serde_json::to_string_pretty(&settings).expect("JSON") + "\n"
            },
        };
        for pause in [4, 9, 15, 22, 30, 40, 12, 26] {
            loop {
                replace(&path, &named);
                let Round {
                    status,
                    stderr,
                    writes,
                    last,
                    unsure,
                } = race.run(pause);
                let text = fs::read_to_string(&path).expect("read the settings");
                let mut settings: serde_json::Value =
                    serde_json::from_str(&text).expect("the settings are whole JSON");
                match status.code() {
                    Some(0) => {
                        assert_eq!(stderr, "", "pause {pause}");
                        let counted = settings.get("otherProgramWrites").and_then(|n| n.as_u64());
                        let expected = (writes > 0).then_some(writes);
                        if counted != expected {
                            losses += 1;
                            assert!(
                                losses <= RACE_LOSSES,
                                "pause {pause}: the other program's write was lost in {losses} \
                                 rounds; this one ends with {counted:?} where it wrote \
                                 {expected:?}: {text}"
                            );
                            continue;
                        }
                        if !unsure {
                            settings
                                .as_object_mut()
                                .expect("an object")
                                .remove("otherProgramWrites");
                            assert_eq!(settings, installed, "pause {pause}: {text}");
                        }
                    }
                    Some(1) => {
                        assert!(stderr.starts_with("babylon: "), "pause {pause}: {stderr}");
                        assert!(!stderr.contains("panicked"), "pause {pause}: {stderr}");
                        assert_eq!(text, last, "pause {pause}");
                    }
                    other => panic!("pause {pause}: exit status {other:?}: {stderr}"),
                }
                break;
            }
        }

        done.store(true, Ordering::Relaxed);
        observer
            .join()
            .expect("the settings were whole and held each entry once, every time");
    });
    assert_no_leftovers(&home.files());
}

/// The settings `text` are whole JSON in which `PreToolUse` and
/// `SessionStart` each hold exactly one handler whose command is one of
/// the two owned strings.
#[track_caller]
fn assert_one_entry_per_event(text: &str, case: &str) {
    let settings: serde_json::Value =
        serde_json::from_str(text).unwrap_or_else(|error| panic!("{case}: {error}: {text:?}"));
    for event in ["PreToolUse", "SessionStart"] {
        let mine = settings["hooks"][event]
            .as_array()
            .unwrap_or_else(|| panic!("{case}: no `{event}` in {text}"))
            .iter()
            .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
            .filter(|handler| {
                let command = handler["command"].as_str();
                command == Some("~/.local/bin/babylon hook")
                    || command == Some("~/.local/bin/babylon hook claude")
            })
            .count();
        assert_eq!(mine, 1, "{case}: `{event}` in {text}");
    }
}

#[test]
fn an_install_over_named_entries_killed_at_any_moment_leaves_the_settings_in_one_form_or_the_other()
{
    let machine = Machine::new();
    let home = &machine.home;
    let path = home.join(SETTINGS);
    let named = owner_named();
    home.claude_settings(&named);
    // This release is installed and stays so: the entries always have a
    // program to run.
    let started = Instant::now();
    ok(machine.install());
    // Capped, so a machine stalled during that install cannot stretch the
    // rounds past the test runner's limit.
    let whole = started.elapsed().min(std::time::Duration::from_secs(4));

    let mut rewritten = 0;
    for round in 0..24u32 {
        replace(&path, &named);
        let mut child = Command::new(&machine.babylon)
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .arg("install")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("babylon starts");
        // Each killed a little later than the round before; the last ones
        // run to the end.
        std::thread::sleep(whole * round / 16);
        let _ = child.kill();
        child.wait().expect("babylon ended");

        // The rewrite is one rename: the file is the one text or the
        // other, never a mix and never cut short.
        let settings = home.read(SETTINGS);
        if settings == OWNER_INSTALLED {
            rewritten += 1;
        } else {
            assert_eq!(settings, named, "round {round}");
        }
        // Whichever it holds, the hook answers.
        assert_no_objection(&hook_as(&machine, NAMED));
        assert_no_objection(&hook_as(&machine, COMMAND));
    }
    assert!(rewritten > 0, "no round reached the settings");
    assert!(rewritten < 24, "no round was killed before the settings");

    // Whatever the killed runs left, the next one finishes the job.
    replace(&path, &named);
    ok(machine.install());
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert_no_leftovers(&home.files());
}

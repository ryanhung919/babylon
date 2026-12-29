//! The user's Claude settings file: its mode and symlinks kept, other
//! handlers left alone, and settings Babylon cannot edit safely refused.

use std::fs;
use std::path::Path;
use std::time::Duration;

use super::{
    BACKUP, COMMAND, Machine, OWNER, OWNER_INSTALLED, SETTINGS, assert_no_leftovers, contents,
    failed, ok,
};
use crate::support::Home;

#[test]
fn the_mode_and_a_symlinked_settings_file_are_kept() {
    let machine = Machine::new();
    let home = &machine.home;
    // settings.json -> ../dotfiles/current.json -> claude.json
    home.write("dotfiles/claude.json", OWNER);
    home.set_mode("dotfiles/claude.json", 0o640);
    home.symlink(Path::new("claude.json"), "dotfiles/current.json");
    home.symlink(Path::new("../dotfiles/current.json"), SETTINGS);
    let before = home.files();

    ok(machine.install());

    let installed = home.files();
    assert_eq!(
        installed.get(Path::new(SETTINGS)),
        before.get(Path::new(SETTINGS))
    );
    assert_eq!(
        installed.get(Path::new("dotfiles/current.json")),
        before.get(Path::new("dotfiles/current.json"))
    );
    assert_eq!(
        contents(&installed, "dotfiles/claude.json"),
        (OWNER_INSTALLED.to_string(), 0o640)
    );
    assert_no_leftovers(&installed);

    ok(machine.uninstall());

    let after = home.files();
    assert_eq!(
        after.get(Path::new(SETTINGS)),
        before.get(Path::new(SETTINGS))
    );
    assert_eq!(
        contents(&after, "dotfiles/claude.json"),
        (OWNER.to_string(), 0o640)
    );
}

#[test]
fn a_machine_without_claude_settings_gets_a_private_file_with_the_hooks_and_the_statusline() {
    let machine = Machine::new();
    let home = &machine.home;

    ok(machine.install());

    let command = COMMAND;
    let expected = format!(
        r#"{{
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
      }}
    ],
    "SessionStart": [
      {{
        "hooks": [
          {{
            "type": "command",
            "command": "{command}",
            "timeout": 5
          }}
        ]
      }}
    ],
    "SessionEnd": [
      {{
        "hooks": [
          {{
            "type": "command",
            "command": "{command}",
            "timeout": 5
          }}
        ]
      }}
    ],
    "PostToolBatch": [
      {{
        "hooks": [
          {{
            "type": "command",
            "command": "{command}",
            "timeout": 5
          }}
        ]
      }}
    ],
    "Stop": [
      {{
        "hooks": [
          {{
            "type": "command",
            "command": "{command}",
            "timeout": 5
          }}
        ]
      }}
    ]
  }},
  "statusLine": {{
    "type": "command",
    "command": "~/.local/bin/statusline claude",
    "refreshInterval": 60
  }}
}}
"#
    );
    assert_eq!(home.read(SETTINGS), expected);
    assert_eq!(home.mode(SETTINGS), 0o600);

    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), "{}\n");
}

#[test]
fn a_changed_managed_entry_is_updated_where_it_stands() {
    let machine = Machine::new();
    let home = &machine.home;
    let command = COMMAND;
    // Babylon's PreToolUse entry lost its `onFailure` and has another
    // timeout and matcher; its SessionStart handler shares a group with
    // someone else's and gained a field.
    let stale = format!(
        r#"{{
    "hooks": {{
        "PreToolUse": [
            {{ "matcher": "Bash", "hooks": [ {{ "type": "command", "command": "{command}", "timeout": 60 }} ] }},
            {{ "matcher": "Bash", "hooks": [ {{ "type": "command", "command": "guard" }} ] }}
        ],
        "SessionStart": [
            {{
                "hooks": [
                    {{ "type": "command", "command": "greet" }},
                    {{ "type": "command", "command": "{command}", "statusMessage": "x" }}
                ]
            }}
        ]
    }},
    "model": "m"
}}
"#
    );
    let expected = format!(
        r#"{{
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
            {{ "matcher": "Bash", "hooks": [ {{ "type": "command", "command": "guard" }} ] }}
        ],
        "SessionStart": [
            {{
                "hooks": [
                    {{ "type": "command", "command": "greet" }},
                    {{
                        "type": "command",
                        "command": "{command}",
                        "timeout": 5
                    }}
                ]
            }}
        ],
        "SessionEnd": [
            {{
                "hooks": [
                    {{
                        "type": "command",
                        "command": "{command}",
                        "timeout": 5
                    }}
                ]
            }}
        ],
        "PostToolBatch": [
            {{
                "hooks": [
                    {{
                        "type": "command",
                        "command": "{command}",
                        "timeout": 5
                    }}
                ]
            }}
        ],
        "Stop": [
            {{
                "hooks": [
                    {{
                        "type": "command",
                        "command": "{command}",
                        "timeout": 5
                    }}
                ]
            }}
        ]
    }},
    "model": "m",
    "statusLine": {{
        "type": "command",
        "command": "~/.local/bin/statusline claude",
        "refreshInterval": 60
    }}
}}
"#
    );
    home.claude_settings(&stale);

    ok(machine.install());

    assert_eq!(home.read(SETTINGS), expected);
}

#[test]
fn a_command_that_only_resembles_the_managed_one_is_not_babylons() {
    let machine = Machine::new();
    let home = &machine.home;
    let command = COMMAND;
    let program = "~/.local/bin/babylon";
    // The same program by its full path, which is how this machine would
    // spell it but not how Babylon does.
    let full = format!("{}/.local/bin/babylon hook", home.path().display());
    // A longer command, one with a trailing space, a bare name, the same
    // program in Claude's `args` form, and the full path.
    let theirs = format!(
        r#"{{
  "hooks": {{
    "PreToolUse": [
      {{
        "matcher": "*",
        "hooks": [
          {{ "type": "command", "command": "{command} --verbose", "onFailure": "block" }},
          {{ "type": "command", "command": "{command} " }},
          {{ "type": "command", "command": "babylon hook" }},
          {{ "type": "command", "command": "{program}", "args": ["hook"] }},
          {{ "type": "command", "command": "{full}" }}
        ]
      }}
    ],
    "Stop": [
      {{ "hooks": [{{ "type": "command", "command": "babylon hook", "onFailure": "block" }}] }}
    ]
  }}
}}
"#
    );
    home.claude_settings(&theirs);

    ok(machine.install());

    let installed = home.read(SETTINGS);
    for kept in [
        format!(
            r#"{{ "type": "command", "command": "{command} --verbose", "onFailure": "block" }}"#
        ),
        format!(r#"{{ "type": "command", "command": "{command} " }}"#),
        r#"{ "type": "command", "command": "babylon hook" }"#.to_string(),
        format!(r#"{{ "type": "command", "command": "{program}", "args": ["hook"] }}"#),
        format!(r#"{{ "type": "command", "command": "{full}" }}"#),
    ] {
        assert!(installed.contains(&kept), "{kept} is gone from {installed}");
    }
    // Babylon added one entry of its own to each event.
    assert_eq!(
        installed
            .matches(&format!("\"command\": \"{command}\""))
            .count(),
        5
    );

    // Uninstall leaves them too, and warns about each one that runs
    // Babylon's hook, which will fail once Babylon is gone. The `args`
    // form runs `~/.local/bin/babylon` with no `hook` in its command, so
    // it is not recognised.
    let outcome = machine.uninstall();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, machine.uninstalled());
    let user = home.join(SETTINGS);
    assert_eq!(
        outcome.stderr,
        [
            left_in_place_blocking(&user, &format!("{command} --verbose"), "Claude Code"),
            left_in_place(&user, "PreToolUse", &format!("{command} ")),
            left_in_place(&user, "PreToolUse", "babylon hook"),
            left_in_place(&user, "PreToolUse", &full),
            // It fails too, but no tool call waits for it.
            left_in_place(&user, "Stop", "babylon hook"),
        ]
        .concat()
    );
    assert_eq!(home.read(SETTINGS), theirs);
}

/// The warning uninstall prints for a handler in the settings file `path`
/// that runs Babylon as `command`, which is not the managed command.
pub(super) fn left_in_place(path: &Path, event: &str, command: &str) -> String {
    format!(
        "babylon: warning: {} has a {event} handler that runs Babylon as `{command}`, which is \
         not Babylon's managed hook entry and was left in place; it will fail now that Babylon \
         is gone, so delete it by hand\n",
        path.display()
    )
}

/// The same warning for a handler whose `onFailure` is `block`, as in an
/// edited copy of Babylon's own `PreToolUse` entry: `provider` blocks every
/// tool call it matches once the program is gone.
pub(super) fn left_in_place_blocking(path: &Path, command: &str, provider: &str) -> String {
    format!(
        "babylon: warning: {} has a PreToolUse handler that runs Babylon as `{command}`, which is \
         not Babylon's managed hook entry and was left in place; it will fail now that Babylon \
         is gone, and its `onFailure` is `block`, so every tool call {provider} runs it for is \
         blocked until you delete it by hand\n",
        path.display()
    )
}

#[test]
fn uninstall_warns_about_a_projects_handlers_that_run_babylon_under_another_spelling() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    ok(machine.install());
    // A trailing space and the program's absolute path: each runs Babylon's
    // hook, and neither is the managed command, so neither is Babylon's.
    let absolute = format!("{}/.local/bin/babylon hook", home.path().display());
    let theirs = format!(
        r#"{{"hooks":{{"PreToolUse":[{{"hooks":[{{"type":"command","command":"~/.local/bin/babylon hook "}},{{"type":"command","command":"{absolute}"}},{{"type":"command","command":"lint"}}]}}]}}}}"#
    );
    let project = home.write("Projects/app/.claude/settings.json", &theirs);

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, machine.uninstalled());
    assert_eq!(
        outcome.stderr,
        format!(
            "{}{}",
            left_in_place(&project, "PreToolUse", "~/.local/bin/babylon hook "),
            left_in_place(&project, "PreToolUse", &absolute)
        )
    );
    assert_eq!(home.read("Projects/app/.claude/settings.json"), theirs);
    assert_eq!(home.read(SETTINGS), OWNER);
    assert!(!home.join(".local/bin/babylon").exists());
}

#[test]
fn odd_but_valid_settings_survive_install_and_uninstall_byte_for_byte() {
    let machine = Machine::new();
    let home = &machine.home;
    for odd in [
        // One line, a number too big for any machine number, escapes, and
        // things under `hooks` that are not shaped like hooks at all.
        r#"{"big":12345678901234567890123456789,"e":1.50e+3,"s":"\u00e9\ud83d\ude00\/","hooks":{"Notification":5,"PreToolUse":[1,"x",{"hooks":3},{"hooks":[null,5,{"command":7}]}]},"list":[ ]}"#,
        // Tabs, Windows line endings, no final line break.
        "{\r\n\t\"model\": \"m\",\r\n\t\"permissions\": {\r\n\t\t\"allow\": []\r\n\t}\r\n}",
        // A key written twice: the last one counts.
        "{\n  \"hooks\": {\"Stop\": []},\n  \"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"x\"}]}]}\n}\n",
    ] {
        home.claude_settings(odd);

        ok(machine.install());
        let installed = home.read(SETTINGS);
        let parsed: serde_json::Value = serde_json::from_str(&installed).expect("valid JSON");
        let command = COMMAND;
        assert_eq!(
            parsed["hooks"]["SessionStart"],
            serde_json::json!([{ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] }]),
            "{installed}"
        );
        assert_eq!(installed.matches(command).count(), 5, "{installed}");

        ok(machine.uninstall());
        assert_eq!(home.read(SETTINGS), odd);
    }
}

#[test]
fn settings_babylon_cannot_edit_safely_are_refused_with_nothing_changed() {
    let machine = Machine::new();
    let home = &machine.home;
    let path = home.join(SETTINGS);
    let refuse = |why: &str| {
        let before = home.files();
        let stderr = failed(machine.install());
        assert!(
            stderr.starts_with(&format!(
                "babylon: cannot change the Claude Code settings {}: ",
                path.display()
            )),
            "{why}: {stderr}"
        );
        assert_eq!(home.files(), before, "{why}");
    };
    for malformed in [
        "{",
        "{\"hooks\": {\"PreToolUse\": [}}",
        "{} {}",
        "[]",
        "\"settings\"",
        "null",
        "{\"hooks\": []}",
        "{\"hooks\": null}",
        "{\"hooks\": {\"PreToolUse\": {}}}",
        "{\"hooks\": {\"SessionStart\": \"x\"}}",
        "\u{feff}{}",
    ] {
        home.claude_settings(malformed);
        refuse(malformed);
    }
    fs::write(&path, b"{\"model\": \"\xff\"}").expect("write bytes that are not UTF-8");
    refuse("not UTF-8");
    home.claude_settings(OWNER);
    home.set_mode(SETTINGS, 0o444);
    refuse("read-only");
    fs::remove_file(&path).expect("remove");
    home.folder(SETTINGS);
    refuse("a folder");
}

/// A program that writes a file in place empties it first, and the file is
/// empty until that program's text lands. Taking the empty file for "no
/// settings yet" would replace everything the owner has with Babylon's two
/// hooks, so Babylon waits a moment for the text and then refuses.
#[test]
fn an_empty_or_blank_settings_file_is_refused_with_nothing_changed() {
    let refusal = |home: &Home| {
        format!(
            "babylon: cannot change the Claude Code settings {}: it is empty (if it is meant \
             to be, put `{{}}` in it); a file looks like that while another program is writing \
             it, and it was still not whole a second later, so it was left as it is\n",
            home.join(SETTINGS).display()
        )
    };
    let machine = Machine::new();
    let home = &machine.home;
    for blank in ["", " \n\t\n"] {
        home.claude_settings(blank);
        let before = home.files();

        let stderr = failed(machine.install());

        assert_eq!(stderr, refusal(home), "{blank:?}");
        assert_eq!(home.files(), before, "{blank:?}");
    }

    // Uninstall reads an emptied file the same way: Babylon's entries may
    // be in the text that has yet to land, so the binaries stay.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    home.claude_settings("");
    let before = home.files();

    let stderr = failed(machine.uninstall());

    assert_eq!(stderr, refusal(home));
    assert_eq!(home.files(), before);
}

/// A file that is not JSON and does not change while Babylon waits is not
/// a write in progress, so the refusal says the file is damaged instead of
/// blaming another program.
#[test]
fn settings_that_stay_invalid_json_are_refused_as_damaged() {
    let machine = Machine::new();
    let home = &machine.home;
    let too_deep = "[".repeat(200);
    for (text, error) in [
        ("\u{feff}{}", "expected value at line 1 column 1"),
        (
            too_deep.as_str(),
            "recursion limit exceeded at line 1 column 128",
        ),
    ] {
        home.claude_settings(text);
        let before = home.files();

        let stderr = failed(machine.install());

        assert_eq!(
            stderr,
            format!(
                "babylon: cannot change the Claude Code settings {}: it is not valid JSON \
                 ({error}); it was still the same a second later, so it is not a write in \
                 progress but a damaged file, and it was left as it is\n",
                home.join(SETTINGS).display()
            )
        );
        assert_eq!(home.files(), before);
    }
}

#[test]
fn settings_emptied_by_a_program_that_then_writes_them_whole_are_waited_for() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    // Everything but the settings is in place after this, so the install
    // below reaches the settings within a few milliseconds.
    ok(machine.install());
    // The other program read the settings before Babylon was installed,
    // changed the theme, and is now writing its text back in place: the
    // file is emptied first, and the text lands a moment later.
    let theirs = OWNER.replace(r#""theme": "auto""#, r#""theme": "dark""#);
    assert_ne!(theirs, OWNER);
    let path = home.claude_settings("");

    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            fs::write(&path, &theirs).expect("the other program writes its text");
        });
        ok(machine.install());
    });

    // Their text, whole, with Babylon's entries back in it.
    assert_eq!(
        home.read(SETTINGS),
        OWNER_INSTALLED.replace(r#""theme": "auto""#, r#""theme": "dark""#)
    );
    // The backup is their whole text, never the empty file read first.
    assert_eq!(home.read(BACKUP), theirs);
}

#[test]
fn a_named_pipe_where_the_settings_should_be_is_refused_without_waiting() {
    let machine = Machine::new();
    machine.home.fifo(SETTINGS);

    let stderr = failed(machine.install());

    assert!(stderr.contains("is not a regular file"), "{stderr}");
    assert!(!machine.home.join(".local").exists());
}

#[test]
fn surplus_registrations_in_the_settings_are_removed_and_reported() {
    let machine = Machine::new();
    let home = &machine.home;
    let command = COMMAND;
    let group = format!(
        r#"{{ "matcher": "*", "hooks": [ {{ "type": "command", "command": "{command}", "timeout": 5, "onFailure": "block" }} ] }}"#
    );
    // Three in PreToolUse, and one under an event the hook table does not
    // have.
    home.claude_settings(&format!(
        "{{\n  \"hooks\": {{\n    \"PreToolUse\": [\n      {group},\n      {group},\n      {group}\n    ],\n    \"Notification\": [\n      {group}\n    ]\n  }}\n}}\n"
    ));

    let outcome = machine.install();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: {} held a managed hook entry more than once; \
             2 surplus entries were removed\n",
            home.join(SETTINGS).display()
        )
    );
    let parsed: serde_json::Value = serde_json::from_str(&home.read(SETTINGS)).expect("JSON");
    assert_eq!(
        parsed,
        serde_json::json!({
            "hooks": {
                "PreToolUse": [{ "matcher": "*", "hooks": [
                    { "type": "command", "command": command, "timeout": 5, "onFailure": "block" }
                ] }],
                "SessionStart": [{ "hooks": [
                    { "type": "command", "command": command, "timeout": 5 }
                ] }],
                "SessionEnd": [{ "hooks": [
                    { "type": "command", "command": command, "timeout": 5 }
                ] }],
                "PostToolBatch": [{ "hooks": [
                    { "type": "command", "command": command, "timeout": 5 }
                ] }],
                "Stop": [{ "hooks": [
                    { "type": "command", "command": command, "timeout": 5 }
                ] }],
            },
            "statusLine": {
                "type": "command",
                "command": "~/.local/bin/statusline claude",
                "refreshInterval": 60
            },
        })
    );
}

#[test]
fn a_settings_symlink_that_leads_nowhere_yet_gets_its_file_and_stays_a_symlink() {
    let machine = Machine::new();
    let home = &machine.home;
    home.folder("dotfiles");
    let link = home.symlink(Path::new("../dotfiles/claude.json"), SETTINGS);

    ok(machine.install());

    assert_eq!(
        fs::read_link(&link).expect("still a symlink"),
        Path::new("../dotfiles/claude.json")
    );
    let created: serde_json::Value =
        serde_json::from_str(&home.read("dotfiles/claude.json")).expect("valid JSON");
    assert_eq!(
        created["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        COMMAND
    );
    assert_eq!(home.mode("dotfiles/claude.json"), 0o600);
}

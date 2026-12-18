//! `babylon install` and `babylon uninstall`, run against a temporary home
//! directory that holds a Claude settings file shaped like the owner's.
//!
//! `babylon install` installs the build it is run from, so each test puts a
//! build (a copy of the binary under test and a stand-in `statusline`) into
//! a Babylon checkout inside the temporary home and runs that copy.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use support::{Entry, Home, Outcome, changes};

/// The owner-shaped settings file, and the same file after install with
/// `{HOME}` still to fill in. Both are written by hand.
const OWNER: &str = include_str!("fixtures/settings/owner.json");
const OWNER_INSTALLED: &str = include_str!("fixtures/settings/owner.installed.json");

const SETTINGS: &str = ".claude/settings.json";
const RECORD: &str = ".local/state/babylon/install.toml";
const BACKUP: &str = ".local/state/babylon/claude-settings.backup.json";
const DEADLINE: Duration = Duration::from_secs(60);

/// A temporary home with a Babylon checkout at `Projects/babylon` and a
/// build in it.
struct Machine {
    home: Home,
    checkout: PathBuf,
    /// The built `babylon`, at `Projects/babylon/target/release/babylon`.
    babylon: PathBuf,
}

impl Machine {
    fn new() -> Machine {
        let home = Home::new();
        let checkout = home.git_repo("Projects/babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        let babylon = home.release_build(&checkout, "#!/bin/sh\necho statusline one\n");
        Machine {
            home,
            checkout,
            babylon,
        }
    }

    /// A machine whose Claude settings are the owner-shaped fixture.
    fn with_owner_settings() -> Machine {
        let machine = Machine::new();
        machine.home.claude_settings(OWNER);
        machine
    }

    fn install(&self) -> Outcome {
        self.home
            .run(&self.babylon, ["install"])
            .run_within(DEADLINE)
    }

    fn uninstall(&self) -> Outcome {
        self.home
            .run(&self.babylon, ["uninstall"])
            .run_within(DEADLINE)
    }

    /// The managed command string for this home.
    fn command(&self) -> String {
        format!("{}/.local/bin/babylon hook", self.home.path().display())
    }

    fn owner_installed(&self) -> String {
        OWNER_INSTALLED.replace("{HOME}", &self.home.path().display().to_string())
    }

    /// The names of the releases installed.
    fn releases(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.home.join(".local/share/babylon/releases"))
            .map(|entries| {
                entries
                    .map(|entry| {
                        entry
                            .expect("entry")
                            .file_name()
                            .into_string()
                            .expect("UTF-8")
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// The one release installed.
    fn release(&self) -> String {
        let releases = self.releases();
        assert_eq!(releases.len(), 1, "{releases:?}");
        releases[0].clone()
    }
}

/// Asserts a run succeeded and returns its standard output.
#[track_caller]
fn ok(outcome: Outcome) -> String {
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stderr, "", "{outcome:?}");
    outcome.stdout
}

/// Asserts a run failed as a command does (exit status 1, a message, no
/// output and no crash) and returns the message.
#[track_caller]
fn failed(outcome: Outcome) -> String {
    assert_eq!(outcome.code, Some(1), "{outcome:?}");
    assert_eq!(outcome.stdout, "", "{outcome:?}");
    assert!(outcome.stderr.starts_with("babylon: "), "{outcome:?}");
    assert!(!outcome.stderr.contains("panicked"), "{outcome:?}");
    outcome.stderr
}

fn contents(snapshot: &BTreeMap<PathBuf, Entry>, path: &str) -> (String, u32) {
    match snapshot.get(Path::new(path)) {
        Some(Entry::File { contents, mode, .. }) => {
            (String::from_utf8(contents.clone()).expect("UTF-8"), *mode)
        }
        other => panic!("{path} is not a file: {other:?}"),
    }
}

fn target(snapshot: &BTreeMap<PathBuf, Entry>, path: &str) -> PathBuf {
    match snapshot.get(Path::new(path)) {
        Some(Entry::Symlink { target, .. }) => target.clone(),
        other => panic!("{path} is not a symlink: {other:?}"),
    }
}

/// No temporary file of Babylon's is left anywhere.
#[track_caller]
fn assert_no_leftovers(snapshot: &BTreeMap<PathBuf, Entry>) {
    let leftovers: Vec<&PathBuf> = snapshot
        .keys()
        .filter(|path| path.to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn install_puts_the_build_in_a_release_activates_it_records_it_and_registers_the_hooks() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let before = home.files();

    let stdout = ok(machine.install());

    let release = machine.release();
    // The version, then sixteen hexadecimal digits.
    let fingerprint = release
        .strip_prefix("0.1.0-")
        .expect("starts with the version");
    assert_eq!(fingerprint.len(), 16, "{release}");
    assert!(
        fingerprint.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{release}"
    );
    assert_eq!(
        stdout,
        format!("installed babylon 0.1.0 as release {release}\n")
    );

    let after = home.files();
    let folder = format!(".local/share/babylon/releases/{release}");
    assert_eq!(
        changes(&before, &after),
        [
            format!("changed {SETTINGS}"),
            "created .local".to_string(),
            "created .local/bin".to_string(),
            "created .local/bin/babylon".to_string(),
            "created .local/bin/statusline".to_string(),
            "created .local/share".to_string(),
            "created .local/share/babylon".to_string(),
            "created .local/share/babylon/releases".to_string(),
            format!("created {folder}"),
            format!("created {folder}/babylon"),
            format!("created {folder}/statusline"),
            "created .local/state".to_string(),
            "created .local/state/babylon".to_string(),
            format!("created {BACKUP}"),
            format!("created {RECORD}"),
        ]
    );
    // The release holds the build's two binaries, executable.
    let built = fs::read(&machine.babylon).expect("read the build");
    match after.get(Path::new(&format!("{folder}/babylon"))) {
        Some(Entry::File { contents, mode, .. }) => {
            assert!(
                *contents == built,
                "the release's babylon is not the build's"
            );
            assert_eq!(*mode, 0o755);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        contents(&after, &format!("{folder}/statusline")),
        ("#!/bin/sh\necho statusline one\n".to_string(), 0o755)
    );
    // The stable symlinks lead into it, by absolute path.
    assert_eq!(
        target(&after, ".local/bin/babylon"),
        home.join(&format!("{folder}/babylon"))
    );
    assert_eq!(
        target(&after, ".local/bin/statusline"),
        home.join(&format!("{folder}/statusline"))
    );
    // The install record names the checkout, the release and the version.
    assert_eq!(
        contents(&after, RECORD).0,
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
    // The settings gained Babylon's two entries and nothing else changed;
    // the file as it was is kept, readable by the owner alone.
    assert_eq!(
        contents(&after, SETTINGS),
        (machine.owner_installed(), 0o644)
    );
    assert_eq!(contents(&after, BACKUP), (OWNER.to_string(), 0o600));
    assert_eq!(home.mode(".local/state/babylon"), 0o700);
    assert_no_leftovers(&after);

    // The stable symlink runs.
    let version = home
        .run(&home.join(".local/bin/babylon"), ["--version"])
        .run();
    assert_eq!(ok(version), "babylon 0.1.0\n");
}

#[test]
fn a_second_install_writes_nothing() {
    let machine = Machine::with_owner_settings();
    ok(machine.install());
    let release = machine.release();
    let before = machine.home.files();

    let stdout = ok(machine.install());

    assert_eq!(
        stdout,
        format!("babylon 0.1.0 is already installed as release {release}: nothing changed\n")
    );
    // Equal stamps too: no file, symlink or folder was written again.
    assert_eq!(machine.home.files(), before);
}

#[test]
fn uninstall_leaves_the_settings_as_they_were_and_removes_what_install_added() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let before = home.files();
    ok(machine.install());

    assert_eq!(ok(machine.uninstall()), "uninstalled babylon\n");

    let after = home.files();
    assert_eq!(contents(&after, SETTINGS), (OWNER.to_string(), 0o644));
    // What remains: the folders, and the settings as they were just before
    // uninstall changed them.
    assert_eq!(
        changes(&before, &after),
        [
            format!("rewritten {SETTINGS}"),
            "created .local".to_string(),
            "created .local/bin".to_string(),
            "created .local/share".to_string(),
            "created .local/state".to_string(),
            "created .local/state/babylon".to_string(),
            format!("created {BACKUP}"),
        ]
    );
    assert_eq!(contents(&after, BACKUP), (machine.owner_installed(), 0o600));

    // Again: nothing to do, nothing written.
    assert_eq!(
        ok(machine.uninstall()),
        "babylon is not installed: nothing to remove\n"
    );
    assert_eq!(home.files(), after);
}

#[test]
fn uninstall_on_a_machine_that_never_had_babylon_changes_nothing() {
    let machine = Machine::with_owner_settings();
    let before = machine.home.files();

    assert_eq!(
        ok(machine.uninstall()),
        "babylon is not installed: nothing to remove\n"
    );
    assert_eq!(machine.home.files(), before);
}

#[test]
fn a_build_in_a_linked_worktree_records_the_main_checkout() {
    let machine = Machine::new();
    let home = &machine.home;
    let worktree = home.worktree(&machine.checkout, "Trees/babylon-fix");
    let built = home.release_build(&worktree, "statusline\n");

    ok(home.run(&built, ["install"]).run_within(DEADLINE));

    let release = machine.release();
    assert_eq!(
        home.read(RECORD),
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
}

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
        (machine.owner_installed(), 0o640)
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
fn a_machine_without_claude_settings_gets_a_private_settings_file_with_only_the_hooks() {
    let machine = Machine::new();
    let home = &machine.home;

    ok(machine.install());

    let command = machine.command();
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
    ]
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
    let command = machine.command();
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
        ]
    }},
    "model": "m"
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
    let command = machine.command();
    let program = command.strip_suffix(" hook").expect("ends in hook");
    // A longer command, one with a trailing space, a bare name, and the
    // same program in Claude's `args` form.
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
          {{ "type": "command", "command": "{program}", "args": ["hook"] }}
        ]
      }}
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
    ] {
        assert!(installed.contains(&kept), "{kept} is gone from {installed}");
    }
    // Babylon added one entry of its own to each event.
    assert_eq!(
        installed
            .matches(&format!("\"command\": \"{command}\""))
            .count(),
        2
    );

    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), theirs);
}

#[test]
fn odd_but_valid_settings_survive_install_and_uninstall_byte_for_byte() {
    let machine = Machine::new();
    let home = &machine.home;
    for odd in [
        // One line, a number too big for any machine number, escapes, and
        // things under `hooks` that are not shaped like hooks at all.
        r#"{"big":12345678901234567890123456789,"e":1.50e+3,"s":"\u00e9\ud83d\ude00\/","hooks":{"Stop":5,"PreToolUse":[1,"x",{"hooks":3},{"hooks":[null,5,{"command":7}]}]},"list":[ ]}"#,
        // Tabs, Windows line endings, no final line break.
        "{\r\n\t\"model\": \"m\",\r\n\t\"permissions\": {\r\n\t\t\"allow\": []\r\n\t}\r\n}",
        // A key written twice: the last one counts.
        "{\n  \"hooks\": {\"Stop\": []},\n  \"hooks\": {\"Stop\": [{\"hooks\": [{\"type\": \"command\", \"command\": \"x\"}]}]}\n}\n",
    ] {
        home.claude_settings(odd);

        ok(machine.install());
        let installed = home.read(SETTINGS);
        let parsed: serde_json::Value = serde_json::from_str(&installed).expect("valid JSON");
        let command = machine.command();
        assert_eq!(
            parsed["hooks"]["SessionStart"],
            serde_json::json!([{ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] }]),
            "{installed}"
        );
        assert_eq!(installed.matches(&command).count(), 2, "{installed}");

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
    let command = machine.command();
    let group = format!(
        r#"{{ "matcher": "*", "hooks": [ {{ "type": "command", "command": "{command}", "timeout": 5, "onFailure": "block" }} ] }}"#
    );
    // Three in PreToolUse, and one under an event the hook table does not
    // have.
    home.claude_settings(&format!(
        "{{\n  \"hooks\": {{\n    \"PreToolUse\": [\n      {group},\n      {group},\n      {group}\n    ],\n    \"Stop\": [\n      {group}\n    ]\n  }}\n}}\n"
    ));

    let outcome = machine.install();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: {} registered Babylon's hook more than once; \
             2 surplus registration(s) removed\n",
            home.join(SETTINGS).display()
        )
    );
    let parsed: serde_json::Value = serde_json::from_str(&home.read(SETTINGS)).expect("JSON");
    assert_eq!(
        parsed,
        serde_json::json!({ "hooks": {
            "PreToolUse": [{ "matcher": "*", "hooks": [
                { "type": "command", "command": command, "timeout": 5, "onFailure": "block" }
            ] }],
            "SessionStart": [{ "hooks": [
                { "type": "command", "command": command, "timeout": 5 }
            ] }],
        } })
    );
}

#[test]
fn a_registration_in_a_projects_own_settings_is_reported_as_a_duplicate() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let command = machine.command();
    home.git_repo("Projects/app");
    let local = home.write(
        "Projects/app/.claude/settings.local.json",
        &format!(
            r#"{{ "hooks": {{ "PreToolUse": [ {{ "hooks": [ {{ "type": "command", "command": "{command}" }} ] }} ] }} }}"#
        ),
    );
    // Another project's hooks are no duplicate.
    home.git_repo("Projects/other");
    home.write(
        "Projects/other/.claude/settings.json",
        r#"{ "hooks": { "PreToolUse": [ { "hooks": [ { "type": "command", "command": "lint" } ] } ] } }"#,
    );
    let project_files = home.read("Projects/app/.claude/settings.local.json");

    let outcome = machine.install();

    let user = home.join(SETTINGS);
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: duplicate registration: {local} also registers Babylon's hook \
             (PreToolUse), which {user} already does; remove it from {local}\n",
            local = local.display(),
            user = user.display()
        )
    );
    // Reported, never edited.
    assert_eq!(
        home.read("Projects/app/.claude/settings.local.json"),
        project_files
    );

    let outcome = machine.uninstall();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: {local} still registers Babylon's hook (PreToolUse), which no \
             longer exists, so Claude Code will block tool calls there; remove it from {local}\n",
            local = local.display()
        )
    );
}

#[test]
fn install_refuses_what_it_cannot_install_safely_with_nothing_changed() {
    // Something that is not Babylon's stands where a stable symlink goes.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.write(".local/bin/statusline", "someone else's program\n");
    let before = home.files();
    let stderr = failed(machine.install());
    assert_eq!(
        stderr,
        format!(
            "babylon: {} exists and is not Babylon's symlink, so nothing was installed; move \
             it away and run the command again\n",
            home.join(".local/bin/statusline").display()
        )
    );
    assert_eq!(home.files(), before);

    // The build has no statusline.
    let machine = Machine::with_owner_settings();
    fs::remove_file(machine.checkout.join("target/release/statusline")).expect("remove");
    let before = machine.home.files();
    let stderr = failed(machine.install());
    assert!(stderr.contains("the build is incomplete"), "{stderr}");
    assert_eq!(machine.home.files(), before);

    // The checkout's registry is broken: every hook would fail closed.
    let machine = Machine::with_owner_settings();
    machine
        .home
        .registry(&machine.checkout, "projects_root = [\n");
    let before = machine.home.files();
    let stderr = failed(machine.install());
    assert!(
        stderr.contains("cannot serve as Babylon's checkout"),
        "{stderr}"
    );
    assert_eq!(machine.home.files(), before);

    // The program is not a build inside a checkout.
    let home = Home::new();
    home.claude_settings(OWNER);
    let stray = home.release_build(&home.folder("Downloads"), "statusline\n");
    let before = home.files();
    let stderr = failed(home.run(&stray, ["install"]).run_within(DEADLINE));
    assert!(
        stderr.contains("is not a build inside a Babylon checkout"),
        "{stderr}"
    );
    assert_eq!(home.files(), before);
}

#[test]
fn an_installed_babylon_cannot_install_itself_again() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let before = home.files();

    let stderr = failed(
        home.run(&home.join(".local/bin/babylon"), ["install"])
            .run_within(DEADLINE),
    );

    assert!(
        stderr.contains("is not a build inside a Babylon checkout"),
        "{stderr}"
    );
    assert_eq!(home.files(), before);
}

#[test]
fn a_home_directory_with_a_space_is_refused() {
    let machine = Machine::new();
    let spaced = machine.home.folder("my home");

    let outcome = machine
        .home
        .run(&machine.babylon, ["install"])
        .env("HOME", &spaced)
        .run_within(DEADLINE);

    assert_eq!(
        failed(outcome),
        format!(
            "babylon: the home directory {} has a space or another character that cannot go \
             in a hook command, so Babylon cannot be installed there\n",
            spaced.display()
        )
    );
    assert_eq!(fs::read_dir(&spaced).expect("read").count(), 0);
}

#[test]
fn install_and_uninstall_take_no_arguments_and_never_prompt() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    for name in ["install", "uninstall"] {
        let outcome = home.run(&machine.babylon, [name, "--force"]).run();
        assert_eq!(outcome.code, Some(2), "{outcome:?}");
        assert!(
            outcome.stderr.starts_with(&format!(
                "babylon: unexpected argument `--force` for {name}\n"
            )),
            "{outcome:?}"
        );
    }
    assert!(!home.join(".local").exists());

    // Standard input is left open with nothing on it: a prompt would wait
    // for ever, and the deadline would fail the test.
    for name in ["install", "uninstall"] {
        let outcome = home
            .run(&machine.babylon, [name])
            .stdin_left_open()
            .run_within(DEADLINE);
        assert_eq!(outcome.code, Some(0), "{outcome:?}");
    }
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn a_new_build_gets_its_own_release_and_the_settings_are_not_rewritten() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    let before = home.files();

    home.release_build(&machine.checkout, "#!/bin/sh\necho statusline two\n");
    ok(machine.install());

    let releases = machine.releases();
    assert_eq!(releases.len(), 2, "{releases:?}");
    let second = releases
        .iter()
        .find(|name| **name != first)
        .expect("a new release");
    let after = home.files();
    let folder = format!(".local/share/babylon/releases/{second}");
    // The settings and their backup are not in this list: not rewritten.
    assert_eq!(
        changes(&before, &after),
        [
            "changed .local/bin/babylon".to_string(),
            "changed .local/bin/statusline".to_string(),
            format!("created {folder}"),
            format!("created {folder}/babylon"),
            format!("created {folder}/statusline"),
            format!("changed {RECORD}"),
            // The new build itself, in the checkout.
            "changed Projects/babylon/target/release/statusline".to_string(),
        ]
    );
    // The release it replaced is still there.
    assert!(releases.contains(&first));
    assert_eq!(
        target(&after, ".local/bin/statusline"),
        home.join(&format!("{folder}/statusline"))
    );
    assert_eq!(
        contents(&after, RECORD).0,
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{second}\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
}

#[test]
fn the_stable_symlink_is_never_missing_while_builds_replace_each_other() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let link = home.join(".local/bin/statusline");
    let done = AtomicBool::new(false);

    std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let mut looks = 0u64;
            while !done.load(Ordering::Relaxed) {
                // `metadata` follows the symlink: it fails if the link, or
                // the file it names, is missing even for an instant.
                let found = fs::metadata(&link);
                assert!(
                    found.is_ok_and(|file| file.is_file()),
                    "after {looks} looks"
                );
                looks += 1;
            }
        });
        for round in 0..6 {
            home.release_build(&machine.checkout, &format!("statusline {round}\n"));
            ok(machine.install());
        }
        done.store(true, Ordering::Relaxed);
        watcher
            .join()
            .expect("the watcher saw the symlink every time");
    });
}

#[test]
fn several_installs_at_once_all_succeed_and_leave_one_registration() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;

    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..6).map(|_| scope.spawn(|| machine.install())).collect();
        for run in runs {
            let outcome = run.join().expect("install ran");
            assert_eq!(outcome.code, Some(0), "{outcome:?}");
            assert_eq!(outcome.stderr, "", "{outcome:?}");
        }
    });

    assert_eq!(home.read(SETTINGS), machine.owner_installed());
    machine.release();
    assert_no_leftovers(&home.files());
}

#[test]
fn installs_racing_uninstalls_end_either_installed_or_not() {
    let machine = Machine::with_owner_settings();

    for _ in 0..4 {
        std::thread::scope(|scope| {
            let runs = [
                scope.spawn(|| machine.install()),
                scope.spawn(|| machine.uninstall()),
                scope.spawn(|| machine.install()),
                scope.spawn(|| machine.uninstall()),
            ];
            for run in runs {
                let outcome = run.join().expect("ran");
                assert_eq!(outcome.code, Some(0), "{outcome:?}");
            }
        });
        assert_consistent(&machine);
    }
}

/// The machine is wholly installed or wholly not: hook entries exist only
/// together with the binary and the install record they need.
#[track_caller]
fn assert_consistent(machine: &Machine) {
    let home = &machine.home;
    let settings = home.read(SETTINGS);
    let runs = fs::metadata(home.join(".local/bin/babylon")).is_ok_and(|file| file.is_file());
    let recorded = home.join(RECORD).is_file();
    if settings == machine.owner_installed() {
        assert!(runs && recorded, "hooks registered without what they run");
    } else {
        assert_eq!(settings, OWNER, "the settings are neither state");
    }
}

#[test]
fn a_run_killed_at_any_moment_leaves_whole_settings_and_no_hook_without_its_binary() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let start = |name: &str| {
        Command::new(&machine.babylon)
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("babylon starts")
    };
    for round in 0..40u64 {
        // Install from nothing on even rounds, uninstall on odd ones, each
        // killed a little later than the round before.
        let name = if round % 2 == 0 {
            "install"
        } else {
            "uninstall"
        };
        let mut child = start(name);
        std::thread::sleep(Duration::from_micros(round * 3000));
        let _ = child.kill();
        child.wait().expect("babylon ended");
        assert_consistent(&machine);
        if round % 2 == 1 {
            ok(machine.uninstall());
        }
    }
    // Whatever the killed runs left, the next ones finish the job and tidy
    // up after them.
    ok(machine.install());
    assert_eq!(home.read(SETTINGS), machine.owner_installed());
    assert_no_leftovers(&home.files());
    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn temporary_files_left_by_a_killed_run_are_cleared() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let release = machine.release();
    home.write(".claude/.settings.json.babylon-99999.tmp", "{");
    home.write(".local/bin/.babylon.babylon-99999.tmp", "");
    home.write(
        ".local/state/babylon/.install.toml.babylon-99999.tmp",
        "check",
    );
    home.write(
        &format!(".local/share/babylon/releases/{release}/.statusline.babylon-99999.tmp"),
        "half",
    );
    // Someone else's file with a similar name stays.
    home.write(".claude/.settings.json.12345.tmp", "theirs");

    ok(machine.install());

    let after = home.files();
    let left: Vec<&PathBuf> = after
        .keys()
        .filter(|path| path.to_string_lossy().ends_with(".tmp"))
        .collect();
    assert_eq!(left, [Path::new(".claude/.settings.json.12345.tmp")]);
}

#[test]
fn an_install_gives_up_when_another_holds_the_lock_and_changes_nothing() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let state = home.folder(".local/state/babylon");
    let lock = fs::File::open(&state).expect("open the state folder");
    lock.lock().expect("take the lock");
    let before = home.files();

    let stderr = failed(machine.install());

    assert_eq!(
        stderr,
        format!(
            "babylon: another process still holds the lock on {} after 10 seconds, so nothing \
             was changed; if it is another `babylon install` or `babylon uninstall`, wait for \
             it to finish or stop it if it is stuck, then run this command again\n",
            state.display()
        )
    );
    assert_eq!(home.files(), before);

    // Released in time, the lock only delays.
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(lock);
        });
        ok(machine.install());
    });
    assert_eq!(home.read(SETTINGS), machine.owner_installed());
}

#[test]
fn uninstall_stops_before_the_binaries_when_the_hook_entries_cannot_be_removed() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    // The settings were damaged after install: Babylon's entries may still
    // be in there, and cannot be taken out.
    home.claude_settings("{ \"hooks\": ");
    let before = home.files();

    let stderr = failed(machine.uninstall());

    assert!(
        stderr.starts_with(&format!(
            "babylon: cannot change the Claude Code settings {}: it is not valid JSON",
            home.join(SETTINGS).display()
        )),
        "{stderr}"
    );
    // The binaries, the symlinks and the install record are all still there.
    assert_eq!(home.files(), before);
}

#[test]
fn a_damaged_install_record_is_repaired_by_install_and_does_not_stop_uninstall() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let record = home.read(RECORD);

    home.write(RECORD, "checkout = [\n");
    ok(machine.install());
    assert_eq!(home.read(RECORD), record);

    home.write(RECORD, "\u{0}not a record");
    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
    assert!(!home.join(RECORD).exists());
    assert!(!home.join(".local/share/babylon").exists());
}

#[test]
fn uninstall_leaves_a_program_that_is_not_babylons_symlink() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let theirs = home.join(".local/bin/statusline");
    fs::remove_file(&theirs).expect("remove the symlink");
    home.write(".local/bin/statusline", "someone else's program\n");

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: {} is not Babylon's symlink and was left in place\n",
            theirs.display()
        )
    );
    assert_eq!(
        home.read(".local/bin/statusline"),
        "someone else's program\n"
    );
    assert!(fs::symlink_metadata(home.join(".local/bin/babylon")).is_err());
}

#[test]
fn the_registered_command_answers_a_hook_and_never_crashes_on_a_damaged_installation() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    // What Claude Code runs: the managed command string, through a shell.
    let hook = |payload: &str| {
        home.run(Path::new("/bin/sh"), ["-c", machine.command().as_str()])
            .stdin(payload)
            .run_within(DEADLINE)
    };
    let tool_use = format!(
        r#"{{"hook_event_name":"PreToolUse","cwd":"{cwd}","tool_name":"Read","tool_input":{{"file_path":"{cwd}/README.md"}}}}"#,
        cwd = machine.checkout.display()
    );
    let session_start = format!(
        r#"{{"hook_event_name":"SessionStart","cwd":"{}","source":"startup"}}"#,
        machine.checkout.display()
    );

    // Installed: in a project, no objection and nothing said.
    for payload in [&tool_use, &session_start] {
        let outcome = hook(payload);
        assert_eq!(
            (outcome.code, outcome.stdout.as_str()),
            (Some(0), ""),
            "{outcome:?}"
        );
        assert_eq!(outcome.stderr, "", "{outcome:?}");
    }

    // A damaged or missing install record: the enforcement hook blocks with
    // a reason (exit status 2), the lifecycle hook lets the session start,
    // and neither crashes.
    for damage in [
        Some("checkout = [\n"),
        Some(""),
        Some("checkout = \"relative\"\n"),
        None,
    ] {
        match damage {
            Some(text) => drop(home.write(RECORD, text)),
            None => fs::remove_file(home.join(RECORD)).expect("remove the record"),
        }
        let blocked = hook(&tool_use);
        assert_eq!(blocked.code, Some(2), "{damage:?}: {blocked:?}");
        assert_eq!(blocked.stdout, "", "{blocked:?}");
        assert!(
            blocked.stderr.starts_with(
                "babylon hook: Babylon blocked this operation because its hook failed: "
            ),
            "{blocked:?}"
        );
        let open = hook(&session_start);
        assert_eq!(
            (open.code, open.stdout.as_str(), open.stderr.as_str()),
            (Some(0), "", "")
        );
    }

    // Uninstalled: the settings no longer name the command, and it is gone.
    ok(machine.install());
    ok(machine.uninstall());
    assert!(!home.read(SETTINGS).contains(&machine.command()));
    assert_eq!(hook(&tool_use).code, Some(127));
}

#[test]
fn no_environment_variable_moves_what_install_writes() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let elsewhere = home.folder("elsewhere");
    let other_checkout = home.git_repo("Other/babylon");
    home.registry(&other_checkout, "projects_root = \"~/Other\"\n");

    let outcome = home
        .run(&machine.babylon, ["install"])
        .env("XDG_BIN_HOME", elsewhere.join("bin"))
        .env("XDG_DATA_HOME", elsewhere.join("data"))
        .env("XDG_STATE_HOME", elsewhere.join("state"))
        .env("XDG_CONFIG_HOME", elsewhere.join("config"))
        .env("BABYLON_ROOT", &other_checkout)
        .run_within(DEADLINE);

    ok(outcome);
    let release = machine.release();
    assert_eq!(fs::read_dir(&elsewhere).expect("read").count(), 0);
    assert_eq!(
        home.read(RECORD),
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
    assert_eq!(home.read(SETTINGS), machine.owner_installed());
    assert!(home.join(".local/bin/babylon").exists());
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
        machine.command()
    );
    assert_eq!(home.mode("dotfiles/claude.json"), 0o600);
}

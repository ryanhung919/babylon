//! `babylon install` and `babylon uninstall`, run against a temporary home
//! directory that holds a Claude settings file shaped like the owner's.
//!
//! `babylon install` installs the build it is run from, so each test puts a
//! build (a copy of the binary under test and a stand-in `statusline`) into
//! a Babylon checkout inside the temporary home and runs that copy.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use support::{Entry, Home, Outcome, changes, nonce_of, without_nonce};

/// The owner-shaped settings file, and the same file after install. Both
/// are written by hand.
const OWNER: &str = include_str!("fixtures/settings/owner.json");
const OWNER_INSTALLED: &str = include_str!("fixtures/settings/owner.installed.json");

/// The managed command string, the same on every machine. Claude Code hands
/// it to a shell, which reads the leading `~` as the home directory.
const COMMAND: &str = "~/.local/bin/babylon hook";

const SETTINGS: &str = ".claude/settings.json";
const RECORD: &str = ".local/state/babylon/install.toml";
const BACKUP: &str = ".local/state/babylon/claude-settings.backup.json";
const PREVIOUS: &str = ".local/bin/babylon-previous";
const SNAPSHOT: &str = ".local/state/babylon/registry-snapshot.toml";
const DEADLINE: Duration = Duration::from_secs(60);

/// What install prints after its result, written by hand: the one command
/// that recovers from a broken current binary. With a previous release
/// kept, it goes back to it; on a first install it removes the hooks.
const ROLL_BACK: &str = "if this release breaks your agent's tools, go back to the previous one \
with:\n  ~/.local/bin/babylon-previous rollback\n";
const NO_PREVIOUS: &str = "there is no previous release to go back to; if this release breaks your \
agent's tools, remove Babylon's managed hook entries with:\n  ~/.local/bin/babylon uninstall\nthat works only \
while ~/.local/bin/babylon can start; if it cannot, see \"Recovering from a broken Babylon\" in \
the README\n";

/// What rollback prints after its result, written by hand.
const STILL_BLOCKED: &str = "if Babylon still blocks your agent's tools, remove its managed hook entries with:\n  \
~/.local/bin/babylon uninstall\n";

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

    /// Puts another build in the checkout (another `statusline` makes it
    /// another release), installs it and returns install's output.
    fn install_build(&self, statusline: &str) -> String {
        self.home.release_build(&self.checkout, statusline);
        ok(self.install())
    }

    /// The release the stable symlink at `link` leads into.
    fn release_at(&self, link: &str) -> String {
        let target = fs::read_link(self.home.join(link)).expect("a symlink");
        let folder = target.parent().expect("inside a release folder");
        assert_eq!(
            folder.parent(),
            Some(self.home.join(".local/share/babylon/releases").as_path())
        );
        folder
            .file_name()
            .and_then(|name| name.to_str())
            .expect("UTF-8")
            .to_string()
    }

    /// Runs a command line the way the owner pastes it into a terminal:
    /// through a shell, which reads `~` as the home directory.
    fn shell(&self, line: &str) -> Outcome {
        self.home
            .run(Path::new("/bin/sh"), ["-c", line])
            .run_within(DEADLINE)
    }

    /// What Claude Code does before a tool call in the checkout: runs the
    /// managed command through a shell with a `PreToolUse` payload.
    fn hook(&self) -> Outcome {
        let payload = format!(
            r#"{{"hook_event_name":"PreToolUse","cwd":"{cwd}","tool_name":"Read","tool_input":{{"file_path":"{cwd}/README.md"}}}}"#,
            cwd = self.checkout.display()
        );
        self.home
            .run(Path::new("/bin/sh"), ["-c", COMMAND])
            .stdin(payload)
            .run_within(DEADLINE)
    }

    /// The install record's text for `release`, written out by hand, with
    /// `<nonce>` where the activation's nonce is: compare it with
    /// [`without_nonce`] of the record.
    fn record(&self, release: &str) -> String {
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}.<nonce>\"\nversion = \"0.1.0\"\n",
            self.checkout.display()
        )
    }

    /// The install record's text after a rollback to `release` from the
    /// release `from`, as [`Machine::record`] gives it.
    fn rolled_back(&self, release: &str, from: &str) -> String {
        format!("{}rolled_back_from = \"{from}\"\n", self.record(release))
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

/// The command install or rollback printed: the one line set in by two
/// spaces.
#[track_caller]
fn printed_command(stdout: &str) -> &str {
    let commands: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("  "))
        .collect();
    assert_eq!(commands.len(), 1, "{stdout}");
    commands[0]
}

/// The hook has no objection and says nothing.
#[track_caller]
fn assert_no_objection(outcome: &Outcome) {
    assert_eq!(
        (
            outcome.code,
            outcome.stdout.as_str(),
            outcome.stderr.as_str()
        ),
        (Some(0), "", ""),
    );
}

/// No temporary file of Babylon's is left anywhere, nor the self-test's
/// scratch folder.
#[track_caller]
fn assert_no_scratch(home: &Home) {
    assert!(!home.join(".local/state/babylon/self-test").exists());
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
        format!("installed babylon 0.1.0 as release {release}\n{NO_PREVIOUS}")
    );
    assert_no_scratch(home);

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
            format!("created {folder}/install.toml"),
            format!("created {folder}/statusline"),
            "created .local/state".to_string(),
            "created .local/state/babylon".to_string(),
            format!("created {BACKUP}"),
            format!("created {RECORD}"),
            format!("created {SNAPSHOT}"),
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
        without_nonce(&contents(&after, RECORD).0),
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}.<nonce>\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
    // The first snapshot: the checkout's registry, validated, tagged with
    // the release. Twenty-nine bytes; the checksum worked out by hand.
    // Its tag is the install record's identity, nonce and all.
    let snapshot = contents(&after, SNAPSHOT);
    assert_eq!(nonce_of(&snapshot.0), nonce_of(&contents(&after, RECORD).0));
    assert_eq!(
        (without_nonce(&snapshot.0), snapshot.1),
        (
            format!(
                "# Babylon's last-known-good copy of the registry. Babylon writes this file; \
                 do not edit it.\n# schema: 1\n# installation: {release}.<nonce>\n# length: 29\n\
                 # fnv1a64: 3f156e0e00a7f7dc\nprojects_root = \"~/Projects\"\n"
            ),
            0o644
        )
    );
    // The settings gained Babylon's two entries and nothing else changed;
    // the file as it was is kept, readable by the owner alone.
    assert_eq!(
        contents(&after, SETTINGS),
        (OWNER_INSTALLED.to_string(), 0o644)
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
        format!(
            "babylon 0.1.0 is already installed as release {release}: nothing changed\n\
             {NO_PREVIOUS}"
        )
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
    assert_eq!(
        contents(&after, BACKUP),
        (OWNER_INSTALLED.to_string(), 0o600)
    );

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
    // The commit is the worktree's, as git itself names it.
    let head = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&worktree)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", home.path())
        .output()
        .expect("git runs");
    let head = String::from_utf8(head.stdout).expect("UTF-8");
    assert_eq!(
        without_nonce(&home.read(RECORD)),
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}.<nonce>\"\nversion = \"0.1.0\"\n\
             commit = \"{}\"\n",
            machine.checkout.display(),
            head.trim()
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
fn a_machine_without_claude_settings_gets_a_private_settings_file_with_only_the_hooks() {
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
        2
    );

    // Uninstall leaves them too, and warns about each one that runs
    // Babylon's hook, which will fail once Babylon is gone. The `args`
    // form runs `~/.local/bin/babylon` with no `hook` in its command, so
    // it is not recognised.
    let outcome = machine.uninstall();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, "uninstalled babylon\n");
    let user = home.join(SETTINGS);
    assert_eq!(
        outcome.stderr,
        [
            format!("{command} --verbose"),
            format!("{command} "),
            "babylon hook".to_string(),
            full,
        ]
        .iter()
        .map(|handler| left_in_place(&user, "PreToolUse", handler))
        .collect::<String>()
    );
    assert_eq!(home.read(SETTINGS), theirs);
}

/// The warning uninstall prints for a handler in the settings file `path`
/// that runs Babylon as `command`, which is not the managed command.
fn left_in_place(path: &Path, event: &str, command: &str) -> String {
    format!(
        "babylon: warning: {} has a {event} handler that runs Babylon as `{command}`, which is \
         not Babylon's managed hook entry and was left in place; it will fail now that Babylon \
         is gone, so delete it by hand\n",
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
    assert_eq!(outcome.stdout, "uninstalled babylon\n");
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
        let command = COMMAND;
        assert_eq!(
            parsed["hooks"]["SessionStart"],
            serde_json::json!([{ "hooks": [{ "type": "command", "command": command, "timeout": 5 }] }]),
            "{installed}"
        );
        assert_eq!(installed.matches(command).count(), 2, "{installed}");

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
        "{{\n  \"hooks\": {{\n    \"PreToolUse\": [\n      {group},\n      {group},\n      {group}\n    ],\n    \"Stop\": [\n      {group}\n    ]\n  }}\n}}\n"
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

/// A project settings file that holds one managed hook entry, in a group
/// it shares with the project's own hook, and the same file without it.
const PROJECT_REGISTERED: &str = r#"{"permissions":{"allow":["Bash(ls:*)"]},"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"lint"},{"type":"command","command":"~/.local/bin/babylon hook"}]}]}}"#;
const PROJECT_UNREGISTERED: &str = r#"{"permissions":{"allow":["Bash(ls:*)"]},"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"lint"}]}]}}"#;

/// The copy uninstall kept of a project settings file that held `original`.
fn project_backup(home: &Home, original: &str) -> PathBuf {
    let user = home.join(BACKUP);
    let mut found: Vec<PathBuf> = fs::read_dir(home.join(".local/state/babylon"))
        .expect("the state folder")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            let name = path.file_name().and_then(|name| name.to_str());
            name.is_some_and(|name| name.starts_with("claude-settings.backup."))
                && *path != user
                && fs::read_to_string(path).is_ok_and(|text| text == original)
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

/// What uninstall prints for a project settings file it edited.
fn removed_from(path: &Path, events: &str, backup: &Path) -> String {
    format!(
        "removed the managed hook entry from {} ({events}); the file as it was is kept at {}\n",
        path.display(),
        backup.display()
    )
}

#[test]
fn a_registration_in_a_projects_own_settings_is_reported_by_install_and_removed_by_uninstall() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    let local = home.write(
        "Projects/app/.claude/settings.local.json",
        PROJECT_REGISTERED,
    );
    // Another project's hooks are no duplicate.
    home.git_repo("Projects/other");
    let other = r#"{ "hooks": { "PreToolUse": [ { "hooks": [ { "type": "command", "command": "lint" } ] } ] } }"#;
    home.write("Projects/other/.claude/settings.json", other);

    let outcome = machine.install();

    let user = home.join(SETTINGS);
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: duplicate registration: {local} also holds a managed hook entry \
             (PreToolUse), which {user} already does; remove it from {local}\n",
            local = local.display(),
            user = user.display()
        )
    );
    // Reported, never edited by install.
    assert_eq!(
        home.read("Projects/app/.claude/settings.local.json"),
        PROJECT_REGISTERED
    );

    // Uninstall removes the executables. An entry left in a project's file
    // would then name a program that is gone, and Claude Code blocks a tool
    // call when an enforcement hook's program is missing. A handler whose
    // command is exactly the managed one is Babylon's wherever it stands,
    // so uninstall takes it out of those files too, and says so. A second
    // file holds both entries, in the owner's own layout.
    let shared = home.write("Projects/app/.claude/settings.json", OWNER_INSTALLED);

    let stdout = ok(machine.uninstall());

    assert_eq!(home.read("Projects/app/.claude/settings.json"), OWNER);
    assert_eq!(
        home.read("Projects/app/.claude/settings.local.json"),
        PROJECT_UNREGISTERED
    );
    assert_eq!(home.read("Projects/other/.claude/settings.json"), other);
    assert_eq!(home.read(SETTINGS), OWNER);
    assert_eq!(
        stdout,
        format!(
            "{}{}uninstalled babylon\n",
            removed_from(
                &shared,
                "PreToolUse, SessionStart",
                &project_backup(home, OWNER_INSTALLED)
            ),
            removed_from(
                &local,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            ),
        )
    );
    assert!(!home.join(".local/bin/babylon").exists());
    assert!(!home.join(".local/share/babylon").exists());
}

#[test]
fn uninstall_refuses_with_nothing_changed_when_a_projects_settings_cannot_be_edited_safely() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    home.git_repo("Projects/zeta");
    ok(machine.install());
    // One file uninstall could edit, in a project that comes first, and
    // one it cannot: neither may be touched.
    home.write("Projects/app/.claude/settings.json", PROJECT_REGISTERED);
    let ending = "nothing was uninstalled. That file may hold a managed hook entry, and Claude \
                  Code blocks tool calls on a hook entry whose program is gone: put the file \
                  right or delete it, then run `babylon uninstall` again\n";

    // Not JSON: half-written for good, or damaged. Whether it holds the
    // entry cannot be told.
    let damaged = home.write(
        "Projects/zeta/.claude/settings.local.json",
        "{ \"hooks\": { \"PreToolUse\": [ { \"hooks\": [ { \"command\": \"~/.local/bin/babylon hook\"",
    );
    let before = home.files();
    let stderr = failed(machine.uninstall());
    assert!(
        stderr.starts_with(&format!(
            "babylon: cannot change the Claude Code settings {}: it is not valid JSON (",
            damaged.display()
        )),
        "{stderr}"
    );
    assert!(stderr.ends_with(ending), "{stderr}");
    assert_eq!(home.files(), before);

    // Read-only, with the entry in it.
    home.write(
        "Projects/zeta/.claude/settings.local.json",
        PROJECT_REGISTERED,
    );
    home.set_mode("Projects/zeta/.claude/settings.local.json", 0o444);
    let before = home.files();
    assert_eq!(
        failed(machine.uninstall()),
        format!(
            "babylon: cannot change the Claude Code settings {path}: {path} is read-only, so \
             it was not changed; {ending}",
            path = damaged.display()
        )
    );
    assert_eq!(home.files(), before);

    // Put right, both files are edited and uninstall goes through.
    home.set_mode("Projects/zeta/.claude/settings.local.json", 0o644);
    let stdout = ok(machine.uninstall());
    assert!(stdout.ends_with("uninstalled babylon\n"), "{stdout}");
    assert_eq!(
        home.read("Projects/app/.claude/settings.json"),
        PROJECT_UNREGISTERED
    );
    assert_eq!(
        home.read("Projects/zeta/.claude/settings.local.json"),
        PROJECT_UNREGISTERED
    );
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn uninstall_waits_for_a_projects_settings_that_another_program_is_writing() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    ok(machine.install());
    // The other program has emptied the file and writes its text, with the
    // entry in it, a moment later. Taken for "no registration", the entry
    // would outlive the program it runs.
    let path = home.write("Projects/app/.claude/settings.json", "");

    let stdout = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            fs::write(&path, PROJECT_REGISTERED).expect("the other program writes its text");
        });
        ok(machine.uninstall())
    });

    assert_eq!(
        home.read("Projects/app/.claude/settings.json"),
        PROJECT_UNREGISTERED
    );
    assert_eq!(
        stdout,
        format!(
            "{}uninstalled babylon\n",
            removed_from(
                &path,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            )
        )
    );
}

#[test]
fn uninstall_with_an_unreadable_install_record_still_searches_and_says_what_it_could_not() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    ok(machine.install());
    let path = home.write("Projects/app/.claude/settings.json", PROJECT_REGISTERED);

    // The record is damaged, and so is the registry. The release's own copy
    // of the record still names the checkout, but the snapshot cannot stand
    // in for the registry without the identity the record held: only the
    // checkout's own settings can be looked at, and uninstall says so.
    home.write(RECORD, "\u{0}not a record");
    break_registry(&machine);
    let outcome = machine.uninstall();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, "uninstalled babylon\n");
    let start = format!(
        "babylon: warning: the projects could not be found (the registry {} is invalid: ",
        machine.checkout.join("config/projects.toml").display()
    );
    let end = format!(
        "), so only {} was searched for settings files that hold a managed hook entry; if a \
         project's .claude/settings.json or .claude/settings.local.json runs `{COMMAND}`, \
         remove that entry by hand\n",
        machine.checkout.display()
    );
    assert!(
        outcome.stderr.starts_with(&start) && outcome.stderr.ends_with(&end),
        "{outcome:?}"
    );
    assert_eq!(outcome.stderr.lines().count(), 1, "{outcome:?}");
    assert_eq!(
        home.read("Projects/app/.claude/settings.json"),
        PROJECT_REGISTERED
    );
    assert_eq!(home.read(SETTINGS), OWNER);
    assert_eq!(
        fs::read_to_string(&path).ok().as_deref(),
        Some(PROJECT_REGISTERED)
    );
}

#[test]
fn uninstall_finds_the_projects_through_the_releases_record_or_the_snapshot() {
    // The install record is damaged: the release's own copy of it names the
    // checkout, whose registry says where the projects are.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    ok(machine.install());
    let path = home.write("Projects/app/.claude/settings.json", PROJECT_REGISTERED);
    home.write(RECORD, "\u{0}not a record");
    let stdout = ok(machine.uninstall());
    assert_eq!(
        stdout,
        format!(
            "{}uninstalled babylon\n",
            removed_from(
                &path,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            )
        )
    );

    // The registry is damaged: the snapshot this installation wrote says
    // where the projects are.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    ok(machine.install());
    let path = home.write("Projects/app/.claude/settings.json", PROJECT_REGISTERED);
    break_registry(&machine);
    let stdout = ok(machine.uninstall());
    assert_eq!(
        stdout,
        format!(
            "{}uninstalled babylon\n",
            removed_from(
                &path,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            )
        )
    );

    // Nothing names a checkout any more: no settings file but the
    // user-level one can be searched, and uninstall says so.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.git_repo("Projects/app");
    ok(machine.install());
    home.write("Projects/app/.claude/settings.json", PROJECT_REGISTERED);
    home.write(RECORD, "\u{0}not a record");
    let copy = format!(
        ".local/share/babylon/releases/{}/install.toml",
        machine.release()
    );
    fs::remove_file(home.join(&copy)).expect("remove the release's copy of the record");
    let outcome = machine.uninstall();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, "uninstalled babylon\n");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: Babylon's checkout could not be found (there is no usable \
             install record at {record}, and no release holds a copy of one), so no project's \
             settings file was searched for a managed hook entry; if a project's \
             .claude/settings.json or .claude/settings.local.json runs `{COMMAND}`, remove that \
             entry by hand\n",
            record = home.join(RECORD).display(),
        )
    );
    assert_eq!(home.read(SETTINGS), OWNER);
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
fn a_home_directory_with_a_space_gets_the_same_command_and_the_command_runs() {
    let outer = Home::new();
    let spaced = outer.folder("my home");
    let checkout = outer.git_repo("my home/Projects/babylon");
    outer.registry(&checkout, "projects_root = \"~/Projects\"\n");
    let babylon = outer.release_build(&checkout, "statusline\n");

    ok(outer
        .run(&babylon, ["install"])
        .env("HOME", &spaced)
        .run_within(DEADLINE));

    // The command names no home directory, so a space in one cannot reach
    // it.
    let settings: serde_json::Value =
        serde_json::from_str(&outer.read("my home/.claude/settings.json")).expect("valid JSON");
    assert_eq!(
        settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "~/.local/bin/babylon hook"
    );
    // The shell puts the home directory in place of `~` as one word, space
    // and all: the hook runs and has no objection.
    let payload = format!(
        r#"{{"hook_event_name":"PreToolUse","cwd":"{cwd}","tool_name":"Read","tool_input":{{"file_path":"{cwd}/README.md"}}}}"#,
        cwd = checkout.display()
    );
    let outcome = outer
        .run(Path::new("/bin/sh"), ["-c", "~/.local/bin/babylon hook"])
        .env("HOME", &spaced)
        .stdin(payload)
        .run_within(DEADLINE);
    assert_eq!(
        (
            outcome.code,
            outcome.stdout.as_str(),
            outcome.stderr.as_str()
        ),
        (Some(0), "", ""),
        "{outcome:?}"
    );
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

    let stdout = machine.install_build("#!/bin/sh\necho statusline two\n");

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
            format!("created {PREVIOUS}"),
            "changed .local/bin/statusline".to_string(),
            format!("created {folder}"),
            format!("created {folder}/babylon"),
            format!("created {folder}/install.toml"),
            format!("created {folder}/statusline"),
            format!("changed {RECORD}"),
            // A snapshot belongs to one installation (ADR 0009).
            format!("changed {SNAPSHOT}"),
            // The new build itself, in the checkout: the test puts a new
            // copy of the same `babylon` there, and another `statusline`.
            "rewritten Projects/babylon/target/release/babylon".to_string(),
            "changed Projects/babylon/target/release/statusline".to_string(),
        ]
    );
    // The release it replaced is still there, reachable through its own
    // stable symlink, and install says how to go back to it.
    assert!(releases.contains(&first));
    assert_eq!(
        target(&after, PREVIOUS),
        home.join(&format!(".local/share/babylon/releases/{first}/babylon"))
    );
    assert_eq!(
        ok(home.run(&home.join(PREVIOUS), ["--version"]).run()),
        "babylon 0.1.0\n"
    );
    assert_eq!(
        stdout,
        format!("installed babylon 0.1.0 as release {second}\n{ROLL_BACK}")
    );
    assert_eq!(
        target(&after, ".local/bin/statusline"),
        home.join(&format!("{folder}/statusline"))
    );
    assert_eq!(
        without_nonce(&contents(&after, RECORD).0),
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{second}.<nonce>\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
}

/// A program that runs a stable symlink reaches the file in two steps: it
/// reads the name the symlink holds, then looks that name up. This test is
/// such a program, held up between the two steps while two more builds are
/// installed. The second install moves `babylon-previous` off the release
/// the program is on its way to, and must leave that release in place.
#[test]
fn a_program_held_up_while_following_a_stable_symlink_finds_its_file_two_installs_later() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    // The first step: the names the stable symlinks hold.
    let named = [".local/bin/babylon", ".local/bin/statusline"]
        .map(|link| fs::read_link(home.join(link)).expect("a symlink"));

    machine.install_build("statusline two\n");
    machine.install_build("statusline three\n");

    // The second step, two installs later.
    for file in &named {
        assert!(
            fs::metadata(file).is_ok_and(|file| file.is_file()),
            "{} is gone",
            file.display()
        );
    }
}

/// What a program sees that runs `~/.local/bin/statusline` while one build
/// after another is installed, as Claude Code does with the hook entries.
///
/// The stable symlink itself is never missing: each install renames a new
/// symlink over it in one step.
///
/// The file it leads to takes two steps to reach: read the name the
/// symlink holds, then look that name up. The operating system may pause a
/// program between the two for as long as it likes, and install cannot see
/// a program that is paused there. So what install promises has an end. A
/// release that a stable symlink named when an install began is still there
/// when that install ends, and the release that was active stays as the
/// previous one through the install after it. The file can therefore be
/// gone only for a look so slow that two installs ended while it was under
/// way. Such a look is let pass; any other look that finds no file fails
/// the test.
///
/// One more thing can go wrong that install cannot prevent. On some macOS
/// versions (seen on the CI runner, never on macOS 27), a look that crosses
/// the very instant a symlink is renamed over another fails with "Invalid
/// argument" although both the old and the new target exist. The next look
/// succeeds. The test lets such a look pass only if looking again at once
/// finds the file, and only as many times as there were swaps.
#[test]
fn the_stable_symlink_is_never_missing_while_builds_replace_each_other() {
    /// How many builds replace each other, so how often the symlink is swapped.
    const ROUNDS: u32 = 6;

    /// Whether a look failed the way the operating system fails a look that
    /// crosses the swap of a symlink.
    fn swap_blip(found: &std::io::Result<fs::Metadata>) -> bool {
        found
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::InvalidInput)
    }

    /// Whether the file is there on the look straight after.
    fn looked_again(link: &Path) -> bool {
        fs::metadata(link).is_ok_and(|file| file.is_file())
    }

    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let link = home.join(".local/bin/statusline");
    let done = AtomicBool::new(false);
    // How many of the installs below have ended.
    let ended = AtomicU32::new(0);

    std::thread::scope(|scope| {
        // The scope ends only when the watcher does, and the watcher only
        // when `done` is set. Without this guard an install that fails
        // below would leave the test waiting for ever.
        let finish = Finish(&done);
        let watcher = scope.spawn(|| {
            let mut looks = 0u64;
            let mut blips = 0u32;
            while !done.load(Ordering::Relaxed) {
                let ended_before = ended.load(Ordering::SeqCst);
                // `metadata` follows the symlink: it fails if the link, or
                // the file it names, is missing even for an instant.
                let found = fs::metadata(&link);
                let ended_after = ended.load(Ordering::SeqCst);
                // `symlink_metadata` looks at the link itself, in one step.
                let itself = fs::symlink_metadata(&link);
                assert!(
                    itself.as_ref().is_ok_and(|link| link.is_symlink()),
                    "after {looks} looks the stable symlink itself was missing: {itself:?}"
                );
                if swap_blip(&found) && looked_again(&link) {
                    // See `swap_blip`: the operating system's answer for the
                    // instant of the swap, gone on the next look.
                    blips += 1;
                    assert!(
                        blips <= ROUNDS,
                        "after {looks} looks, {blips} looks failed as a symlink was swapped, \
                         more than the {ROUNDS} swaps there were"
                    );
                } else if !found.as_ref().is_ok_and(|file| file.is_file()) {
                    assert!(
                        ended_after - ended_before >= 2,
                        "after {looks} looks, a look during which {} installs ended found no \
                         file: {found:?}; the symlink now names {:?} and the releases are {:?}",
                        ended_after - ended_before,
                        fs::read_link(&link),
                        machine.releases()
                    );
                }
                looks += 1;
            }
        });
        for round in 0..ROUNDS {
            home.release_build(&machine.checkout, &format!("statusline {round}\n"));
            ok(machine.install());
            ended.fetch_add(1, Ordering::SeqCst);
        }
        drop(finish);
        watcher
            .join()
            .expect("the watcher found the program every time");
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

    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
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
    if settings == OWNER_INSTALLED {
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
    // How long a whole install takes here. It now runs the candidate a
    // dozen times, so the kills are spread over this, not a fixed time:
    // the last rounds must still reach the settings being written.
    let started = Instant::now();
    ok(machine.install());
    let whole = started.elapsed();
    ok(machine.uninstall());
    for round in 0..40u32 {
        // Install from nothing on even rounds, uninstall on odd ones, each
        // killed a little later than the round before.
        let name = if round % 2 == 0 {
            "install"
        } else {
            "uninstall"
        };
        let mut child = start(name);
        std::thread::sleep(whole * round / 32);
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
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert_no_leftovers(&home.files());
    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
}

/// A started `babylon`. If the test fails before it has ended it is killed,
/// so a stopped process is never left behind.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Sends a signal to a process this test started and has not yet waited
/// for. Until it is waited for, its process id names nothing else.
fn signal(name: &str, process: u32) -> bool {
    Command::new("/bin/kill")
        .args([name, &process.to_string()])
        .status()
        .is_ok_and(|status| status.success())
}

/// A process held still with `SIGSTOP`, and let go again (`SIGCONT`) when
/// this value is dropped, however the code in between ends.
struct Frozen(u32);

impl Frozen {
    fn new(process: u32) -> Frozen {
        assert!(signal("-STOP", process), "cannot stop process {process}");
        Frozen(process)
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        signal("-CONT", self.0);
    }
}

/// Sets a flag when dropped, so a thread that waits for the flag is
/// released even when the test fails.
struct Finish<'a>(&'a AtomicBool);

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// How many rounds of
/// [`an_install_racing_a_program_that_replaces_the_settings_never_loses_the_registration`]
/// may lose the other program's write, in all, before it fails.
const RACE_LOSSES: u32 = 2;

/// Replaces the file at `path` in one step, the way a careful program
/// does: the text goes to a new file, which is renamed over the old one.
fn replace(path: &Path, text: &str) {
    let temporary = path.with_extension("json.other-program");
    fs::write(&temporary, text).expect("write the new file");
    fs::rename(&temporary, path).expect("rename it over the old one");
}

/// Another program keeps replacing the settings while `babylon install`
/// runs. Nothing coordinates the two (Claude Code does not take Babylon's
/// lock), so this test claims only what holds however they interleave:
///
/// - whenever anyone looks, the settings are one whole JSON text;
/// - an install that succeeds leaves exactly Babylon's two entries in the
///   other program's settings, and one that gives up has not touched them;
/// - an install that succeeds kept the other program's last change: it
///   counts its writes in the file, and the last count is still there.
///
/// The second claim needs the other program never to write a stale copy
/// over Babylon's. A real program can (ADR 0008 accepts that small
/// window), so here the other program freezes `babylon` while it reads,
/// changes and replaces the file. Its changes then land at arbitrary
/// points of Babylon's run, but never in the middle of one of its steps.
///
/// One change can still be lost: one that lands while `babylon` is frozen
/// between its last read and its rename, the window ADR 0008 accepts. That
/// is rare, so a round that loses the count is run again, and the test
/// fails only when more than [`RACE_LOSSES`] rounds in all lose it.
#[test]
fn an_install_racing_a_program_that_replaces_the_settings_never_loses_the_registration() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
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
                let text = fs::read(&path).expect("the settings file is always there");
                assert!(
                    serde_json::from_slice::<serde_json::Value>(&text).is_ok(),
                    "look {looks} found {:?}",
                    String::from_utf8_lossy(&text)
                );
                looks += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
        });

        // A different pause between the other program's writes each round,
        // so they land at different points of the install.
        for pause in [4, 9, 15, 22, 30, 40, 12, 26] {
            loop {
                replace(&path, OWNER);
                let mut last = OWNER.to_string();
                let mut child = Started(
                    Command::new(&machine.babylon)
                        .env_clear()
                        .env("HOME", home.path())
                        .current_dir(home.path())
                        .arg("install")
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .expect("babylon starts"),
                );
                let process = child.0.id();
                // The file Babylon writes its version to before renaming it
                // over the settings.
                let planned = home.join(&format!(".claude/.settings.json.babylon-{process}.tmp"));
                let mut writes = 0u64;
                // `kill` returns once the process is marked stopped, but a
                // step the process had already handed to the operating system
                // may still finish. Only its rename matters, and that makes
                // `planned` disappear: if it does so while the other program is
                // at work, the rename may have landed between that program's
                // read and its write, and this round cannot say which.
                let mut unsure = false;
                let started = Instant::now();
                let status = loop {
                    // Once this returns the exit status, the process id is no
                    // longer ours, and no more signals are sent.
                    if let Some(status) = child.0.try_wait().expect("check on babylon") {
                        break status;
                    }
                    assert!(started.elapsed() < DEADLINE, "babylon did not finish");
                    {
                        let _frozen = Frozen::new(process);
                        let was_planned = planned.exists();
                        let mut settings: serde_json::Value =
                            serde_json::from_slice(&fs::read(&path).expect("read the settings"))
                                .expect("the settings are whole JSON");
                        writes += 1;
                        settings["otherProgramWrites"] = writes.into();
                        last = serde_json::to_string_pretty(&settings).expect("JSON") + "\n";
                        replace(&path, &last);
                        unsure |= was_planned && !planned.exists();
                    }
                    std::thread::sleep(Duration::from_millis(pause));
                };
                let mut stderr = String::new();
                let mut pipe = child.0.stderr.take().expect("standard error is piped");
                pipe.read_to_string(&mut stderr).expect("read it");

                let text = fs::read_to_string(&path).expect("read the settings");
                let mut settings: serde_json::Value =
                    serde_json::from_str(&text).expect("the settings are whole JSON");
                match status.code() {
                    Some(0) => {
                        assert_eq!(stderr, "", "pause {pause}");
                        // The other program's last write survived: Babylon
                        // saw each one and planned again from it.
                        let counted = settings.get("otherProgramWrites").and_then(|n| n.as_u64());
                        let expected = (writes > 0).then_some(writes);
                        if counted != expected {
                            losses += 1;
                            assert!(
                                losses <= RACE_LOSSES,
                                "pause {pause}: the other program's write was lost in {losses} rounds; \
                                 this one ends with {counted:?} where it wrote {expected:?}: {text}"
                            );
                            continue;
                        }
                        if !unsure {
                            // The other program's settings, with its own key
                            // set aside, are the owner's plus one entry per
                            // event of the hook table: the hand-written file.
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
                        // Babylon gave up: the file is the other program's.
                        assert_eq!(text, last, "pause {pause}");
                    }
                    other => panic!("pause {pause}: exit status {other:?}: {stderr}"),
                }
                break;
            }
        }

        done.store(true, Ordering::Relaxed);
        observer.join().expect("the settings were whole every time");
    });
    assert_no_leftovers(&home.files());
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
             was changed; if it is another `babylon install`, `babylon uninstall` or `babylon \
             rollback`, wait for it to finish or stop it if it is stuck, then run this command \
             again\n",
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
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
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
    // The same record but for the nonce: what was tagged with the identity
    // in the damaged record's place cannot be told, so a new one is made.
    assert_eq!(without_nonce(&home.read(RECORD)), without_nonce(&record));
    assert_ne!(nonce_of(&home.read(RECORD)), nonce_of(&record));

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
        home.run(Path::new("/bin/sh"), ["-c", COMMAND])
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
        // Session start lets the session start, and says why the tools
        // are blocked and what the owner runs: there is no previous
        // release to go back to.
        support::assert_broken_notice(&hook(&session_start), support::BROKEN_UNINSTALL);
    }

    // Uninstalled: the settings no longer name the command, and it is gone.
    ok(machine.install());
    ok(machine.uninstall());
    assert!(!home.read(SETTINGS).contains(COMMAND));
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
        without_nonce(&home.read(RECORD)),
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}.<nonce>\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert!(home.join(".local/bin/babylon").exists());
}

/// `CLAUDE_CONFIG_DIR` makes Claude Code read its settings from another
/// folder. Babylon manages `~/.claude/settings.json` only (ADR 0008): it
/// neither follows the variable nor edits a file Claude Code is not
/// reading.
#[test]
fn install_and_uninstall_refuse_when_claude_code_is_told_to_keep_its_settings_elsewhere() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let elsewhere = home.folder("claude-work");
    home.write("claude-work/settings.json", OWNER);
    let refusal = format!(
        "babylon: CLAUDE_CONFIG_DIR is set, so Claude Code reads its settings from that folder \
         and not from {}, which is the only settings file Babylon manages; nothing was changed. \
         Run this command without CLAUDE_CONFIG_DIR\n",
        home.join(SETTINGS).display()
    );
    let run = |name: &str, value: &Path| {
        home.run(&machine.babylon, [name])
            .env("CLAUDE_CONFIG_DIR", value)
            .run_within(DEADLINE)
    };

    let before = home.files();
    assert_eq!(failed(run("install", &elsewhere)), refusal);
    assert_eq!(home.files(), before);

    // The same on an installed machine, for both commands, and even when
    // the variable names the usual folder.
    ok(machine.install());
    let before = home.files();
    assert_eq!(failed(run("uninstall", &elsewhere)), refusal);
    assert_eq!(failed(run("install", &elsewhere)), refusal);
    assert_eq!(failed(run("uninstall", &home.join(".claude"))), refusal);
    assert_eq!(home.files(), before);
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

// Activation, the previous release and rollback.

/// A release older than the current and the previous one is removed, but
/// not by the install that moved the last stable symlink off it. A program
/// that read that symlink a moment before the move is still on its way to
/// the file, so the release stays until the install after.
#[test]
fn releases_older_than_the_current_and_the_previous_one_are_removed_by_the_next_install() {
    let machine = Machine::with_owner_settings();
    ok(machine.install());
    let first = machine.release();
    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");

    machine.install_build("statusline three\n");

    // `babylon-previous` named the first release when the third install
    // began, so that install left it.
    let third = machine.release_at(".local/bin/babylon");
    assert!(first != second && second != third && first != third);
    let mut all = vec![first, second.clone(), third.clone()];
    all.sort();
    assert_eq!(machine.releases(), all);
    assert_eq!(machine.release_at(PREVIOUS), second);
    assert_eq!(machine.release_at(".local/bin/statusline"), third);

    // The next install has nothing else to do, and removes it.
    assert_eq!(
        ok(machine.install()),
        format!("installed babylon 0.1.0 as release {third}\n{ROLL_BACK}")
    );

    let mut kept = vec![second.clone(), third.clone()];
    kept.sort();
    assert_eq!(machine.releases(), kept);
    assert_eq!(machine.release_at(PREVIOUS), second);
    assert_eq!(machine.release_at(".local/bin/statusline"), third);
    // And the one after that finds nothing to remove.
    assert_eq!(
        ok(machine.install()),
        format!(
            "babylon 0.1.0 is already installed as release {third}: nothing changed\n{ROLL_BACK}"
        )
    );
    assert_eq!(machine.releases(), kept);
}

/// The acceptance test of the recovery path: the current binary is broken
/// in three ways, and each time the command install printed, pasted into a
/// shell, brings the previous release back.
#[test]
fn the_command_install_prints_recovers_from_a_broken_current_binary() {
    type Break = fn(&Machine, &str);
    let breaks: [(&str, Break); 3] = [
        ("its file is garbage", |machine, release| {
            let file = format!(".local/share/babylon/releases/{release}/babylon");
            fs::write(machine.home.join(&file), b"\x00\x01not a program").expect("overwrite");
        }),
        ("its release folder is gone", |machine, release| {
            let folder = format!(".local/share/babylon/releases/{release}");
            fs::remove_dir_all(machine.home.join(&folder)).expect("remove the release");
        }),
        ("it crashes as soon as it starts", |machine, release| {
            let file = format!(".local/share/babylon/releases/{release}/babylon");
            fs::write(machine.home.join(&file), "#!/bin/sh\nkill -ABRT $$\n").expect("overwrite");
        }),
    ];
    for (case, break_it) in breaks {
        let machine = Machine::with_owner_settings();
        let home = &machine.home;
        ok(machine.install());
        let first = machine.release();
        let stdout = machine.install_build("statusline two\n");
        let second = machine.release_at(".local/bin/babylon");
        let command = printed_command(&stdout);
        assert_eq!(command, "~/.local/bin/babylon-previous rollback", "{case}");
        assert_no_objection(&machine.hook());

        break_it(&machine, &second);
        // Broken: the hook no longer answers, so Claude Code would block.
        let broken = machine.hook();
        assert_ne!(broken.code, Some(0), "{case}: {broken:?}");

        let recovered = machine.shell(command);

        assert_eq!(
            ok(recovered),
            format!("rolled back to babylon 0.1.0, release {first}\n{STILL_BLOCKED}"),
            "{case}"
        );
        assert_no_objection(&machine.hook());
        for link in [".local/bin/babylon", ".local/bin/statusline", PREVIOUS] {
            assert_eq!(machine.release_at(link), first, "{case}: {link}");
        }
        // The install record names the release that is active again, and
        // the settings were not touched.
        assert_eq!(
            without_nonce(&home.read(RECORD)),
            machine.rolled_back(&first, &second),
            "{case}"
        );
        assert_eq!(home.read(SETTINGS), OWNER_INSTALLED, "{case}");
        assert_no_leftovers(&home.files());

        // The panic button can be pressed twice: the same release stays
        // active and nothing is written.
        let before = home.files();
        assert_eq!(
            ok(machine.shell(command)),
            format!(
                "babylon 0.1.0, release {first}, is already active: nothing changed\n\
                 {STILL_BLOCKED}"
            ),
            "{case}"
        );
        assert_eq!(home.files(), before, "{case}");
    }
}

#[test]
fn after_a_rollback_the_newer_build_can_be_installed_again() {
    let machine = Machine::with_owner_settings();
    ok(machine.install());
    let first = machine.release();
    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");
    ok(machine.shell("~/.local/bin/babylon-previous rollback"));

    let stdout = ok(machine.install());

    assert_eq!(
        stdout,
        format!("installed babylon 0.1.0 as release {second}\n{ROLL_BACK}")
    );
    assert_eq!(machine.release_at(".local/bin/babylon"), second);
    assert_eq!(machine.release_at(PREVIOUS), first);
    assert_eq!(
        without_nonce(&machine.home.read(RECORD)),
        machine.record(&second)
    );
}

/// On a first install there is nothing to go back to. The command install
/// prints then takes the managed hook entries out, and `rollback` refuses.
#[test]
fn with_no_previous_release_rollback_refuses_and_the_printed_command_removes_the_hooks() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let stdout = ok(machine.install());
    let command = printed_command(&stdout);
    assert_eq!(command, "~/.local/bin/babylon uninstall");
    let before = home.files();

    let stderr = failed(machine.shell("~/.local/bin/babylon rollback"));

    assert_eq!(
        stderr,
        format!(
            "babylon: there is no previous release to roll back to ({} does not exist), so \
             nothing was changed; to remove Babylon's managed hook entries instead, run \
             `~/.local/bin/babylon uninstall`\n",
            home.join(PREVIOUS).display()
        )
    );
    assert_eq!(home.files(), before);

    assert_eq!(ok(machine.shell(command)), "uninstalled babylon\n");
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn rollback_refuses_a_previous_release_it_cannot_run_with_nothing_changed() {
    // On a machine that never had Babylon, not even a folder is created.
    let machine = Machine::with_owner_settings();
    let before = machine.home.files();
    let outcome = machine.home.run(&machine.babylon, ["rollback"]).run();
    assert!(failed(outcome).contains("there is no previous release to roll back to"));
    assert_eq!(machine.home.files(), before);

    // Something that is not Babylon's stands at the symlink's path.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    home.write(PREVIOUS, "someone else's program\n");
    let before = home.files();
    let stderr = failed(machine.shell("~/.local/bin/babylon rollback"));
    assert_eq!(
        stderr,
        format!(
            "babylon: {} is not Babylon's symlink, so nothing was changed; to remove Babylon's \
             managed hook entries instead, run `~/.local/bin/babylon uninstall`\n",
            home.join(PREVIOUS).display()
        )
    );
    assert_eq!(home.files(), before);

    // The previous release lost a binary.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    machine.install_build("statusline two\n");
    let lost = home.join(&format!(".local/share/babylon/releases/{first}/statusline"));
    fs::remove_file(&lost).expect("remove the binary");
    let before = home.files();
    let stderr = failed(machine.shell("~/.local/bin/babylon rollback"));
    assert_eq!(
        stderr,
        format!(
            "babylon: the previous release is incomplete: there is no {}, so nothing was \
             changed; to remove Babylon's managed hook entries instead, run \
             `~/.local/bin/babylon uninstall`\n",
            lost.display()
        )
    );
    assert_eq!(home.files(), before);

    // It takes no arguments.
    let outcome = home.run(&machine.babylon, ["rollback", "--force"]).run();
    assert_eq!(outcome.code, Some(2), "{outcome:?}");
    assert!(
        outcome
            .stderr
            .starts_with("babylon: unexpected argument `--force` for rollback\n"),
        "{outcome:?}"
    );
}

/// Rollback puts back an install record that is damaged or gone, from the
/// copy kept in the release folder. With both unusable it still makes the
/// previous release active, and says what is left to do.
#[test]
fn rollback_repairs_a_damaged_or_missing_install_record() {
    for damage in [Some("checkout = [\n"), Some(""), None] {
        let machine = Machine::with_owner_settings();
        let home = &machine.home;
        ok(machine.install());
        let first = machine.release();
        machine.install_build("statusline two\n");
        let second = machine.release_at(".local/bin/babylon");
        match damage {
            Some(text) => drop(home.write(RECORD, text)),
            None => fs::remove_file(home.join(RECORD)).expect("remove the record"),
        }
        assert_eq!(machine.hook().code, Some(2), "{damage:?}");

        ok(machine.shell("~/.local/bin/babylon-previous rollback"));

        assert_eq!(
            without_nonce(&home.read(RECORD)),
            machine.rolled_back(&first, &second),
            "{damage:?}"
        );
        assert_no_objection(&machine.hook());
    }

    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    machine.install_build("statusline two\n");
    home.write(RECORD, "checkout = [\n");
    home.write(
        &format!(".local/share/babylon/releases/{first}/install.toml"),
        "\u{0}",
    );

    let stderr = failed(machine.shell("~/.local/bin/babylon-previous rollback"));

    assert_eq!(
        stderr,
        format!(
            "babylon: release {first} is active again, but the install record {} could not be \
             repaired (it does not say where Babylon's checkout is), so Babylon's hooks will \
             block until Babylon is installed again from its checkout; to remove Babylon's \
             managed hook entries instead, run `~/.local/bin/babylon uninstall`\n",
            home.join(RECORD).display()
        )
    );
    assert_eq!(machine.release_at(".local/bin/babylon"), first);
    assert_eq!(
        ok(machine.shell("~/.local/bin/babylon uninstall")),
        "uninstalled babylon\n"
    );
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn uninstall_removes_the_previous_release_and_what_a_killed_self_test_left() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    machine.install_build("statusline two\n");
    home.write(
        ".local/state/babylon/self-test/home/left",
        "by a killed run",
    );

    assert_eq!(ok(machine.uninstall()), "uninstalled babylon\n");

    assert!(fs::symlink_metadata(home.join(PREVIOUS)).is_err());
    assert!(!home.join(".local/share/babylon").exists());
    assert_no_scratch(home);
    assert_eq!(home.read(SETTINGS), OWNER);

    // A scratch folder alone is cleared by the next install.
    home.write(".local/state/babylon/self-test/stdout", "left");
    ok(machine.install());
    assert_no_scratch(home);
}

/// A self-test that fails leaves the current release active and install
/// exits 1. Seen from outside, the candidate is always a copy of a working
/// binary, so two things around it are broken instead: the scratch folder
/// cannot be made, and the candidate's file may not be executed. What
/// install does with a candidate that answers wrongly is in the unit tests
/// of `src/install.rs` and `src/self_test.rs`.
#[test]
fn a_failed_self_test_leaves_the_current_release_active_and_exits_1() {
    // The state folder is read-only, so the self-test cannot be set up.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    home.release_build(&machine.checkout, "statusline two\n");
    let before = home.files();
    home.set_mode(".local/state/babylon", 0o500);

    let stderr = failed(machine.install());

    home.set_mode(".local/state/babylon", 0o700);
    assert!(
        stderr.contains("failed its self-test because it could not be set up: ")
            && stderr.ends_with(
                "; it was not activated, and the release that was active before, if any, \
                 still is\n"
            ),
        "{stderr}"
    );
    // Nothing differs: the candidate's folder is gone again.
    assert_eq!(changes(&before, &home.files()), Vec::<String>::new());
    assert_eq!(machine.releases(), std::slice::from_ref(&first));
    assert_no_objection(&machine.hook());

    // The candidate's file may not be executed. An access control entry
    // forbids it without changing the file's bytes or mode, so install
    // finds the file as it wants it and goes on to run it.
    let second_stdout = ok(machine.install());
    let second = machine.release_at(".local/bin/babylon");
    assert!(second_stdout.ends_with(ROLL_BACK));
    ok(machine.shell("~/.local/bin/babylon-previous rollback"));
    let candidate = home.join(&format!(".local/share/babylon/releases/{second}/babylon"));
    let denied = Command::new("/bin/chmod")
        .args(["+a", "everyone deny execute"])
        .arg(&candidate)
        .status()
        .expect("chmod runs");
    assert!(denied.success(), "cannot forbid executing the candidate");
    let settings = home.read(SETTINGS);

    let stderr = failed(machine.install());

    assert!(
        stderr.starts_with(&format!(
            "babylon: the candidate {} failed its self-test on the recorded payload \
             `pre-tool-use-bash`: it could not be run: ",
            candidate.display()
        )),
        "{stderr}"
    );
    assert_eq!(machine.release_at(".local/bin/babylon"), first);
    assert_eq!(
        without_nonce(&home.read(RECORD)),
        machine.rolled_back(&first, &second)
    );
    assert_eq!(home.read(SETTINGS), settings);
    assert_eq!(machine.releases(), [first]);
    assert_no_scratch(home);
    assert_no_objection(&machine.hook());
}

/// An upgrade killed at any moment: the stable symlink still runs a whole
/// binary, `babylon-previous` never names a release that is gone, the
/// settings keep their entries, and the hook still answers.
#[test]
fn an_upgrade_killed_at_any_moment_leaves_a_release_that_runs_and_a_previous_one_that_exists() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let started = Instant::now();
    machine.install_build("statusline 0\n");
    let whole = started.elapsed();

    for round in 1..=30u32 {
        home.release_build(&machine.checkout, &format!("statusline {round}\n"));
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
        std::thread::sleep(whole * round / 26);
        let _ = child.kill();
        child.wait().expect("babylon ended");

        for link in [".local/bin/babylon", ".local/bin/statusline", PREVIOUS] {
            assert!(
                fs::metadata(home.join(link)).is_ok_and(|file| file.is_file()),
                "round {round}: {link} names nothing"
            );
        }
        assert_eq!(home.read(SETTINGS), OWNER_INSTALLED, "round {round}");
        let answer = machine.hook();
        assert_eq!(answer.code, Some(0), "round {round}: {answer:?}");
        // The recovery command works whatever the killed run left.
        if round % 10 == 0 {
            ok(machine.shell("~/.local/bin/babylon-previous rollback"));
            assert_no_objection(&machine.hook());
        }
    }
    // The next complete install tidies up after the killed ones. The last
    // round ended with a rollback, which leaves all three stable symlinks
    // on one release, so that one and the build installed here are the two
    // this install must keep.
    ok(machine.install());
    assert_no_scratch(home);
    assert_no_leftovers(&home.files());
    assert_eq!(machine.releases().len(), 2, "{:?}", machine.releases());
    assert_eq!(
        without_nonce(&home.read(RECORD)),
        machine.record(&machine.release_at(".local/bin/babylon"))
    );
}

/// Installs and rollbacks at the same time take turns. However they
/// interleave, every one succeeds and the install record names the release
/// the stable symlink leads to.
#[test]
fn installs_racing_rollbacks_leave_the_record_naming_the_active_release() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");

    for _ in 0..3 {
        std::thread::scope(|scope| {
            let runs = [
                scope.spawn(|| machine.install()),
                scope.spawn(|| machine.shell("~/.local/bin/babylon-previous rollback")),
                scope.spawn(|| machine.install()),
                scope.spawn(|| machine.shell("~/.local/bin/babylon-previous rollback")),
            ];
            for run in runs {
                let outcome = run.join().expect("ran");
                assert_eq!(outcome.code, Some(0), "{outcome:?}");
            }
        });
        let active = machine.release_at(".local/bin/babylon");
        assert_eq!(machine.release_at(".local/bin/statusline"), active);
        // A rollback last leaves the release it rolled back from recorded.
        let record = if active == first {
            machine.rolled_back(&first, &second)
        } else {
            machine.record(&active)
        };
        assert_eq!(without_nonce(&home.read(RECORD)), record);
        assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
        assert_no_objection(&machine.hook());
    }
    assert_no_leftovers(&home.files());
}

// The installation identity of each activation.

/// Breaks the registry, as an interrupted edit would.
fn break_registry(machine: &Machine) {
    machine
        .home
        .registry(&machine.checkout, "projects_root = [not toml\n");
}

/// A, then B, then back to A: what A wrote before the upgrade is not valid
/// again, because B ran in between. Each activation records a new identity,
/// and the snapshot is written again under it.
#[test]
fn every_activation_records_a_new_identity_and_state_from_before_it_is_never_valid_again() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    let first_record = home.read(RECORD);
    let first_snapshot = home.read(SNAPSHOT);
    assert_eq!(without_nonce(&first_record), machine.record(&first));

    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");
    let second_record = home.read(RECORD);
    assert_ne!(nonce_of(&second_record), nonce_of(&first_record));
    assert_eq!(nonce_of(&home.read(SNAPSHOT)), nonce_of(&second_record));

    ok(machine.shell("~/.local/bin/babylon-previous rollback"));

    // The first release again, under an identity it never had.
    let third_record = home.read(RECORD);
    assert_eq!(
        without_nonce(&third_record),
        machine.rolled_back(&first, &second)
    );
    assert_ne!(nonce_of(&third_record), nonce_of(&first_record));
    assert_ne!(nonce_of(&third_record), nonce_of(&second_record));
    // Rollback wrote the activation's snapshot, as install does.
    assert_eq!(
        without_nonce(&home.read(SNAPSHOT)),
        without_nonce(&first_snapshot)
    );
    assert_eq!(nonce_of(&home.read(SNAPSHOT)), nonce_of(&third_record));

    // The snapshot from before the upgrade, put back, is another
    // installation's: with the registry broken the hook blocks.
    home.write(SNAPSHOT, &first_snapshot);
    break_registry(&machine);
    let blocked = machine.hook();
    assert_eq!(blocked.code, Some(2), "{blocked:?}");
    assert!(
        blocked.stderr.contains(&format!(
            "belongs to installation `{first}.{}`, not to the installed `{first}.{}`",
            nonce_of(&first_record),
            nonce_of(&third_record)
        )),
        "{blocked:?}"
    );
}

/// The snapshot of the registry `projects_root = "~/Projects"`, for
/// installation `identity`, written by hand.
fn snapshot_of_projects_root(identity: &str) -> String {
    format!(
        "# Babylon's last-known-good copy of the registry. Babylon writes this file; do not \
         edit it.\n# schema: 1\n# installation: {identity}\n# length: 29\n\
         # fnv1a64: 3f156e0e00a7f7dc\nprojects_root = \"~/Projects\"\n"
    )
}

/// The start of the warning rollback prints when the registry is broken,
/// before what follows the registry's own problem.
fn broken_registry_warning(machine: &Machine) -> String {
    format!(
        "babylon: warning: the registry {} is invalid: ",
        machine.checkout.join("config/projects.toml").display()
    )
}

/// Rolling back while the registry is broken. The snapshot the release
/// that is left wrote holds a registry the release rolled back to accepts,
/// so rollback carries it over as the activation's first snapshot, and the
/// hook answers from it instead of blocking the agent's tools.
#[test]
fn a_rollback_with_a_broken_registry_carries_over_a_snapshot_the_older_release_accepts() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");
    break_registry(&machine);
    assert_no_objection(&machine.hook());

    let outcome = machine.shell("~/.local/bin/babylon-previous rollback");

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stdout,
        format!("rolled back to babylon 0.1.0, release {first}\n{STILL_BLOCKED}")
    );
    let carried = format!(
        "; the last-known-good registry snapshot was carried over to release {first}, so \
         Babylon's hooks use it until the registry is repaired\n"
    );
    assert!(
        outcome
            .stderr
            .starts_with(&broken_registry_warning(&machine))
            && outcome.stderr.ends_with(&carried)
            && outcome.stderr.lines().count() == 1,
        "{outcome:?}"
    );
    let record = home.read(RECORD);
    assert_eq!(without_nonce(&record), machine.rolled_back(&first, &second));
    assert_eq!(
        home.read(SNAPSHOT),
        snapshot_of_projects_root(&format!("{first}.{}", nonce_of(&record)))
    );
    assert_no_objection(&machine.hook());

    // Rolling back again finds the snapshot already this activation's.
    let before = home.files();
    let again = machine.shell("~/.local/bin/babylon-previous rollback");
    assert_eq!(again.code, Some(0), "{again:?}");
    assert!(again.stderr.ends_with(&carried), "{again:?}");
    assert_eq!(home.files(), before);
}

/// Rolling back while the registry is broken, when there is no snapshot to
/// carry over, or the snapshot holds a registry the release rolled back to
/// rejects (here a key a newer release might know). Rollback writes no
/// snapshot, the incompatible one is never read as valid, the hook blocks,
/// and the warning names the two ways out.
#[test]
fn a_rollback_with_a_broken_registry_and_no_snapshot_the_older_release_accepts_blocks() {
    /// Puts the snapshot in place, and returns what it holds, if any.
    type Prepare = fn(&Machine) -> Option<String>;
    let cases: [(&str, Prepare); 2] = [
        ("a newer registry", |machine| {
            let identity = format!(
                "{}.{}",
                machine.release_at(".local/bin/babylon"),
                nonce_of(&machine.home.read(RECORD))
            );
            let snapshot = format!(
                "# Babylon's last-known-good copy of the registry. Babylon writes this file; do \
                 not edit it.\n# schema: 1\n# installation: {identity}\n# length: 48\n\
                 # fnv1a64: b94072ba8890bb1e\nprojects_root = \"~/Projects\"\n\
                 context_epochs = 3\n"
            );
            machine.home.write(SNAPSHOT, &snapshot);
            Some(snapshot)
        }),
        ("no snapshot", |machine| {
            fs::remove_file(machine.home.join(SNAPSHOT)).expect("remove the snapshot");
            None
        }),
    ];
    for (case, snapshot) in cases {
        let machine = Machine::with_owner_settings();
        let home = &machine.home;
        ok(machine.install());
        let first = machine.release();
        machine.install_build("statusline two\n");
        let second = machine.release_at(".local/bin/babylon");
        let kept = snapshot(&machine);
        break_registry(&machine);

        let outcome = machine.shell("~/.local/bin/babylon-previous rollback");

        assert_eq!(outcome.code, Some(0), "{case}: {outcome:?}");
        assert_eq!(
            outcome.stdout,
            format!("rolled back to babylon 0.1.0, release {first}\n{STILL_BLOCKED}"),
            "{case}"
        );
        let why = match kept {
            Some(_) => format!(
                "{} holds a registry that is not valid: ",
                home.join(SNAPSHOT).display()
            ),
            None => format!("there is no snapshot at {}", home.join(SNAPSHOT).display()),
        };
        let fix = format!(
            "; so Babylon's hooks block until the registry is repaired: repair \
             config/projects.toml in {} from a terminal outside your agent, or remove Babylon's \
             hooks with `~/.local/bin/babylon uninstall`\n",
            machine.checkout.display()
        );
        assert!(
            outcome
                .stderr
                .starts_with(&broken_registry_warning(&machine))
                && outcome.stderr.contains(&format!(
                    "; and the last-known-good registry snapshot could not be carried over to \
                     release {first}: {why}"
                ))
                && outcome.stderr.ends_with(&fix)
                && outcome.stderr.lines().count() == 1,
            "{case}: {outcome:?}"
        );
        // Nothing was written in the snapshot's place.
        assert_eq!(fs::read_to_string(home.join(SNAPSHOT)).ok(), kept, "{case}");
        assert_eq!(
            without_nonce(&home.read(RECORD)),
            machine.rolled_back(&first, &second),
            "{case}"
        );
        let blocked = machine.hook();
        assert_eq!(blocked.code, Some(2), "{case}: {blocked:?}");
        let refused = match kept {
            Some(_) => "belongs to installation ",
            None => "there is no snapshot at ",
        };
        assert!(blocked.stderr.contains(refused), "{case}: {blocked:?}");

        // The first way out: the registry repaired from outside the agent.
        home.registry(&machine.checkout, "projects_root = \"~/Projects\"\n");
        assert_no_objection(&machine.hook());
    }
}

/// An install or rollback killed after the stable symlinks moved and before
/// the install record was rewritten leaves the new release running under
/// the old release's record. Its hook trusts nothing tagged with that
/// identity: it works from the live registry, does not write the snapshot,
/// and blocks when the registry cannot be used. The next install records
/// the release that runs.
#[test]
fn a_release_left_active_under_another_releases_record_trusts_no_tagged_state() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    let first_record = home.read(RECORD);
    let first_snapshot = home.read(SNAPSHOT);
    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");
    // What the kill leaves: the second release active, the first's record
    // and snapshot.
    home.write(RECORD, &first_record);
    home.write(SNAPSHOT, &first_snapshot);

    let before = home.files();
    assert_no_objection(&machine.hook());
    assert_eq!(home.files(), before);

    break_registry(&machine);
    let blocked = machine.hook();
    assert_eq!(blocked.code, Some(2), "{blocked:?}");
    assert_eq!(blocked.stdout, "", "{blocked:?}");
    assert!(
        blocked.stderr.ends_with(&format!(
            "; and no last-known-good snapshot was consulted, because the install record {} \
             names installation `{first}.{}`, which is not of the release this hook runs from, \
             `{second}`\n",
            home.join(RECORD).display(),
            nonce_of(&first_record)
        )),
        "{blocked:?}"
    );

    home.registry(&machine.checkout, "projects_root = \"~/Projects\"\n");
    assert_eq!(
        ok(machine.install()),
        format!("installed babylon 0.1.0 as release {second}\n{ROLL_BACK}")
    );
    assert_eq!(without_nonce(&home.read(RECORD)), machine.record(&second));
    assert_ne!(nonce_of(&home.read(RECORD)), nonce_of(&first_record));
    assert_eq!(nonce_of(&home.read(SNAPSHOT)), nonce_of(&home.read(RECORD)));
}

/// A release folder no stable symlink names, as an install killed before
/// activation leaves, is removed by the next install that succeeds, even
/// one that has nothing else to do.
#[test]
fn a_release_folder_left_by_a_killed_install_is_removed_by_the_next_install() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let release = machine.release();
    home.write(
        ".local/share/babylon/releases/0.1.0-00000000000000ff/babylon",
        "half an install\n",
    );

    assert_eq!(
        ok(machine.install()),
        format!("installed babylon 0.1.0 as release {release}\n{NO_PREVIOUS}")
    );

    assert_eq!(machine.releases(), [release]);
}

/// Installing a fix over a current release that does not start: the broken
/// release is nothing to go back to, so `babylon-previous` stays on the
/// good release before it. The broken one is removed by the install after:
/// the stable symlinks named it when this install began, and a program that
/// read one of them just before it moved is still on its way to the file.
#[test]
fn a_current_release_that_does_not_start_never_becomes_the_previous_release() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let good = machine.release();
    machine.install_build("statusline two\n");
    let broken = machine.release_at(".local/bin/babylon");
    let file = home.join(&format!(".local/share/babylon/releases/{broken}/babylon"));
    fs::write(&file, "#!/bin/sh\nkill -ABRT $$\n").expect("break the current release");
    home.release_build(&machine.checkout, "statusline three\n");

    let outcome = machine.install();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: the release active until now, {broken}, was not kept as the \
             previous release: {} does not start: asked for its version, it was killed by \
             signal 6\n",
            file.display()
        )
    );
    let fixed = machine.release_at(".local/bin/babylon");
    assert_eq!(
        outcome.stdout,
        format!("installed babylon 0.1.0 as release {fixed}\n{ROLL_BACK}")
    );
    assert_eq!(machine.release_at(PREVIOUS), good);
    let mut all = vec![good.clone(), broken, fixed.clone()];
    all.sort();
    assert_eq!(machine.releases(), all);
    // The next install has nothing else to do, and removes the broken one.
    assert_eq!(
        ok(machine.install()),
        format!("installed babylon 0.1.0 as release {fixed}\n{ROLL_BACK}")
    );
    let mut kept = vec![good.clone(), fixed];
    kept.sort();
    assert_eq!(machine.releases(), kept);
    // The way back works.
    ok(machine.shell("~/.local/bin/babylon-previous rollback"));
    assert_eq!(machine.release_at(".local/bin/babylon"), good);
    assert_no_objection(&machine.hook());
}

/// An install that fails after the new release became active still says
/// how to get back. Here the settings' backup cannot be written, which
/// nothing checks before activation.
#[test]
fn an_install_that_fails_after_activation_still_prints_the_recovery_command() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    // The hooks are gone from the settings, so install must write them
    // again, and a folder stands where the backup goes.
    home.claude_settings(OWNER);
    fs::remove_file(home.join(BACKUP)).expect("remove the backup");
    home.write(&format!("{BACKUP}/in-the-way"), "");
    home.release_build(&machine.checkout, "statusline two\n");

    let stderr = failed(machine.install());

    let second = machine.release_at(".local/bin/babylon");
    assert_ne!(second, first);
    assert!(
        stderr.ends_with(&format!(
            "\ninstall stopped after it began to make release {second} the active one; put \
             that right and run `babylon install` again. Meanwhile, if this release breaks your \
             agent's tools, go back to the previous one with:\n  \
             ~/.local/bin/babylon-previous rollback\n"
        )),
        "{stderr}"
    );
    ok(machine.shell(printed_command(&stderr)));
    assert_eq!(machine.release_at(".local/bin/babylon"), first);
}

/// The self-test writes the scratch home's path into JSON payloads. A home
/// directory with a quotation mark and a backslash in its name must not
/// make a good candidate fail it.
#[test]
fn a_home_directory_with_a_quote_and_a_backslash_in_its_name_installs() {
    let outer = Home::new();
    let odd = outer.folder("we\"ird\\home");
    let checkout = outer.git_repo("we\"ird\\home/Projects/babylon");
    outer.registry(&checkout, "projects_root = \"~/Projects\"\n");
    let babylon = outer.release_build(&checkout, "statusline\n");

    let stdout = ok(outer
        .run(&babylon, ["install"])
        .env("HOME", &odd)
        .run_within(DEADLINE));

    assert!(
        stdout.starts_with("installed babylon 0.1.0 as release "),
        "{stdout}"
    );
    let version = outer
        .run(&odd.join(".local/bin/babylon"), ["--version"])
        .env("HOME", &odd)
        .run();
    assert_eq!(ok(version), "babylon 0.1.0\n");
}

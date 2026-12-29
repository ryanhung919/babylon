//! Babylon's managed hook entries in Codex's hooks file (ADR 0021): with
//! `~/.codex` present, install registers one for each row of Codex's hook
//! table in `~/.codex/hooks.json`, by the rules Claude Code's settings
//! follow (ADR 0008), and uninstall takes them out again. Babylon writes no
//! trust record: install says the owner's approval is owed.
//!
//! Every expected file here is written by hand.

use std::fs;

use super::codex::{BABYLONS, CONFIG, PLAIN, plain_selecting};
use super::settings::{left_in_place, left_in_place_blocking};
use super::{Machine, assert_no_leftovers, assert_unchanged, failed, ok};

pub(super) const HOOKS: &str = ".codex/hooks.json";
/// Where the hooks file as it was before the last change is kept.
const HOOKS_BACKUP: &str = ".local/state/babylon/codex-hooks.backup.json";
/// Where install remembers that it created the hooks file.
const CREATED: &str = ".local/state/babylon/codex-hooks.created";

/// A hooks file shaped like the owner's, and the same file after install.
pub(super) const OWNER: &str = include_str!("../fixtures/hooks-file/owner.json");
pub(super) const OWNER_INSTALLED: &str =
    include_str!("../fixtures/hooks-file/owner.installed.json");
/// The file install creates where there is none.
pub(super) const CREATED_FILE: &str = include_str!("../fixtures/hooks-file/created.json");

/// The managed command string of Codex's entries, the same on every
/// machine.
const COMMAND: &str = "~/.local/bin/babylon hook codex";

/// Babylon's group under `PreToolUse`, as one line of JSON.
const PRE_TOOL_USE: &str = r#"{"matcher":"*","hooks":[{"type":"command","command":"~/.local/bin/babylon hook codex","timeout":5,"onFailure":"block"}]}"#;
/// Babylon's group under `SessionStart`, as one line of JSON.
const SESSION_START: &str =
    r#"{"hooks":[{"type":"command","command":"~/.local/bin/babylon hook codex","timeout":5}]}"#;

impl Machine {
    /// A machine with Codex on it, whose hooks file is `hooks`.
    pub(super) fn with_codex_hooks(hooks: &str) -> Machine {
        let machine = Machine::with_codex(PLAIN);
        machine.home.write(HOOKS, hooks);
        machine
    }

    /// The line install prints when it added or changed a managed hook
    /// entry of Codex's, written by hand.
    pub(super) fn approval_owed(&self) -> String {
        format!(
            "Babylon's managed hook entries in {} are new or changed. Until you approve them, \
             Codex may run without Babylon, or may refuse file changes in projects, depending on \
             which entries it already trusts. Run `CODEX_HOME=~/.codex codex` and choose \"Trust \
             all and continue\" if it asks\n",
            self.home.join(HOOKS).display()
        )
    }

    /// The names of what is in `~/.codex`.
    fn codex_folder(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.home.join(".codex"))
            .expect("read ~/.codex")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .into_string()
                    .expect("UTF-8")
            })
            .collect();
        names.sort();
        names
    }
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).expect("JSON")
}

#[test]
fn a_missing_hooks_file_is_created_with_hooks_as_its_only_key_and_uninstall_removes_it() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;

    let stdout = ok(machine.install());

    assert_eq!(home.read(HOOKS), CREATED_FILE);
    // By hand, apart from the fixture: `hooks` alone at the top, the
    // enforcement entry blocks on failure and the lifecycle entry does not.
    let file = json(&home.read(HOOKS));
    let top: Vec<&String> = file.as_object().expect("an object").keys().collect();
    assert_eq!(top, ["hooks"]);
    assert_eq!(
        file["hooks"]["PreToolUse"],
        json(&format!("[{PRE_TOOL_USE}]"))
    );
    assert_eq!(
        file["hooks"]["SessionStart"],
        json(&format!("[{SESSION_START}]"))
    );
    assert_eq!(
        stdout.matches(&machine.approval_owed()).count(),
        1,
        "{stdout}"
    );
    assert!(home.join(CREATED).exists());
    // There was no file to keep a copy of.
    assert!(!home.join(HOOKS_BACKUP).exists());
    assert_eq!(machine.codex_folder(), ["config.toml", "hooks.json"]);

    // Uninstall leaves no file behind that it created and nothing else
    // came to be in.
    ok(machine.uninstall());
    assert!(!home.join(HOOKS).exists());
    assert!(!home.join(CREATED).exists());
    assert_eq!(machine.codex_folder(), ["config.toml"]);
    assert_no_leftovers(&home.files());
}

#[test]
fn the_owners_hooks_file_gains_babylons_group_last_in_each_event_and_nothing_else_changes() {
    let machine = Machine::with_codex_hooks(OWNER);
    let home = &machine.home;
    home.set_mode(HOOKS, 0o640);

    let stdout = ok(machine.install());

    assert_eq!(home.read(HOOKS), OWNER_INSTALLED);
    assert_eq!(home.mode(HOOKS), 0o640);
    assert_eq!(home.read(HOOKS_BACKUP), OWNER);
    assert_eq!(
        stdout.matches(&machine.approval_owed()).count(),
        1,
        "{stdout}"
    );
    // Every group that was there stands where it stood: Codex keys an
    // entry's trust by its position.
    let (before, after) = (json(OWNER), json(&home.read(HOOKS)));
    for (event, groups) in before["hooks"].as_object().expect("events") {
        for (index, group) in groups.as_array().expect("groups").iter().enumerate() {
            assert_eq!(&after["hooks"][event][index], group, "{event} {index}");
        }
    }
    assert_eq!(after["hooks"]["PreToolUse"][2], json(PRE_TOOL_USE));
    assert_eq!(after["hooks"]["SessionStart"][1], json(SESSION_START));
    // Install did not create the file, so it remembers nothing.
    assert!(!home.join(CREATED).exists());

    // Installing again writes nothing at all, and owes no approval.
    let installed = home.files();
    let stdout = ok(machine.install());
    assert!(stdout.contains("nothing changed"), "{stdout}");
    assert!(!stdout.contains("approve"), "{stdout}");
    assert_eq!(home.files(), installed);

    // Uninstall leaves the owner's file as it was, byte for byte.
    ok(machine.uninstall());
    assert_eq!(home.read(HOOKS), OWNER);
    assert_eq!(home.mode(HOOKS), 0o640);
    assert_eq!(home.read(HOOKS_BACKUP), OWNER_INSTALLED);
}

/// Trust records as Codex writes them for the owner's entries, and one
/// for Babylon's own entry the owner approved earlier.
fn trust_records(machine: &Machine) -> String {
    let hooks = machine.home.join(HOOKS);
    let hooks = hooks.display();
    format!(
        "\n[hooks.state.\"{hooks}:pre_tool_use:0:0\"]\ntrusted_hash = \"sha256:1f0c\"\n\n\
         [hooks.state.\"{hooks}:pre_tool_use:1:0\"]\ntrusted_hash = \"sha256:77aa\"\nenabled = false\n\n\
         [hooks.state.\"{hooks}:pre_tool_use:2:0\"]\ntrusted_hash = \"sha256:0b0b\"\n\n\
         [hooks.state.\"{hooks}:session_start:0:0\"]\ntrusted_hash = \"sha256:9e41\"\n"
    )
}

#[test]
fn install_and_uninstall_leave_every_trust_record_byte_for_byte() {
    let machine = Machine::with_codex_hooks(OWNER);
    let home = &machine.home;
    let records = trust_records(&machine);
    let original = format!("{PLAIN}{records}");
    home.write(CONFIG, &original);

    ok(machine.install());

    // The configuration gains the statusline's two entries and nothing
    // else: every `[hooks.state]` table is where it was, as it was, and
    // none is added for the entries install wrote.
    let installed = plain_selecting(BABYLONS) + &records + &machine.server_entry();
    assert_eq!(home.read(CONFIG), installed);
    assert_eq!(home.read(CONFIG).matches("[hooks.state.").count(), 5);
    assert_eq!(machine.codex_folder(), ["config.toml", "hooks.json"]);

    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), original);
    assert_eq!(machine.codex_folder(), ["config.toml", "hooks.json"]);
}

#[test]
fn a_duplicate_a_misshapen_and_a_stale_entry_are_repaired_where_they_stand() {
    // Babylon's `PreToolUse` entry twice, the first with another timeout
    // and between the owner's groups; a `SessionStart` entry with no
    // timeout; and one under `Interrupt`, an event the hook table does not have.
    let owners = r#"{"matcher":"Bash","hooks":[{"type":"command","command":"afplay tink.aiff"}]}"#;
    let slow = PRE_TOOL_USE.replace("\"timeout\":5", "\"timeout\":60");
    let bare = SESSION_START.replace(",\"timeout\":5", "");
    let start = format!(
        "{{\"hooks\":{{\"PreToolUse\":[{slow},{owners},{PRE_TOOL_USE}],\"SessionStart\":[{bare}],\"Interrupt\":[{bare}]}}}}\n"
    );
    assert_eq!(start.matches(COMMAND).count(), 4);
    let machine = Machine::with_codex_hooks(&start);
    let home = &machine.home;

    let outcome = machine.install();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: {} held a managed hook entry more than once; 1 surplus entry was \
             removed\n",
            home.join(HOOKS).display()
        )
    );
    // The first entry stays where it stood and is rewritten as the table
    // says; the owner's group keeps its place after it.
    let after = json(&home.read(HOOKS));
    assert_eq!(
        after["hooks"],
        json(&format!(
            "{{\"PreToolUse\":[{PRE_TOOL_USE},{owners}],\"SessionStart\":[{SESSION_START}],\
             \"SessionEnd\":[{SESSION_START}],\"PreModelRequest\":[{SESSION_START}],\
             \"Stop\":[{SESSION_START}]}}"
        ))
    );
    assert_eq!(
        outcome.stdout.matches(&machine.approval_owed()).count(),
        1,
        "{outcome:?}"
    );
    assert_eq!(home.read(HOOKS_BACKUP), start);
}

#[test]
fn a_symlinked_hooks_file_is_edited_where_it_leads_and_the_link_stays() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    let real = home.write("dotfiles/codex-hooks.json", OWNER);
    home.symlink(&real, HOOKS);

    ok(machine.install());

    assert_eq!(
        fs::read_link(home.join(HOOKS)).expect("still a symlink"),
        real
    );
    assert_eq!(home.read("dotfiles/codex-hooks.json"), OWNER_INSTALLED);
    assert_eq!(home.read(HOOKS_BACKUP), OWNER);

    ok(machine.uninstall());
    assert_eq!(
        fs::read_link(home.join(HOOKS)).expect("still a symlink"),
        real
    );
    assert_eq!(home.read("dotfiles/codex-hooks.json"), OWNER);
    assert_no_leftovers(&home.files());
}

/// The owner made the link, so the arrangement is the owner's: a file
/// install creates at its far end is never remembered as install's, and
/// uninstall removes neither.
#[test]
fn a_symlink_that_leads_nowhere_gets_its_file_and_uninstall_removes_neither() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    let real = home.folder("dotfiles").join("codex-hooks.json");
    home.symlink(&real, HOOKS);

    ok(machine.install());

    assert_eq!(home.read("dotfiles/codex-hooks.json"), CREATED_FILE);
    assert!(!home.join(CREATED).exists());

    ok(machine.uninstall());
    assert_eq!(
        fs::read_link(home.join(HOOKS)).expect("still a symlink"),
        real
    );
    assert_eq!(home.read("dotfiles/codex-hooks.json"), "{}\n");
}

/// An install killed after it created the file and before it remembered
/// doing so leaves no note. Uninstall then cannot tell the file from one
/// the owner wrote, and leaves it: an empty file Codex still reads.
#[test]
fn a_created_file_that_was_never_remembered_is_left_behind_empty() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    fs::remove_file(home.join(CREATED)).expect("forget, as a killed install would");

    ok(machine.uninstall());

    assert_eq!(home.read(HOOKS), "{}\n");
}

#[test]
fn a_created_file_the_owner_added_a_hook_to_is_kept_with_that_hook() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    let owners = r#"{"hooks":[{"type":"command","command":"afplay glass.aiff"}]}"#;
    let theirs = CREATED_FILE.replace("    \"Stop\": [", &format!("    \"Stop\": [{owners},"));
    assert_ne!(theirs, CREATED_FILE);
    home.write(HOOKS, &theirs);

    ok(machine.uninstall());

    assert_eq!(
        home.read(HOOKS),
        format!("{{\n  \"hooks\": {{\n    \"Stop\": [{owners}\n    ]\n  }}\n}}\n")
    );
    // Nothing is remembered once Babylon is out: the file is the owner's.
    assert!(!home.join(CREATED).exists());
}

/// What install remembers is that the file it created has held Babylon's
/// entries ever since. A file found without them is another file: the
/// owner deleted install's and wrote their own. It is never removed, even
/// when the owner later empties it.
#[test]
fn a_file_the_owner_wrote_in_place_of_the_created_one_is_never_removed() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    assert!(home.join(CREATED).exists());
    let owners = "{\n  \"hooks\": {}\n}\n";
    home.write(HOOKS, owners);

    ok(machine.install());
    assert!(!home.join(CREATED).exists());
    assert_eq!(json(&home.read(HOOKS)), json(CREATED_FILE));

    ok(machine.uninstall());
    assert!(home.join(HOOKS).exists());
    assert_eq!(json(&home.read(HOOKS)), json("{}"));
}

/// A hooks file that is not whole JSON, or whose `hooks` Babylon cannot
/// add to, refuses the install before anything is changed, as Claude
/// Code's settings do: not a release, not Claude Code's hooks.
#[test]
fn a_hooks_file_that_cannot_be_edited_refuses_the_install_with_nothing_changed() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    let shown = home.join(HOOKS).display().to_string();
    for (text, problem) in [
        (
            "",
            "it is empty (if it is meant to be, put `{}` in it); a file looks like that while \
             another program is writing it, and it was still not whole a second later, so it was \
             left as it is",
        ),
        (
            "{\"hooks\": {\"PreToolUse\": [",
            "it is not valid JSON (EOF while parsing a list at line 1 column 26); it was still \
             the same a second later, so it is not a write in progress but a damaged file, and \
             it was left as it is",
        ),
        ("{\"hooks\": []}\n", "its `hooks` is not an object"),
        ("[]\n", "it does not hold a JSON object"),
        (
            "{\"hooks\": {\"PreToolUse\": {}}}\n",
            "its `hooks.PreToolUse` is not an array",
        ),
    ] {
        home.write(HOOKS, text);
        let before = home.files();

        let stderr = failed(machine.install());

        assert_eq!(
            stderr,
            format!("babylon: cannot change the Codex hooks file {shown}: {problem}\n"),
            "{text:?}"
        );
        assert_eq!(home.files(), before, "{text:?}");
    }
    // A folder where the file belongs cannot be read at all.
    fs::remove_file(home.join(HOOKS)).expect("remove");
    home.folder(HOOKS);
    let before = home.files();
    let stderr = failed(machine.install());
    assert!(
        stderr.starts_with(&format!(
            "babylon: cannot change the Codex hooks file {shown}: "
        )),
        "{stderr}"
    );
    assert_eq!(home.files(), before);
}

/// Babylon's entries may be in the text that has yet to land, and Codex
/// blocks every tool call on an enforcement entry whose program is gone
/// (ADR 0005). So uninstall removes nothing: not the executables, and not
/// Claude Code's entries either.
#[test]
fn a_hooks_file_that_is_not_whole_json_refuses_the_uninstall_with_nothing_removed() {
    let machine = Machine::with_codex_hooks(OWNER);
    let home = &machine.home;
    ok(machine.install());
    let shown = home.join(HOOKS).display().to_string();
    for (text, problem) in [
        (
            "",
            "it is empty (if it is meant to be, put `{}` in it); a file looks like that while \
             another program is writing it, and it was still not whole a second later, so it was \
             left as it is",
        ),
        (
            "{\"hooks\": {\"PreToolUse\": [",
            "it is not valid JSON (EOF while parsing a list at line 1 column 26); it was still \
             the same a second later, so it is not a write in progress but a damaged file, and \
             it was left as it is",
        ),
    ] {
        home.write(HOOKS, text);
        let before = home.files();

        let stderr = failed(machine.uninstall());

        assert_eq!(
            stderr,
            format!("babylon: cannot change the Codex hooks file {shown}: {problem}\n"),
            "{text:?}"
        );
        assert_unchanged(&before, home);
        assert!(home.join(".local/bin/babylon").exists());
    }

    // Put right, the same uninstall goes through, and the entries are out
    // of a file Codex still reads.
    home.write(HOOKS, OWNER_INSTALLED);
    ok(machine.uninstall());
    assert_eq!(home.read(HOOKS), OWNER);
    assert!(!home.join(".local/bin/babylon").exists());
}

/// A handler that runs Babylon's hook under another spelling is not a
/// managed hook entry (ADR 0008), in Codex's hooks file as in Claude
/// Code's settings: install and uninstall leave it, and uninstall says it
/// now names a program that is gone.
#[test]
fn uninstall_warns_about_a_codex_handler_that_runs_babylon_under_another_spelling() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    // The program's absolute path, and Claude Code's managed command,
    // which in Codex's file is not Codex's.
    let full = format!("{}/.local/bin/babylon hook codex", home.path().display());
    let claudes = "~/.local/bin/babylon hook claude";
    let theirs = format!(
        r#"{{
  "hooks": {{
    "PreToolUse": [
      {{ "hooks": [{{ "type": "command", "command": "{full}", "onFailure": "block" }}] }},
      {{ "hooks": [{{ "type": "command", "command": "{claudes}" }}] }}
    ]
  }}
}}
"#
    );
    home.write(HOOKS, &theirs);
    let outcome = machine.install();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, machine.uninstalled());
    let hooks = home.join(HOOKS);
    assert_eq!(
        outcome.stderr,
        format!(
            "{}{}",
            left_in_place_blocking(&hooks, &full, "Codex"),
            left_in_place(&hooks, "PreToolUse", claudes)
        )
    );
    assert_eq!(home.read(HOOKS), theirs);
}

/// An installation from before `SessionEnd` was registered, in both
/// providers' files: install adds that entry and moves nothing, a second
/// one writes nothing, and uninstall takes out every entry and what hooks
/// kept about agents.
#[test]
fn an_older_installation_gains_the_session_end_entry_and_uninstall_leaves_nothing() {
    let without_session_end = |text: &str| {
        let mut file = json(text);
        file["hooks"]
            .as_object_mut()
            .expect("events")
            .remove("SessionEnd")
            .expect("the entry of this release");
        file
    };
    let machine = Machine::with_codex_hooks("{}");
    let home = &machine.home;
    ok(machine.install());
    let files = [HOOKS, ".claude/settings.json"];
    let current = files.map(|file| home.read(file));
    let older = [0, 1].map(|n| without_session_end(&current[n]));
    for (file, older) in files.iter().zip(&older) {
        home.write(file, &older.to_string());
    }

    ok(machine.install());

    for (n, file) in files.iter().enumerate() {
        let installed = home.read(file);
        assert_eq!(json(&installed), json(&current[n]), "{file}");
        assert_eq!(without_session_end(&installed), older[n], "{file}");
    }
    // Codex refuses `onFailure` on this event.
    assert_eq!(
        json(&home.read(HOOKS))["hooks"]["SessionEnd"],
        json(&format!("[{SESSION_START}]"))
    );
    let before = files.map(|file| home.read(file));
    ok(machine.install());
    assert_eq!(files.map(|file| home.read(file)), before);

    let agents = ".local/state/babylon/agents";
    home.write(&format!("{agents}/sessions/codex/s/main.json"), "{}");
    ok(machine.uninstall());
    for file in files {
        let left = fs::read_to_string(home.join(file)).unwrap_or_default();
        assert!(!left.contains("babylon hook"), "{file}: {left}");
    }
    assert!(!home.join(agents).exists());
}

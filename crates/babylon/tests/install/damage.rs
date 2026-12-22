//! A damaged or contested installation: leftovers of killed runs, the lock,
//! a damaged install record and symlinks that are not Babylon's.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::codex::PLAIN;
use super::{
    COMMAND, DEADLINE, Machine, OWNER, OWNER_INSTALLED, RECORD, SETTINGS, assert_unchanged, failed,
    ok,
};
use crate::support::{self, nonce_of, without_nonce};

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

/// Before its first change, an install tries the state folder by making a
/// file beside each saved original, and beside the install record, and
/// removing it again. A run killed in
/// between leaves that file, and the saved original itself may never be
/// written again: an install that finds the slot empty saves nothing, and
/// one that finds Babylon's statusline in place leaves it alone. Every
/// install and uninstall clears the file all the same.
#[test]
fn a_file_a_killed_check_left_beside_a_saved_original_is_cleared() {
    const LEFT: [&str; 3] = [
        ".local/state/babylon/.claude-statusline.original.json.babylon-99999.tmp",
        ".local/state/babylon/.codex-statusline.original.toml.babylon-99999.tmp",
        // The same check's file beside the install record, which
        // uninstall removes without writing it.
        ".local/state/babylon/.install.toml.babylon-99999.tmp",
    ];
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    let leave = || LEFT.map(|path| home.write(path, ""));
    let left = || LEFT.into_iter().filter(|path| home.join(path).exists());

    // Each slot is empty: nothing is saved.
    leave();
    ok(machine.install());
    assert_eq!(left().collect::<Vec<_>>(), [""; 0]);

    // Babylon's statusline is in each slot already: nothing is replaced.
    leave();
    ok(machine.install());
    assert_eq!(left().collect::<Vec<_>>(), [""; 0]);

    // Nothing was saved, so uninstall has nothing to put back or forget.
    leave();
    ok(machine.uninstall());
    assert_eq!(left().collect::<Vec<_>>(), [""; 0]);
}

/// An uninstall that cannot read Codex's configuration passes over it, and
/// still clears what a killed check left beside Codex's saved original.
#[test]
fn an_uninstall_that_cannot_read_codexs_configuration_still_clears_the_file_a_killed_check_left() {
    const LEFT: &str = ".local/state/babylon/.codex-statusline.original.toml.babylon-99999.tmp";
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    fs::remove_file(home.join(".codex/config.toml")).expect("remove Codex's configuration");
    home.folder(".codex/config.toml");
    home.write(LEFT, "");

    // It finishes, with a warning about the configuration it passed over.
    let outcome = machine.uninstall();
    assert_eq!(outcome.code, Some(0), "{outcome:?}");

    assert!(!home.join(LEFT).exists(), "{LEFT} was left");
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
    assert_unchanged(&before, home);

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
        r#"{{"session_id":"s","hook_event_name":"PreToolUse","cwd":"{cwd}","tool_name":"Read","tool_input":{{"file_path":"{cwd}/README.md"}}}}"#,
        cwd = machine.checkout.display()
    );
    let session_start = format!(
        r#"{{"session_id":"s","hook_event_name":"SessionStart","cwd":"{}","source":"startup"}}"#,
        machine.checkout.display()
    );

    // Installed: in a project, no objection and nothing wrong.
    for payload in [&tool_use, &session_start] {
        let outcome = hook(payload).without_index();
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

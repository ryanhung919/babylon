//! Managed hook entries in a project's own settings: reported by install,
//! removed by uninstall, and the projects found to search.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    BACKUP, Machine, OWNER, OWNER_INSTALLED, RECORD, SETTINGS, assert_unchanged, break_registry,
    failed, ok,
};
use crate::support::Home;

/// A project settings file that holds one managed hook entry, in a group
/// it shares with the project's own hook, and the same file without it.
const PROJECT_REGISTERED: &str = r#"{"permissions":{"allow":["Bash(ls:*)"]},"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"lint"},{"type":"command","command":"~/.local/bin/babylon hook claude"}]}]}}"#;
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
    // file holds every entry, in the owner's own layout.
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
            "{}{}{}",
            removed_from(
                &shared,
                "PostToolBatch, PreToolUse, SessionEnd, SessionStart, Stop",
                &project_backup(home, OWNER_INSTALLED)
            ),
            removed_from(
                &local,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            ),
            machine.uninstalled()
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
        "{ \"hooks\": { \"PreToolUse\": [ { \"hooks\": [ { \"command\": \"~/.local/bin/babylon hook claude\"",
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
    assert_unchanged(&before, home);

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
    assert_unchanged(&before, home);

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
            "{}{}",
            removed_from(
                &path,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            ),
            machine.uninstalled()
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
    assert_eq!(outcome.stdout, machine.uninstalled());
    let start = format!(
        "babylon: warning: the projects could not be found (the registry {} is invalid: ",
        machine.checkout.join("config/projects.toml").display()
    );
    let end = format!(
        "), so only {} was searched for settings files that hold a managed hook entry; if a \
         project's .claude/settings.json or .claude/settings.local.json runs \
         `~/.local/bin/babylon hook claude` or `~/.local/bin/babylon hook`, remove that entry \
         by hand\n",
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
            "{}{}",
            removed_from(
                &path,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            ),
            machine.uninstalled()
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
            "{}{}",
            removed_from(
                &path,
                "PreToolUse",
                &project_backup(home, PROJECT_REGISTERED)
            ),
            machine.uninstalled()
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
    assert_eq!(outcome.stdout, machine.uninstalled());
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: Babylon's checkout could not be found (there is no usable \
             install record at {record}, and no release holds a copy of one), so no project's \
             settings file was searched for a managed hook entry; if a project's \
             .claude/settings.json or .claude/settings.local.json runs \
             `~/.local/bin/babylon hook claude` or `~/.local/bin/babylon hook`, remove that \
             entry by hand\n",
            record = home.join(RECORD).display(),
        )
    );
    assert_eq!(home.read(SETTINGS), OWNER);
}

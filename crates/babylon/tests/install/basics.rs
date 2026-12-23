//! Install and uninstall on an ordinary machine: what install puts where,
//! that a second install writes nothing, and that uninstall undoes it.

use std::fs;
use std::path::Path;
use std::process::Command;

use super::NO_CODEX;
use super::job::job_file;
use super::{
    BACKUP, DEADLINE, FIRST_STATUSLINE, Machine, NO_PREVIOUS, OWNER, OWNER_INSTALLED, RECORD,
    SETTINGS, SNAPSHOT, assert_no_leftovers, assert_no_scratch, contents, ok, target,
};
use crate::support::{
    Entry, Home, changes, nonce_of, statusline_stand_in as stand_in, without_nonce,
};

/// What a first install changes in a home with the owner-shaped settings,
/// its release in `folder`. Written by hand.
fn changed_by_install(home: &Home, folder: &str) -> Vec<String> {
    vec![
        "created .agents".to_string(),
        "created .agents/skills".to_string(),
        "created .agents/skills/project-bootstrap".to_string(),
        format!("changed {SETTINGS}"),
        "created .claude/skills".to_string(),
        "created .claude/skills/project-bootstrap".to_string(),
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
        "created .local/share/babylon/skills".to_string(),
        "created .local/share/babylon/skills/project-bootstrap".to_string(),
        "created .local/share/babylon/skills/project-bootstrap/SKILL.md".to_string(),
        "created .local/state".to_string(),
        "created .local/state/babylon".to_string(),
        format!("created {BACKUP}"),
        format!("created {RECORD}"),
        format!("created {SNAPSHOT}"),
        // Upkeep's folder, for the job's output: launchd does not make it.
        "created .local/state/babylon/upkeep".to_string(),
        "created Library".to_string(),
        "created Library/LaunchAgents".to_string(),
        format!("created {}", job_file(home)),
    ]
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
    let wrote = machine.wrote_job();
    let installed = format!("installed babylon 0.1.0 as release {release}\n");
    let left = machine.left_statusline();
    assert_eq!(stdout, installed + &left + &wrote + NO_CODEX + NO_PREVIOUS);
    assert_no_scratch(home);

    let after = home.files();
    let folder = format!(".local/share/babylon/releases/{release}");
    assert_eq!(changes(&before, &after), changed_by_install(home, &folder));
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
        (stand_in(FIRST_STATUSLINE), 0o755)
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
    // The settings gained Babylon's entries and nothing else changed;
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
             {}{NO_CODEX}{NO_PREVIOUS}",
            machine.left_statusline()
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

    assert_eq!(ok(machine.uninstall()), machine.uninstalled());

    let after = home.files();
    assert_eq!(contents(&after, SETTINGS), (OWNER.to_string(), 0o644));
    // What remains: the folders, and the settings as they were just before
    // uninstall changed them.
    assert_eq!(
        changes(&before, &after),
        [
            // The skill folders stay: other skills live there too.
            "created .agents".to_string(),
            "created .agents/skills".to_string(),
            format!("rewritten {SETTINGS}"),
            "created .claude/skills".to_string(),
            "created .local".to_string(),
            "created .local/bin".to_string(),
            "created .local/share".to_string(),
            "created .local/state".to_string(),
            "created .local/state/babylon".to_string(),
            format!("created {BACKUP}"),
            // Like the state folder above it, upkeep's folder stays.
            "created .local/state/babylon/upkeep".to_string(),
            // The folder launchd reads stays: other programs' jobs live
            // there too. The job file itself is gone.
            "created Library".to_string(),
            "created Library/LaunchAgents".to_string(),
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

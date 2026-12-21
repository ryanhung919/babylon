//! Files and folders whose permission bits say they can be written and
//! that cannot: locked against changes (the `uchg` flag, which Finder
//! shows as "Locked"). A folder owned by another user, one with an access
//! list that denies the write, and a read-only volume look the same to
//! Babylon. Install and uninstall find out before their first change, by
//! trying, and change nothing.
//!
//! Every expected message here is written by hand.

use std::path::Path;
use std::process::Command;

use super::codex::{CONFIG, ORIGINAL, OWNERS, PLAIN, assert_refused, plain_selecting};
use super::{Machine, OWNER, RECORD, SETTINGS, SNAPSHOT, ok};

/// What the operating system answers for a write to something locked.
const LOCKED: &str = "Operation not permitted (os error 1)";

/// Locks a file or folder against changes for as long as this value
/// lives, so that the temporary home can be cleared away afterwards. A
/// locked folder takes no new file and gives none up; its permission bits
/// stay as they were.
struct Locked<'a>(&'a Path);

impl<'a> Locked<'a> {
    fn lock(path: &'a Path) -> Locked<'a> {
        chflags("uchg", path);
        Locked(path)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        chflags("nouchg", self.0);
    }
}

fn chflags(flag: &str, path: &Path) {
    let status = Command::new("/usr/bin/chflags")
        .arg(flag)
        .arg(path)
        .status()
        .expect("run chflags");
    assert!(status.success(), "chflags {flag} {}", path.display());
}

#[test]
fn a_locked_codex_folder_stops_install_before_its_first_change() {
    // No configuration yet: install would create one.
    let machine = Machine::new();
    let folder = machine.home.folder(".codex");
    {
        let _locked = Locked::lock(&folder);
        assert_refused(
            &machine,
            || machine.install(),
            &format!(
                "babylon: cannot change the Codex hooks file {}: nothing can be written in \
                 the folder {}: {LOCKED}\n",
                machine.home.join(".codex/hooks.json").display(),
                folder.display()
            ),
        );
    }

    // A configuration that is there is replaced through the same folder.
    let machine = Machine::with_codex(PLAIN);
    let folder = machine.home.join(".codex");
    let _locked = Locked::lock(&folder);
    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            ": nothing can be written in the folder {}: {LOCKED}\n",
            folder.display()
        ),
    );
}

#[test]
fn a_locked_codex_configuration_stops_install_before_its_first_change() {
    let machine = Machine::with_codex(PLAIN);
    let config = machine.home.join(CONFIG);
    let _locked = Locked::lock(&config);

    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            "babylon: cannot change the Codex configuration {config}: {config} cannot be \
             written to ({LOCKED}), so it was not changed\n",
            config = config.display()
        ),
    );
}

/// Taking out the server entry an earlier install added, beside a
/// selection the owner made since, is a change like any other.
#[test]
fn a_locked_codex_configuration_stops_an_install_that_would_take_its_entry_out() {
    let machine = Machine::with_codex(PLAIN);
    ok(machine.install());
    let kept = plain_selecting(OWNERS) + &machine.server_entry();
    let config = machine.home.write(CONFIG, &kept);
    let _locked = Locked::lock(&config);

    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            "babylon: cannot change the Codex configuration {config}: {config} cannot be \
             written to ({LOCKED}), so it was not changed\n",
            config = config.display()
        ),
    );
}

#[test]
fn a_locked_claude_folder_stops_install_before_its_first_change() {
    let machine = Machine::with_owner_settings();
    let folder = machine.home.join(".claude");
    let _locked = Locked::lock(&folder);

    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            "babylon: cannot change the Claude Code settings {}: nothing can be written in the \
             folder {}: {LOCKED}\n",
            machine.home.join(SETTINGS).display(),
            folder.display()
        ),
    );
}

/// Claude Code's folder with no settings in it yet: install would make
/// the file, and finds out that it cannot.
#[test]
fn a_locked_claude_folder_without_settings_stops_install_before_its_first_change() {
    let machine = Machine::new();
    let folder = machine.home.folder(".claude");
    let _locked = Locked::lock(&folder);

    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            ": nothing can be written in the folder {}: {LOCKED}\n",
            folder.display()
        ),
    );
}

/// Settings that are a symlink into a folder that is not there: install
/// makes Claude Code's own folder and no other.
#[test]
fn a_settings_symlink_into_a_folder_that_is_not_there_stops_install_before_its_first_change() {
    let machine = Machine::new();
    let home = &machine.home;
    home.folder(".claude");
    home.symlink(&home.join("gone/claude.json"), SETTINGS);

    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            "babylon: cannot change the Claude Code settings {}: there is no folder {} to write \
             it in\n",
            home.join(SETTINGS).display(),
            home.join("gone").display()
        ),
    );
}

#[test]
fn locked_claude_settings_stop_install_before_its_first_change() {
    let machine = Machine::with_owner_settings();
    let settings = machine.home.join(SETTINGS);
    let _locked = Locked::lock(&settings);

    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            "babylon: cannot change the Claude Code settings {settings}: {settings} cannot be \
             written to ({LOCKED}), so it was not changed\n",
            settings = settings.display()
        ),
    );
}

/// The folder the saved original goes in is Babylon's own. The release
/// is already active here, so this run has nothing to do but replace the
/// owner's selection, and nothing else would stop it first.
#[test]
fn a_locked_state_folder_stops_an_install_that_would_save_an_original() {
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install());
    let state = home.join(".local/state/babylon");
    let _locked = Locked::lock(&state);

    assert_refused(
        &machine,
        || machine.install_replacing(),
        &format!(
            "babylon: cannot change the Codex configuration {}: nothing can be written in the \
             folder {}: {LOCKED}, so the statusline Babylon replaces could not be kept at {}; \
             nothing was changed\n",
            home.join(CONFIG).display(),
            state.display(),
            home.join(ORIGINAL).display()
        ),
    );
}

#[test]
fn uninstall_finds_a_locked_folder_before_its_first_change() {
    let machine = Machine::with_owner_settings();
    ok(machine.install());
    let folder = machine.home.join(".claude");
    let _locked = Locked::lock(&folder);
    assert_ne!(machine.home.read(SETTINGS), OWNER);

    assert_refused(
        &machine,
        || machine.uninstall(),
        &format!(
            "babylon: cannot change the Claude Code settings {}: nothing can be written in the \
             folder {}: {LOCKED}\n",
            machine.home.join(SETTINGS).display(),
            folder.display()
        ),
    );
}

/// What uninstall adds when Codex's configuration stops it, written by
/// hand.
pub(super) const CODEX_BY_HAND: &str = "; nothing was uninstalled. Put that right, or take \
    Babylon's entries out of that file by hand (its `[mcp_servers.babylon-statusline]` table \
    and a `status_line_provider` that names `babylon-statusline`), then run `babylon uninstall` \
    again\n";

/// A machine with the owner-shaped Claude Code settings and Codex, with
/// Babylon installed in both.
fn installed_in_both() -> Machine {
    let machine = Machine::with_owner_settings();
    machine.home.write(CONFIG, PLAIN);
    ok(machine.install());
    assert_ne!(machine.home.read(SETTINGS), OWNER);
    assert_ne!(machine.home.read(CONFIG), PLAIN);
    machine
}

/// Codex's configuration is edited after Claude Code's settings. One that
/// holds Babylon's entries and cannot be rewritten is found before either
/// is touched.
#[test]
fn a_locked_codex_configuration_stops_uninstall_before_its_first_change() {
    let machine = installed_in_both();
    let config = machine.home.join(CONFIG);
    let _locked = Locked::lock(&config);

    assert_refused(
        &machine,
        || machine.uninstall(),
        &format!(
            "babylon: cannot change the Codex configuration {config}: {config} cannot be \
             written to ({LOCKED}), so it was not changed{CODEX_BY_HAND}",
            config = config.display()
        ),
    );
}

#[test]
fn a_locked_codex_folder_stops_uninstall_before_its_first_change() {
    let machine = installed_in_both();
    let folder = machine.home.join(".codex");
    let _locked = Locked::lock(&folder);

    assert_refused(
        &machine,
        || machine.uninstall(),
        &format!(
            "babylon: cannot change the Codex hooks file {}: nothing can be written in the \
             folder {}: {LOCKED}\n",
            machine.home.join(".codex/hooks.json").display(),
            folder.display()
        ),
    );
}

/// A configuration that holds nothing of Babylon's is not rewritten, so
/// it does not matter whether it could be.
#[test]
fn a_locked_codex_configuration_without_babylons_entries_does_not_stop_uninstall() {
    let owners = plain_selecting(OWNERS);
    let machine = Machine::with_codex(&owners);
    ok(machine.install());
    // Nor does the hooks file: the owner deleted the one install created,
    // and Babylon's entries with it.
    std::fs::remove_file(machine.home.join(".codex/hooks.json")).expect("remove the hooks file");
    let config = machine.home.join(CONFIG);
    let folder = machine.home.join(".codex");
    let _locked = (Locked::lock(&config), Locked::lock(&folder));

    let stdout = ok(machine.uninstall());

    assert!(stdout.ends_with("uninstalled babylon\n"), "{stdout}");
    assert_eq!(machine.home.read(CONFIG), owners);
}

/// An upgrade writes the install record after the stable symlinks have
/// moved, into Babylon's own folder. One that takes no new file is found
/// before the release is written or anything moves.
#[test]
fn a_locked_state_folder_stops_an_upgrade_before_its_first_change() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let active = machine.release_at(".local/bin/babylon");
    home.release_build(&machine.checkout, "#!/bin/sh\necho statusline two\n");
    let state = home.join(".local/state/babylon");
    let _locked = Locked::lock(&state);

    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            "babylon: cannot record which release is active: nothing can be written in the \
             folder {}: {LOCKED}; nothing was installed\n",
            state.display()
        ),
    );
    assert_eq!(machine.release_at(".local/bin/babylon"), active);
    assert_eq!(machine.releases(), [active]);
}

/// The same for the two files the activation is written down in, where
/// the folder takes a new file and the file cannot be replaced.
#[test]
fn a_locked_install_record_or_snapshot_stops_an_upgrade_before_its_first_change() {
    for file in [RECORD, SNAPSHOT] {
        let machine = Machine::with_owner_settings();
        let home = &machine.home;
        ok(machine.install());
        let active = machine.release_at(".local/bin/babylon");
        home.release_build(&machine.checkout, "#!/bin/sh\necho statusline two\n");
        let locked = home.join(file);
        let _locked = Locked::lock(&locked);

        assert_refused(
            &machine,
            || machine.install(),
            &format!(
                "babylon: cannot record which release is active: {} cannot be written to \
                 ({LOCKED}), so it was not changed; nothing was installed\n",
                locked.display()
            ),
        );
        assert_eq!(machine.release_at(".local/bin/babylon"), active);
        assert_eq!(machine.releases(), [active]);
    }
}

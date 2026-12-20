//! The statusline's registration in Claude Code's settings (ADR 0008, ADR
//! 0020): install points `statusLine` at Babylon's, replaces one that is
//! not Babylon's only with `--replace-statusline`, saves what it replaced,
//! and uninstall puts that back only while the value is still Babylon's.

use std::fs;

use super::{DEADLINE, Machine, OWNER, OWNER_INSTALLED, ROLL_BACK, SETTINGS, failed, ok};
use crate::support::Outcome;

/// Where the statusline Babylon replaced is kept.
const ORIGINAL: &str = ".local/state/babylon/claude-statusline.original.json";

/// Settings with one setting and no statusline, and the same file after
/// install. Both are written by hand.
const PLAIN: &str = r#"{
  "theme": "dark"
}
"#;
const PLAIN_INSTALLED: &str = r#"{
  "theme": "dark",
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "*",
        "hooks": [
          {
            "type": "command",
            "command": "~/.local/bin/babylon hook",
            "timeout": 5,
            "onFailure": "block"
          }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "~/.local/bin/babylon hook",
            "timeout": 5
          }
        ]
      }
    ]
  },
  "statusLine": {
    "type": "command",
    "command": "~/.local/bin/statusline claude",
    "refreshInterval": 60
  }
}
"#;

/// The owner-shaped fixture's statusline, exactly as that file spells its
/// value, and Babylon's as install writes it there. Both are copied in by
/// hand.
const OWNERS: &str = r#"{
    "type": "command",
    "command": "input=$(cat); model=$(echo \"$input\" | jq -r '.model.display_name // \"Claude\"'); remaining=$(echo \"$input\" | jq -r '.context_window.remaining_percentage // empty'); status=\"$model\"; [ -n \"$remaining\" ] && status=\"$status | Context: ${remaining}% remaining\"; echo \"$status\""
  }"#;
const BABYLONS: &str = r#"{
    "type": "command",
    "command": "~/.local/bin/statusline claude",
    "refreshInterval": 60
  }"#;

/// `settings`, which hold the owner-shaped fixture's statusline once, with
/// `statusline` in its place.
#[track_caller]
fn with_statusline(settings: &str, statusline: &str) -> String {
    assert_eq!(settings.matches(OWNERS).count(), 1);
    settings.replace(OWNERS, statusline)
}

impl Machine {
    /// The line install prints when it replaced a statusline, written by
    /// hand.
    fn replaced_statusline(&self) -> String {
        format!(
            "replaced the statusline in {} with Babylon's; the one that was there is kept at {} \
             and `babylon uninstall` puts it back\n",
            self.home.join(SETTINGS).display(),
            self.home.join(ORIGINAL).display()
        )
    }

    /// The line uninstall prints when it put the saved statusline back,
    /// written by hand.
    fn put_back_statusline(&self) -> String {
        format!(
            "put back the statusline that was in {} before Babylon's\n",
            self.home.join(SETTINGS).display()
        )
    }

    fn install_replacing_statusline(&self) -> Outcome {
        self.home
            .run(&self.babylon, ["install", "--replace-statusline"])
            .run_within(DEADLINE)
    }
}

#[test]
fn install_points_claude_code_at_babylons_statusline_when_none_is_set() {
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(PLAIN);

    ok(machine.install());

    assert_eq!(home.read(SETTINGS), PLAIN_INSTALLED);
    // Nothing was replaced, so nothing is kept to restore.
    assert!(!home.join(ORIGINAL).exists());
}

#[test]
fn a_statusline_that_is_not_babylons_is_left_without_the_flag() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;

    let stdout = ok(machine.install());

    // The hooks are registered; the statusline is the owner's still.
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert!(stdout.contains(&machine.left_statusline()), "{stdout}");
    assert!(!home.join(ORIGINAL).exists());

    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn with_the_flag_it_is_replaced_and_what_was_there_is_saved_for_uninstall_to_put_back() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;

    let stdout = ok(machine.install_replacing_statusline());

    assert_eq!(
        home.read(SETTINGS),
        with_statusline(OWNER_INSTALLED, BABYLONS)
    );
    assert_eq!(home.read(ORIGINAL), OWNERS);
    // The owner's command may carry a secret: the copy is private.
    assert_eq!(home.mode(ORIGINAL), 0o600);
    assert!(stdout.contains(&machine.replaced_statusline()), "{stdout}");

    let stdout = ok(machine.uninstall());

    // Byte for byte the file the owner had.
    assert_eq!(home.read(SETTINGS), OWNER);
    assert_eq!(
        stdout,
        format!("{}{}", machine.put_back_statusline(), machine.uninstalled())
    );
    assert!(!home.join(ORIGINAL).exists());
}

#[test]
fn the_saved_original_survives_repeated_installs_and_an_upgrade() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install_replacing_statusline());
    let release = machine.release();
    let before = home.files();

    // Again, with the flag and without: Babylon's statusline is not an
    // original to save, and nothing at all is written.
    for again in [machine.install_replacing_statusline(), machine.install()] {
        assert_eq!(
            ok(again),
            format!(
                "babylon 0.1.0 is already installed as release {release}: nothing changed\n\
                 {}",
                super::NO_PREVIOUS
            )
        );
        assert_eq!(home.files(), before);
    }

    // An upgrade: another build, installed without the flag.
    let stdout = machine.install_build("#!/bin/sh\necho statusline two\n");
    let upgraded = machine.release_at(".local/bin/statusline");
    assert_ne!(upgraded, release);
    assert_eq!(
        stdout,
        format!("installed babylon 0.1.0 as release {upgraded}\n{ROLL_BACK}")
    );
    assert_eq!(
        home.read(SETTINGS),
        with_statusline(OWNER_INSTALLED, BABYLONS)
    );
    assert_eq!(home.read(ORIGINAL), OWNERS);

    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn a_statusline_configured_after_install_survives_uninstall() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install_replacing_statusline());
    // The owner sets another statusline, over Babylon's.
    let later = r#"{ "type": "command", "command": "~/bin/my-statusline" }"#;
    home.claude_settings(&with_statusline(OWNER_INSTALLED, later));

    let stdout = ok(machine.uninstall());

    // The hooks are gone and the later statusline is as the owner wrote
    // it: the saved original was not put over it.
    assert_eq!(home.read(SETTINGS), with_statusline(OWNER, later));
    assert_eq!(stdout, machine.uninstalled());
}

#[test]
fn uninstall_takes_babylons_statusline_out_when_there_was_none_before() {
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(PLAIN);
    ok(machine.install());

    assert_eq!(ok(machine.uninstall()), machine.uninstalled());

    assert_eq!(home.read(SETTINGS), PLAIN);
}

/// The statusline goes back before the program it replaced is removed: an
/// uninstall that cannot remove the stable symlinks has put the settings
/// right already.
#[test]
fn uninstall_puts_the_statusline_back_before_it_removes_the_executables() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install_replacing_statusline());
    // Nothing can be removed from a folder that cannot be written.
    home.set_mode(".local/bin", 0o555);

    let stderr = failed(machine.uninstall());

    home.set_mode(".local/bin", 0o755);
    assert!(stderr.contains("cannot remove"), "{stderr}");
    assert!(fs::symlink_metadata(home.join(".local/bin/statusline")).is_ok());
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn the_flag_combines_with_launchd_in_either_order_and_the_usage_names_it() {
    for flags in [
        ["--replace-statusline", "--launchd"],
        ["--launchd", "--replace-statusline"],
    ] {
        let machine = Machine::with_owner_settings();
        let launchctl = super::job::Launchctl::new(&machine.home);
        let mut args = vec!["install"];
        args.extend(flags);

        let stdout = ok(super::job::run(&machine, &args, Some(&launchctl)));

        assert!(stdout.contains(&machine.replaced_statusline()), "{stdout}");
        assert!(stdout.contains("loaded the upkeep job "), "{stdout}");
        assert_eq!(
            machine.home.read(SETTINGS),
            with_statusline(OWNER_INSTALLED, BABYLONS)
        );
    }

    let machine = Machine::with_owner_settings();
    for wrong in [
        vec!["install", "--replace-statusline", "--replace-statusline"],
        vec!["uninstall", "--replace-statusline"],
    ] {
        let outcome = machine
            .home
            .run(&machine.babylon, wrong)
            .run_within(DEADLINE);
        assert_eq!(outcome.code, Some(2), "{outcome:?}");
        assert!(
            outcome.stderr.contains(
                "  install [--launchd] [--replace-statusline] install this build and register \
                 its hooks and its"
            ),
            "{outcome:?}"
        );
    }
    assert_eq!(machine.home.read(SETTINGS), OWNER);
}

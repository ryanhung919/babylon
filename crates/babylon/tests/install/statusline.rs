//! The statusline's registration in Claude Code's settings (ADR 0008, ADR
//! 0020): install points `statusLine` at Babylon's, replaces one that is
//! not Babylon's only with `--replace-statusline`, saves what it replaced,
//! and uninstall puts that back only while the value is still Babylon's.

use std::fs;

use super::NO_CODEX;
use super::codex::assert_refused;
use super::{
    DEADLINE, Machine, OWNER, OWNER_INSTALLED, ROLL_BACK, SETTINGS, assert_unchanged, failed, ok,
};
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
            "command": "~/.local/bin/babylon hook claude",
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
            "command": "~/.local/bin/babylon hook claude",
            "timeout": 5
          }
        ]
      }
    ],
    "SessionEnd": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "~/.local/bin/babylon hook claude",
            "timeout": 5
          }
        ]
      }
    ],
    "PostToolBatch": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "~/.local/bin/babylon hook claude",
            "timeout": 5
          }
        ]
      }
    ],
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "~/.local/bin/babylon hook claude",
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
                super::NO_CODEX.to_string() + super::NO_PREVIOUS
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
        format!("installed babylon 0.1.0 as release {upgraded}\n{NO_CODEX}{ROLL_BACK}")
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
fn a_statusline_configured_after_install_survives_uninstall_and_the_saved_one_is_forgotten() {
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
    // Uninstall was the last thing that could need the saved original,
    // which may hold a secret: it is not left behind.
    assert!(!home.join(ORIGINAL).exists());
}

/// An uninstall killed after it put the original back and before it forgot
/// the saved copy leaves the original in both places. The next uninstall
/// finds the slot no longer Babylon's, leaves it, and forgets the copy.
#[test]
fn an_uninstall_after_a_killed_one_forgets_the_saved_original_it_left() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install_replacing_statusline());
    assert_eq!(home.read(ORIGINAL), OWNERS);
    // What the killed uninstall wrote: the hooks out and the owner's
    // statusline back, with everything else still installed.
    home.claude_settings(OWNER);

    ok(machine.uninstall());

    assert_eq!(home.read(SETTINGS), OWNER);
    assert!(!home.join(ORIGINAL).exists());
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

/// Settings holding only a statusline, spelled `value`.
fn only(value: &str) -> String {
    format!("{{\n  \"statusLine\": {value}\n}}\n")
}

/// Whether the settings hold Babylon's statusline.
fn is_babylons(settings: &str) -> bool {
    let parsed: serde_json::Value = serde_json::from_str(settings).expect("whole JSON");
    parsed["statusLine"]["command"] == "~/.local/bin/statusline claude"
}

/// Whatever JSON stands in the setting, install does not crash on it: a
/// value that is not exactly Babylon's is the owner's, kept without the
/// flag and, with it, saved and put back byte for byte.
#[test]
fn a_statusline_of_any_shape_is_the_owners_unless_its_command_is_exactly_babylons() {
    for value in [
        "null",
        "\"text\"",
        "7",
        "[1, {\"command\": \"~/.local/bin/statusline claude\"}]",
        "{}",
        "{ \"command\": 5 }",
        "{ \"type\": \"command\", \"command\": \"~/.local/bin/statusline claude --wide\" }",
        "{ \"type\": \"command\", \"command\": \"~/.local/bin/statusline\" }",
        "{ \"type\": \"command\", \"command\": \"$HOME/.local/bin/statusline claude\" }",
    ] {
        let machine = Machine::new();
        let home = &machine.home;
        home.claude_settings(&only(value));

        ok(machine.install());
        let kept = format!("{{\n  \"statusLine\": {value},\n  \"hooks\": {{\n");
        assert!(home.read(SETTINGS).starts_with(&kept), "{value}");
        assert!(!home.join(ORIGINAL).exists(), "{value}");

        ok(machine.install_replacing_statusline());
        assert!(is_babylons(&home.read(SETTINGS)), "{value}");
        assert_eq!(home.read(ORIGINAL), value);

        ok(machine.uninstall());
        assert_eq!(home.read(SETTINGS), only(value));
    }
}

/// Babylon's statusline spelled another way, as after an edit by hand, is
/// still Babylon's: install puts back what Babylon needs without the flag,
/// keeps the options the owner set and saves nothing, and uninstall takes
/// the setting out.
#[test]
fn babylons_statusline_edited_by_the_owner_keeps_their_options_and_is_never_saved_as_an_original() {
    for (theirs, after) in [
        // The type is missing; the owner's options stay as they set them.
        (
            "{ \"command\": \"~/.local/bin/statusline claude\", \"refreshInterval\": 5, \"padding\": 2 }",
            "{ \"command\": \"~/.local/bin/statusline claude\", \"refreshInterval\": 5, \"padding\": 2, \"type\": \"command\" }",
        ),
        // A type Claude Code does not know, and no interval.
        (
            "{ \"type\": \"text\", \"padding\": 2, \"command\": \"~/.local/bin/statusline claude\" }",
            "{ \"type\": \"command\", \"padding\": 2, \"command\": \"~/.local/bin/statusline claude\", \"refreshInterval\": 60 }",
        ),
        // Nothing is wrong with it: it stays byte for byte.
        (
            "{\"padding\":2,  \"type\":\"command\", \"command\":\"~/.local/bin/statusline claude\",\"refreshInterval\":5}",
            "{\"padding\":2,  \"type\":\"command\", \"command\":\"~/.local/bin/statusline claude\",\"refreshInterval\":5}",
        ),
    ] {
        let machine = Machine::new();
        let home = &machine.home;
        home.claude_settings(&only(theirs));

        ok(machine.install());

        let kept = format!("{{\n  \"statusLine\": {after},\n  \"hooks\": {{\n");
        let installed = home.read(SETTINGS);
        assert!(installed.starts_with(&kept), "{theirs}: {installed}");
        assert!(!home.join(ORIGINAL).exists(), "{theirs}");

        // The flag is about a statusline that is not Babylon's.
        ok(machine.install_replacing_statusline());
        assert_eq!(home.read(SETTINGS), installed);
        assert!(!home.join(ORIGINAL).exists(), "{theirs}");

        ok(machine.uninstall());
        assert_eq!(home.read(SETTINGS), "{}\n");
    }
}

/// An install killed after it saved the original and before it wrote the
/// settings leaves a saved original for a statusline it never replaced.
/// The next install saves what it replaces then.
#[test]
fn a_saved_original_left_by_a_killed_install_is_not_trusted_by_the_next() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.write(ORIGINAL, "\"left by a run that was killed\"");

    ok(machine.install_replacing_statusline());

    assert_eq!(home.read(ORIGINAL), OWNERS);
    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
}

/// An uninstall killed after it put the original back and before it forgot
/// the saved copy leaves that copy. If the owner then removes the
/// statusline, a later install and uninstall must not bring it back.
#[test]
fn a_saved_original_left_by_a_killed_uninstall_is_never_put_back_into_an_empty_slot() {
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(PLAIN);
    home.write(ORIGINAL, OWNERS);

    ok(machine.install());
    assert!(!home.join(ORIGINAL).exists());
    ok(machine.uninstall());

    assert_eq!(home.read(SETTINGS), PLAIN);
}

/// Uninstall is how a broken Babylon is taken off a machine, so a saved
/// original that cannot be read never stops it. Babylon's statusline goes
/// with the program it runs, the file is left for the owner, and a
/// warning says so.
#[test]
fn a_saved_original_that_cannot_be_read_does_not_stop_uninstall() {
    /// Damages the saved original of a machine.
    type Damage = fn(&Machine);
    let damage: [(&str, Damage); 4] = [
        ("is empty", |machine| {
            machine.home.write(ORIGINAL, " \n");
        }),
        ("is not valid JSON", |machine| {
            machine.home.write(ORIGINAL, "{ \"type\": \"comm");
        }),
        ("is not UTF-8 text", |machine| {
            fs::write(machine.home.join(ORIGINAL), [0xff, 0xfe]).expect("write bytes");
        }),
        ("is not a regular file", |machine| {
            fs::remove_file(machine.home.join(ORIGINAL)).expect("remove the file");
            fs::create_dir(machine.home.join(ORIGINAL)).expect("a folder in its place");
        }),
    ];
    for (problem, damage) in damage {
        let machine = Machine::with_owner_settings();
        let home = &machine.home;
        ok(machine.install_replacing_statusline());
        damage(&machine);

        let outcome = machine.uninstall();

        assert_eq!(outcome.code, Some(0), "{problem}: {outcome:?}");
        assert_eq!(outcome.stdout, machine.uninstalled(), "{problem}");
        assert_eq!(
            outcome.stderr,
            format!(
                "babylon: warning: the statusline Babylon replaced could not be put back, \
                 because {original} {problem}{detail}; Babylon's statusline was taken out of \
                 {settings} with nothing in its place, and that file was left as it is\n",
                original = home.join(ORIGINAL).display(),
                detail = if problem == "is not valid JSON" {
                    " (EOF while parsing a string at line 1 column 15)"
                } else {
                    ""
                },
                settings = home.join(SETTINGS).display()
            ),
            "{problem}"
        );
        // No hook, no statusline, and the rest as the owner had it.
        let expected = with_statusline(OWNER, "null").replace("  \"statusLine\": null,\n", "");
        assert_eq!(home.read(SETTINGS), expected, "{problem}");
        assert!(
            fs::symlink_metadata(home.join(ORIGINAL)).is_ok(),
            "{problem}"
        );
        assert!(!home.join(".local/bin/babylon").exists(), "{problem}");
    }
}

/// The original is saved before the settings are written, so install
/// checks that it can be saved before its first change. When it cannot,
/// the owner's statusline is not replaced and nothing else has moved: no
/// release, no stable symlink.
#[test]
fn a_statusline_that_cannot_be_saved_stops_install_before_its_first_change() {
    let machine = Machine::with_owner_settings();
    machine.home.folder(ORIGINAL);

    assert_refused(
        &machine,
        || machine.install_replacing_statusline(),
        "is not a regular file, so the statusline Babylon replaces could not be kept at ",
    );
    assert_eq!(machine.home.read(SETTINGS), OWNER);
}

/// A read-only settings file is refused before anything is installed, also
/// when the statusline is all that would change in it.
#[test]
fn read_only_settings_are_refused_when_only_the_statusline_would_change() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    home.set_mode(SETTINGS, 0o444);
    let before = home.files();

    ok(machine.install());
    let stderr = failed(machine.install_replacing_statusline());

    assert!(
        stderr.contains("is read-only, so it was not changed"),
        "{stderr}"
    );
    assert_unchanged(&before, home);
}

/// Several agents installing at once: the original is saved once, and
/// never replaced by Babylon's own statusline.
#[test]
fn installs_racing_to_replace_the_statusline_save_the_original_once() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;

    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| machine.install_replacing_statusline()))
            .collect();
        for run in runs {
            let outcome = run.join().expect("ran");
            assert_eq!(outcome.code, Some(0), "{outcome:?}");
        }
    });

    assert_eq!(
        home.read(SETTINGS),
        with_statusline(OWNER_INSTALLED, BABYLONS)
    );
    assert_eq!(home.read(ORIGINAL), OWNERS);
}

/// Killed at any moment, an install or uninstall leaves the settings whole
/// and the owner's statusline in the settings or in the saved original,
/// and Babylon's statusline never without the program it runs.
#[test]
fn a_run_killed_at_any_moment_never_loses_the_owners_statusline() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let started = std::time::Instant::now();
    ok(machine.install_replacing_statusline());
    let whole = started.elapsed();
    ok(machine.uninstall());
    for round in 0..24u32 {
        let args: &[&str] = if round % 2 == 0 {
            &["install", "--replace-statusline"]
        } else {
            &["uninstall"]
        };
        let mut child = std::process::Command::new(&machine.babylon)
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("babylon starts");
        std::thread::sleep(whole * round / 20);
        let _ = child.kill();
        child.wait().expect("babylon ended");

        let settings = home.read(SETTINGS);
        if is_babylons(&settings) {
            assert_eq!(home.read(ORIGINAL), OWNERS, "round {round}");
            assert!(
                home.join(".local/bin/statusline").is_file(),
                "round {round}: Babylon's statusline without its program"
            );
        } else {
            assert_eq!(settings.matches(OWNERS).count(), 1, "round {round}");
        }
    }
    ok(machine.install_replacing_statusline());
    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
}

/// Babylon's statusline alone is enough for uninstall to have work to do:
/// left behind, Claude Code would go on running a program that is gone.
#[test]
fn uninstall_takes_out_babylons_statusline_even_when_nothing_else_is_installed() {
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(&only(BABYLONS));

    // It warns that it found no checkout to search for project settings.
    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, "uninstalled babylon\n");
    assert_eq!(home.read(SETTINGS), "{}\n");
}

/// A key written twice: the last one counts, for Claude Code and for
/// Babylon. Taking out only that one would bring the earlier one back to
/// life, so uninstall takes out both, and is never left unable to finish.
#[test]
fn uninstall_takes_out_every_copy_of_a_statusline_key_written_twice() {
    let machine = Machine::new();
    let home = &machine.home;
    home.claude_settings(&format!(
        "{{\n  \"statusLine\": \"dead\",\n  \"theme\": \"dark\",\n  \"statusLine\": {BABYLONS}\n}}\n"
    ));

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(home.read(SETTINGS), PLAIN);
}

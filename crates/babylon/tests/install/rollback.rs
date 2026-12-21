//! Activation, the previous release and rollback.

use std::fs;
use std::process::{Command, Stdio};
use std::time::Instant;

use super::NO_CODEX;
use super::{
    Machine, OWNER, OWNER_INSTALLED, PREVIOUS, RECORD, ROLL_BACK, SETTINGS, STILL_BLOCKED,
    assert_no_leftovers, assert_no_objection, assert_no_scratch, failed, ok, printed_command,
};
use crate::support::{changes, without_nonce};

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
        format!(
            "installed babylon 0.1.0 as release {third}\n{}{NO_CODEX}{ROLL_BACK}",
            machine.left_statusline()
        )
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
            "babylon 0.1.0 is already installed as release {third}: nothing changed\n{}{NO_CODEX}{ROLL_BACK}",
            machine.left_statusline()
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
        format!(
            "installed babylon 0.1.0 as release {second}\n{}{NO_CODEX}{ROLL_BACK}",
            machine.left_statusline()
        )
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

    assert_eq!(ok(machine.shell(command)), machine.uninstalled());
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
        machine.uninstalled()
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

    assert_eq!(ok(machine.uninstall()), machine.uninstalled());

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
/// binary, so something around it is broken instead: the candidate's file
/// may not be executed. What install does with a candidate that answers
/// wrongly is in the unit tests of `src/install/activation.rs` and
/// `src/self_test.rs`.
///
/// A state folder that takes no new file would fail the self-test too,
/// which could not make its scratch folder. Install finds that earlier,
/// before the candidate is written.
#[test]
fn a_failed_self_test_leaves_the_current_release_active_and_exits_1() {
    // The state folder is read-only.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    home.release_build(&machine.checkout, "statusline two\n");
    let before = home.files();
    home.set_mode(".local/state/babylon", 0o500);

    let stderr = failed(machine.install());

    home.set_mode(".local/state/babylon", 0o700);
    assert_eq!(
        stderr,
        format!(
            "babylon: cannot record which release is active: nothing can be written in the \
             folder {}: Permission denied (os error 13); nothing was installed\n",
            home.join(".local/state/babylon").display()
        )
    );
    // Nothing differs: the candidate was never written.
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
            "babylon: the candidate {} failed its self-test as Claude Code's hook, on the \
             recorded payload `pre-tool-use-bash`: it could not be run: ",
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

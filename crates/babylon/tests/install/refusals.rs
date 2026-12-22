//! What install and uninstall refuse or ignore: builds they cannot install
//! safely, arguments, and the environment.

use std::fs;
use std::path::Path;

use super::{DEADLINE, Machine, OWNER, OWNER_INSTALLED, RECORD, SETTINGS, failed, ok};
use crate::support::{Home, without_nonce};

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
        "~/.local/bin/babylon hook claude"
    );
    // The shell puts the home directory in place of `~` as one word, space
    // and all: the hook runs and has no objection.
    let payload = format!(
        r#"{{"session_id":"s","hook_event_name":"PreToolUse","cwd":"{cwd}","tool_name":"Read","tool_input":{{"file_path":"{cwd}/README.md"}}}}"#,
        cwd = checkout.display()
    );
    let outcome = outer
        .run(
            Path::new("/bin/sh"),
            ["-c", "~/.local/bin/babylon hook claude"],
        )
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

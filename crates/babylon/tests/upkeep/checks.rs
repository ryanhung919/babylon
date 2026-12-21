//! The checks that read the upkeep record: the session-start notice and
//! `doctor`'s `codex-version`.

use super::*;

#[test]
fn session_start_names_a_failed_pair_and_one_left_unverified_for_an_hour() {
    let machine = Machine::new();
    let log = machine
        .home
        .join(".local/state/babylon/upkeep/live-claude.log");

    // A failed pair.
    result(
        &machine,
        &format!(
            "result = \"failed\"\nfinished_at = 1\nsummary = \"case tilde failed\"\n\
             log = \"{}\"\n",
            log.display()
        ),
    );
    assert_eq!(
        machine.notice().expect("a notice"),
        format!(
            "Babylon is unhealthy (claude-code-version): the live suite failed on Claude Code \
             2.1.353 with release {RELEASE}: case tilde failed. `~/.local/bin/babylon doctor` \
             says what is wrong and what fixes it."
        )
    );

    // A passed pair.
    result(&machine, "result = \"passed\"\nfinished_at = 1\n");
    assert_eq!(machine.notice(), None);

    // A pair with no result, Claude Code and Babylon installed just now.
    fs::remove_file(machine.home.join(RECORD)).expect("remove the record");
    assert_eq!(machine.notice(), None);

    // Claude Code changed long ago, Babylon was installed just now: the
    // pair is new, and upkeep has an hour to verify it.
    machine.changed("claude", "202001010000");
    assert_eq!(machine.notice(), None);

    // Both long ago.
    machine.changed("babylon", "202001010000");
    assert_eq!(
        machine.notice().expect("a notice"),
        format!(
            "Babylon is unhealthy (claude-code-version): Babylon has not been verified against \
             Claude Code 2.1.353 with release {RELEASE}. `~/.local/bin/babylon doctor` says what \
             is wrong and what fixes it."
        )
    );
    // The result of another pair is no result for this one.
    machine.home.write(
        RECORD,
        &format!(
            "[suites.claude]\nrelease = \"{RELEASE}\"\nversion = \"2.1.352\"\n\
             result = \"passed\"\nfinished_at = 1\n"
        ),
    );
    assert!(machine.notice().is_some());
}

/// What the `codex-version` check says, from `doctor --json`: its first
/// problem, `None` when it passed. With the installer's `current` symlink
/// in place it reads the version there, as at session start, and starts
/// no program.
fn codex_version(machine: &Machine) -> Option<String> {
    let out = machine
        .home
        .babylon(["doctor", "--json"])
        .env("PATH", machine.home.join("stubs"))
        .run_within(DEADLINE);
    let json: Value = serde_json::from_str(&out.stdout).expect("JSON");
    let check = json["checks"]
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["name"] == "codex-version"))
        .cloned()
        .expect("the codex-version check");
    check["problems"][0]["problem"].as_str().map(str::to_string)
}

#[test]
fn codex_version_names_a_codex_pair_left_unverified_for_an_hour_and_one_that_failed() {
    let machine = Machine::new();
    machine.codex("0.179.0");
    result(&machine, "result = \"passed\"\nfinished_at = 1\n");

    // Codex updated just now: an hour for upkeep.
    assert_eq!(codex_version(&machine), None);

    // Codex and Babylon both changed long ago, Claude Code's pair passed.
    let status = Command::new("/usr/bin/touch")
        .args(["-h", "-t", "202001010000"])
        .arg(machine.home.join(".codex/packages/standalone/current"))
        .status()
        .expect("touch runs");
    assert!(status.success());
    machine.changed("babylon", "202001010000");
    assert_eq!(
        codex_version(&machine),
        Some(format!(
            "Babylon has not been verified against Codex 0.179.0 with release {RELEASE}"
        ))
    );

    // Codex's own result, read from its own table.
    machine.home.write(
        RECORD,
        &format!(
            "[suites.claude]\nrelease = \"{RELEASE}\"\nversion = \"2.1.353\"\n\
             result = \"passed\"\nfinished_at = 1\n\n\
             [suites.codex]\nrelease = \"{RELEASE}\"\nversion = \"0.179.0\"\n\
             result = \"failed\"\nfinished_at = 1\nsummary = \"case codex-crash failed\"\n"
        ),
    );
    assert_eq!(
        codex_version(&machine),
        Some(format!(
            "the live suite failed on Codex 0.179.0 with release {RELEASE}: case codex-crash \
             failed"
        ))
    );

    // Not installed: nothing to verify.
    fs::remove_dir_all(machine.home.join(".codex")).expect("remove Codex");
    assert_eq!(codex_version(&machine), None);
}

#[test]
fn session_start_starts_no_claude_when_the_version_cannot_be_read_from_the_symlink() {
    let machine = Machine::new();
    fs::remove_file(machine.home.join(".local/bin/claude")).expect("remove the symlink");
    let marker = machine.home.join("claude-ran");
    machine.home.write(
        "stubs/claude",
        &format!(
            "#!/bin/sh\ntouch '{}'\necho '2.1.353 (Claude Code)'\n",
            marker.display()
        ),
    );
    machine.home.set_mode("stubs/claude", 0o755);

    assert_eq!(machine.notice(), None);
    assert!(!marker.exists());
}

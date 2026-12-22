//! `babylon doctor` and the session-start health notice (ADR 0016): one set
//! of checks; `doctor` runs them all, session start only the cheap ones.
//!
//! `Home::babylon` clears the environment, `PATH` included, so every test
//! sets `PATH` to a folder of stand-in programs it made: the real `claude`,
//! `cargo` or `launchctl` can never answer.

// The shared harness lives beside this folder, in tests/support/.
#[path = "../support/mod.rs"]
mod support;

mod claude_attribution;
mod claude_hooks;
mod codex_asked;
mod codex_hooks;
mod codex_recorded;
mod statusline;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use support::{BROKEN_ROLLBACK, BROKEN_UNINSTALL, Home, INSTALL_RECORD, Outcome, RELEASE};

const REGISTRY: &str = "projects_root = \"~/Projects\"\n";

/// The tools `doctor` looks for besides `claude`, written out by hand.
/// `hyperfine` is not one: `just setup` installs it, but nothing Babylon
/// runs needs it, so a healthy machine may lack it.
const TOOLS: &[&str] = &[
    "git",
    "just",
    "rustup",
    "cargo",
    "cargo-nextest",
    "lefthook",
];

const DEADLINE: Duration = Duration::from_secs(30);

/// Two commit names, written by hand, and how `doctor` shortens them.
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

/// The output of `doctor` when every check passes.
const ALL_OK: &str = "ok    install-record\nok    symlinks\nok    claude-hooks\n\
                      ok    codex-hooks\nok    claude-statusline\nok    codex-statusline\n\
                      ok    registry\nok    installed-build\nok    project-settings\n\
                      ok    tools\nok    claude-code-version\nok    codex-version\nok    upkeep-job\n\
                      ok    claude-attribution\nhealthy: all 14 checks passed\n";

/// Points the checkout's branch `main`, which its `HEAD` names, at
/// `commit`, as a commit in the checkout would.
fn commit(home: &Home, commit: &str) {
    home.write(
        "Projects/babylon/.git/refs/heads/main",
        &format!("{commit}\n"),
    );
}

/// Writes the install record: the checkout, the identity line when `id`
/// is given, the version, then `extra` lines.
fn record(home: &Home, checkout: &Path, id: Option<&str>, extra: &str) -> PathBuf {
    let id = id.map_or(String::new(), |id| format!("installation_id = \"{id}\"\n"));
    home.write(
        INSTALL_RECORD,
        &format!(
            "checkout = \"{}\"\n{id}version = \"0.1.0\"\n{extra}",
            checkout.display()
        ),
    )
}

/// `babylon install` of the checkout's build, as `just install` runs it,
/// with `statusline` as the build's statusline so that each text makes
/// another release. Returns the release made active.
fn install(home: &Home, checkout: &Path, statusline: &str) -> String {
    let build = home.release_build(checkout, statusline);
    let out = home.run(&build, ["install"]).run_within(DEADLINE);
    assert_eq!(out.code, Some(0), "{out:?}");
    active(home)
}

/// The release `~/.local/bin/babylon` leads into.
fn active(home: &Home) -> String {
    let target = fs::read_link(home.join(".local/bin/babylon")).expect("a symlink");
    let release = target
        .parent()
        .and_then(Path::file_name)
        .expect("a release");
    release.to_str().expect("UTF-8").to_string()
}

/// The one-line context of the session-start notice in `Projects/dragunov`.
fn notice(home: &Home) -> String {
    let out = session_start(home, &home.join("Projects/dragunov"));
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    let json: Value = serde_json::from_str(&out.stdout).expect("one JSON line");
    json["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext")
        .to_string()
}

#[track_caller]
fn assert_healthy(home: &Home) {
    let out = doctor(home, &[]);
    assert_eq!(
        (out.stdout.as_str(), out.code),
        (ALL_OK, Some(0)),
        "{out:?}"
    );
}

/// A healthy home: Babylon installed, its hooks registered, the registry
/// valid, the upkeep record saying the live suite passed on the installed
/// release with Claude Code 2.1.352, and a stand-in folder holding every
/// tool, a `claude` that is 2.1.352, a `launchctl` that says every job is
/// loaded, and a `codex` that trusts both of Babylon's entries, which
/// `doctor` asks only where the home has a `~/.codex`.
fn healthy() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    home.write(
        ".local/state/babylon/upkeep.toml",
        &format!(
            "[suites.claude]\nrelease = \"{RELEASE}\"\nversion = \"2.1.352\"\nresult = \"passed\"\n\
             finished_at = 1\n"
        ),
    );
    home.healthy_install(&checkout);
    home.git_repo("Projects/dragunov");
    for tool in TOOLS {
        stub(&home, tool, "exit 0");
    }
    stub(&home, "claude", "echo '2.1.352 (Claude Code)'");
    stub(&home, "launchctl", "exit 0");
    codex_asked::trusting_codex(&home);
    (home, checkout)
}

/// A stand-in program `name` in `~/stubs` running the shell `body`.
fn stub(home: &Home, name: &str, body: &str) {
    let path = home.write(&format!("stubs/{name}"), &format!("#!/bin/sh\n{body}\n"));
    home.set_mode(&format!("stubs/{name}"), 0o755);
    drop(path);
}

fn doctor(home: &Home, args: &[&str]) -> Outcome {
    let mut all = vec!["doctor"];
    all.extend_from_slice(args);
    home.babylon(all)
        .env("PATH", home.join("stubs"))
        .run_within(DEADLINE)
}

/// The session-start hook, in a project, with the same `PATH`, and its
/// answer without the project index.
fn session_start(home: &Home, cwd: &Path) -> Outcome {
    let payload = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude-code/2.1.352/session-start.json"
    ))
    .expect("read fixture")
    .replace("{CWD}", cwd.to_str().expect("UTF-8"))
    .replace("{HOME}", home.path().to_str().expect("UTF-8"));
    home.babylon(["hook", "claude"])
        .env("PATH", home.join("stubs"))
        .stdin(payload)
        .run_within(DEADLINE)
        .without_index()
}

/// The text `doctor` printed for the check `name`: its status line and the
/// lines under it.
fn section(out: &Outcome, name: &str) -> String {
    let mut lines = out
        .stdout
        .lines()
        .skip_while(|line| !line.ends_with(&format!("  {name}")));
    let mut text = lines.next().unwrap_or_default().to_string();
    for line in lines.take_while(|line| line.starts_with("      ")) {
        text.push('\n');
        text.push_str(line);
    }
    text
}

#[track_caller]
fn assert_fails(out: &Outcome, name: &str, needles: &[&str]) {
    assert_eq!(out.code, Some(1), "{out:?}");
    let text = section(out, name);
    assert!(
        text.starts_with("FAIL"),
        "{name} did not fail: {}",
        out.stdout
    );
    for needle in needles {
        assert!(text.contains(needle), "{name} lacks {needle:?}: {text}");
    }
}

#[track_caller]
fn assert_session_start_silent(home: &Home) {
    let out = session_start(home, &home.join("Projects/dragunov"));
    assert_eq!(
        (out.code, out.stdout.as_str(), out.stderr.as_str()),
        (Some(0), "", "")
    );
}

#[test]
fn a_healthy_installation_passes_every_check_and_session_start_says_nothing() {
    let (home, _) = healthy();

    let out = doctor(&home, &[]);

    assert_eq!(out.stdout, ALL_OK);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    let json: Value = serde_json::from_str(&doctor(&home, &["--json"]).stdout).expect("JSON");
    assert_eq!(json["healthy"], true);
    assert_eq!(json["checks"].as_array().map(Vec::len), Some(14));
    assert_session_start_silent(&home);
}

#[test]
fn an_unknown_argument_is_a_usage_error() {
    let (home, _) = healthy();
    assert_eq!(doctor(&home, &["--fix"]).code, Some(2));
}

#[test]
fn not_installed_is_reported_once_and_nothing_else_fails_for_it() {
    let (home, checkout) = healthy();
    fs::remove_dir_all(home.join(".local")).expect("remove the installation");
    fs::remove_file(home.join(".claude/settings.json")).expect("remove the settings");

    let out = doctor(&home, &[]);

    assert_eq!(
        out.stdout,
        format!(
            "FAIL  install-record\n      \
             problem: Babylon is not installed: there is no install record at {}\n      \
             fix: run `just install` in the Babylon checkout\n\
             ok    symlinks\nok    claude-hooks\nok    codex-hooks\nok    claude-statusline\n\
             ok    codex-statusline\nok    registry\n\
             ok    installed-build\nok    project-settings\nok    tools\n\
             ok    claude-code-version\nok    codex-version\nok    upkeep-job\n\
             ok    claude-attribution\nunhealthy: 1 of 14 checks failed (install-record)\n",
            home.join(INSTALL_RECORD).display()
        )
    );
    assert_eq!(out.code, Some(1));

    // The development override names the checkout: the fix says where,
    // its registry is read, and nothing says the advice to set it.
    let out = home
        .babylon(["doctor"])
        .env("PATH", home.join("stubs"))
        .dev_override(&checkout)
        .run_within(DEADLINE);
    assert_fails(
        &out,
        "install-record",
        &[&format!(
            "fix: run `cd {} && just install`",
            checkout.display()
        )],
    );
    assert!(
        section(&out, "registry").starts_with("ok"),
        "{}",
        out.stdout
    );
    assert!(!out.stdout.contains("BABYLON_ROOT"), "{}", out.stdout);

    // A broken registry under the override fails, but no hook is
    // registered, so nothing claims a tool call is blocked.
    home.registry(&checkout, "projects_root = [not toml\n");
    let out = home
        .babylon(["doctor"])
        .env("PATH", home.join("stubs"))
        .dev_override(&checkout)
        .run_within(DEADLINE);
    assert_fails(&out, "registry", &["problem: no usable registry: "]);
    assert!(!out.stdout.contains("blocked"), "{}", out.stdout);
}

#[test]
fn hooks_left_registered_without_an_install_record_are_said_to_block() {
    let (home, _) = healthy();
    fs::remove_file(home.join(INSTALL_RECORD)).expect("remove the record");

    assert_fails(
        &doctor(&home, &[]),
        "install-record",
        &[&format!(
            "problem: Babylon is not installed: there is no install record at {}, yet {} \
             holds a managed hook entry, so every tool call is blocked",
            home.join(INSTALL_RECORD).display(),
            home.join(".claude/settings.json").display()
        )],
    );
}

#[test]
fn a_damaged_install_record_fails_once_and_session_start_says_babylon_is_broken() {
    let (home, checkout) = healthy();
    let path = home.write(INSTALL_RECORD, "checkout = [\n");

    let out = doctor(&home, &[]);

    let text = section(&out, "install-record");
    assert!(
        text.starts_with(&format!(
            "FAIL  install-record\n      problem: the install record {} is invalid: ",
            path.display()
        )) && text.ends_with(
            "; until it is repaired every tool call is blocked\n      \
             fix: only the owner can act, from a terminal outside the agent: run \
             `~/.local/bin/babylon uninstall`, or `just install` in the Babylon checkout; \
             either writes the install record again"
        ),
        "{text}"
    );
    assert!(
        out.stdout
            .ends_with("unhealthy: 1 of 14 checks failed (install-record)\n"),
        "{}",
        out.stdout
    );
    let notice = support::assert_broken_notice(
        &session_start(&home, &home.join("Projects/dragunov")),
        BROKEN_UNINSTALL,
    );
    assert!(
        notice.starts_with(&format!(
            "Babylon is broken: the install record {} is invalid: ",
            path.display()
        )),
        "{notice}"
    );

    // With a previous release kept, the way out is the rollback.
    let previous = ".local/share/babylon/releases/0.1.0-00000000000000cd";
    home.write(&format!("{previous}/babylon"), "");
    home.write(&format!("{previous}/statusline"), "");
    home.symlink(
        &home.join(&format!("{previous}/babylon")),
        ".local/bin/babylon-previous",
    );
    support::assert_broken_notice(
        &session_start(&home, &home.join("Projects/dragunov")),
        BROKEN_ROLLBACK,
    );
    assert_fails(
        &doctor(&home, &[]),
        "install-record",
        &["run `~/.local/bin/babylon-previous rollback`, or `just install`"],
    );
    drop(checkout);
}

#[test]
fn an_install_record_with_no_identity_or_another_releases_fails_install_record() {
    let (home, checkout) = healthy();
    let path = record(&home, &checkout, None, "");
    let fix = format!("fix: run `cd {} && just install`", checkout.display());

    assert_eq!(
        section(&doctor(&home, &[]), "install-record"),
        format!(
            "FAIL  install-record\n      problem: the install record {} names no installation \
             identity\n      {fix}",
            path.display()
        )
    );

    let other = "0.1.0-00000000000000cd.00000000000000a1";
    record(&home, &checkout, Some(other), "");
    assert_eq!(
        section(&doctor(&home, &[]), "install-record"),
        format!(
            "FAIL  install-record\n      problem: the install record {} names installation \
             `{other}`, which is not of release {RELEASE}, the one ~/.local/bin/babylon runs: \
             an install or rollback stopped part-way\n      {fix}",
            path.display()
        )
    );
}

#[test]
fn a_checkout_that_no_longer_exists_is_said_once_and_no_fix_points_into_it() {
    let (home, _) = healthy();
    let gone = home.join("Projects/gone");
    let path = record(&home, &gone, Some(support::INSTALLATION), "");

    let out = doctor(&home, &[]);

    assert_eq!(
        section(&out, "install-record"),
        format!(
            "FAIL  install-record\n      problem: the install record {} names the canonical \
             checkout {}, which no longer exists\n      fix: run `just install` in the Babylon \
             checkout where it is now, which records its new place",
            path.display(),
            gone.display()
        )
    );
    let gone = gone.display().to_string();
    for line in out.stdout.lines().filter(|line| line.contains(&gone)) {
        assert!(line.starts_with("      problem: "), "{line}");
    }
}

#[test]
fn hook_registrations_missing_repeated_misshapen_or_in_another_spelling_fail_claude_hooks() {
    let (home, checkout) = healthy();
    let absolute = format!("{}/.local/bin/babylon hook", home.path().display());
    home.claude_settings(&format!(
        r#"{{"hooks": {{
          "PreToolUse": [
            {{"matcher": "*", "hooks": [{{"type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5, "onFailure": "block"}}]}},
            {{"matcher": "*", "hooks": [{{"type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5, "onFailure": "block"}}]}}
          ],
          "Notification": [{{"hooks": [{{"type": "command", "command": "{absolute}"}}]}}]
        }}}}"#
    ));

    let out = doctor(&home, &[]);

    assert_fails(
        &out,
        "claude-hooks",
        &[
            "holds 2 managed hook entries for `PreToolUse`",
            "has no managed hook entry for `SessionStart`",
            &format!("runs `babylon hook` for `Notification` as `{absolute}`"),
            "delete that handler",
            &format!("cd {} && just install", checkout.display()),
        ],
    );

    // A managed entry whose shape differs from the hook table.
    home.claude_settings(&support::MANAGED_HOOKS.replace(", \"onFailure\": \"block\"", ""));
    assert_fails(
        &doctor(&home, &[]),
        "claude-hooks",
        &["the managed hook entry for `PreToolUse` in"],
    );

    // Session start sees it too, in one line.
    let start = session_start(&home, &home.join("Projects/dragunov"));
    assert_eq!((start.code, start.stderr.as_str()), (Some(0), ""));
    let notice: Value = serde_json::from_str(&start.stdout).expect("one JSON line");
    let context = notice["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext");
    assert!(
        context.starts_with("Babylon is unhealthy (claude-hooks): ")
            && context
                .ends_with("`~/.local/bin/babylon doctor` says what is wrong and what fixes it."),
        "{context}"
    );
    assert_eq!(
        notice["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    assert_eq!(start.stdout.lines().count(), 1);
}

#[test]
fn a_project_registering_the_hook_again_fails_doctor_but_not_session_start() {
    let (home, _) = healthy();
    let shared = home.write(
        "Projects/dragunov/.claude/settings.json",
        r#"{"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "~/.local/bin/babylon hook claude"}]}]}}"#,
    );

    assert_fails(
        &doctor(&home, &[]),
        "project-settings",
        &[
            &format!(
                "{} also holds a managed hook entry (SessionStart)",
                shared.display()
            ),
            "delete the managed hook entries from",
        ],
    );
    assert_session_start_silent(&home);
}

#[test]
fn missing_tools_and_an_unverified_claude_code_fail_doctor_but_not_session_start() {
    let (home, _) = healthy();
    fs::remove_file(home.join("stubs/lefthook")).expect("remove lefthook");
    fs::remove_file(home.join("stubs/just")).expect("remove just");
    stub(&home, "claude", "echo '2.1.400 (Claude Code)'");
    // Installed long ago, so the unverified pair is past its hour.
    let status = std::process::Command::new("/usr/bin/touch")
        .args(["-h", "-t", "202001010000"])
        .arg(home.join(".local/bin/babylon"))
        .status()
        .expect("touch runs");
    assert!(status.success());

    let out = doctor(&home, &[]);

    assert_fails(
        &out,
        "tools",
        &[
            "just, lefthook",
            "only the owner can act: install just",
            "just setup",
        ],
    );
    assert_fails(
        &out,
        "claude-code-version",
        &[
            &format!(
                "Babylon has not been verified against Claude Code 2.1.400 with release \
                 {RELEASE}"
            ),
            "fix: run `~/.local/bin/babylon upkeep --now`: it runs the live suite",
        ],
    );
    assert_session_start_silent(&home);

    fs::remove_file(home.join("stubs/claude")).expect("remove claude");
    assert_fails(
        &doctor(&home, &[]),
        "claude-code-version",
        &["is not on PATH"],
    );
}

#[test]
fn degraded_mode_fails_registry() {
    let (home, checkout) = healthy();
    // A hook run from the installed release writes the first snapshot.
    let read = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude-code/2.1.352/pre-tool-use-read.json"
    ))
    .expect("fixture")
    .replace(
        "{CWD}",
        home.join("Projects/dragunov").to_str().expect("UTF-8"),
    )
    .replace("{HOME}", home.path().to_str().expect("UTF-8"));
    let first = home
        .installed_babylon(["hook", "claude"])
        .stdin(read)
        .run_within(DEADLINE);
    assert_eq!(first.code, Some(0), "{first:?}");
    home.registry(&checkout, "projects_root = [not toml\n");

    assert_fails(
        &doctor(&home, &[]),
        "registry",
        &["degraded mode", "last-known-good snapshot", "repair"],
    );
}

#[test]
fn a_checkout_at_another_commit_than_the_installed_build_fails_installed_build() {
    let (home, checkout) = healthy();
    record(
        &home,
        &checkout,
        Some(support::INSTALLATION),
        &format!("commit = \"{A}\"\n"),
    );
    commit(&home, A);
    assert_healthy(&home);

    // A commit made, and nothing built or installed since.
    commit(&home, B);
    let out = doctor(&home, &[]);

    assert_eq!(
        section(&out, "installed-build"),
        format!(
            "FAIL  installed-build\n      problem: the checkout is at bbbbbbb, the installed \
             build was made from aaaaaaa\n      fix: run `cd {} && just install`",
            checkout.display()
        )
    );
    let json: Value = serde_json::from_str(&doctor(&home, &["--json"]).stdout).expect("JSON");
    assert_eq!(json["healthy"], false);
    assert_eq!(json["checks"][7]["name"], "installed-build");
    assert_eq!(json["checks"][7]["passed"], false);
    assert_eq!(
        notice(&home),
        "Babylon is unhealthy (installed-build): the checkout is at bbbbbbb, the installed \
         build was made from aaaaaaa. `~/.local/bin/babylon doctor` says what is wrong and what \
         fixes it."
    );

    // Branches packed into `packed-refs` are read too.
    fs::remove_file(checkout.join(".git/refs/heads/main")).expect("remove the loose ref");
    home.write(
        "Projects/babylon/.git/packed-refs",
        &format!("# pack-refs with: peeled fully-peeled sorted\n{A} refs/heads/main\n"),
    );
    assert_healthy(&home);
}

#[test]
fn an_install_record_from_before_commits_were_recorded_reports_nothing_for_installed_build() {
    let (home, _) = healthy();
    commit(&home, B);
    // A build in the checkout newer than the installed one is no
    // evidence either way: only the commits are compared.
    home.write("Projects/babylon/target/release/babylon", "a newer build\n");

    assert_healthy(&home);
}

#[test]
fn install_records_the_commit_and_rollback_the_release_it_rolled_back_from() {
    let (home, checkout) = healthy();
    commit(&home, A);
    install(&home, &checkout, "statusline 1\n");
    assert!(
        home.read(INSTALL_RECORD)
            .ends_with(&format!("version = \"0.1.0\"\ncommit = \"{A}\"\n")),
        "{}",
        home.read(INSTALL_RECORD)
    );
    assert_healthy(&home);

    commit(&home, B);
    let newer = install(&home, &checkout, "statusline 2\n");
    assert_healthy(&home);

    let back = home
        .run(&home.join(".local/bin/babylon-previous"), ["rollback"])
        .run_within(DEADLINE);
    assert_eq!(back.code, Some(0), "{back:?}");

    // The older release, built from A, runs; the checkout is at B, whose
    // build was rolled back from: installing it again as it is would bring
    // the trouble back.
    assert!(
        home.read(INSTALL_RECORD).ends_with(&format!(
            "version = \"0.1.0\"\ncommit = \"{A}\"\nrolled_back_from = \"{newer}\"\n"
        )),
        "{}",
        home.read(INSTALL_RECORD)
    );
    let out = doctor(&home, &[]);
    assert_eq!(
        section(&out, "installed-build"),
        format!(
            "FAIL  installed-build\n      problem: release {newer} was rolled back from; the \
             build in the checkout is not installed\n      fix: do not install the checkout's \
             build again as it is: first find and fix what made release {newer} roll back, in \
             {c}; only once that build works, run `cd {c} && just install`, which clears this",
            c = checkout.display()
        )
    );
    assert!(
        out.stdout
            .ends_with("unhealthy: 1 of 14 checks failed (installed-build)\n"),
        "{}",
        out.stdout
    );

    // The repaired build installs, and that clears it.
    install(&home, &checkout, "statusline 3\n");
    assert!(!home.read(INSTALL_RECORD).contains("rolled_back_from"));
    assert_healthy(&home);
}

#[test]
fn a_dangling_or_foreign_babylon_previous_has_a_fix_that_works() {
    let (home, _) = healthy();
    let previous = home.symlink(
        &home.join(".local/share/babylon/releases/0.1.0-00000000000000cd/babylon"),
        ".local/bin/babylon-previous",
    );

    assert_eq!(
        section(&doctor(&home, &[]), "symlinks"),
        format!(
            "FAIL  symlinks\n      problem: {p} does not lead to a complete release, so \
             `~/.local/bin/babylon-previous rollback` would not recover a broken release\n      \
             fix: run `rm {p}`; nothing is lost, and the next install of a new build points it \
             at the release active then",
            p = previous.display()
        )
    );
    fs::remove_file(&previous).expect("follow the fix");
    assert_healthy(&home);

    home.write(".local/bin/babylon-previous", "someone else's\n");
    assert_eq!(
        section(&doctor(&home, &[]), "symlinks"),
        format!(
            "FAIL  symlinks\n      problem: {p} is not Babylon's symlink: something else put \
             it there, and `babylon install` refuses to replace it\n      fix: only the owner \
             can act: {p} is not Babylon's, and Babylon never removes what it did not put there; \
             move it somewhere else",
            p = previous.display()
        )
    );
    fs::rename(&previous, home.join("elsewhere")).expect("follow the fix");
    assert_healthy(&home);
}

#[test]
fn a_missing_foreign_or_dangling_stable_symlink_has_a_fix_that_works() {
    let (home, checkout) = healthy();
    let statusline = home.join(".local/bin/statusline");
    let babylon = home.join(".local/bin/babylon");
    let install_fix = format!("run `cd {} && just install`", checkout.display());

    // Missing: an install puts it back.
    fs::remove_file(&statusline).expect("remove statusline");
    assert_fails(
        &doctor(&home, &[]),
        "symlinks",
        &[
            &format!(
                "problem: {} does not lead to the statusline of release {RELEASE}",
                statusline.display()
            ),
            &format!("fix: {install_fix}"),
        ],
    );
    install(&home, &checkout, "statusline\n");
    assert_healthy(&home);

    // Foreign: moved away, then installed.
    fs::remove_file(&statusline).expect("remove statusline");
    home.write(".local/bin/statusline", "someone else's\n");
    assert_eq!(
        section(&doctor(&home, &[]), "symlinks"),
        format!(
            "FAIL  symlinks\n      problem: {p} is not Babylon's symlink: something else put \
             it there, and `babylon install` refuses to replace it\n      fix: only the owner \
             can act: {p} is not Babylon's, and Babylon never removes what it did not put there; \
             move it somewhere else, then {install_fix}",
            p = statusline.display()
        )
    );
    fs::rename(&statusline, home.join("elsewhere")).expect("follow the fix");
    install(&home, &checkout, "statusline\n");
    assert_healthy(&home);

    // Dangling: it leads into a release folder that is gone. That is not
    // an install or rollback stopped part-way.
    fs::remove_file(&babylon).expect("remove babylon");
    let gone = home.symlink(
        &home.join(".local/share/babylon/releases/0.1.0-00000000000000ee/babylon"),
        ".local/bin/babylon",
    );
    let out = doctor(&home, &[]);
    assert!(
        section(&out, "install-record").starts_with("ok"),
        "{}",
        out.stdout
    );
    assert_fails(
        &out,
        "symlinks",
        &[
            &format!(
                "problem: {} leads to release 0.1.0-00000000000000ee, which is incomplete",
                gone.display()
            ),
            &format!("fix: {install_fix}"),
        ],
    );
    install(&home, &checkout, "statusline\n");
    assert_healthy(&home);

    // Foreign `babylon`: moved away, then installed.
    fs::remove_file(&babylon).expect("remove babylon");
    home.write(".local/bin/babylon", "someone else's\n");
    assert_fails(
        &doctor(&home, &[]),
        "symlinks",
        &[&format!("move it somewhere else, then {install_fix}")],
    );
    fs::rename(&babylon, home.join("elsewhere-too")).expect("follow the fix");
    install(&home, &checkout, "statusline\n");
    assert_healthy(&home);
}

#[test]
fn every_spelling_of_babylons_hook_command_is_found() {
    let (home, _) = healthy();
    let others = [
        "babylon hook",
        "~/.local/bin/babylon  hook",
        "~/.local/bin/babylon hook 2>/dev/null",
        "~/.local/bin/babylon-previous hook",
        "~/.local/share/babylon/releases/0.1.0-00000000000000ab/babylon hook",
        "$HOME/.local/bin/babylon hook",
        "bash -c \"~/.local/bin/babylon hook\"",
        // The same with the provider named, and another provider's command:
        // only the exact managed command string is a managed hook entry.
        "babylon hook claude",
        "~/.local/bin/babylon  hook claude",
        "$HOME/.local/bin/babylon hook claude",
        "~/.local/bin/babylon hook claude 2>/dev/null",
        "~/.local/bin/babylon hook codex",
        // Behind another command, in a subshell or under a condition, and
        // in a line that is not read as commands.
        "cd /tmp && /opt/babylon hook",
        "(/opt/babylon hook)>log",
        "if true; then /opt/babylon hook; fi",
        "sh -c 'bash -c \"/opt/babylon hook\"'",
        "dirs=(a b); /opt/babylon hook",
        "run() { /opt/babylon hook; }; run",
        // The script of a shell in such a line.
        "dirs=(a b); sh -c '/opt/babylon hook'",
        "f() { :; }; bash -c '~/.local/bin/babylon hook claude'",
        "n=$((1<<2)); bash -c '/opt/babylon hook'",
        "dirs=(a b); /bin/zsh -o pipefail -lc \"cd /tmp && /opt/babylon hook\"",
        "dirs=(a b); sh -c 'dirs=(a b); bash -c \"/opt/babylon hook\"'",
    ];
    // Commands that only mention Babylon: not its hook.
    let not_hooks = [
        "echo babylon hook",
        "~/.local/bin/babylon doctor",
        "~/.local/bin/babylon-hook",
        "echo 'then; /opt/babylon hook'",
        "true # /opt/babylon hook",
        "cat <<X\nbabylon hook\nX",
        "dirs=(a b); babylon doctor",
        "dirs=(a b); sh -c 'echo /opt/babylon hook'",
        "dirs=(a b); echo 'run /opt/babylon hook'",
        "dirs=(a b); bash -x '/opt/babylon hook'",
    ];
    let mut settings: Value = serde_json::from_str(support::MANAGED_HOOKS).expect("JSON");
    let handlers: Vec<Value> = others
        .iter()
        .chain(&not_hooks)
        .map(|command| serde_json::json!({"type": "command", "command": command}))
        .collect();
    settings["hooks"]["Notification"] = serde_json::json!([{ "hooks": handlers }]);
    home.claude_settings(&settings.to_string());

    let out = doctor(&home, &[]);

    let text = section(&out, "claude-hooks");
    for command in others {
        assert!(
            text.contains(&format!(
                "runs `babylon hook` for `Notification` as `{command}`, "
            )),
            "{command}: {text}"
        );
    }
    assert_eq!(text.matches("problem: ").count(), others.len(), "{text}");
}

#[test]
fn an_invalid_registry_with_no_snapshot_fails_registry_and_session_start_says_babylon_is_broken() {
    let (home, checkout) = healthy();
    let registry = home.registry(&checkout, "projects_root = [not toml\n");

    assert_fails(
        &doctor(&home, &[]),
        "registry",
        &[
            "problem: no usable registry, so every tool call is blocked: ",
            &format!(
                "fix: repair {} as the problem says; Babylon goes back to it by itself once it \
                 is valid",
                registry.display()
            ),
        ],
    );
    support::assert_broken_notice(
        &session_start(&home, &home.join("Projects/dragunov")),
        BROKEN_UNINSTALL,
    );
}

#[test]
fn a_claude_that_leaves_its_output_open_cannot_hold_doctor_past_the_deadline() {
    let (home, _) = healthy();
    // It prints its version and exits, but a program it started keeps its
    // standard output open for longer than the test's own deadline.
    stub(
        &home,
        "claude",
        "/bin/sleep 60 &\necho '2.1.352 (Claude Code)'",
    );

    let started = std::time::Instant::now();
    let out = doctor(&home, &[]);

    assert!(started.elapsed() < Duration::from_secs(20), "{out:?}");
    assert_fails(
        &out,
        "claude-code-version",
        &["did not finish within 10 seconds, or a program it started kept its output open"],
    );
}

#[test]
fn a_claude_whose_version_is_not_a_version_word_is_not_taken_for_one() {
    // Bytes that are not UTF-8 are read as U+FFFD, and a word holding it,
    // or anything but letters, digits, `.`, `-`, `+` and `_`, is no
    // version: upkeep would record a pair for it.
    for printed in [r"\377\376 x", r"2.1<352> (Claude Code)"] {
        let (home, _) = healthy();
        stub(&home, "claude", &format!("printf '{printed}\\n'"));

        assert_fails(
            &doctor(&home, &[]),
            "claude-code-version",
            &[&format!(
                "problem: cannot tell the Claude Code version: `{} --version` printed nothing",
                home.join("stubs/claude").display()
            )],
        );
    }
}

/// Points `~/.local/bin/claude` into a `versions` folder, as Claude Code's
/// installer makes it, so that session start can tell the version.
fn claude_link(home: &Home, version: &str) {
    let relative = format!(".local/share/claude/versions/{version}");
    let target = home.write(
        &relative,
        &format!("#!/bin/sh\necho '{version} (Claude Code)'\n"),
    );
    home.set_mode(&relative, 0o755);
    home.symlink(&target, ".local/bin/claude");
}

/// Sets the modification time of the symlink `~/.local/bin/<name>` itself
/// to `hours` hours ago: `touch -A` moves it back from now.
fn changed_hours_ago(home: &Home, name: &str, hours: u32) {
    let link = home.join(&format!(".local/bin/{name}"));
    for args in [
        vec!["-h".to_string()],
        vec![
            "-h".to_string(),
            "-A".to_string(),
            format!("-{hours:02}0000"),
        ],
    ] {
        let status = std::process::Command::new("/usr/bin/touch")
            .args(&args)
            .arg(&link)
            .status()
            .expect("touch runs");
        assert!(status.success());
    }
}

/// Writes the upkeep record by hand: one result for the installed release
/// with Claude Code 2.1.352, finished now, as a retry would renew it.
fn suite_result(home: &Home, result: &str, summary: &str) -> PathBuf {
    let log = home.join(".local/state/babylon/upkeep/live.log");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs();
    home.write(
        ".local/state/babylon/upkeep.toml",
        &format!(
            "[suites.claude]\nrelease = \"{RELEASE}\"\nversion = \"2.1.352\"\nresult = \"{result}\"\n\
             finished_at = {now}\nsummary = \"{summary}\"\nlog = \"{}\"\n",
            log.display()
        ),
    );
    log
}

#[test]
fn an_unreachable_pair_is_quiet_for_a_day_after_the_pair_changed_then_says_claude_was_not_reached()
{
    let (home, _) = healthy();
    claude_link(&home, "2.1.352");
    suite_result(&home, "unreachable", "Claude Code is not signed in");

    // Past the hour's grace, within a day of the later change: Babylon
    // installed two hours ago, Claude Code updated long before.
    changed_hours_ago(&home, "claude", 30);
    changed_hours_ago(&home, "babylon", 2);
    assert_healthy(&home);
    assert_session_start_silent(&home);

    // Claude Code updated two hours ago, Babylon installed long before.
    changed_hours_ago(&home, "claude", 2);
    changed_hours_ago(&home, "babylon", 30);
    assert_healthy(&home);
    assert_session_start_silent(&home);

    // Both more than a day ago. The result finished just now, as each
    // retry renews it; that does not hold the problem back.
    changed_hours_ago(&home, "claude", 25);
    changed_hours_ago(&home, "babylon", 30);
    let out = doctor(&home, &[]);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert_eq!(
        section(&out, "claude-code-version"),
        format!(
            "FAIL  claude-code-version\n      \
             problem: the live suite could not reach Claude on Claude Code 2.1.352 with release \
             {RELEASE}: Claude Code is not signed in\n      \
             fix: upkeep tries again by itself; if Claude Code is signed out, sign in; \
             `~/.local/bin/babylon upkeep --now` runs it at once"
        )
    );
    assert_eq!(
        notice(&home),
        format!(
            "Babylon is unhealthy (claude-code-version): the live suite could not reach Claude \
             on Claude Code 2.1.352 with release {RELEASE}: Claude Code is not signed in. \
             `~/.local/bin/babylon doctor` says what is wrong and what fixes it."
        )
    );
}

#[test]
fn a_failed_pair_is_reported_at_once_and_a_passed_one_never() {
    let (home, _) = healthy();
    claude_link(&home, "2.1.352");
    // The pair changed just now.
    let log = suite_result(&home, "failed", "case tilde failed");

    let out = doctor(&home, &[]);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert_eq!(
        section(&out, "claude-code-version"),
        format!(
            "FAIL  claude-code-version\n      \
             problem: the live suite failed on Claude Code 2.1.352 with release {RELEASE}: \
             case tilde failed\n      \
             fix: read the log {}, fix the cause, then run `~/.local/bin/babylon upkeep --now`",
            log.display()
        )
    );
    assert_eq!(
        notice(&home),
        format!(
            "Babylon is unhealthy (claude-code-version): the live suite failed on Claude Code \
             2.1.352 with release {RELEASE}: case tilde failed. `~/.local/bin/babylon doctor` \
             says what is wrong and what fixes it."
        )
    );

    // Long after the pair changed, a pass is still quiet.
    suite_result(&home, "passed", "");
    changed_hours_ago(&home, "claude", 30);
    changed_hours_ago(&home, "babylon", 30);
    assert_healthy(&home);
    assert_session_start_silent(&home);
}

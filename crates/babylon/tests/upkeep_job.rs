//! The `upkeep-job` check (ADR 0019): the launchd job file is what install
//! writes for this home and checkout, and for full `doctor`, launchd has
//! the job loaded.
//!
//! `Home::babylon` clears the environment, `PATH` included. Every run here
//! is given a `PATH` that is only `~/stubs`, whose `launchctl` is a stand-in
//! the test wrote: the real one is never started.

mod support;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use support::{Home, Outcome, upkeep_job_file, upkeep_job_text, upkeep_label};

const DEADLINE: Duration = Duration::from_secs(30);

/// The tools `doctor` looks for besides `claude`, written out by hand.
const TOOLS: &[&str] = &[
    "git",
    "just",
    "rustup",
    "cargo",
    "cargo-nextest",
    "lefthook",
];

/// A home where Babylon is installed and healthy, with a project to start a
/// session in and stand-in programs in `~/stubs`: every tool `doctor` looks
/// for, a `claude`, and a `launchctl` that says every job is loaded.
fn healthy() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, "projects_root = \"~/Projects\"\n");
    home.healthy_install(&checkout);
    home.git_repo("Projects/dragunov");
    for tool in TOOLS {
        stub(&home, tool, "exit 0");
    }
    stub(&home, "claude", "echo '2.1.352 (Claude Code)'");
    stub(&home, "launchctl", "exit 0");
    (home, checkout)
}

/// A home with only a checkout and its build in it, before any install.
fn uninstalled() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, "projects_root = \"~/Projects\"\n");
    home.git_repo("Projects/dragunov");
    stub(&home, "launchctl", "exit 0");
    (home, checkout)
}

/// `babylon install` of the checkout's build, as the tests of install run
/// it: no `PATH`, so it starts no `launchctl`.
fn install(home: &Home, checkout: &Path) -> Outcome {
    let build = home.release_build(checkout, "#!/bin/sh\necho statusline\n");
    home.run(&build, ["install"]).run_within(DEADLINE)
}

/// A stand-in program `name` in `~/stubs` running the shell `body`.
fn stub(home: &Home, name: &str, body: &str) {
    home.write(&format!("stubs/{name}"), &format!("#!/bin/sh\n{body}\n"));
    home.set_mode(&format!("stubs/{name}"), 0o755);
}

fn doctor(home: &Home) -> Outcome {
    home.babylon(["doctor"])
        .env("PATH", home.join("stubs"))
        .run_within(DEADLINE)
}

/// The session-start hook in `Projects/dragunov`, with the same `PATH`, and
/// its answer without the project index.
fn session_start(home: &Home) -> Outcome {
    let payload = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude-code/2.1.352/session-start.json"
    ))
    .expect("read fixture")
    .replace(
        "{CWD}",
        home.join("Projects/dragunov").to_str().expect("UTF-8"),
    )
    .replace("{HOME}", home.path().to_str().expect("UTF-8"));
    home.babylon(["hook", "claude"])
        .env("PATH", home.join("stubs"))
        .stdin(payload)
        .run_within(DEADLINE)
        .without_index()
}

/// The session-start notice, or `None` when session start says nothing.
/// Session start exits 0 whatever it finds (ADR 0005).
#[track_caller]
fn notice(home: &Home) -> Option<String> {
    let out = session_start(home);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    if out.stdout.is_empty() {
        return None;
    }
    let json: Value = serde_json::from_str(&out.stdout).expect("one JSON line");
    Some(
        json["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("additionalContext")
            .to_string(),
    )
}

/// What `doctor` printed for the `upkeep-job` check: its status line and
/// the lines under it.
fn section(out: &Outcome) -> String {
    let mut lines = out
        .stdout
        .lines()
        .skip_while(|line| !line.ends_with("  upkeep-job"));
    let mut text = lines.next().unwrap_or_default().to_string();
    for line in lines.take_while(|line| line.starts_with("      ")) {
        text.push('\n');
        text.push_str(line);
    }
    text
}

/// The job file of `home`, as a path inside it.
fn job_file(home: &Home) -> String {
    upkeep_job_file(home.path())
}

/// The fix every `upkeep-job` failure gives, written by hand.
fn fix(checkout: &Path) -> String {
    format!("      fix: run `cd {} && just install`", checkout.display())
}

/// `doctor` fails `upkeep-job` alone, with `problem` and the install fix.
#[track_caller]
fn assert_doctor_fails(home: &Home, checkout: &Path, problem: &str) {
    let out = doctor(home);
    assert_eq!(
        section(&out),
        format!(
            "FAIL  upkeep-job\n      problem: {problem}\n{}",
            fix(checkout)
        ),
        "{out:?}"
    );
    assert!(
        out.stdout
            .ends_with("unhealthy: 1 of 14 checks failed (upkeep-job)\n"),
        "{out:?}"
    );
    assert_eq!(out.code, Some(1));
}

/// Session start names `upkeep-job` and `problem`, and only that.
#[track_caller]
fn assert_session_start_names(home: &Home, problem: &str) {
    assert_eq!(
        notice(home).as_deref(),
        Some(
            format!(
                "Babylon is unhealthy (upkeep-job): {problem}. `~/.local/bin/babylon doctor` \
                 says what is wrong and what fixes it."
            )
            .as_str()
        )
    );
}

#[test]
fn the_job_file_install_writes_passes_at_session_start_and_in_doctor() {
    let (home, checkout) = uninstalled();
    home.claude_settings(r#"{"attribution": {"commit": "", "pr": ""}}"#);
    let out = install(&home, &checkout);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");

    assert_eq!(notice(&home), None);
    assert_eq!(section(&doctor(&home)), "ok    upkeep-job");
}

#[test]
fn a_missing_job_file_fails_at_session_start_and_in_doctor() {
    let (home, checkout) = healthy();
    fs::remove_file(home.join(&job_file(&home))).expect("remove the job file");
    let file = home.join(&job_file(&home));
    let problem = format!(
        "the upkeep job file {} is missing, so upkeep does not start by itself",
        file.display()
    );

    assert_session_start_names(&home, &problem);
    assert_doctor_fails(&home, &checkout, &problem);
}

#[test]
fn a_changed_job_file_fails_at_session_start_and_in_doctor() {
    let (home, checkout) = healthy();
    let file = home.join(&job_file(&home));
    let problem = format!(
        "the upkeep job file {} is not what install writes for this home and checkout",
        file.display()
    );
    let written = upkeep_job_text(home.path(), &checkout);

    // One character changed, the length the same.
    home.write(
        &job_file(&home),
        &written.replace("<integer>21600</integer>", "<integer>21601</integer>"),
    );
    assert_session_start_names(&home, &problem);
    assert_doctor_fails(&home, &checkout, &problem);

    // Written before upkeep watched for a Codex update: `just install`
    // writes it again.
    let codex = format!(
        "\t\t<string>{}</string>\n",
        home.join(".codex/packages/standalone").display()
    );
    assert!(written.contains(&codex));
    home.write(&job_file(&home), &written.replace(&codex, ""));
    assert_session_start_names(&home, &problem);
    assert_doctor_fails(&home, &checkout, &problem);

    // Written for another checkout.
    home.write(
        &job_file(&home),
        &upkeep_job_text(home.path(), &home.join("Projects/elsewhere")),
    );
    assert_session_start_names(&home, &problem);
    assert_doctor_fails(&home, &checkout, &problem);

    // Written as it should be, it passes again.
    home.write(&job_file(&home), &written);
    assert_eq!(notice(&home), None);
    assert_eq!(section(&doctor(&home)), "ok    upkeep-job");
}

#[test]
fn a_folder_a_named_pipe_or_an_unreadable_file_at_the_job_path_fails_and_never_hangs() {
    let (home, checkout) = healthy();
    let relative = job_file(&home);
    let file = home.join(&relative);
    let differs = format!(
        "the upkeep job file {} is not what install writes for this home and checkout",
        file.display()
    );

    // A folder. `run_within` fails the test if a run hangs.
    fs::remove_file(&file).expect("remove the job file");
    home.folder(&relative);
    assert_session_start_names(&home, &differs);
    assert_doctor_fails(&home, &checkout, &differs);

    // A named pipe: opening it would wait for a writer for ever.
    fs::remove_dir(&file).expect("remove the folder");
    home.fifo(&relative);
    assert_session_start_names(&home, &differs);
    assert_doctor_fails(&home, &checkout, &differs);

    // The right bytes, but nobody may read them.
    fs::remove_file(&file).expect("remove the pipe");
    home.write(&relative, &upkeep_job_text(home.path(), &checkout));
    home.set_mode(&relative, 0o000);
    let unreadable = format!(
        "the upkeep job file is unusable: cannot read {}: Permission denied (os error 13)",
        file.display()
    );
    assert_session_start_names(&home, &unreadable);
    assert_doctor_fails(&home, &checkout, &unreadable);
}

#[test]
fn a_read_only_job_folder_lets_install_succeed_and_doctor_fail_upkeep_job() {
    let (home, checkout) = uninstalled();
    home.folder("Library/LaunchAgents");
    home.set_mode("Library/LaunchAgents", 0o555);

    let out = install(&home, &checkout);

    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        out.stderr
            .starts_with("babylon: warning: the upkeep job file was not written: "),
        "{out:?}"
    );
    let out = doctor(&home);
    assert_eq!(
        section(&out),
        format!(
            "FAIL  upkeep-job\n      problem: the upkeep job file {} is missing, so upkeep \
             does not start by itself\n{}",
            home.join(&job_file(&home)).display(),
            fix(&checkout)
        ),
        "{out:?}"
    );
    home.set_mode("Library/LaunchAgents", 0o755);
}

#[test]
fn full_doctor_asks_launchd_and_fails_when_the_job_is_not_loaded() {
    let (home, checkout) = healthy();
    let calls = home.join("stubs/calls");
    let label = upkeep_label(home.path());
    let uid = fs::metadata(home.path()).expect("the home").uid();

    // `launchctl print` fails for a job launchd does not have.
    stub(
        &home,
        "launchctl",
        &format!("echo \"$*\" >> '{}'\nexit 113", calls.display()),
    );
    assert_doctor_fails(
        &home,
        &checkout,
        &format!(
            "launchd does not have the upkeep job {label} loaded, so upkeep does not start by \
             itself"
        ),
    );
    assert_eq!(
        fs::read_to_string(&calls).expect("launchctl was asked"),
        format!("print gui/{uid}/{label}\n")
    );

    // And succeeds for one it has.
    stub(&home, "launchctl", "exit 0");
    assert_eq!(section(&doctor(&home)), "ok    upkeep-job");

    // With no `launchctl` to ask, doctor cannot tell, and says so.
    fs::remove_file(home.join("stubs/launchctl")).expect("remove the stand-in");
    assert_doctor_fails(
        &home,
        &checkout,
        &format!(
            "cannot tell whether launchd has the upkeep job {label} loaded: `launchctl` is not \
             on PATH, so launchd cannot be asked"
        ),
    );
}

#[test]
fn session_start_starts_no_launchctl() {
    let (home, _) = healthy();
    let marker = home.join("stubs/started");
    stub(
        &home,
        "launchctl",
        &format!("echo \"$*\" >> '{}'\nexit 113", marker.display()),
    );

    assert_eq!(notice(&home), None);
    assert!(!marker.exists(), "session start started launchctl");

    // The stand-in is on the `PATH` session start was given: doctor finds
    // and starts it.
    doctor(&home);
    assert!(marker.exists(), "doctor did not start the stand-in");
}

//! The time limit, the second attempt and what upkeep records of a failing
//! suite, tested here rather than through the binary: the binary's limit
//! is twenty minutes, its wait one minute and its retry limit five, and
//! nothing outside it can shorten them, so no setting a test could use
//! reaches the owner's upkeep. `upkeep_within` is `babylon upkeep` with
//! those times as values; its tests set up a scratch home as the binary's
//! tests do.

use super::process::{POLL, run_within_using};
use super::*;
use crate::testing::Temp;

/// A scratch checkout whose `justfile` is `justfile`, committed.
fn checkout(temp: &Temp, justfile: &str) -> (PathBuf, String) {
    let checkout = temp.join("checkout");
    temp.write("checkout/justfile", justfile);
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", temp.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&checkout)
            .args(args)
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).expect("UTF-8")
    };
    git(&["init", "--quiet", "--initial-branch=main"]);
    git(&["add", "--all"]);
    git(&[
        "-c",
        "user.name=Babylon Test",
        "-c",
        "user.email=test@example.com",
        "commit",
        "--quiet",
        "--message",
        "a stand-in suite",
    ]);
    let commit = git(&["rev-parse", "HEAD"]).trim().to_string();
    (checkout, commit)
}

/// Upkeep's folders in a scratch home, the folders it finds programs in
/// (the test's own `PATH` first, for `just`), and Claude Code's pair with
/// the installed commit of `checkout`, exported.
fn upkeep_in(temp: &Temp, checkout: PathBuf, commit: String) -> (Layout, Vec<PathBuf>, Observed) {
    let layout = Layout::new(&temp.join("home"));
    files::create_folder(&layout.folder, 0o700).expect("the upkeep folder");
    let folders: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .chain(FIXED_FOLDERS.iter().map(PathBuf::from))
        .collect();
    let observed = Observed {
        checkout,
        commit,
        release: "0.1.0-00000000000000ab".to_string(),
        versions: vec![(Provider::Claude, Ok("2.1.353".to_string()))],
    };
    export(&layout, &folders, &observed).expect("the export");
    (layout, folders, observed)
}

/// The pair the scratch home verifies for Claude Code.
fn claude_pair() -> Pair {
    Pair {
        release: "0.1.0-00000000000000ab".to_string(),
        version: "2.1.353".to_string(),
    }
}

/// Times no run reaches, a wait of `pause`, and a failed first attempt
/// run again whatever it took.
fn times(pause: Duration) -> Times {
    Times {
        limit: Limit {
            run: Duration::from_secs(30),
            grace: Duration::from_secs(1),
        },
        pause,
        retried_within: Duration::from_secs(30),
    }
}

/// A stand-in `live` recipe that adds a line to `runs` each time it
/// runs, touches `started-<run>` and `ended-<run>` beside `runs` as the
/// run starts and ends, leaves a file named for the run in the folder it
/// runs in, sleeps `seconds`, and fails its first `fails` runs, naming the
/// run. A run that passes ends with `cargo nextest`'s summary of one case
/// run and passed.
fn counting(runs: &Path, fails: usize, seconds: &str) -> String {
    format!(
        "live provider:\n    echo ran >> '{runs}'; n=$(( $(wc -l < '{runs}') )); touch \"{marks}/started-$n\"; \
         touch \"left-by-run-$n\"; sleep {seconds}; \
         if [ \"$n\" -le {fails} ]; then echo \"case lifecycle: run $n failed\"; \
         touch \"{marks}/ended-$n\"; exit 1; fi; \
         echo \"run $n passed\"; echo '{PASSED_ONE}'; touch \"{marks}/ended-$n\"\n",
        runs = runs.display(),
        marks = runs.parent().expect("the scratch folder").display()
    )
}

/// The line `cargo nextest` ends a run with in which one case ran and
/// passed.
const PASSED_ONE: &str = "Summary [   0.1s] 1 test run: 1 passed, 0 skipped";

/// How many times the stand-in recipe ran, from the scratch folder's
/// `runs` file.
fn times_run(temp: &Temp) -> usize {
    fs::read_to_string(temp.join("runs"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// When the stand-in recipe touched the mark `name`.
fn marked(temp: &Temp, name: &str) -> SystemTime {
    fs::metadata(temp.join(name))
        .and_then(|meta| meta.modified())
        .unwrap_or_else(|error| panic!("the mark {name}: {error}"))
}

/// Runs the stand-in suite that sleeps `seconds` a run and fails its first
/// `fails` runs, given `times`.
fn run_counting(fails: usize, seconds: &str, times: Times) -> (Temp, Layout, Ran) {
    let temp = Temp::new();
    let runs = temp.join("runs");
    let (checkout, commit) = checkout(&temp, &counting(&runs, fails, seconds));
    let (layout, folders, _observed) = upkeep_in(&temp, checkout, commit);
    let ran =
        run_suite(&layout, &folders, Provider::Claude, &claude_pair(), times).expect("the export");
    (temp, layout, ran)
}

#[test]
fn a_suite_that_passes_runs_once() {
    let (temp, _layout, ran) = run_counting(0, "0", times(Duration::from_millis(100)));

    assert!(ran.suite.result == Verdict::Passed);
    assert_eq!((ran.attempts, times_run(&temp)), (1, 1));
}

#[test]
fn a_suite_that_fails_once_then_passes_is_recorded_as_passed_from_the_same_clone() {
    let (temp, layout, ran) = run_counting(1, "0", times(Duration::from_millis(100)));

    assert!(ran.suite.result == Verdict::Passed);
    assert_eq!((ran.suite.summary, ran.suite.log), (None, None));
    assert_eq!(
        ran.suite.first_failure.as_deref(),
        Some("case lifecycle: run 1 failed")
    );
    assert_eq!((ran.attempts, times_run(&temp)), (2, 2));
    // No new clone: the first run's file is still there for the second.
    assert!(layout.export.join("left-by-run-1").exists());
    let logged = fs::read_to_string(layout.log(Provider::Claude)).expect("the log");
    for line in ["case lifecycle: run 1 failed", "run 2 passed"] {
        assert!(logged.contains(line), "{line:?} not in {logged}");
    }
}

#[test]
fn a_suite_that_fails_twice_is_recorded_as_failed_with_the_second_run_s_summary_and_both_in_the_log()
 {
    let pause = Duration::from_secs(1);

    let (temp, layout, ran) = run_counting(2, "0", times(pause));

    // Measured between the runs, not around them: the clone and the two
    // runs alone take longer than the wait.
    let gap = marked(&temp, "started-2")
        .duration_since(marked(&temp, "ended-1"))
        .expect("the second run started after the first ended");
    assert!(gap >= pause, "only {gap:?} between the runs");
    assert!(ran.suite.result == Verdict::Failed);
    assert_eq!(
        ran.suite.summary.as_deref(),
        Some("case lifecycle: run 2 failed")
    );
    assert_eq!(
        ran.suite.log.as_deref(),
        Some(layout.log(Provider::Claude).as_path())
    );
    assert_eq!(ran.suite.first_failure, None);
    assert_eq!((ran.attempts, times_run(&temp)), (2, 2));
    assert!(layout.export.join("left-by-run-1").exists());
    let logged = fs::read_to_string(layout.log(Provider::Claude)).expect("the log");
    for line in [
        "case lifecycle: run 1 failed",
        "case lifecycle: run 2 failed",
    ] {
        assert!(logged.contains(line), "{line:?} not in {logged}");
    }
}

#[test]
fn a_first_attempt_that_ran_longer_than_the_retry_limit_before_failing_is_not_run_again() {
    let quick = Times {
        retried_within: Duration::from_millis(100),
        ..times(Duration::from_millis(100))
    };

    let (temp, layout, ran) = run_counting(1, "0.5", quick);

    assert!(ran.suite.result == Verdict::Failed);
    assert_eq!(
        ran.suite.summary.as_deref(),
        Some("case lifecycle: run 1 failed")
    );
    assert_eq!((ran.attempts, times_run(&temp)), (1, 1));
    let logged = fs::read_to_string(layout.log(Provider::Claude)).expect("the log");
    assert!(
        logged.contains("after running for more than 0.1 seconds, so it is not run again"),
        "{logged}"
    );
}

#[test]
fn a_first_attempt_that_failed_within_the_retry_limit_is_run_again() {
    let patient = Times {
        retried_within: Duration::from_secs(10),
        ..times(Duration::from_millis(100))
    };

    let (temp, _layout, ran) = run_counting(1, "0.5", patient);

    assert!(ran.suite.result == Verdict::Passed);
    assert_eq!((ran.attempts, times_run(&temp)), (2, 2));
}

/// Whether process `pid` is still running. One that has exited but not
/// yet been waited for by its parent counts as gone.
fn running(pid: &str) -> bool {
    let output = Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .expect("ps runs");
    let state = String::from_utf8_lossy(&output.stdout);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

#[test]
fn a_suite_past_its_limit_is_stopped_with_everything_it_started_recorded_as_failed_and_run_once() {
    let temp = Temp::new();
    let pid = temp.join("pid");
    let runs = temp.join("runs");
    // A `live` recipe that starts a program that ignores `SIGTERM` and
    // runs for a minute, writes its process ID to `pid`, and waits for
    // it.
    let (checkout, commit) = checkout(
        &temp,
        &format!(
            "live provider:\n    echo ran >> '{}'\n    sh -c 'trap \"\" TERM; sleep 60 & echo $! > {}; wait'\n",
            runs.display(),
            pid.display()
        ),
    );
    let (layout, folders, _observed) = upkeep_in(&temp, checkout, commit);
    let limit = Limit {
        run: Duration::from_millis(1500),
        grace: Duration::from_millis(300),
    };
    let started = Instant::now();

    let ran = run_suite(
        &layout,
        &folders,
        Provider::Claude,
        &claude_pair(),
        Times {
            limit,
            ..times(Duration::from_millis(100))
        },
    )
    .expect("the export");

    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(ran.suite.result == Verdict::Failed);
    assert_eq!(
        ran.suite.summary.as_deref(),
        Some("the live suite did not finish within 1.5 seconds, so upkeep stopped it")
    );
    assert_eq!((ran.attempts, times_run(&temp)), (1, 1));
    let pid = fs::read_to_string(&pid).expect("the recipe started its program");
    let pid = pid.trim();
    let stopping = Instant::now();
    while running(pid) {
        assert!(
            stopping.elapsed() < Duration::from_secs(5),
            "process {pid}, started by the suite, outlived it"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

/// Points `~/.local/bin/claude` at Claude Code `version`, as its installer
/// does. Upkeep reads the version from the link and never runs it.
fn claude_code(home: &Path, version: &str) {
    let link = home.join(".local/bin/claude");
    let _ = fs::remove_file(&link);
    fs::create_dir_all(home.join(".local/bin")).expect("the bin folder");
    // The link leads to a program, as on a machine with Claude Code: upkeep
    // looks for one before it runs the suite, and the machine the tests
    // run on may have none.
    let program = home.join(".local/share/claude/versions").join(version);
    fs::create_dir_all(program.parent().expect("the versions folder")).expect("the folder");
    fs::write(&program, "#!/bin/sh\n").expect("the stand-in program");
    fs::set_permissions(
        &program,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("make it executable");
    std::os::unix::fs::symlink(&program, &link).expect("the claude symlink");
}

/// A scratch home with release 0.1.0-00000000000000ab installed from the
/// stand-in checkout's commit, and Claude Code 2.1.353; the stand-in suite
/// sleeps nothing and fails its first `fails` runs.
fn installed(temp: &Temp, fails: usize) -> PathBuf {
    installed_with(temp, &counting(&temp.join("runs"), fails, "0"))
}

/// A scratch home with release 0.1.0-00000000000000ab installed from a
/// stand-in checkout whose `justfile` is `justfile`, and Claude Code
/// 2.1.353.
fn installed_with(temp: &Temp, justfile: &str) -> PathBuf {
    let (checkout, commit) = checkout(temp, justfile);
    temp.write(
        "home/.local/state/babylon/install.toml",
        &format!(
            "checkout = \"{}\"\ninstallation_id = \"0.1.0-00000000000000ab.00000000000000a1\"\n\
             version = \"0.1.0\"\ncommit = \"{commit}\"\n",
            checkout.display()
        ),
    );
    let home = temp.join("home");
    claude_code(&home, "2.1.353");
    home
}

/// The upkeep record's text.
fn record_text(home: &Path) -> String {
    fs::read_to_string(home.join(".local/state/babylon/upkeep.toml")).expect("the upkeep record")
}

#[test]
fn upkeep_records_a_suite_that_fails_twice_as_failed_with_the_second_run_s_summary() {
    let temp = Temp::new();
    let home = installed(&temp, 2);

    let said = upkeep_within(&home, false, times(Duration::from_millis(100))).expect("upkeep");

    let log = home.join(".local/state/babylon/upkeep/live-claude.log");
    assert_eq!(
        said,
        format!(
            "upkeep: the live suite failed twice on Claude Code 2.1.353 with release \
             0.1.0-00000000000000ab: case lifecycle: run 2 failed; log in {}\n",
            log.display()
        )
    );
    let text = record_text(&home);
    for line in [
        "result = \"failed\"".to_string(),
        "summary = \"case lifecycle: run 2 failed\"".to_string(),
        format!("log = \"{}\"", log.display()),
    ] {
        assert!(text.contains(&line), "{line:?} not in {text}");
    }
    assert!(!text.contains("first_failure"), "{text}");
}

#[test]
fn upkeep_keeps_a_pass_on_the_second_attempt_with_the_first_failure_and_a_log_the_next_run_leaves()
{
    let temp = Temp::new();
    let home = installed(&temp, 1);
    let kept = home.join(".local/state/babylon/upkeep/live-claude-retried.log");

    let said = upkeep_within(&home, false, times(Duration::from_millis(100))).expect("upkeep");

    assert_eq!(
        said,
        format!(
            "upkeep: the live suite passed on Claude Code 2.1.353 with release \
             0.1.0-00000000000000ab, on its second attempt; the first failed: case lifecycle: \
             run 1 failed; log of both in {}\n",
            kept.display()
        )
    );
    let text = record_text(&home);
    for line in [
        "result = \"passed\"".to_string(),
        "first_failure = \"case lifecycle: run 1 failed\"".to_string(),
        format!("retried_log = \"{}\"", kept.display()),
    ] {
        assert!(text.contains(&line), "{line:?} not in {text}");
    }
    let first = fs::read_to_string(&kept).expect("the kept log");
    for line in ["case lifecycle: run 1 failed", "run 2 passed"] {
        assert!(first.contains(line), "{line:?} not in {first}");
    }

    // A new Claude Code version: the suite runs again, and passes at once.
    claude_code(&home, "2.1.354");
    let said = upkeep_within(&home, false, times(Duration::from_millis(100))).expect("upkeep");

    assert_eq!(
        said,
        "upkeep: the live suite passed on Claude Code 2.1.354 with release \
         0.1.0-00000000000000ab\n"
    );
    let text = record_text(&home);
    assert!(text.contains("result = \"passed\""), "{text}");
    assert!(
        !text.contains("first_failure") && !text.contains("retried_log"),
        "{text}"
    );
    assert_eq!(fs::read_to_string(&kept).expect("the kept log"), first);
    let logged = fs::read_to_string(home.join(".local/state/babylon/upkeep/live-claude.log"));
    assert!(logged.expect("the log").contains("run 3 passed"));
}

/// The end of a `just live` run in which the `lifecycle` and `notice-unhealthy`
/// cases got no answer from Claude and one case passed, as `cargo nextest`
/// prints it, written by hand.
const SIGNED_OUT: &[&str] = &[
    "        FAIL [   0.412s] (1/3) babylon::live a_failing_lifecycle_hook_does_not_block_the_session",
    "  stderr ───",
    "    thread 'a_failing_lifecycle_hook_does_not_block_the_session' panicked at \
     crates/babylon/tests/live.rs:660:13:",
    "    UNREACHABLE lifecycle: Claude Code is not signed in",
    "    Claude gave no answer, so this case tested nothing; the session's output is in /tmp/x",
    "    FAIL lifecycle: scratch folder kept at /tmp/x",
    "        PASS [   9.120s] (2/3) babylon::live claude_code_expands_a_leading_tilde_in_a_hook_command",
    "        FAIL [   0.398s] (3/3) babylon::live the_health_notice_reaches_the_model_when_a_check_fails",
    "  stderr ───",
    "    UNREACHABLE notice-unhealthy: Claude Code is not signed in",
    "────────────",
    "     Summary [  10.001s] 3 tests run: 1 passed, 2 failed, 0 skipped",
    "        FAIL [   0.412s] (1/3) babylon::live a_failing_lifecycle_hook_does_not_block_the_session",
    "        FAIL [   0.398s] (3/3) babylon::live the_health_notice_reaches_the_model_when_a_check_fails",
    "error: test run failed",
];

/// A stand-in `live` recipe that adds a line to `runs` each time it runs,
/// prints `output`, and fails.
fn printing(runs: &Path, output: &[&str]) -> String {
    // Each line in single quotes for `sh`, a quote in it written `'\''`.
    let lines: Vec<String> = output
        .iter()
        .map(|line| format!("'{}'", line.replace('\'', "'\\''")))
        .collect();
    format!(
        "live provider:\n    @echo ran >> '{}'\n    @printf '%s\\n' {}\n    @exit 1\n",
        runs.display(),
        lines.join(" ")
    )
}

/// Runs the stand-in suite that prints `output` and fails.
fn run_printing(output: &[&str]) -> (Temp, Layout, Ran) {
    let temp = Temp::new();
    let (checkout, commit) = checkout(&temp, &printing(&temp.join("runs"), output));
    let (layout, folders, _observed) = upkeep_in(&temp, checkout, commit);
    let ran = run_suite(
        &layout,
        &folders,
        Provider::Claude,
        &claude_pair(),
        times(Duration::from_millis(100)),
    )
    .expect("the export");
    (temp, layout, ran)
}

#[test]
fn a_suite_whose_failed_cases_all_got_no_answer_is_unreachable_and_not_run_again() {
    let (temp, layout, ran) = run_printing(SIGNED_OUT);

    assert_eq!(ran.suite.result, Verdict::Unreachable);
    assert_eq!(
        ran.suite.summary.as_deref(),
        Some("Claude Code is not signed in")
    );
    assert_eq!(
        ran.suite.log.as_deref(),
        Some(layout.log(Provider::Claude).as_path())
    );
    assert_eq!((ran.attempts, times_run(&temp)), (1, 1));
}

#[test]
fn a_suite_with_one_case_failed_for_another_reason_is_failed_and_run_twice() {
    let mut output = SIGNED_OUT.to_vec();
    // The passing case fails on its own account instead.
    output[6] = "        FAIL [   9.120s] (2/3) babylon::live \
                 claude_code_expands_a_leading_tilde_in_a_hook_command";
    output[11] = "     Summary [  10.001s] 3 tests run: 0 passed, 3 failed, 0 skipped";

    let (temp, _layout, ran) = run_printing(&output);

    assert_eq!(ran.suite.result, Verdict::Failed);
    assert_eq!((ran.attempts, times_run(&temp)), (2, 2));
}

#[test]
fn a_run_with_no_count_of_its_cases_is_failed_whatever_its_cases_said() {
    // As when the build fails, or `cargo nextest` stops before its summary.
    let output: Vec<&str> = SIGNED_OUT
        .iter()
        .copied()
        .filter(|line| !line.contains("Summary ["))
        .collect();

    let (_temp, _layout, ran) = run_printing(&output);

    assert_eq!(ran.suite.result, Verdict::Failed);
}

/// Runs a stand-in suite that prints `output` and passes.
fn run_printing_and_passing(output: &[&str]) -> (Temp, Ran) {
    let temp = Temp::new();
    let justfile = printing(&temp.join("runs"), output).replace("@exit 1", "@exit 0");
    let (checkout, commit) = checkout(&temp, &justfile);
    let (layout, folders, _observed) = upkeep_in(&temp, checkout, commit);
    let ran = run_suite(
        &layout,
        &folders,
        Provider::Claude,
        &claude_pair(),
        times(Duration::from_millis(100)),
    )
    .expect("the export");
    (temp, ran)
}

#[test]
fn a_suite_that_passes_without_a_case_run_and_passed_is_failed_and_run_once() {
    for (output, says) in [
        // As when the recipe skipped every case, or ran no `cargo nextest`.
        (
            &["live: `codex` was not found, so its cases were skipped"][..],
            "`just live` passed, but no case ran: its log has no summary from `cargo nextest`",
        ),
        (
            &["Summary [   0.0s] 0 tests run: 0 passed, 12 skipped"][..],
            "`just live` passed, but no case ran: `cargo nextest` ran 0 tests",
        ),
        (
            &["Summary [   0.0s] 2 tests run: 0 passed, 2 skipped"][..],
            "`just live` passed, but no case passed: `cargo nextest` ran 2 tests and passed none",
        ),
    ] {
        let (temp, ran) = run_printing_and_passing(output);

        assert_eq!(ran.suite.result, Verdict::Failed, "{output:?}");
        assert_eq!(ran.suite.summary.as_deref(), Some(says));
        assert_eq!((ran.attempts, times_run(&temp)), (1, 1), "{output:?}");
    }
}

#[test]
fn a_suite_that_passes_with_a_case_run_and_passed_is_passed() {
    // Only the last summary counts: a test binary's own before it does not.
    let (_temp, ran) = run_printing_and_passing(&[
        "Summary [   0.0s] 0 tests run: 0 passed, 3 skipped",
        "     Summary [   9.9s] 3 tests run: 1 passed, 2 skipped",
    ]);

    assert_eq!(ran.suite.result, Verdict::Passed);
}

#[test]
fn upkeep_records_a_suite_that_ran_no_case_as_failed() {
    let temp = Temp::new();
    let justfile = printing(&temp.join("runs"), &["no case ran"]).replace("@exit 1", "@exit 0");
    let home = installed_with(&temp, &justfile);

    let said = upkeep_within(&home, false, times(Duration::from_millis(100))).expect("upkeep");

    let log = home.join(".local/state/babylon/upkeep/live-claude.log");
    assert_eq!(
        said,
        format!(
            "upkeep: the live suite failed on Claude Code 2.1.353 with release \
             0.1.0-00000000000000ab: `just live` passed, but no case ran: its log has no summary \
             from `cargo nextest`; log in {}\n",
            log.display()
        )
    );
    let text = record_text(&home);
    assert!(text.contains("result = \"failed\""), "{text}");
    assert_eq!(times_run(&temp), 1);
}

#[test]
fn which_cases_did_not_pass_is_counted_from_nextest_s_summary() {
    let temp = Temp::new();
    let log = temp.write("live.log", "");
    let said = |lines: &[&str]| {
        fs::write(&log, lines.join("\n")).expect("write the log");
        unreachable(&log, 0)
    };
    let not_signed_in = Some("Claude Code is not signed in".to_string());

    assert_eq!(said(SIGNED_OUT), not_signed_in);
    // One case said so twice: still one case, and another failed.
    assert_eq!(
        said(&[
            "UNREACHABLE lifecycle: Claude Code is not signed in",
            "UNREACHABLE lifecycle: Claude Code is not signed in",
            "Summary [   1.0s] 2 tests run: 0 passed, 2 failed, 0 skipped",
        ]),
        None
    );
    // A case that timed out said nothing.
    assert_eq!(
        said(&[
            "UNREACHABLE lifecycle: Claude Code is not signed in",
            "Summary [   1.0s] 2 tests run: 0 passed, 1 failed, 1 timed out, 0 skipped",
        ]),
        None
    );
    assert_eq!(
        said(&[
            "UNREACHABLE lifecycle: Claude Code is not signed in",
            "Summary [   1.0s] 1 test run: 0 passed, 1 failed, 10 skipped",
        ]),
        not_signed_in
    );
    // Nothing did not pass, or no case said so.
    assert_eq!(
        said(&["Summary [   1.0s] 11 tests run: 11 passed, 0 skipped"]),
        None
    );
    assert_eq!(
        said(&["Summary [   1.0s] 1 test run: 0 passed, 1 failed, 0 skipped"]),
        None
    );
    // Only the run that starts at `from` counts: a first attempt's lines
    // are not the second's.
    fs::write(
        &log,
        "UNREACHABLE lifecycle: Claude Code is not signed in\n\
         Summary [   1.0s] 1 test run: 0 passed, 1 failed, 0 skipped\n",
    )
    .expect("write the log");
    let first = fs::metadata(&log).expect("the log").len();
    fs::write(
        &log,
        format!(
            "{}Summary [   1.0s] 1 test run: 0 passed, 1 failed, 0 skipped\n",
            fs::read_to_string(&log).expect("the log")
        ),
    )
    .expect("write the log");
    assert_eq!(unreachable(&log, first), None);
}

/// Writes an upkeep record by hand: the result `result` for the pair the
/// scratch home has installed, finished `ago`.
fn recorded(home: &Path, result: Verdict, ago: Duration) {
    let mut record = record::Record::default();
    record.set_result(
        Provider::Claude,
        Suite {
            release: "0.1.0-00000000000000ab".to_string(),
            version: "2.1.353".to_string(),
            result,
            finished_at: seconds_now() - ago.as_secs(),
            summary: Some("a summary written by hand".to_string()),
            log: None,
            first_failure: None,
            retried_log: None,
        },
    );
    record::write(home, &record).expect("write the record");
}

/// A scratch home whose stand-in suite gets no answer from Claude.
fn signed_out(temp: &Temp) -> PathBuf {
    installed_with(temp, &printing(&temp.join("runs"), SIGNED_OUT))
}

#[test]
fn a_real_failure_then_a_second_attempt_that_got_no_answer_is_the_first_failure() {
    let temp = Temp::new();
    let runs = temp.join("runs");
    // The first run fails for a reason of its own; the second gets no
    // answer from Claude.
    let justfile = printing(&runs, SIGNED_OUT).replace(
        "    @printf",
        &format!(
            "    @if [ $(wc -l < '{}') -le 1 ]; then echo 'case lifecycle: the hook ran twice'; \
             exit 1; fi\n    @printf",
            runs.display()
        ),
    );
    let home = installed_with(&temp, &justfile);

    let said = upkeep_within(&home, false, times(Duration::from_millis(100))).expect("upkeep");

    let log = home.join(".local/state/babylon/upkeep/live-claude.log");
    assert_eq!(
        said,
        format!(
            "upkeep: the live suite failed on Claude Code 2.1.353 with release \
             0.1.0-00000000000000ab: case lifecycle: the hook ran twice; the second attempt \
             could not reach Claude (Claude Code is not signed in); log in {}\n",
            log.display()
        )
    );
    let text = record_text(&home);
    for line in [
        "result = \"failed\"".to_string(),
        "summary = \"case lifecycle: the hook ran twice\"".to_string(),
        format!("log = \"{}\"", log.display()),
    ] {
        assert!(text.contains(&line), "{line:?} not in {text}");
    }
    assert!(fs::read_to_string(&log).expect("the log").contains(
        "upkeep: the second attempt could not reach Claude (Claude Code is not signed in), \
             so the first attempt's failure is the result"
    ));
    assert_eq!(times_run(&temp), 2);
}

#[test]
fn upkeep_records_a_suite_that_got_no_answer_as_unreachable_and_says_it_tries_again() {
    let temp = Temp::new();
    let home = signed_out(&temp);

    let said = upkeep_within(&home, false, times(Duration::from_millis(100))).expect("upkeep");

    let log = home.join(".local/state/babylon/upkeep/live-claude.log");
    assert_eq!(
        said,
        format!(
            "upkeep: the live suite could not run on Claude Code 2.1.353 with release \
             0.1.0-00000000000000ab: Claude Code is not signed in; upkeep tries again by itself; \
             log in {}\n",
            log.display()
        )
    );
    let text = record_text(&home);
    for line in [
        "result = \"unreachable\"".to_string(),
        "summary = \"Claude Code is not signed in\"".to_string(),
        format!("log = \"{}\"", log.display()),
    ] {
        assert!(text.contains(&line), "{line:?} not in {text}");
    }
    assert_eq!(times_run(&temp), 1);
}

#[test]
fn an_unreachable_pair_is_run_again_after_an_hour_or_with_now() {
    let temp = Temp::new();
    let home = signed_out(&temp);
    let upkeep =
        |now: bool| upkeep_within(&home, now, times(Duration::from_millis(100))).expect("upkeep");

    // Within the hour, no run.
    recorded(&home, Verdict::Unreachable, Duration::from_secs(59 * 60));
    assert_eq!(
        upkeep(false),
        "upkeep: the live suite could not reach Claude on Claude Code 2.1.353 with release \
         0.1.0-00000000000000ab less than an hour ago, so it was not run again; `babylon upkeep \
         --now` runs it\n"
    );
    assert_eq!(times_run(&temp), 0);

    // `--now` runs it.
    assert!(upkeep(true).contains("could not run"));
    assert_eq!(times_run(&temp), 1);

    // After an hour it runs without being asked.
    recorded(&home, Verdict::Unreachable, Duration::from_secs(61 * 60));
    assert!(upkeep(false).contains("could not run"));
    assert_eq!(times_run(&temp), 2);

    // A failure still waits six hours.
    recorded(&home, Verdict::Failed, Duration::from_secs(5 * 60 * 60));
    assert!(upkeep(false).contains("less than six hours ago"));
    assert_eq!(times_run(&temp), 2);
}

#[test]
fn a_passed_pair_is_never_run_again_so_never_recorded_unreachable() {
    let temp = Temp::new();
    let home = signed_out(&temp);
    recorded(&home, Verdict::Passed, Duration::from_secs(7 * 60 * 60));

    for now in [false, true] {
        let said = upkeep_within(&home, now, times(Duration::from_millis(100))).expect("upkeep");
        assert!(said.contains("already passed"), "{said}");
    }

    assert_eq!(times_run(&temp), 0);
    assert!(record_text(&home).contains("result = \"passed\""));
}

/// A program run by `sh`, in a folder that exists.
fn shell(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]).stdin(Stdio::null());
    command
}

#[test]
fn a_program_that_ends_during_the_last_wait_before_the_limit_has_exited() {
    // Shorter than one look at the program, so the only look after the
    // first comes at the limit itself.
    let limit = Limit {
        run: POLL / 2,
        grace: Duration::from_secs(30),
    };
    let mut exited = 0;
    for _ in 0..20 {
        match run_within(&mut shell("exit 3"), limit).expect("sh runs") {
            Ended::Exited(status) => {
                assert_eq!(status.code(), Some(3));
                exited += 1;
            }
            Ended::Stopped => {}
        }
    }
    // Without the last look every one of these is stopped; a loaded
    // machine may still be too slow to start `sh` for a few.
    assert!(exited >= 10, "only {exited} of 20 were seen to exit");
}

#[test]
fn the_grace_ends_as_soon_as_the_stopped_group_is_gone() {
    let limit = Limit {
        run: Duration::from_millis(300),
        grace: Duration::from_secs(60),
    };
    let started = Instant::now();

    let ended = run_within(&mut shell("exec sleep 120"), limit).expect("sh runs");

    assert!(matches!(ended, Ended::Stopped));
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_program_is_still_stopped_when_the_signals_cannot_be_sent() {
    let limit = Limit {
        run: Duration::from_millis(300),
        grace: Duration::from_millis(300),
    };
    let started = Instant::now();

    let ended = run_within_using(&mut shell("exec sleep 120"), limit, "/nonexistent/kill")
        .expect("sh runs");

    assert!(matches!(ended, Ended::Stopped));
    assert!(started.elapsed() < Duration::from_secs(20));
}

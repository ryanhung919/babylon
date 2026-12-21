//! `just stress FILTER RUNS PROCS` (`scripts/stress.sh`): what it says at its
//! end and whether it keeps its logs. A stand-in `cargo` writes, for each
//! nextest process, a log in nextest's own format, recorded from
//! cargo-nextest 0.9.154 and shortened.

use std::fs;
use std::process::Output;

use super::support::Home;
use super::{run_script, stand_in, stdout};

/// Two failing runs of one process: an assertion and a timeout, then the
/// summary, which names them again with no output.
const FAILING: &str = "\
 Stress test iteration 2/3 (00:00:01 elapsed so far, 2 iterations remaining)
        PASS [   0.020s] [2/3] (1/3) babylon::upkeep a_calm_test
        FAIL [   0.021s] [2/3] (2/3) babylon::upkeep a_race
  stdout ───

    running 1 test
    test a_race ... FAILED

  stderr ───

    thread 'a_race' (53461173) panicked at crates/babylon/tests/upkeep.rs:10:5:
    assertion `left == right` failed: the record
      left: \"passed\"
     right: \"failed\"
    note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

     TIMEOUT [ 300.004s] [3/3] (3/3) babylon::why a_hang
  stdout ───

    running 1 test

 Stress test [   0.024s] iteration 3/3: 3 tests run: 1 passed, 2 failed, 0 skipped
────────────
     Summary [ 301.061s] 3/3 stress run iterations: 1 passed, 2 failed
        FAIL [   0.021s] [2/3] (2/3) babylon::upkeep a_race
     TIMEOUT [ 300.004s] [3/3] (3/3) babylon::why a_hang
error: test run failed
";

/// Runs `stress.sh a_ 3 2` with a stand-in `cargo` whose test runs print
/// `log` and exit with `status`. Returns the output and the arguments
/// `cargo` was given, one run a line.
fn stress(home: &Home, log: &str, status: u8) -> (Output, String) {
    let bin = home.folder("bin");
    let log_file = home.write("nextest.log", log);
    let calls = home.join("calls");
    stand_in(
        &bin,
        "cargo",
        &format!(
            "echo \"$*\" >> '{calls}'\ncase \"$*\" in *--no-run*) exit 0 ;; esac\n\
             cat '{log}'\nexit {status}\n",
            calls = calls.display(),
            log = log_file.display()
        ),
    );
    let out = run_script("stress.sh", home.path(), &bin, home.path())
        .args(["a_", "3", "2"])
        .env("TMPDIR", home.folder("tmp"))
        .output()
        .expect("run scripts/stress.sh");
    (out, fs::read_to_string(calls).unwrap_or_default())
}

#[test]
fn every_failing_run_is_printed_with_its_panic_and_the_logs_are_kept() {
    let home = Home::new();
    let (out, calls) = stress(&home, FAILING, 100);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let run = "nextest run --workspace --locked --no-fail-fast --color never --failure-output \
               immediate --success-output never -E test(/a_/) --stress-count 3";
    assert_eq!(
        calls,
        format!("nextest run --workspace --locked --no-run\n{run}\n{run}\n")
    );

    let text = stdout(&out);
    let (report, logs) = text.split_once("logs: ").expect("the logs are named");
    let failure = |process| {
        format!(
            "FAIL babylon::upkeep a_race (process {process}, run 2/3)\n    \
             panicked at crates/babylon/tests/upkeep.rs:10:5:\n    \
             assertion `left == right` failed: the record\n      \
             left: \"passed\"\n     right: \"failed\"\n\
             TIMEOUT babylon::why a_hang (process {process}, run 3/3)\n"
        )
    };
    assert_eq!(
        report,
        format!(
            "\nfailures:\n   2 FAIL babylon::upkeep a_race\n   2 TIMEOUT babylon::why a_hang\n\n{}{}",
            failure(1),
            failure(2)
        )
    );
    let logs = logs.trim_end();
    assert!(
        logs.starts_with(home.join("tmp").to_str().unwrap()),
        "{logs}"
    );
    assert_eq!(
        fs::read_to_string(format!("{logs}/2.log")).unwrap(),
        FAILING
    );
}

#[test]
fn the_logs_are_deleted_when_every_run_passed() {
    let home = Home::new();
    let (out, _) = stress(
        &home,
        "     Summary [   0.061s] 3/3 stress run iterations: 3 passed, 0 failed\n",
        0,
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(stdout(&out), "stress: every run passed\n");
    assert_eq!(fs::read_dir(home.join("tmp")).unwrap().count(), 0);
}

#[test]
fn a_build_that_fails_runs_nothing() {
    let home = Home::new();
    let bin = home.folder("bin");
    stand_in(
        &bin,
        "cargo",
        "echo 'error: could not compile' >&2\nexit 101\n",
    );
    let out = run_script("stress.sh", home.path(), &bin, home.path())
        .args(["a_", "3", "2"])
        .env("TMPDIR", home.folder("tmp"))
        .output()
        .expect("run scripts/stress.sh");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(fs::read_dir(home.join("tmp")).unwrap().count(), 0);
}

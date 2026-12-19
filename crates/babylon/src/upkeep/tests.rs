//! The time limit and the second attempt, tested here rather than
//! through the binary: the binary's limit is twenty minutes and its wait
//! one minute, and nothing outside it can shorten them, so no setting a
//! test could use reaches the owner's upkeep.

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
/// (the test's own `PATH` first, for `just`), and the pair it verifies
/// with the installed commit of `checkout`.
fn upkeep_in(temp: &Temp, checkout: PathBuf, commit: String) -> (Layout, Vec<PathBuf>, Observed) {
    let layout = Layout::new(&temp.join("home"));
    files::create_folder(&layout.folder, 0o700).expect("the upkeep folder");
    let folders: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .chain(FIXED_FOLDERS.iter().map(PathBuf::from))
        .collect();
    let observed = Observed {
        checkout,
        commit,
        pair: Pair {
            release: "0.1.0-00000000000000ab".to_string(),
            claude_code: "2.1.353".to_string(),
        },
    };
    (layout, folders, observed)
}

/// A stand-in `live` recipe that adds a line to `runs` each time it
/// runs, leaves a file named for the run in the folder it runs in, and
/// fails its first `fails` runs, naming the run.
fn counting(runs: &Path, fails: usize) -> String {
    format!(
        "live:\n    echo ran >> '{runs}'; n=$(( $(wc -l < '{runs}') )); touch \"left-by-run-$n\"; \
         if [ \"$n\" -le {fails} ]; then echo \"case lifecycle: run $n failed\"; exit 1; fi; \
         echo \"run $n passed\"\n",
        runs = runs.display()
    )
}

/// How many times the stand-in recipe ran, from the scratch folder's
/// `runs` file.
fn times_run(temp: &Temp) -> usize {
    fs::read_to_string(temp.join("runs"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// Runs the stand-in suite that fails its first `fails` runs, with a
/// limit no run reaches and a wait of `pause`.
fn run_counting(fails: usize, pause: Duration) -> (Temp, Layout, Ran) {
    let temp = Temp::new();
    let runs = temp.join("runs");
    let (checkout, commit) = checkout(&temp, &counting(&runs, fails));
    let (layout, folders, observed) = upkeep_in(&temp, checkout, commit);
    let limit = Limit {
        run: Duration::from_secs(30),
        grace: Duration::from_secs(1),
    };
    let ran = run_suite(&layout, &folders, &observed, limit, pause).expect("the export");
    (temp, layout, ran)
}

#[test]
fn a_suite_that_passes_runs_once() {
    let (temp, _layout, ran) = run_counting(0, Duration::from_millis(100));

    assert!(ran.suite.result == Verdict::Passed);
    assert_eq!((ran.attempts, times_run(&temp)), (1, 1));
}

#[test]
fn a_suite_that_fails_once_then_passes_is_recorded_as_passed_from_the_same_clone() {
    let (temp, layout, ran) = run_counting(1, Duration::from_millis(100));

    assert!(ran.suite.result == Verdict::Passed);
    assert_eq!((ran.suite.summary, ran.suite.log), (None, None));
    assert_eq!((ran.attempts, times_run(&temp)), (2, 2));
    // No new clone: the first run's file is still there for the second.
    assert!(layout.export.join("left-by-run-1").exists());
    let logged = fs::read_to_string(&layout.log).expect("the log");
    for line in ["case lifecycle: run 1 failed", "run 2 passed"] {
        assert!(logged.contains(line), "{line:?} not in {logged}");
    }
}

#[test]
fn a_suite_that_fails_twice_is_recorded_as_failed_with_the_second_run_s_summary_and_both_in_the_log()
 {
    let pause = Duration::from_millis(500);
    let started = Instant::now();

    let (temp, layout, ran) = run_counting(2, pause);

    assert!(started.elapsed() >= pause, "no wait between the runs");
    assert!(ran.suite.result == Verdict::Failed);
    assert_eq!(
        ran.suite.summary.as_deref(),
        Some("case lifecycle: run 2 failed")
    );
    assert_eq!(ran.suite.log.as_deref(), Some(layout.log.as_path()));
    assert_eq!((ran.attempts, times_run(&temp)), (2, 2));
    assert!(layout.export.join("left-by-run-1").exists());
    let logged = fs::read_to_string(&layout.log).expect("the log");
    for line in [
        "case lifecycle: run 1 failed",
        "case lifecycle: run 2 failed",
    ] {
        assert!(logged.contains(line), "{line:?} not in {logged}");
    }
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
            "live:\n    echo ran >> '{}'\n    sh -c 'trap \"\" TERM; sleep 60 & echo $! > {}; wait'\n",
            runs.display(),
            pid.display()
        ),
    );
    let (layout, folders, observed) = upkeep_in(&temp, checkout, commit);
    let limit = Limit {
        run: Duration::from_millis(1500),
        grace: Duration::from_millis(300),
    };
    let started = Instant::now();

    let ran = run_suite(
        &layout,
        &folders,
        &observed,
        limit,
        Duration::from_millis(100),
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

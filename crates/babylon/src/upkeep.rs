//! `babylon upkeep` (ADR 0019): runs the live suite when the installed
//! release or the Claude Code version changed, and records the result in
//! the upkeep record.
//!
//! It never installs and never touches Claude Code's settings. It may start
//! programs: git, to clone the installed commit and to compare commits, and
//! `just live` in that clone. A failed suite is a result it records, not an
//! error of its own: the session-start check reports it.

pub mod record;

use std::fs::{self, File};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::checkout;
use crate::files::{self, Lock};
use crate::health;
use record::{Build, Pair, Record, Suite, Verdict};

/// The files that make up a build: a commit that changes none of them
/// builds the same program as the commit before it.
const BUILD_INPUTS: &[&str] = &["crates", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml"];

/// The folders upkeep looks for programs in, and the start of the `PATH`
/// it gives the suite, after `~/.local/bin` and `~/.cargo/bin`: Homebrew's
/// (where `just` and `cargo-nextest` are), then the folders every macOS
/// program may rely on, which are all a launchd job's `PATH` holds.
const FIXED_FOLDERS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];

/// How long the suite may run before upkeep stops it and records a
/// failure. A full run takes a few minutes.
const SUITE_LIMIT: Limit = Limit {
    run: Duration::from_secs(20 * 60),
    grace: Duration::from_secs(30),
};

/// How long upkeep waits after `just live` fails before running it once
/// more in the same clone. Only a suite that fails twice is recorded as
/// failed: a session-start notice must mean a real failure, not a model's
/// one-off answer.
const SECOND_ATTEMPT_AFTER: Duration = Duration::from_secs(60);

/// How many times `just live` runs for one result at most.
const ATTEMPTS: usize = 2;

/// The variable that names the Claude Code version the suite must run on.
/// The `live` recipe passes it on to the suite, which fails a session that
/// ran on another version.
const VERSION_VARIABLE: &str = "BABYLON_LIVE_CLAUDE_VERSION";

/// How long a failed pair is left alone before upkeep runs it again,
/// unless asked with `--now`.
const RETRY_AFTER: Duration = Duration::from_secs(6 * 60 * 60);

/// How many times one upkeep runs the suite at most, when the pair keeps
/// changing while the suite runs.
const ROUNDS: usize = 3;

/// The longest summary kept in the record, in characters.
const SUMMARY_LIMIT: usize = 300;

/// Where upkeep keeps its own files, under one home directory.
struct Layout {
    /// `~/.local/state/babylon/upkeep`: the folder locked while upkeep
    /// runs, holding the export and the log.
    folder: PathBuf,
    /// The clone of the checkout, on the installed commit, that the suite
    /// runs in.
    export: PathBuf,
    /// The output of the last suite run.
    log: PathBuf,
}

impl Layout {
    fn new(home: &Path) -> Layout {
        let folder = home.join(".local/state/babylon/upkeep");
        Layout {
            export: folder.join("checkout"),
            log: folder.join("live.log"),
            folder,
        }
    }
}

/// What upkeep reads before each round.
struct Observed {
    checkout: PathBuf,
    /// The commit the installed build was made from.
    commit: String,
    pair: Pair,
}

/// Runs `babylon upkeep` and returns the one line to print. `now` runs a
/// pair that failed less than six hours ago again.
pub fn upkeep(home: &Path, now: bool) -> Result<String, String> {
    let layout = Layout::new(home);
    files::create_folder(&home.join(".local/state/babylon"), 0o700)?;
    files::create_folder(&layout.folder, 0o700)?;
    // Upkeep has a lock of its own: a suite takes minutes, and an install
    // must not wait for it.
    let Some(_lock) = Lock::try_take(&layout.folder)? else {
        return Ok(format!(
            "upkeep: another upkeep is running, so this one did nothing; its suite writes to \
             {}; run `babylon upkeep` again when it ends\n",
            layout.log.display()
        ));
    };
    let folders = program_folders(home);
    let mut said = Vec::new();
    let mut observed = observe(home, &folders)?;
    for _ in 0..ROUNDS {
        let record = record::read(home);
        let pair = &observed.pair;
        let skip = match record.result_for(pair) {
            Some(suite) if suite.result == Verdict::Passed => Some(format!(
                "Claude Code {} with release {} already passed the live suite; nothing run",
                pair.claude_code, pair.release
            )),
            Some(suite) if !now && age(suite.finished_at) < RETRY_AFTER => Some(format!(
                "the live suite failed on Claude Code {} with release {} less than six hours ago, \
                 so it was not run again; `babylon upkeep --now` runs it",
                pair.claude_code, pair.release
            )),
            _ => None,
        };
        if let Some(skip) = skip {
            said.push(skip);
            break;
        }
        let ran = run_suite(
            &layout,
            &folders,
            &observed,
            SUITE_LIMIT,
            SECOND_ATTEMPT_AFTER,
        )?;
        let retried = if ran.attempts > 1 { " twice" } else { "" };
        said.push(match ran.suite.result {
            Verdict::Passed if ran.attempts > 1 => format!(
                "the live suite passed on Claude Code {} with release {}, on its second attempt",
                pair.claude_code, pair.release
            ),
            Verdict::Passed => format!(
                "the live suite passed on Claude Code {} with release {}",
                pair.claude_code, pair.release
            ),
            Verdict::Failed => format!(
                "the live suite failed{retried} on Claude Code {} with release {}: {}; log in {}",
                pair.claude_code,
                pair.release,
                ran.suite.summary.as_deref().unwrap_or_default(),
                layout.log.display()
            ),
        });
        record::write(
            home,
            &Record {
                suite: Some(ran.suite),
                build: record.build,
            },
        )?;
        let again = observe(home, &folders)?;
        if again.pair == observed.pair {
            break;
        }
        observed = again;
    }
    Ok(format!("upkeep: {}\n", said.join("; then ")))
}

/// Reads the install record and the Claude Code version, and records
/// whether the checkout's commit builds the same as the installed one.
fn observe(home: &Path, folders: &[PathBuf]) -> Result<Observed, String> {
    let located = checkout::locate_installation(home)?;
    let commit = located.provenance.commit.clone().ok_or_else(|| {
        format!(
            "the install record {} names no commit, so there is nothing to verify; run `cd {} \
             && just install`",
            checkout::record_path(home).display(),
            located.checkout.display()
        )
    })?;
    let release = record::installed_release(&located).ok_or_else(|| {
        format!(
            "the install record {} names no release; run `cd {} && just install`",
            checkout::record_path(home).display(),
            located.checkout.display()
        )
    })?;
    let claude_code = match record::claude_code_link(home) {
        Some((version, _)) => version,
        None => {
            let claude = health::find_program(folders, "claude").ok_or_else(|| {
                "Claude Code (`claude`) was not found, so its version cannot be told".to_string()
            })?;
            health::version_of(&claude)
                .map_err(|text| format!("cannot tell the Claude Code version: {text}"))?
        }
    };
    record_build(home, folders, &located.checkout, &commit)?;
    Ok(Observed {
        checkout: located.checkout,
        commit,
        pair: Pair {
            release,
            claude_code,
        },
    })
}

/// When the checkout's `HEAD` is not `installed`, asks git whether any
/// build input differs between the two and records the answer. No answer
/// (git failed, a commit is missing) records nothing.
fn record_build(
    home: &Path,
    folders: &[PathBuf],
    checkout: &Path,
    installed: &str,
) -> Result<(), String> {
    let Some(head) = checkout::head_commit(checkout) else {
        return Ok(());
    };
    let record = record::read(home);
    let known = record
        .build
        .as_ref()
        .is_some_and(|build| build.installed == installed && build.checkout == head);
    if head == installed || known {
        return Ok(());
    }
    let Some(git) = health::find_program(folders, "git") else {
        return Ok(());
    };
    let status = Command::new(git)
        .arg("-C")
        .arg(checkout)
        .args(["diff", "--quiet", "--no-ext-diff", installed, &head, "--"])
        .args(BUILD_INPUTS)
        .env("PATH", joined(folders))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let builds_same = match status.map(|status| status.code()) {
        Ok(Some(0)) => true,
        Ok(Some(1)) => false,
        _ => return Ok(()),
    };
    record::write(
        home,
        &Record {
            build: Some(Build {
                installed: installed.to_string(),
                checkout: head,
                builds_same,
            }),
            ..record
        },
    )
}

/// How long a program may run, and how long it is given to stop once
/// asked to.
#[derive(Clone, Copy)]
struct Limit {
    run: Duration,
    grace: Duration,
}

/// A result of the live suite, and how many times `just live` ran for it.
struct Ran {
    suite: Suite,
    attempts: usize,
}

/// Exports the installed commit and runs `just live` in it, its output in
/// the log, on the pair's Claude Code version, for at most `limit` a run.
/// When it fails, waits `pause` and runs it once more in the same export;
/// only a second failure is a failure. A run stopped at its limit, or one
/// that could not start, is not run again. Errs only when the export cannot
/// be made.
fn run_suite(
    layout: &Layout,
    folders: &[PathBuf],
    observed: &Observed,
    limit: Limit,
    pause: Duration,
) -> Result<Ran, String> {
    export(layout, folders, observed)?;
    File::create(&layout.log)
        .map_err(|error| format!("cannot write {}: {error}", layout.log.display()))?;
    let failed = |summary: String| Suite {
        release: observed.pair.release.clone(),
        claude_code: observed.pair.claude_code.clone(),
        result: Verdict::Failed,
        finished_at: seconds_now(),
        summary: Some(summary),
        log: Some(layout.log.clone()),
    };
    let Some(just) = health::find_program(folders, "just") else {
        let summary = format!(
            "`just` was not found in {}, so the live suite could not start",
            joined(folders)
        );
        let _ = fs::write(&layout.log, format!("{summary}\n"));
        return Ok(Ran {
            suite: failed(summary),
            attempts: 0,
        });
    };
    let mut attempts = 0;
    loop {
        attempts += 1;
        // Where this run's output starts in the log: its summary is read
        // from there on, so a second failure is summed up by its own lines.
        let from = fs::metadata(&layout.log).map_or(0, |meta| meta.len());
        let suite = match run_live(&just, layout, folders, observed, limit) {
            Ok(Ended::Exited(status)) if status.success() => Suite {
                result: Verdict::Passed,
                summary: None,
                log: None,
                ..failed(String::new())
            },
            Ok(Ended::Exited(status)) if attempts < ATTEMPTS => {
                let _ = append(
                    &layout.log,
                    &format!(
                        "\nupkeep: `just live` failed ({status}); running it once more in {}\n\n",
                        spoken(pause)
                    ),
                );
                thread::sleep(pause);
                continue;
            }
            Ok(Ended::Exited(status)) => {
                failed(summary(&layout.log, from).unwrap_or_else(|| {
                    format!("`just live` failed ({status}) and printed nothing")
                }))
            }
            Ok(Ended::Stopped) => failed(format!(
                "the live suite did not finish within {}, so upkeep stopped it",
                spoken(limit.run)
            )),
            Err(error) => failed(format!(
                "cannot run {} with its output in {}: {error}",
                just.display(),
                layout.log.display()
            )),
        };
        return Ok(Ran { suite, attempts });
    }
}

/// Runs `just live` once in the export, its output added to the log.
fn run_live(
    just: &Path,
    layout: &Layout,
    folders: &[PathBuf],
    observed: &Observed,
    limit: Limit,
) -> std::io::Result<Ended> {
    let log = File::options().append(true).open(&layout.log)?;
    let errors = log.try_clone()?;
    let mut command = Command::new(just);
    command
        .arg("live")
        .current_dir(&layout.export)
        .env("PATH", joined(folders))
        .env(VERSION_VARIABLE, &observed.pair.claude_code)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors);
    run_within(&mut command, limit)
}

/// Adds `text` to the end of the file at `path`.
fn append(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    File::options()
        .append(true)
        .open(path)?
        .write_all(text.as_bytes())
}

/// How a program run with [`run_within`] ended.
enum Ended {
    Exited(ExitStatus),
    /// It ran past its limit and was stopped.
    Stopped,
}

/// Runs `command` in a process group of its own. When it is still running
/// after `limit.run`, the whole group is asked to stop (`SIGTERM`), given
/// `limit.grace`, then killed (`SIGKILL`). The group matters: `just` starts
/// `cargo nextest`, which starts the tests, which start Claude Code
/// sessions; stopping only `just` would leave them running. `cargo nextest`
/// puts each test in a group of its own and stops them itself when asked
/// to, which is what the grace is for.
fn run_within(command: &mut Command, limit: Limit) -> std::io::Result<Ended> {
    let mut child = command.process_group(0).spawn()?;
    let started = Instant::now();
    while started.elapsed() < limit.run {
        if let Some(status) = child.try_wait()? {
            return Ok(Ended::Exited(status));
        }
        thread::sleep(Duration::from_millis(100));
    }
    // The group's ID is the child's process ID. The child is not waited for
    // until the group has been killed: until then its ID cannot be given to
    // another process, so the signals reach no one else.
    let group = format!("-{}", child.id());
    signal(&group, "TERM");
    thread::sleep(limit.grace);
    signal(&group, "KILL");
    let _ = child.wait();
    Ok(Ended::Stopped)
}

/// Sends `name` to the process or group `target` with `/bin/kill`. A target
/// already gone is no error worth reporting.
fn signal(target: &str, name: &str) {
    let _ = Command::new("/bin/kill")
        .args(["-s", name, "--", target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// A limit as a person would say it: whole minutes, or else seconds.
fn spoken(limit: Duration) -> String {
    let seconds = limit.as_secs();
    if seconds == 60 && limit.subsec_nanos() == 0 {
        "1 minute".to_string()
    } else if seconds >= 60 && seconds.is_multiple_of(60) {
        format!("{} minutes", seconds / 60)
    } else {
        format!("{:.1} seconds", limit.as_secs_f64())
    }
}

/// Replaces the export with a clone of the checkout, on the installed
/// commit: only committed files reach it, whatever branch the checkout is
/// on, and it has the `.git` the suite's own `babylon install` needs. Every
/// file is written anew, so a build in it never takes another commit's
/// files for up to date.
fn export(layout: &Layout, folders: &[PathBuf], observed: &Observed) -> Result<(), String> {
    let cannot = |why: String| format!("cannot export commit {}: {why}", observed.commit);
    match fs::remove_dir_all(&layout.export) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(cannot(format!(
                "cannot remove {}: {error}",
                layout.export.display()
            )));
        }
    }
    let git = health::find_program(folders, "git")
        .ok_or_else(|| cannot(format!("`git` was not found in {}", joined(folders))))?;
    let run = |args: &[&std::ffi::OsStr]| {
        let output = Command::new(&git)
            .args(args)
            .env("PATH", joined(folders))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|error| cannot(format!("cannot run git: {error}")))?;
        if output.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        Err(cannot(format!(
            "`git {}` failed ({}): {}",
            args.first()
                .map(|arg| arg.to_string_lossy())
                .unwrap_or_default(),
            output.status,
            said.trim()
        )))
    };
    run(&[
        "clone".as_ref(),
        "--quiet".as_ref(),
        "--no-checkout".as_ref(),
        observed.checkout.as_os_str(),
        layout.export.as_os_str(),
    ])?;
    run(&[
        "-C".as_ref(),
        layout.export.as_os_str(),
        "checkout".as_ref(),
        "--quiet".as_ref(),
        "--detach".as_ref(),
        observed.commit.as_ref(),
    ])
}

/// The folders upkeep looks for programs in, and gives the suite as its
/// `PATH`: `~/.local/bin` first, where Claude Code's installer puts the
/// `claude` whose version upkeep read; then `~/.cargo/bin` and
/// [`FIXED_FOLDERS`]; then the `PATH` upkeep was started with. Each once,
/// in that order. A launchd job's `PATH` holds only the system folders.
fn program_folders(home: &Path) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    let inherited: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let all = [home.join(".local/bin"), home.join(".cargo/bin")]
        .into_iter()
        .chain(FIXED_FOLDERS.iter().map(PathBuf::from))
        .chain(inherited);
    for folder in all {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

fn joined(folders: &[PathBuf]) -> String {
    std::env::join_paths(folders)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// One line from a failed run's log, read from byte `from` on: its last
/// line that says more than that something failed, cut to
/// [`SUMMARY_LIMIT`] characters. `just` ends
/// with its own report that the recipe failed, and `cargo nextest` before
/// it with `error: test run failed`; the line above those names the case
/// that failed, or the build error.
fn summary(log: &Path, from: u64) -> Option<String> {
    let bytes = fs::read(log).ok()?;
    let text = String::from_utf8_lossy(bytes.get(usize::try_from(from).ok()?..)?);
    let line = text.lines().map(str::trim).rfind(|line| {
        let lower = line.to_lowercase();
        !line.is_empty()
            && !lower.starts_with("error: recipe `")
            && lower != "error: test run failed"
    })?;
    Some(line.chars().take(SUMMARY_LIMIT).collect())
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// How long ago `finished_at`, in seconds since 1970, was. A time in the
/// future counts as now.
fn age(finished_at: u64) -> Duration {
    Duration::from_secs(seconds_now().saturating_sub(finished_at))
}

#[cfg(test)]
mod tests {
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
    fn upkeep_in(
        temp: &Temp,
        checkout: PathBuf,
        commit: String,
    ) -> (Layout, Vec<PathBuf>, Observed) {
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
    fn a_suite_past_its_limit_is_stopped_with_everything_it_started_recorded_as_failed_and_run_once()
     {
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
}

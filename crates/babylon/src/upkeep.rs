//! `babylon upkeep` (ADR 0019): runs the live suite when the installed
//! release or the Claude Code version changed, and records the result in
//! the upkeep record.
//!
//! It never installs and never touches Claude Code's settings. It may start
//! programs: git, to clone the installed commit and to compare commits, and
//! `just live` in that clone. A failed suite is a result it records, not an
//! error of its own: the session-start check reports it. So is a suite that
//! got no answer from Claude (signed out, at a usage limit, offline), which
//! it records as unreachable rather than failed, and runs again sooner.

pub mod job;
pub mod launchd;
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
use crate::provider::Provider;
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

/// A first attempt that ran longer than this before failing is not run
/// again. A full run takes one or two minutes, so a long failed run is no
/// passing glitch; and this keeps a retried result, at worst five minutes,
/// one minute's wait and [`SUITE_LIMIT`], well inside the hour the
/// session-start check waits for one.
const RETRIED_WITHIN: Duration = Duration::from_secs(5 * 60);

/// How many times `just live` runs for one result at most.
const ATTEMPTS: usize = 2;

/// How long upkeep lets the suite take: values, so that the tests inside
/// this crate can shorten them.
#[derive(Clone, Copy)]
struct Times {
    /// How long one run may take, and its grace.
    limit: Limit,
    /// The wait before the second attempt.
    pause: Duration,
    /// The longest a failed first attempt may have run and still be run
    /// again.
    retried_within: Duration,
}

const TIMES: Times = Times {
    limit: SUITE_LIMIT,
    pause: SECOND_ATTEMPT_AFTER,
    retried_within: RETRIED_WITHIN,
};

/// The variable that names the Claude Code version the suite must run on.
/// The `live` recipe passes it on to the suite, which fails a session that
/// ran on another version.
const VERSION_VARIABLE: &str = "BABYLON_LIVE_CLAUDE_VERSION";

/// How long a failed pair is left alone before upkeep runs it again,
/// unless asked with `--now`.
const RETRY_AFTER: Duration = Duration::from_secs(6 * 60 * 60);

/// How long a pair the suite could not reach Claude on is left alone
/// before upkeep runs it again, unless asked with `--now`: nothing was
/// tested, and the owner may sign in, or a usage limit lift, at any time.
const UNREACHABLE_RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

/// How the live suite fails a case whose session got no answer from
/// Claude: a line that starts with this, then `<case>: <reason>`
/// (`UNREACHABLE` in `tests/live.rs`, which must write it alike).
const UNREACHABLE: &str = "UNREACHABLE ";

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
    /// A copy of the log of the last run that passed only on its second
    /// attempt. Only the next such run replaces it.
    retried_log: PathBuf,
}

impl Layout {
    fn new(home: &Path) -> Layout {
        let folder = home.join(".local/state/babylon/upkeep");
        Layout {
            export: folder.join("checkout"),
            log: folder.join("live.log"),
            retried_log: folder.join("live-retried.log"),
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
    upkeep_within(home, now, TIMES)
}

/// [`upkeep`], with the suite given `times`.
fn upkeep_within(home: &Path, now: bool, times: Times) -> Result<String, String> {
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
            Some(suite)
                if suite.result == Verdict::Unreachable
                    && !now
                    && age(suite.finished_at) < UNREACHABLE_RETRY_AFTER =>
            {
                Some(format!(
                    "the live suite could not reach Claude on Claude Code {} with release {} \
                     less than an hour ago, so it was not run again; `babylon upkeep --now` runs \
                     it",
                    pair.claude_code, pair.release
                ))
            }
            Some(suite)
                if suite.result == Verdict::Failed
                    && !now
                    && age(suite.finished_at) < RETRY_AFTER =>
            {
                Some(format!(
                    "the live suite failed on Claude Code {} with release {} less than six hours \
                     ago, so it was not run again; `babylon upkeep --now` runs it",
                    pair.claude_code, pair.release
                ))
            }
            _ => None,
        };
        if let Some(skip) = skip {
            said.push(skip);
            break;
        }
        let ran = run_suite(&layout, &folders, &observed, times)?;
        said.push(outcome(pair, &ran, &layout));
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

/// What one run of the suite came to, as upkeep's line says it.
fn outcome(pair: &Pair, ran: &Ran, layout: &Layout) -> String {
    let on = format!(
        "on Claude Code {} with release {}",
        pair.claude_code, pair.release
    );
    // A log the suite names, or else the one every run writes to.
    let log = |path: &Option<PathBuf>| path.as_deref().unwrap_or(&layout.log).display().to_string();
    match ran.suite.result {
        Verdict::Passed if ran.attempts > 1 => format!(
            "the live suite passed {on}, on its second attempt; the first failed: {}; log of both \
             in {}",
            ran.suite.first_failure.as_deref().unwrap_or_default(),
            log(&ran.suite.retried_log)
        ),
        Verdict::Passed => format!("the live suite passed {on}"),
        Verdict::Failed if let Some(reason) = &ran.unreached => format!(
            "the live suite failed {on}: {}; the second attempt could not reach Claude ({reason}); \
             log in {}",
            ran.suite.summary.as_deref().unwrap_or_default(),
            log(&ran.suite.log)
        ),
        Verdict::Failed => format!(
            "the live suite failed{} {on}: {}; log in {}",
            if ran.attempts > 1 { " twice" } else { "" },
            ran.suite.summary.as_deref().unwrap_or_default(),
            log(&ran.suite.log)
        ),
        Verdict::Unreachable => format!(
            "the live suite could not run {on}: {}; upkeep tries again by itself; log in {}",
            ran.suite.summary.as_deref().unwrap_or_default(),
            log(&ran.suite.log)
        ),
    }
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
            let claude =
                health::find_program(folders, Provider::Claude.program()).ok_or_else(|| {
                    "Claude Code (`claude`) was not found, so its version cannot be told"
                        .to_string()
                })?;
            Provider::Claude
                .version(&claude)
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
    /// For a failure whose second attempt could not reach Claude: why. The
    /// result is then the first attempt's failure.
    unreached: Option<String>,
}

/// Exports the installed commit and runs `just live` in it, its output in
/// the log, on the pair's Claude Code version, for at most `times.limit` a
/// run. When it fails, waits `times.pause` and runs it once more in the
/// same export; only a second failure is a failure. A run in which every
/// case that did not pass got no answer from Claude is unreachable, and is
/// not run again: a minute's wait signs no one in. A second attempt that
/// got no answer, after a first that failed for a reason of its own, is
/// that first failure. A pass on the second
/// attempt keeps the first's summary, and a copy of the log in
/// [`Layout::retried_log`]. A run stopped at its limit, one that could not
/// start, and one that ran longer than `times.retried_within` before it
/// failed are not run again. Errs only when the export cannot be made.
fn run_suite(
    layout: &Layout,
    folders: &[PathBuf],
    observed: &Observed,
    times: Times,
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
        first_failure: None,
        retried_log: None,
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
            unreached: None,
        });
    };
    let (mut attempts, mut first_failure, mut unreached) = (0, None, None);
    loop {
        attempts += 1;
        // Where this run's output starts in the log: its summary is read
        // from there on, so a second failure is summed up by its own lines.
        let from = fs::metadata(&layout.log).map_or(0, |meta| meta.len());
        let started = Instant::now();
        let suite = match run_live(&just, layout, folders, observed, times.limit) {
            Ok(Ended::Exited(status)) if status.success() => Suite {
                result: Verdict::Passed,
                summary: None,
                log: None,
                retried_log: first_failure
                    .as_ref()
                    .and_then(|_| keep_retried_log(layout)),
                first_failure,
                ..failed(String::new())
            },
            Ok(Ended::Exited(_)) if let Some(reason) = unreachable(&layout.log, from) => {
                if let Some(first) = first_failure {
                    note_unreached(&layout.log, &reason);
                    unreached = Some(reason);
                    failed(first)
                } else {
                    Suite {
                        result: Verdict::Unreachable,
                        ..failed(reason)
                    }
                }
            }
            Ok(Ended::Exited(status)) => {
                let summary = summary(&layout.log, from).unwrap_or_else(|| {
                    format!("`just live` failed ({status}) and printed nothing")
                });
                let quick = started.elapsed() <= times.retried_within;
                if attempts < ATTEMPTS && quick {
                    let _ = append(
                        &layout.log,
                        &format!(
                            "\nupkeep: `just live` failed ({status}); running it once more in \
                             {}\n\n",
                            spoken(times.pause)
                        ),
                    );
                    thread::sleep(times.pause);
                    first_failure = Some(summary);
                    continue;
                }
                if attempts < ATTEMPTS {
                    let _ = append(
                        &layout.log,
                        &format!(
                            "\nupkeep: `just live` failed ({status}) after running for more than \
                             {}, so it is not run again\n",
                            spoken(times.retried_within)
                        ),
                    );
                }
                failed(summary)
            }
            Ok(Ended::Stopped) => failed(format!(
                "the live suite did not finish within {}, so upkeep stopped it",
                spoken(times.limit.run)
            )),
            Err(error) => failed(format!(
                "cannot run {} with its output in {}: {error}",
                just.display(),
                layout.log.display()
            )),
        };
        return Ok(Ran {
            suite,
            attempts,
            unreached,
        });
    }
}

/// Copies the log to [`Layout::retried_log`] after a pass on the second
/// attempt. It is kept apart, as the next run starts the log anew: such a
/// pass may hide a fault that comes and goes.
fn keep_retried_log(layout: &Layout) -> Option<PathBuf> {
    fs::copy(&layout.log, &layout.retried_log)
        .ok()
        .map(|_| layout.retried_log.clone())
}

/// Notes in the log that the second attempt could not reach Claude, for
/// `reason`, after a first that failed for a reason of its own. That first
/// failure is a real fault, which a second attempt that tested nothing
/// does not clear, so it is the result.
fn note_unreached(log: &Path, reason: &str) {
    let _ = append(
        log,
        &format!(
            "\nupkeep: the second attempt could not reach Claude ({reason}), so the first \
             attempt's failure is the result\n"
        ),
    );
}

/// Runs `just live claude` once in the export, its output added to the
/// log.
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
        // Claude Code's pair is the one upkeep verifies, so only its cases.
        .args(["live", Provider::Claude.name()])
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
    run_within_using(command, limit, KILL)
}

/// The program that sends a signal to a process group.
const KILL: &str = "/bin/kill";

/// How often a running program is looked at.
const POLL: Duration = Duration::from_millis(100);

/// [`run_within`], with the program that sends the signals named: a test
/// names one that cannot start.
fn run_within_using(command: &mut Command, limit: Limit, kill: &str) -> std::io::Result<Ended> {
    let mut child = command.process_group(0).spawn()?;
    let started = Instant::now();
    // The last look comes after the last sleep, at the limit itself: a
    // program that ended during that sleep has exited, not run out of time.
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Ended::Exited(status));
        }
        let left = limit.run.saturating_sub(started.elapsed());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(POLL));
    }
    // The group's ID is the child's process ID. The child is not waited for
    // until the group has been killed: until then its ID cannot be given to
    // another process, so the signals reach no one else.
    let group = format!("-{}", child.id());
    signal(kill, &group, "TERM");
    // The grace ends as soon as nothing in the group is running any more.
    // Signal 0 is sent to no one: it only asks whether anyone is there, and
    // a child that has ended but is not yet waited for does not count.
    let asked = Instant::now();
    while asked.elapsed() < limit.grace && signal(kill, &group, "0") != Some(false) {
        thread::sleep(limit.grace.saturating_sub(asked.elapsed()).min(POLL));
    }
    signal(kill, &group, "KILL");
    // Should the signals not have been sent at all, this still ends the
    // child itself, so the wait below cannot last for ever.
    let _ = child.kill();
    let _ = child.wait();
    Ok(Ended::Stopped)
}

/// Sends signal `name` to the process or group `target` with the program
/// `kill`. Says whether the signal was taken: `Some(false)` when no one was
/// there to take it, `None` when `kill` itself could not run.
fn signal(kill: &str, target: &str, name: &str) -> Option<bool> {
    Command::new(kill)
        .args(["-s", name, "--", target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()
        .map(|status| status.success())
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

/// Why the run whose output starts at byte `from` of the log got no answer
/// from Claude: the reason the first case to say so gave. `None` unless
/// some case did not pass and every one that did not said so, by
/// [`UNREACHABLE`]. Which cases did not pass is counted from the line
/// `cargo nextest` ends a run with,
/// `Summary [   2.0s] 11 tests run: 9 passed, 2 failed, 0 skipped`: a log
/// without one, as when the build failed, is a failure.
fn unreachable(log: &Path, from: u64) -> Option<String> {
    let bytes = fs::read(log).ok()?;
    let text = String::from_utf8_lossy(bytes.get(usize::try_from(from).ok()?..)?);
    // Each case that said so, once, with its reason.
    let mut said: Vec<(&str, &str)> = Vec::new();
    let mut not_passed = None;
    for line in text.lines().map(str::trim) {
        if let Some((case, reason)) = line
            .strip_prefix(UNREACHABLE)
            .and_then(|rest| rest.split_once(": "))
        {
            if !said.iter().any(|(named, _)| *named == case) {
                said.push((case, reason));
            }
        } else if let Some(counts) = line.strip_prefix("Summary [") {
            not_passed = not_passed_in(counts);
        }
    }
    let not_passed = not_passed?;
    let (_, reason) = said.first()?;
    (said.len() == not_passed).then(|| reason.chars().take(SUMMARY_LIMIT).collect())
}

/// How many cases did not pass, from what follows `Summary [` in
/// `cargo nextest`'s last line: `   2.0s] 11 tests run: 9 passed, …`.
fn not_passed_in(counts: &str) -> Option<usize> {
    let (_, counts) = counts.split_once("] ")?;
    let (run, rest) = counts.split_once(' ')?;
    let (_, rest) = rest.split_once(": ")?;
    let (passed, _) = rest.split_once(" passed")?;
    let run: usize = run.parse().ok()?;
    run.checked_sub(passed.parse().ok()?)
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
mod tests;

//! `babylon upkeep` (ADR 0019): runs the live suite when the installed
//! release or the Claude Code version changed, and records the result in
//! the upkeep record.
//!
//! It never installs and never touches Claude Code's settings. It may start
//! programs: git, to clone the installed commit and to compare commits, and
//! `just live` in that clone. A failed suite is a result it records, not an
//! error of its own: the session-start check reports it.

// The job file and launchd are not wired into install, uninstall and
// `doctor` yet (#52 part 2, in progress): until then nothing calls them.
#[allow(dead_code)]
pub mod job;
#[allow(dead_code)]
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
        let suite = run_suite(&layout, &folders, &observed, SUITE_LIMIT)?;
        said.push(match suite.result {
            Verdict::Passed => format!(
                "the live suite passed on Claude Code {} with release {}",
                pair.claude_code, pair.release
            ),
            Verdict::Failed => format!(
                "the live suite failed on Claude Code {} with release {}: {}; log in {}",
                pair.claude_code,
                pair.release,
                suite.summary.as_deref().unwrap_or_default(),
                layout.log.display()
            ),
        });
        record::write(
            home,
            &Record {
                suite: Some(suite),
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

/// Exports the installed commit and runs `just live` in it, its output in
/// the log, on the pair's Claude Code version, for at most `limit`. Errs
/// only when the export cannot be made.
fn run_suite(
    layout: &Layout,
    folders: &[PathBuf],
    observed: &Observed,
    limit: Limit,
) -> Result<Suite, String> {
    export(layout, folders, observed)?;
    let log = File::create(&layout.log)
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
        return Ok(failed(summary));
    };
    let errors = log
        .try_clone()
        .map_err(|error| format!("cannot write {}: {error}", layout.log.display()))?;
    let mut command = Command::new(&just);
    command
        .arg("live")
        .current_dir(&layout.export)
        .env("PATH", joined(folders))
        .env(VERSION_VARIABLE, &observed.pair.claude_code)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors);
    match run_within(&mut command, limit) {
        Ok(Ended::Exited(status)) if status.success() => Ok(Suite {
            result: Verdict::Passed,
            summary: None,
            log: None,
            ..failed(String::new())
        }),
        Ok(Ended::Exited(status)) => {
            Ok(failed(summary(&layout.log).unwrap_or_else(|| {
                format!("`just live` failed ({status}) and printed nothing")
            })))
        }
        Ok(Ended::Stopped) => Ok(failed(format!(
            "the live suite did not finish within {}, so upkeep stopped it",
            spoken(limit.run)
        ))),
        Err(error) => Ok(failed(format!("cannot run {}: {error}", just.display()))),
    }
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
    if seconds >= 60 && seconds.is_multiple_of(60) {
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

/// One line from a failed run's log: its last line that says more than
/// that something failed, cut to [`SUMMARY_LIMIT`] characters. `just` ends
/// with its own report that the recipe failed, and `cargo nextest` before
/// it with `error: test run failed`; the line above those names the case
/// that failed, or the build error.
fn summary(log: &Path) -> Option<String> {
    let text = fs::read_to_string(log).ok()?;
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
    //! The time limit, tested here rather than through the binary: the
    //! binary's limit is twenty minutes and nothing outside it can shorten
    //! it, so no setting a test could use reaches the owner's upkeep.

    use super::*;
    use crate::testing::Temp;

    /// A scratch checkout whose `live` recipe starts a program that ignores
    /// `SIGTERM` and runs for a minute, writes its process ID to `pid`, and
    /// waits for it.
    fn checkout(temp: &Temp, pid: &Path) -> (PathBuf, String) {
        let checkout = temp.join("checkout");
        temp.write(
            "checkout/justfile",
            &format!(
                "live:\n    sh -c 'trap \"\" TERM; sleep 60 & echo $! > {}; wait'\n",
                pid.display()
            ),
        );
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
            "a suite that never ends",
        ]);
        let commit = git(&["rev-parse", "HEAD"]).trim().to_string();
        (checkout, commit)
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
    fn a_suite_past_its_limit_is_stopped_with_everything_it_started_and_recorded_as_failed() {
        let temp = Temp::new();
        let pid = temp.join("pid");
        let (checkout, commit) = checkout(&temp, &pid);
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
        let limit = Limit {
            run: Duration::from_millis(1500),
            grace: Duration::from_millis(300),
        };
        let started = Instant::now();

        let suite = run_suite(&layout, &folders, &observed, limit).expect("the export");

        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(suite.result == Verdict::Failed);
        assert_eq!(
            suite.summary.as_deref(),
            Some("the live suite did not finish within 1.5 seconds, so upkeep stopped it")
        );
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
}

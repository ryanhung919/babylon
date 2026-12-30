//! `babylon upkeep` (ADR 0019, as amended by ADR 0021): for each installed
//! provider, runs that provider's cases of the live suite when the
//! installed release or the provider's version changed, and records the
//! result in the upkeep record, each provider's by itself.
//!
//! At each start it also asks each installed provider that runs a hook
//! entry only once the owner has approved it whether it runs Babylon's
//! managed hook entries, and records the answer, which the session-start
//! check reads. A provider that cannot be asked is an answer it records,
//! and leaves the suites to run.
//!
//! It never installs and never touches a provider's configuration. It may
//! start programs: git, to clone the installed commit and to compare
//! commits, a provider's program, to tell its version and to ask it about
//! the hook entries, and `just live <provider>` in that clone. A failed suite is a result it records, not an
//! error of its own: the session-start check reports it. So is a suite
//! that got no answer (signed out, at a usage limit, offline), which it
//! records as unreachable rather than failed, and runs again sooner.

pub mod job;
pub mod launchd;
mod log;
pub mod process;
pub mod record;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::checkout;
use crate::files::{self, Lock};
use crate::health;
use crate::provider::Provider;
use log::{no_case_ran, summary, unreachable};
use process::{Ended, Limit, run_within};
use record::{Build, HooksAnswer, HooksAsked, Pair, Suite, Verdict};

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

/// The variable that, in a debug build only, names the folders upkeep
/// searches in place of [`FIXED_FOLDERS`], as a `PATH` does: the binary's
/// tests set it, so that what the machine running them has in Homebrew's
/// folders (a `codex`, a `claude`) never reaches them. A release build,
/// which `just install` makes, does not read it.
#[cfg(debug_assertions)]
const FIXED_FOLDERS_IN_TESTS: &str = "BABYLON_TEST_FIXED_FOLDERS";

/// The folders upkeep searches besides `~/.local/bin`, `~/.cargo/bin` and
/// `PATH`: [`FIXED_FOLDERS`], or in a debug build the ones
/// [`FIXED_FOLDERS_IN_TESTS`] names.
fn fixed_folders() -> Vec<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(named) = std::env::var_os(FIXED_FOLDERS_IN_TESTS) {
        return std::env::split_paths(&named).collect();
    }
    FIXED_FOLDERS.iter().map(PathBuf::from).collect()
}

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

/// The variable that names the version of `provider` the suite must run
/// on: `BABYLON_LIVE_CODEX_VERSION`. The `live` recipe passes it on to the
/// suite, which fails a session that ran on another version.
fn version_variable(provider: Provider) -> String {
    format!("BABYLON_LIVE_{}_VERSION", provider.name().to_uppercase())
}

/// How long a failed pair is left alone before upkeep runs it again,
/// unless asked with `--now`.
const RETRY_AFTER: Duration = Duration::from_secs(6 * 60 * 60);

/// How long a pair the suite could not reach Claude on is left alone
/// before upkeep runs it again, unless asked with `--now`: nothing was
/// tested, and the owner may sign in, or a usage limit lift, at any time.
const UNREACHABLE_RETRY_AFTER: Duration = Duration::from_secs(60 * 60);

/// How many times one upkeep runs the suite at most, when the pair keeps
/// changing while the suite runs.
const ROUNDS: usize = 3;

/// Where upkeep keeps its own files, under one home directory.
struct Layout {
    /// `~/.local/state/babylon/upkeep`: the folder locked while upkeep
    /// runs, holding the export and the logs.
    folder: PathBuf,
    /// The clone of the checkout, on the installed commit, that the suite
    /// runs in.
    export: PathBuf,
}

impl Layout {
    fn new(home: &Path) -> Layout {
        let folder = home.join(".local/state/babylon/upkeep");
        Layout {
            export: folder.join("checkout"),
            folder,
        }
    }

    /// The output of the last suite run of `provider`'s cases:
    /// `live-codex.log`.
    fn log(&self, provider: Provider) -> PathBuf {
        self.folder.join(format!("live-{}.log", provider.name()))
    }

    /// A copy of the log of `provider`'s last run that passed only on its
    /// second attempt. Only the next such run replaces it.
    fn retried_log(&self, provider: Provider) -> PathBuf {
        self.folder
            .join(format!("live-{}-retried.log", provider.name()))
    }
}

/// What upkeep reads before each round.
struct Observed {
    checkout: PathBuf,
    /// The commit the installed build was made from.
    commit: String,
    /// The installed release.
    release: String,
    /// Each installed provider, with its version, or why that cannot be
    /// told.
    versions: Vec<(Provider, Result<String, String>)>,
}

impl Observed {
    /// The pair upkeep verifies for `provider`: the installed release with
    /// `version`.
    fn pair(&self, version: &str) -> Pair {
        Pair {
            release: self.release.clone(),
            version: version.to_string(),
        }
    }
}

/// What `provider` with `pair` is, in upkeep's line: `Codex 0.179.0 with
/// release 0.1.0-…`.
fn named(provider: Provider, pair: &Pair) -> String {
    format!(
        "{} {} with release {}",
        provider.title(),
        pair.version,
        pair.release
    )
}

/// Runs `babylon upkeep` and returns the one line to print. `now` runs a
/// pair that failed less than six hours ago again.
pub fn upkeep(home: &Path, now: bool) -> Result<String, String> {
    upkeep_within(home, now, TIMES)
}

/// [`upkeep`], with the suite given `times`. Each installed provider's
/// pair is verified by itself, under the same rules: one that is at a
/// usage limit, or whose program is missing, leaves the others' results
/// as they are.
fn upkeep_within(home: &Path, now: bool, times: Times) -> Result<String, String> {
    let layout = Layout::new(home);
    files::create_folder(&home.join(".local/state/babylon"), 0o700)?;
    files::create_folder(&layout.folder, 0o700)?;
    // Upkeep has a lock of its own: a suite takes minutes, and an install
    // must not wait for it.
    let Some(_lock) = Lock::try_take(&layout.folder)? else {
        return Ok(format!(
            "upkeep: another upkeep is running, so this one did nothing; its suites write their \
             logs in {}; run `babylon upkeep` again when it ends\n",
            layout.folder.display()
        ));
    };
    let folders = program_folders(home);
    let mut said: Vec<String> = Vec::new();
    // The pairs this upkeep has dealt with, and the commit it exported.
    let mut done: Vec<(Provider, Pair)> = Vec::new();
    let mut exported: Option<String> = None;
    let mut observed = observe(home, &folders)?;
    for (provider, _) in &observed.versions {
        if let Some(asked) = provider.ask_hooks(home, &folders) {
            said.push(hooks_said(*provider, &asked));
            let mut record = record::read(home);
            record.set_hooks_asked(*provider, asked);
            record::write(home, &record)?;
        }
    }
    for _ in 0..ROUNDS {
        for (provider, version) in &observed.versions {
            let provider = *provider;
            let pair = match version {
                Ok(version) => observed.pair(version),
                Err(why) => {
                    if !said.contains(why) {
                        said.push(why.clone());
                    }
                    continue;
                }
            };
            if done.contains(&(provider, pair.clone())) {
                continue;
            }
            done.push((provider, pair.clone()));
            let record = record::read(home);
            if let Some(skip) = skipped(provider, &pair, record.result_for(provider, &pair), now) {
                said.push(skip);
                continue;
            }
            // `just live` skips a provider whose program it does not find,
            // and passes: that is no pass for this pair.
            if health::find_program(&folders, provider.program()).is_none() {
                said.push(format!(
                    "{} (`{}`) was not found in {}, so its live suite was not run",
                    provider.title(),
                    provider.program(),
                    joined(&folders)
                ));
                continue;
            }
            if exported.as_ref() != Some(&observed.commit) {
                export(&layout, &folders, &observed)?;
                exported = Some(observed.commit.clone());
            }
            let ran = run_suite(&layout, &folders, provider, &pair, times)?;
            said.push(outcome(provider, &pair, &ran, &layout));
            // Read again, so the build answer `observe` wrote is kept.
            let mut record = record::read(home);
            record.set_result(provider, ran.suite);
            record::write(home, &record)?;
        }
        let again = observe(home, &folders)?;
        if again.release == observed.release && again.versions == observed.versions {
            break;
        }
        observed = again;
    }
    if said.is_empty() {
        said.push("no provider is installed, so there was nothing to verify".to_string());
    }
    Ok(format!("upkeep: {}\n", said.join("; then ")))
}

/// What `provider` answered when asked whether it runs Babylon's managed
/// hook entries, as upkeep's line says it.
fn hooks_said(provider: Provider, asked: &HooksAsked) -> String {
    let title = provider.title();
    match asked.answer {
        HooksAnswer::Trusted => format!("{title} runs Babylon's managed hook entries"),
        HooksAnswer::NotTrusted => format!(
            "{title} does not run every managed hook entry of Babylon's: {}",
            asked
                .problems
                .iter()
                .map(|found| found.problem.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ),
        HooksAnswer::NotAnswered => format!(
            "{title} could not be asked whether it runs Babylon's managed hook entries: {}",
            asked.reason.as_deref().unwrap_or_default()
        ),
    }
}

/// Why `provider`'s `pair`, whose last result is `recorded`, is not run
/// this time, as upkeep's line says it; `None` when it is run.
fn skipped(provider: Provider, pair: &Pair, recorded: Option<&Suite>, now: bool) -> Option<String> {
    let on = named(provider, pair);
    match recorded {
        Some(suite) if suite.result == Verdict::Passed => {
            Some(format!("{on} already passed the live suite; nothing run"))
        }
        Some(suite)
            if suite.result == Verdict::Unreachable
                && !now
                && age(suite.finished_at) < UNREACHABLE_RETRY_AFTER =>
        {
            Some(format!(
                "the live suite could not reach {} on {on} less than an hour ago, so it was not \
                 run again; `babylon upkeep --now` runs it",
                provider.service()
            ))
        }
        Some(suite)
            if suite.result == Verdict::Failed && !now && age(suite.finished_at) < RETRY_AFTER =>
        {
            Some(format!(
                "the live suite failed on {on} less than six hours ago, so it was not run again; \
                 `babylon upkeep --now` runs it"
            ))
        }
        _ => None,
    }
}

/// What one run of `provider`'s cases came to, as upkeep's line says it.
fn outcome(provider: Provider, pair: &Pair, ran: &Ran, layout: &Layout) -> String {
    let on = format!("on {}", named(provider, pair));
    // A log the suite names, or else the one every run writes to.
    let log = |path: &Option<PathBuf>| {
        path.clone()
            .unwrap_or_else(|| layout.log(provider))
            .display()
            .to_string()
    };
    let service = provider.service();
    match ran.suite.result {
        Verdict::Passed if ran.attempts > 1 => format!(
            "the live suite passed {on}, on its second attempt; the first failed: {}; log of both \
             in {}",
            ran.suite.first_failure.as_deref().unwrap_or_default(),
            log(&ran.suite.retried_log)
        ),
        Verdict::Passed => format!("the live suite passed {on}"),
        Verdict::Failed if let Some(reason) = &ran.unreached => format!(
            "the live suite failed {on}: {}; the second attempt could not reach {service} \
             ({reason}); log in {}",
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

/// Reads the install record and each installed provider's version, and
/// records whether the checkout's commit builds the same as the installed
/// one.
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
    let versions = Provider::ALL
        .into_iter()
        .filter(|provider| provider.is_installed(home))
        .map(|provider| (provider, version(home, folders, provider)))
        .collect();
    record_build(home, folders, &located.checkout, &commit)?;
    Ok(Observed {
        checkout: located.checkout,
        commit,
        release,
        versions,
    })
}

/// The installed version of `provider`: from its installer's symlink, or
/// else from its program, found in `folders`.
fn version(home: &Path, folders: &[PathBuf], provider: Provider) -> Result<String, String> {
    if let Some((version, _)) = provider.linked_version(home) {
        return Ok(version);
    }
    let title = provider.title();
    let program = health::find_program(folders, provider.program()).ok_or_else(|| {
        format!(
            "{title} (`{}`) was not found, so its version cannot be told and its live suite was \
             not run",
            provider.program()
        )
    })?;
    provider.version(&program).map_err(|text| {
        format!("cannot tell the {title} version, so its live suite was not run: {text}")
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
    let mut record = record;
    record.build = Some(Build {
        installed: installed.to_string(),
        checkout: head,
        builds_same,
    });
    record::write(home, &record)
}

/// A result of the live suite, and how many times `just live` ran for it.
struct Ran {
    suite: Suite,
    attempts: usize,
    /// For a failure whose second attempt got no answer: why. The result
    /// is then the first attempt's failure.
    unreached: Option<String>,
}

/// Runs `just live <provider>` in the export, its output in the
/// provider's log, on the pair's version, for at most `times.limit` a run.
/// When it fails, waits `times.pause` and runs it once more in the same
/// export; only a second failure is a failure. A run that exits 0 but ran
/// or passed no case, by `cargo nextest`'s summary, is a failure that is
/// not run again: a recipe that skipped every case skips them again. A run in which every case
/// that did not pass got no answer is unreachable, and is not run again: a
/// minute's wait signs no one in. A second attempt that got no answer,
/// after a first that failed for a reason of its own, is that first
/// failure. A pass on the second attempt keeps the first's summary, and a
/// copy of the log in [`Layout::retried_log`]. A run stopped at its limit,
/// one that could not start, and one that ran longer than
/// `times.retried_within` before it failed are not run again. Errs only
/// when the log cannot be written.
fn run_suite(
    layout: &Layout,
    folders: &[PathBuf],
    provider: Provider,
    pair: &Pair,
    times: Times,
) -> Result<Ran, String> {
    let log = layout.log(provider);
    File::create(&log).map_err(|error| format!("cannot write {}: {error}", log.display()))?;
    let failed = |summary: String| Suite {
        release: pair.release.clone(),
        version: pair.version.clone(),
        result: Verdict::Failed,
        finished_at: seconds_now(),
        summary: Some(summary),
        log: Some(log.clone()),
        first_failure: None,
        retried_log: None,
    };
    let Some(just) = health::find_program(folders, "just") else {
        return Ok(Ran {
            suite: failed(no_just(&log, folders)),
            attempts: 0,
            unreached: None,
        });
    };
    let (mut attempts, mut first_failure, mut unreached) = (0, None, None);
    loop {
        attempts += 1;
        // Where this run's output starts in the log: its summary is read
        // from there on, so a second failure is summed up by its own lines.
        let from = fs::metadata(&log).map_or(0, |meta| meta.len());
        let started = Instant::now();
        let suite = match run_live(&just, layout, folders, provider, pair, times.limit) {
            Ok(Ended::Exited(status)) if status.success() => match no_case_ran(&log, from) {
                Some(why) => failed(why),
                None => Suite {
                    result: Verdict::Passed,
                    summary: None,
                    log: None,
                    retried_log: first_failure
                        .as_ref()
                        .and_then(|_| keep_retried_log(layout, provider)),
                    first_failure,
                    ..failed(String::new())
                },
            },
            Ok(Ended::Exited(_)) if let Some(reason) = unreachable(&log, from) => {
                if let Some(first) = first_failure {
                    note_unreached(&log, provider, &reason);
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
                let summary = summary(&log, from).unwrap_or_else(|| {
                    format!("`just live` failed ({status}) and printed nothing")
                });
                let quick = started.elapsed() <= times.retried_within;
                if attempts < ATTEMPTS && quick {
                    let _ = append(
                        &log,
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
                        &log,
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
                log.display()
            )),
        };
        return Ok(Ran {
            suite,
            attempts,
            unreached,
        });
    }
}

/// Why the live suite could not start when `just` is not in `folders`,
/// written to the log as well.
fn no_just(log: &Path, folders: &[PathBuf]) -> String {
    let summary = format!(
        "`just` was not found in {}, so the live suite could not start",
        joined(folders)
    );
    let _ = fs::write(log, format!("{summary}\n"));
    summary
}

/// Copies `provider`'s log to [`Layout::retried_log`] after a pass on the
/// second attempt. It is kept apart, as the next run starts the log anew:
/// such a pass may hide a fault that comes and goes.
fn keep_retried_log(layout: &Layout, provider: Provider) -> Option<PathBuf> {
    let kept = layout.retried_log(provider);
    fs::copy(layout.log(provider), &kept).ok().map(|_| kept)
}

/// Notes in the log that the second attempt got no answer, for `reason`,
/// after a first that failed for a reason of its own. That first failure
/// is a real fault, which a second attempt that tested nothing does not
/// clear, so it is the result.
fn note_unreached(log: &Path, provider: Provider, reason: &str) {
    let _ = append(
        log,
        &format!(
            "\nupkeep: the second attempt could not reach {} ({reason}), so the first \
             attempt's failure is the result\n",
            provider.service()
        ),
    );
}

/// Runs `just live <provider>` once in the export, on the pair's version,
/// its output added to the provider's log.
fn run_live(
    just: &Path,
    layout: &Layout,
    folders: &[PathBuf],
    provider: Provider,
    pair: &Pair,
    limit: Limit,
) -> std::io::Result<Ended> {
    let log = File::options().append(true).open(layout.log(provider))?;
    let errors = log.try_clone()?;
    let mut command = Command::new(just);
    command
        .args(["live", provider.name()])
        .current_dir(&layout.export)
        .env("PATH", joined(folders))
        .env(version_variable(provider), &pair.version)
        // The log is read for its summary line: colour codes forced by the
        // caller's environment or a cargo configuration would hide it.
        .env("CARGO_TERM_COLOR", "never")
        .env("NO_COLOR", "1")
        .env_remove("FORCE_COLOR")
        .env_remove("CLICOLOR_FORCE")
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
/// [`fixed_folders`]; then the `PATH` upkeep was started with. Each once,
/// in that order. A launchd job's `PATH` holds only the system folders.
fn program_folders(home: &Path) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    let inherited: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let all = [home.join(".local/bin"), home.join(".cargo/bin")]
        .into_iter()
        .chain(fixed_folders())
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

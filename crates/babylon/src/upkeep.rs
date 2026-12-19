//! `babylon upkeep` (ADR 0019): runs the live suite when the installed
//! release or the Claude Code version changed, and records the result in
//! the upkeep record.
//!
//! It never installs and never touches Claude Code's settings. It may start
//! programs: git, to export the installed commit and to compare commits,
//! and `just live` in that export. A failed suite is a result it records,
//! not an error of its own: the session-start check reports it.

pub mod record;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::checkout;
use crate::files::{self, Lock};
use crate::health;
use record::{Build, Pair, Record, Suite, Verdict};

/// The files that make up a build: a commit that changes none of them
/// builds the same program as the commit before it.
const BUILD_INPUTS: &[&str] = &["crates", "Cargo.toml", "Cargo.lock", "rust-toolchain.toml"];

/// The folders every macOS program may rely on. A launchd job's `PATH` is
/// only these.
const SYSTEM_FOLDERS: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin"];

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
    /// The export of the installed commit the suite runs in.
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
        return Ok("upkeep: another upkeep is running, so this one did nothing\n".to_string());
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
        let suite = run_suite(&layout, &folders, &observed)?;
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

/// Exports the installed commit and runs `just live` in it, its output in
/// the log. Errs only when the export cannot be made.
fn run_suite(layout: &Layout, folders: &[PathBuf], observed: &Observed) -> Result<Suite, String> {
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
    let status = Command::new(&just)
        .arg("live")
        .current_dir(&layout.export)
        .env("PATH", joined(folders))
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors)
        .status();
    match status {
        Ok(status) if status.success() => Ok(Suite {
            result: Verdict::Passed,
            summary: None,
            log: None,
            ..failed(String::new())
        }),
        Ok(status) => Ok(failed(summary(&layout.log).unwrap_or_else(|| {
            format!("`just live` failed ({status}) and printed nothing")
        }))),
        Err(error) => Ok(failed(format!("cannot run {}: {error}", just.display()))),
    }
}

/// Replaces the export with the files of the installed commit, as
/// `git archive` gives them: no uncommitted change and no other branch
/// reaches it.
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
    files::create_folder(&layout.export, 0o700)?;
    let program = |name: &str| {
        health::find_program(folders, name)
            .ok_or_else(|| cannot(format!("`{name}` was not found in {}", joined(folders))))
    };
    let mut git = Command::new(program("git")?)
        .arg("-C")
        .arg(&observed.checkout)
        .args(["archive", "--format=tar", &observed.commit])
        .env("PATH", joined(folders))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| cannot(format!("cannot run git: {error}")))?;
    let archive = git
        .stdout
        .take()
        .ok_or_else(|| cannot("git gave no output".to_string()))?;
    let tar = Command::new(program("tar")?)
        .args(["-x", "-f", "-", "-C"])
        .arg(&layout.export)
        .stdin(archive)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let git = git.wait();
    match (git, tar) {
        (Ok(git), Ok(tar)) if git.success() && tar.success() => Ok(()),
        (Ok(git), _) if !git.success() => Err(cannot(format!(
            "`git archive` failed ({git}) in {}",
            observed.checkout.display()
        ))),
        (Err(error), _) => Err(cannot(format!("cannot wait for git: {error}"))),
        (_, Ok(tar)) => Err(cannot(format!("`tar` failed ({tar})"))),
        (_, Err(error)) => Err(cannot(format!("cannot run tar: {error}"))),
    }
}

/// The folders upkeep looks for programs in, and gives the suite as its
/// `PATH`: those `doctor` searches, where Claude Code's installer puts
/// `claude`, then the system ones. Each once, in that order.
fn program_folders(home: &Path) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    let all = health::search_path(home)
        .into_iter()
        .chain([home.join(".local/bin")])
        .chain(SYSTEM_FOLDERS.iter().map(PathBuf::from));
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

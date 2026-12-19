//! The `claude-code-version` check: Babylon has been verified against the
//! installed Claude Code, as the upkeep record says (ADR 0019).
//!
//! At session start it starts no program: it reads the `~/.local/bin/claude`
//! symlink, the upkeep record, and the modification times of that symlink
//! and of `~/.local/bin/babylon`. When the symlink cannot tell the version,
//! session start passes and `doctor` asks `claude --version`.
//!
//! A pair with no result yet is given an hour, for upkeep to run, counted
//! from the later of the two symlinks' changes: a Claude Code update
//! replaces the first, an install or rollback the second. Counting from the
//! Claude Code symlink alone would report every fresh install as unverified
//! while its suite is still running.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::{Context, DOCTOR, Problem, find_program, problem, search_path};
use crate::upkeep::record::{self, Pair, Verdict};

/// How long `claude --version` may take before `doctor` gives up on it.
const VERSION_DEADLINE: Duration = Duration::from_secs(10);

/// How long a pair may go unverified before session start says so: time
/// for upkeep to run the suite after Claude Code changed.
const GRACE: Duration = Duration::from_secs(60 * 60);

/// The command that runs the suite again at once, through the stable
/// symlink, which needs nothing on `PATH`.
pub const UPKEEP_NOW: &str = "~/.local/bin/babylon upkeep --now";

/// The installed Claude Code and the installed release have passed the
/// live suite, or Claude Code changed less than an hour ago.
pub(super) fn claude_code_version(context: &Context) -> Vec<Problem> {
    // With no usable install record the install-record check has failed,
    // and there is no installed release to name.
    let Some(release) = context
        .installed
        .as_ref()
        .ok()
        .and_then(record::installed_release)
    else {
        return Vec::new();
    };
    let (version, claude_changed) = match record::claude_code_link(&context.home) {
        Some((version, changed)) => (version, Some(changed)),
        None if !context.starts_programs => return Vec::new(),
        None => match version_from_program(&context.home) {
            Ok(version) => (version, None),
            Err(problem) => return vec![problem],
        },
    };
    let installed_changed = fs::symlink_metadata(context.home.join(".local/bin/babylon"))
        .and_then(|metadata| metadata.modified())
        .ok();
    let changed = claude_changed.max(installed_changed);
    let pair = Pair {
        release,
        claude_code: version,
    };
    let record = record::read(&context.home);
    match record.result_for(&pair) {
        Some(suite) if suite.result == Verdict::Passed => Vec::new(),
        Some(suite) => vec![problem(
            format!(
                "the live suite failed on Claude Code {} with release {}: {}",
                pair.claude_code,
                pair.release,
                suite
                    .summary
                    .as_deref()
                    .unwrap_or("no summary was recorded")
            ),
            format!(
                "read the log {}, fix the cause, then run `{UPKEEP_NOW}`",
                suite.log.as_deref().map_or_else(
                    || "upkeep wrote".to_string(),
                    |log| log.display().to_string()
                )
            ),
        )],
        // A modification time in the future counts as just now.
        None if changed.is_some_and(|changed| {
            SystemTime::now()
                .duration_since(changed)
                .map_or(true, |age| age < GRACE)
        }) =>
        {
            Vec::new()
        }
        None => vec![problem(
            format!(
                "Babylon has not been verified against Claude Code {} with release {}",
                pair.claude_code, pair.release
            ),
            format!(
                "run `{UPKEEP_NOW}`: it runs the live suite, headless Claude Code sessions that \
                 cost tokens, on this pair and records the result in {}",
                record::path(&context.home).display()
            ),
        )],
    }
}

/// The version `claude --version` gives, for `doctor`, or the problem.
fn version_from_program(home: &Path) -> Result<String, Problem> {
    let Some(claude) = find_program(&search_path(home), "claude") else {
        return Err(problem(
            "Claude Code (`claude`) is not on PATH, so its version cannot be told".to_string(),
            format!("run `{DOCTOR}` where `claude` is on PATH"),
        ));
    };
    version_of(&claude).map_err(|text| {
        problem(
            format!("cannot tell the Claude Code version: {text}"),
            format!(
                "run `{} --version` to see what is wrong with it",
                claude.display()
            ),
        )
    })
}

/// The version `claude --version` prints, the first word of its output.
/// One deadline covers both the program's run and the reading of its
/// output: a `claude` that exits while a program it started still holds its
/// standard output open would otherwise keep the read waiting for ever.
pub fn version_of(claude: &Path) -> Result<String, String> {
    let shown = claude.display();
    let mut child = Command::new(claude)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot run {shown}: {error}"))?;
    let started = Instant::now();
    let too_slow = || {
        format!(
            "`{shown} --version` did not finish within {} seconds, or a program it started \
             kept its output open",
            VERSION_DEADLINE.as_secs()
        )
    };
    // The output is read on a thread of its own, so the wait for it can
    // end. A thread still waiting when `doctor` exits ends with it.
    let (sender, output) = mpsc::channel();
    if let Some(mut stdout) = child.stdout.take() {
        thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            let _ = sender.send(text);
        });
    }
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < VERSION_DEADLINE => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(too_slow());
            }
            Err(error) => return Err(format!("cannot wait for {shown}: {error}")),
        }
    };
    let left = VERSION_DEADLINE.saturating_sub(started.elapsed());
    let output = output.recv_timeout(left).map_err(|_| too_slow())?;
    if !status.success() {
        return Err(format!("`{shown} --version` failed ({status})"));
    }
    output
        .split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| format!("`{shown} --version` printed nothing"))
}

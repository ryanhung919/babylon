//! `babylon verify`: runs a repository's own check on the code as it is and
//! says in a few lines what came of it. When the same code already passed the
//! same check with the same tools, it says that instead of running it again.

mod declared;
mod output;
mod state;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::files::{self, Lock, Untaken};
use crate::nonce::nonce;
use crate::projects::Resolver;
use crate::upkeep::process::{Ended, Limit, run_to_file};
use output::Findings;
use state::State;

/// How long a check may run unless told otherwise.
pub const DEFAULT_MINUTES: f64 = 60.0;

/// How long a check that is out of time is given to stop.
const GRACE: Duration = Duration::from_secs(10);

/// How many results of a repository are kept, with their logs.
const KEPT: usize = 20;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    Failed,
    /// It ended well without having checked anything.
    RanNothing,
    TimeLimit,
}

/// What came of a check.
#[derive(Deserialize, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    pub check: Vec<String>,
    /// How many tests it ran, when it printed that in a known form.
    pub tests: Option<u64>,
    pub failing: Vec<String>,
    pub first_error: Vec<String>,
    pub seconds: u64,
    /// When it ended, in milliseconds since 1970.
    pub ended: u64,
    /// What it printed.
    pub log: PathBuf,
    /// Whether this is an earlier run's, or that of another agent that asked
    /// at the same time.
    #[serde(default)]
    pub reused: bool,
    /// Why the result does not stand for later runs, if it does not.
    #[serde(default)]
    pub note: Option<String>,
}

/// A check, and the folder it runs in.
struct Check {
    words: Vec<String>,
    folder: PathBuf,
}

/// What `babylon verify` is asked to do.
pub struct Request {
    /// The check, or nothing for the one that the repository declares.
    pub check: Vec<String>,
    pub minutes: f64,
}

/// Runs the check of the repository that holds `here`, or finds its result.
pub fn verify(
    home: &Path,
    resolver: &Resolver,
    here: &Path,
    request: Request,
) -> Result<Report, String> {
    let worktree = babylon_shared::worktrees_above(here)
        .next()
        .ok_or_else(|| format!("{} is in no repository", here.display()))?;
    let root = &worktree.root;
    // One that is named runs where it was named.
    let check = match request.check.is_empty() {
        true => Check {
            words: declared::check(root, resolver)?,
            folder: root.clone(),
        },
        false => Check {
            words: request.check,
            folder: here.to_path_buf(),
        },
    };
    let common = worktree.common_dir.to_string_lossy();
    let folder = home.join(format!(
        ".local/state/babylon/checks/{:016x}",
        files::fnv1a64(common.as_bytes())
    ));
    files::create_folder(&folder, 0o700)?;
    let store = Store { folder };

    let asked = SystemTime::now();
    let state = State::of(root, &check)?;
    if let Some(report) = store.find(&state, None)? {
        return Ok(report);
    }
    let limit = Duration::from_secs_f64(request.minutes * 60.0);
    let _lock = store.lock(limit)?;
    // While this waited, another agent's run may have ended, and the code may
    // have changed.
    let state = State::of(root, &check)?;
    if let Some(report) = store.find(&state, Some(asked))? {
        return Ok(report);
    }

    // A name of its own, as what is left of a run that was killed may still
    // write in its log.
    let log = store
        .folder
        .join(format!("{}-{:08x}.log", state.key, nonce() as u32));
    let program = match check.words[0].contains('/') {
        true => check.folder.join(&check.words[0]),
        false => PathBuf::from(&check.words[0]),
    };
    let mut command = Command::new(program);
    command.args(&check.words[1..]).current_dir(&check.folder);
    let clock = Instant::now();
    let ended = run_to_file(
        &mut command,
        &log,
        Limit {
            run: limit,
            grace: GRACE,
        },
    )?;
    let printed = files::read(&log)?.unwrap_or_default();
    let findings = Findings::read(&String::from_utf8_lossy(&printed));
    let verdict = match ended {
        Ended::Stopped => Verdict::TimeLimit,
        Ended::Exited(status) if !status.success() => Verdict::Failed,
        Ended::Exited(_) if findings.ran_nothing => Verdict::RanNothing,
        Ended::Exited(_) => Verdict::Passed,
    };
    let is_good = verdict == Verdict::Passed;
    let mut report = Report {
        verdict,
        check: check.words.clone(),
        tests: findings.tests,
        failing: if is_good {
            Vec::new()
        } else {
            findings.failing
        },
        first_error: if is_good {
            Vec::new()
        } else {
            findings.first_error
        },
        seconds: clock.elapsed().as_secs(),
        ended: milliseconds(SystemTime::now()),
        log,
        reused: false,
        note: state.unseen.clone(),
    };
    if State::of(root, &check)? != state {
        report.note = Some("the code changed while it ran".to_string());
    }
    if report.note.is_none() {
        store.keep(&state, &report)?;
    }
    store.prune();
    Ok(report)
}

fn milliseconds(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// The results of a repository's checks, those of all its worktrees.
struct Store {
    folder: PathBuf,
}

impl Store {
    fn path(&self, state: &State) -> PathBuf {
        self.folder.join(format!("{}.json", state.key))
    }

    /// The result kept for `state`: one that passed, or whatever came of a
    /// run that ended since `asked`, which this agent waited for.
    fn find(&self, state: &State, asked: Option<SystemTime>) -> Result<Option<Report>, String> {
        // It may have the key of one that was all looked at.
        if state.unseen.is_some() {
            return Ok(None);
        }
        let Some(text) = files::read(&self.path(state))? else {
            return Ok(None);
        };
        // One that cannot be read says nothing.
        let Ok(mut report) = serde_json::from_slice::<Report>(&text) else {
            return Ok(None);
        };
        report.reused = true;
        // Another agent may have given its run less time.
        let is_shared = asked.is_some_and(|asked| report.ended >= milliseconds(asked))
            && report.verdict != Verdict::TimeLimit;
        Ok((report.verdict == Verdict::Passed || is_shared).then_some(report))
    }

    /// One check of a repository runs at a time, whatever its worktree: they
    /// are heavy, and an agent with the same code can then take the result.
    fn lock(&self, wait: Duration) -> Result<Lock, String> {
        let path = self.folder.join("lock");
        let cannot = |untaken| match untaken {
            Untaken::Held => "another check of this repository did not end in time".to_string(),
            Untaken::Open(error) | Untaken::Refused(error) => {
                format!("cannot lock {}: {error}", path.display())
            }
        };
        match Lock::wait_file(&path, Duration::ZERO) {
            Err(Untaken::Held) => {
                eprintln!("babylon: waiting for another check of this repository to end");
                Lock::wait_file(&path, wait).map_err(cannot)
            }
            taken => taken.map_err(cannot),
        }
    }

    fn keep(&self, state: &State, report: &Report) -> Result<(), String> {
        let text = json(report)?;
        files::put(&self.path(state), text.as_bytes(), 0o600).map(|_| ())
    }

    /// Deletes all but the newest results, and all but the newest logs and
    /// those of the results left. What cannot be deleted stays until a later
    /// run.
    fn prune(&self) {
        let newest_first = |extension: &str| {
            let mut found: Vec<_> = fs::read_dir(&self.folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|found| found == extension))
                .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
                .collect();
            found.sort();
            found.into_iter().rev().map(|(_, path)| path)
        };
        let mut logs = Vec::new();
        for (nth, path) in newest_first("json").enumerate() {
            if nth >= KEPT {
                let _ = fs::remove_file(path);
            } else if let Ok(text) = fs::read(path)
                && let Ok(report) = serde_json::from_slice::<Report>(&text)
            {
                logs.push(report.log);
            }
        }
        for path in newest_first("log").skip(KEPT) {
            if !logs.contains(&path) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn json(report: &Report) -> Result<String, String> {
    serde_json::to_string_pretty(report)
        .map(|text| text + "\n")
        .map_err(|error| format!("cannot write the result as JSON: {error}"))
}

/// Renders the report as the complete text to write to standard output.
pub fn render(report: &Report, as_json: bool) -> Result<String, String> {
    if as_json {
        return json(report);
    }
    let verdict = match report.verdict {
        Verdict::Passed => "passed",
        Verdict::Failed => "failed",
        Verdict::RanNothing => "failed, as it checked nothing",
        Verdict::TimeLimit => "stopped at its time limit",
    };
    let mut out = format!("{verdict}: {}", report.check.join(" "));
    match report.tests {
        Some(1) => out.push_str(", 1 test"),
        Some(tests) => out.push_str(&format!(", {tests} tests")),
        None => {}
    }
    out.push_str(&format!(", {} s", report.seconds));
    if report.reused {
        let ago = milliseconds(SystemTime::now()).saturating_sub(report.ended) / 60_000;
        out.push_str(&format!(
            "\nnot run again: the code, the check and the tools are those of {ago} min ago"
        ));
    }
    if report.verdict == Verdict::Passed && report.tests.is_none() {
        out.push_str("\nno number of tests was found in what it printed");
    }
    if let Some(note) = &report.note {
        out.push_str(&format!("\nthe next call runs it again: {note}"));
    }
    if !report.failing.is_empty() {
        out.push_str("\nfailing:");
        for test in report.failing.iter().take(output::SHOWN) {
            out.push_str(&format!("\n  {test}"));
        }
        let more = report.failing.len().saturating_sub(output::SHOWN);
        if more > 0 {
            out.push_str(&format!("\n  and {more} more"));
        }
    }
    if !report.first_error.is_empty() {
        out.push_str("\nfirst error:");
        for line in &report.first_error {
            out.push_str(&format!("\n  {line}"));
        }
    }
    out.push_str(&format!("\nlog: {}\n", report.log.display()));
    Ok(out)
}

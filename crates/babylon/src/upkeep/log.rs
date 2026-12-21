//! What upkeep reads from a live suite run's log: one line that sums up a
//! failure, and whether every case that did not pass got no answer.

use std::fs;
use std::path::Path;

/// How the live suite fails a case whose session got no answer (from
/// Claude, from OpenAI): a line that starts with this, then `<case>: <reason>`
/// (`UNREACHABLE` in `tests/live.rs`, which must write it alike).
pub const UNREACHABLE: &str = "UNREACHABLE ";

/// The longest summary kept in the record, in characters.
pub const SUMMARY_LIMIT: usize = 300;

/// One line from a failed run's log, read from byte `from` on: its last
/// line that says more than that something failed, cut to
/// [`SUMMARY_LIMIT`] characters. `just` ends
/// with its own report that the recipe failed, and `cargo nextest` before
/// it with `error: test run failed`; the line above those names the case
/// that failed, or the build error.
pub fn summary(log: &Path, from: u64) -> Option<String> {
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

/// Why the run whose output starts at byte `from` of the log got no
/// answer: the reason the first case to say so gave. `None` unless
/// some case did not pass and every one that did not said so, by
/// [`UNREACHABLE`]. Which cases did not pass is counted from the line
/// `cargo nextest` ends a run with,
/// `Summary [   2.0s] 11 tests run: 9 passed, 2 failed, 0 skipped`: a log
/// without one, as when the build failed, is a failure.
pub fn unreachable(log: &Path, from: u64) -> Option<String> {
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
pub fn not_passed_in(counts: &str) -> Option<usize> {
    let (_, counts) = counts.split_once("] ")?;
    let (run, rest) = counts.split_once(' ')?;
    let (_, rest) = rest.split_once(": ")?;
    let (passed, _) = rest.split_once(" passed")?;
    let run: usize = run.parse().ok()?;
    run.checked_sub(passed.parse().ok()?)
}

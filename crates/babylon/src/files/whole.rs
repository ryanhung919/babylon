//! Waiting for a file that another program may be in the middle of
//! writing.
//!
//! A program that writes a file in place empties it first, and the file is
//! empty, or cut off, until that program's text lands. An edit that took
//! such a file as it stands would lose the rest. So an edit that finds a
//! file not whole reads it again for a moment before it gives up, for any
//! provider's file: whether the text is whole is for the caller to say, in
//! its own file format.

use std::thread;
use std::time::{Duration, Instant};

/// How long Babylon keeps re-reading a file that is not whole before it
/// refuses to touch it. A program that writes the file in place leaves it
/// empty, or cut off, for a few milliseconds.
const SETTLE_WAIT: Duration = Duration::from_secs(1);

/// The pause between two of those reads.
const SETTLE_RETRY: Duration = Duration::from_millis(25);

/// Filled in by an attempt of [`when_whole`] that found the file not
/// whole.
#[derive(Default)]
pub struct NotWhole {
    /// What the file held.
    seen: Option<Vec<u8>>,
}

impl NotWhole {
    /// Records that the file held `bytes` and was not whole.
    pub fn saw(&mut self, bytes: Option<&[u8]>) {
        self.seen = Some(bytes.unwrap_or_default().to_vec());
    }
}

/// Runs `attempt`, and runs it again for as long as it reports that the
/// file it read was not whole, up to [`SETTLE_WAIT`]. `attempt` reports
/// that by calling [`NotWhole::saw`] before it returns its error.
///
/// When the wait runs out, the error says which it was. A file that
/// changed meanwhile, or is empty as a program writing in place leaves
/// it, may be another program's write in progress. A file that held the
/// same text all along is damaged: no write is going to finish it.
pub fn when_whole<T>(
    mut attempt: impl FnMut(&mut NotWhole) -> Result<T, String>,
) -> Result<T, String> {
    let started = Instant::now();
    let mut first: Option<Vec<u8>> = None;
    let mut changed = false;
    loop {
        let mut not_whole = NotWhole::default();
        let result = attempt(&mut not_whole);
        let Err(problem) = result else {
            return result;
        };
        let Some(seen) = not_whole.seen else {
            return Err(problem);
        };
        let first = first.get_or_insert_with(|| seen.clone());
        changed |= *first != seen;
        if started.elapsed() >= SETTLE_WAIT {
            let blank = std::str::from_utf8(&seen).is_ok_and(|text| text.trim().is_empty());
            return Err(if changed || blank {
                format!(
                    "{problem}; a file looks like that while another program is writing it, \
                     and it was still not whole a second later, so it was left as it is"
                )
            } else {
                format!(
                    "{problem}; it was still the same a second later, so it is not a write in \
                     progress but a damaged file, and it was left as it is"
                )
            });
        }
        thread::sleep(SETTLE_RETRY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An attempt that reads `text` and finds it not whole.
    fn not_whole(text: &str, not_whole: &mut NotWhole) -> Result<(), String> {
        not_whole.saw(Some(text.as_bytes()));
        Err("it is cut off".to_string())
    }

    /// A file that is not whole and changes while Babylon waits may be
    /// another program's write in progress, so the refusal says so.
    #[test]
    fn a_file_that_keeps_changing_but_never_becomes_whole_may_be_a_write_in_progress() {
        let mut writes = 0;
        let result = when_whole(|seen| {
            writes += 1;
            not_whole(&format!("{{\"half\": {writes}"), seen)
        });
        assert_eq!(
            result.expect_err("never whole"),
            "it is cut off; a file looks like that while another program is writing it, and \
             it was still not whole a second later, so it was left as it is"
        );
    }

    /// One that held the same text all along is damaged.
    #[test]
    fn a_file_that_stays_the_same_and_is_not_whole_is_damaged() {
        let result = when_whole(|seen| not_whole("[tui", seen));
        assert_eq!(
            result.expect_err("never whole"),
            "it is cut off; it was still the same a second later, so it is not a write in \
             progress but a damaged file, and it was left as it is"
        );
    }

    /// The attempt runs again until the file is whole, and an error that
    /// is not about wholeness is returned at once.
    #[test]
    fn the_attempt_runs_again_until_the_file_is_whole_and_other_errors_end_it_at_once() {
        let mut reads = 0;
        let result = when_whole(|seen| {
            reads += 1;
            if reads < 3 {
                not_whole("", seen)?;
            }
            Ok(reads)
        });
        assert_eq!(result, Ok(3));

        let mut reads = 0;
        let result: Result<(), String> = when_whole(|_| {
            reads += 1;
            Err("it is read-only".to_string())
        });
        assert_eq!(result, Err("it is read-only".to_string()));
        assert_eq!(reads, 1);
    }
}

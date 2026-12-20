//! The upkeep record (ADR 0019): what upkeep found, kept under
//! `~/.local/state/babylon/` as machine state.
//!
//! It holds two answers. The last live suite result, for one pair of
//! installed release and Claude Code version. And, for the checkout's
//! commit, whether it builds the same as the installed commit. The
//! session-start checks read it, so reading it is one small file and no
//! program; only `babylon upkeep` writes it, while holding its lock.
//!
//! The file is TOML written by hand, as the install record is, so the
//! `toml` crate needs only its parser:
//!
//! ```toml
//! [suite]
//! release = "0.1.0-00000000000000ab"
//! claude_code = "2.1.353"
//! result = "failed"
//! finished_at = 1766000000
//! summary = "one line"
//! log = "/Users/me/.local/state/babylon/upkeep/live.log"
//!
//! [build]
//! installed = "<commit>"
//! checkout = "<commit>"
//! builds_same = true
//! ```
//!
//! A suite whose every case that did not pass got no answer from Claude
//! (Claude Code was not signed in, at a usage limit or offline) is
//! `result = "unreachable"`, with the reason as its `summary` and the `log`.
//!
//! A suite that passed only on its second attempt keeps what the first
//! failed on, and where that run's output was copied to:
//!
//! ```toml
//! [suite]
//! release = "0.1.0-00000000000000ab"
//! claude_code = "2.1.353"
//! result = "passed"
//! finished_at = 1766000000
//! first_failure = "one line"
//! retried_log = "/Users/me/.local/state/babylon/upkeep/live-retried.log"
//!
//! [build]
//! installed = "<commit>"
//! checkout = "<commit>"
//! builds_same = true
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;

use crate::checkout::Located;
use crate::files;

/// The record's path inside the home directory.
const RECORD: &str = ".local/state/babylon/upkeep.toml";

/// Where the Claude Code launcher stands, as its installer puts it.
const CLAUDE_LINK: &str = ".local/bin/claude";

/// What upkeep verifies: an installed release with a Claude Code version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    pub release: String,
    pub claude_code: String,
}

/// The upkeep record, as read. A part that is missing or cannot be read
/// is `None`: no answer, which the checks report as they did before upkeep.
#[derive(Default, Deserialize)]
pub struct Record {
    pub suite: Option<Suite>,
    pub build: Option<Build>,
}

/// The live suite's last result.
#[derive(Deserialize)]
pub struct Suite {
    pub release: String,
    pub claude_code: String,
    pub result: Verdict,
    /// When the run ended, in seconds since 1970 (UTC).
    pub finished_at: u64,
    /// For a failure: one line saying what failed. For an unreachable
    /// result: why Claude gave no answer.
    pub summary: Option<String>,
    /// For a failure or an unreachable result: the run's whole output.
    pub log: Option<PathBuf>,
    /// For a pass on the second attempt: one line saying what the first
    /// attempt failed on. A record written before this field existed has
    /// none.
    pub first_failure: Option<String>,
    /// For a pass on the second attempt: a copy of that run's whole output,
    /// both attempts, which only the next pass on a second attempt
    /// replaces.
    pub retried_log: Option<PathBuf>,
}

/// What the live suite came to on a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Every case passed.
    Passed,
    /// A case failed for a reason of its own: what Babylon or Claude Code
    /// did was not what the case expects.
    Failed,
    /// Some case did not pass, and every one that did not got no answer
    /// from Claude, so nothing was tested. Run again sooner than a failure.
    Unreachable,
}

/// Whether the checkout's commit differs from the installed one in any
/// build input.
#[derive(Deserialize)]
pub struct Build {
    /// The installed commit it was compared with.
    pub installed: String,
    /// The checkout's commit.
    pub checkout: String,
    pub builds_same: bool,
}

impl Record {
    /// The suite's result for `pair`, if the last one recorded is for it.
    pub fn result_for(&self, pair: &Pair) -> Option<&Suite> {
        self.suite
            .as_ref()
            .filter(|suite| suite.release == pair.release && suite.claude_code == pair.claude_code)
    }

    /// Whether the record says the commit `checkout` builds the same as the
    /// commit `installed`.
    pub fn builds_same(&self, installed: &str, checkout: &str) -> bool {
        self.build.as_ref().is_some_and(|build| {
            build.builds_same && build.installed == installed && build.checkout == checkout
        })
    }

    /// The record as TOML text.
    fn text(&self) -> String {
        let mut text = String::new();
        if let Some(suite) = &self.suite {
            text.push_str(&format!(
                "[suite]\nrelease = {}\nclaude_code = {}\nresult = \"{}\"\nfinished_at = {}\n",
                quoted(&suite.release),
                quoted(&suite.claude_code),
                match suite.result {
                    Verdict::Passed => "passed",
                    Verdict::Failed => "failed",
                    Verdict::Unreachable => "unreachable",
                },
                suite.finished_at
            ));
            if let Some(summary) = &suite.summary {
                text.push_str(&format!("summary = {}\n", quoted(summary)));
            }
            if let Some(log) = &suite.log {
                text.push_str(&format!("log = {}\n", quoted(&log.to_string_lossy())));
            }
            if let Some(first_failure) = &suite.first_failure {
                text.push_str(&format!("first_failure = {}\n", quoted(first_failure)));
            }
            if let Some(retried_log) = &suite.retried_log {
                text.push_str(&format!(
                    "retried_log = {}\n",
                    quoted(&retried_log.to_string_lossy())
                ));
            }
        }
        if let Some(build) = &self.build {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!(
                "[build]\ninstalled = {}\ncheckout = {}\nbuilds_same = {}\n",
                quoted(&build.installed),
                quoted(&build.checkout),
                build.builds_same
            ));
        }
        text
    }
}

/// `text` as a TOML string in double quotes: `\` and `"` escaped, and
/// every control character, line breaks included, written as `\uXXXX`.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            character if character.is_control() => {
                out.push_str(&format!("\\u{:04X}", u32::from(character)));
            }
            character => out.push(character),
        }
    }
    out.push('"');
    out
}

/// The record's path.
pub fn path(home: &Path) -> PathBuf {
    home.join(RECORD)
}

/// Reads the record. One that is missing, damaged or not a regular file
/// reads as empty: no answers.
pub fn read(home: &Path) -> Record {
    files::read(&path(home))
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

/// Writes the record atomically. The caller holds upkeep's lock.
pub fn write(home: &Path, record: &Record) -> Result<(), String> {
    let text = record.text();
    // Read back before it is written, so a record this program could not
    // read again is never left behind.
    if toml::from_str::<Record>(&text).is_err() {
        return Err(format!(
            "the upkeep record {} could not be written as valid TOML",
            path(home).display()
        ));
    }
    files::put(&path(home), text.as_bytes(), 0o600).map(|_| ())
}

/// The installed release, from the install record's installation identity.
pub fn installed_release(located: &Located) -> Option<String> {
    located
        .recorded_installation_id
        .as_ref()
        .and_then(|id| id.release())
        .map(str::to_string)
}

/// The Claude Code version `~/.local/bin/claude` names, and when that
/// symlink itself last changed, when it is a symlink into a folder named
/// `versions`: the version is the name of the file it leads to. `None`
/// otherwise; then only `claude --version` can tell. One `lstat` and one
/// `readlink`, so a hook may call it.
pub fn claude_code_link(home: &Path) -> Option<(String, SystemTime)> {
    let link = home.join(CLAUDE_LINK);
    let metadata = fs::symlink_metadata(&link).ok()?;
    if !metadata.file_type().is_symlink() {
        return None;
    }
    let target = fs::read_link(&link).ok()?;
    let folder = target.parent()?.file_name()?;
    if folder != "versions" {
        return None;
    }
    let version = target.file_name()?.to_str()?.to_string();
    Some((version, metadata.modified().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_record_reads_back_the_same_whatever_its_summary_holds() {
        let record = Record {
            suite: Some(Suite {
                release: "0.1.0-00000000000000ab".to_string(),
                claude_code: "2.1.353".to_string(),
                result: Verdict::Failed,
                finished_at: 1_766_000_000,
                summary: Some("a \"quoted\" \\ line\twith\ncontrols\u{1b}".to_string()),
                log: Some(PathBuf::from("/tmp/a log.txt")),
                first_failure: Some("case \"notice\"\n".to_string()),
                retried_log: Some(PathBuf::from("/tmp/a \\ retried log.txt")),
            }),
            build: Some(Build {
                installed: "a".repeat(40),
                checkout: "b".repeat(40),
                builds_same: true,
            }),
        };

        let read: Record = toml::from_str(&record.text()).expect("valid TOML");

        let suite = read.suite.expect("the suite");
        assert_eq!(
            suite.summary.as_deref(),
            Some("a \"quoted\" \\ line\twith\ncontrols\u{1b}")
        );
        assert!(suite.result == Verdict::Failed);
        assert_eq!(suite.log, Some(PathBuf::from("/tmp/a log.txt")));
        assert_eq!(suite.finished_at, 1_766_000_000);
        assert_eq!(suite.first_failure.as_deref(), Some("case \"notice\"\n"));
        assert_eq!(
            suite.retried_log,
            Some(PathBuf::from("/tmp/a \\ retried log.txt"))
        );
        assert!(read.build.is_some_and(|build| build.builds_same));
    }

    #[test]
    fn an_unreachable_result_is_written_as_unreachable_and_reads_back() {
        let record = Record {
            suite: Some(Suite {
                release: "0.1.0-00000000000000ab".to_string(),
                claude_code: "2.1.353".to_string(),
                result: Verdict::Unreachable,
                finished_at: 1_766_000_000,
                summary: Some("Claude Code is not signed in".to_string()),
                log: Some(PathBuf::from("/tmp/live.log")),
                first_failure: None,
                retried_log: None,
            }),
            build: None,
        };

        let text = record.text();

        assert!(text.contains("result = \"unreachable\"\n"), "{text}");
        let read: Record = toml::from_str(&text).expect("valid TOML");
        assert_eq!(
            read.suite.map(|suite| suite.result),
            Some(Verdict::Unreachable)
        );
    }

    #[test]
    fn a_record_written_before_the_first_failure_was_kept_still_reads() {
        let text = "[suite]\nrelease = \"0.1.0-00000000000000ab\"\nclaude_code = \"2.1.353\"\n\
                    result = \"passed\"\nfinished_at = 1766000000\n";

        let suite = toml::from_str::<Record>(text)
            .expect("valid TOML")
            .suite
            .expect("the suite");

        assert!(suite.result == Verdict::Passed);
        assert_eq!((suite.first_failure, suite.retried_log), (None, None));
    }

    #[test]
    fn a_build_answer_counts_only_for_the_commits_it_compared() {
        let record = Record {
            suite: None,
            build: Some(Build {
                installed: "a".to_string(),
                checkout: "b".to_string(),
                builds_same: true,
            }),
        };
        assert!(record.builds_same("a", "b"));
        assert!(!record.builds_same("a", "c"));
        assert!(!record.builds_same("c", "b"));
    }
}

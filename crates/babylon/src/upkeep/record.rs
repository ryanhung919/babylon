//! The upkeep record (ADR 0019): what upkeep found, kept under
//! `~/.local/state/babylon/` as machine state.
//!
//! It holds two answers. For each installed provider, the last live suite
//! result, for one pair of installed release and that provider's version.
//! And, for the checkout's commit, whether it builds the same as the
//! installed commit. The session-start checks read it, so reading it is one
//! small file and no program; only `babylon upkeep` writes it, while
//! holding its lock.
//!
//! The file is TOML written by hand, as the install record is, so the
//! `toml` crate needs only its parser. Each provider's result is a table
//! named for the provider, as on the command line:
//!
//! ```toml
//! [suites.claude]
//! release = "0.1.0-00000000000000ab"
//! version = "2.1.353"
//! result = "passed"
//! finished_at = 1766000000
//!
//! [suites.codex]
//! release = "0.1.0-00000000000000ab"
//! version = "0.179.0"
//! result = "failed"
//! finished_at = 1766000000
//! summary = "one line"
//! log = "/Users/me/.local/state/babylon/upkeep/live-codex.log"
//!
//! [build]
//! installed = "<commit>"
//! checkout = "<commit>"
//! builds_same = true
//! ```
//!
//! A suite whose every case that did not pass got no answer (the provider
//! was not signed in, at a usage limit or offline) is
//! `result = "unreachable"`, with the reason as its `summary` and the `log`.
//! A suite that passed only on its second attempt keeps what the first
//! failed on, `first_failure`, and where that run's output was copied to,
//! `retried_log`.
//!
//! Each provider's result is read by itself: one that cannot be read, as
//! from a newer Babylon, is no result for that provider and leaves the
//! others. A record written before results were kept per provider has a
//! single `[suite]` table, which is not read: no result, so upkeep runs the
//! suite again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer};

use crate::checkout::Located;
use crate::files;
use crate::provider::Provider;

/// The record's path inside the home directory.
const RECORD: &str = ".local/state/babylon/upkeep.toml";

/// What upkeep verifies: an installed release with a provider's version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    pub release: String,
    pub version: String,
}

/// The upkeep record, as read. A part that is missing or cannot be read
/// is no answer, which the checks report as they did before upkeep.
#[derive(Default, Deserialize)]
pub struct Record {
    /// Each provider's last result, by the provider's name.
    #[serde(default, deserialize_with = "each_readable")]
    suites: BTreeMap<String, Suite>,
    pub build: Option<Build>,
}

/// The entries of a table of tables that read as `T`; one that does not is
/// left out, and the others are kept.
fn each_readable<'de, D, T>(tables: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: for<'a> Deserialize<'a>,
{
    let raw = BTreeMap::<String, toml::Value>::deserialize(tables)?;
    Ok(raw
        .into_iter()
        .filter_map(|(name, value)| Some((name, value.try_into().ok()?)))
        .collect())
}

/// The live suite's last result for one provider.
#[derive(Deserialize)]
pub struct Suite {
    pub release: String,
    /// The provider's version the suite ran on.
    pub version: String,
    pub result: Verdict,
    /// When the run ended, in seconds since 1970 (UTC).
    pub finished_at: u64,
    /// For a failure: one line saying what failed. For an unreachable
    /// result: why the sessions got no answer.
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
    /// A case failed for a reason of its own: what Babylon or the provider
    /// did was not what the case expects.
    Failed,
    /// Some case did not pass, and every one that did not got no answer,
    /// so nothing was tested. Run again sooner than a failure.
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
    /// The suite's result for `provider` on `pair`, if the last one
    /// recorded for the provider is for that pair.
    pub fn result_for(&self, provider: Provider, pair: &Pair) -> Option<&Suite> {
        self.suites
            .get(provider.name())
            .filter(|suite| suite.release == pair.release && suite.version == pair.version)
    }

    /// Keeps `suite` as `provider`'s last result, in place of the one
    /// before it.
    pub fn set_result(&mut self, provider: Provider, suite: Suite) {
        self.suites.insert(provider.name().to_string(), suite);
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
        for (name, suite) in &self.suites {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&format!(
                "[suites.{}]\nrelease = {}\nversion = {}\nresult = \"{}\"\nfinished_at = {}\n",
                quoted(name),
                quoted(&suite.release),
                quoted(&suite.version),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Temp;

    fn pair(version: &str) -> Pair {
        Pair {
            release: "0.1.0-00000000000000ab".to_string(),
            version: version.to_string(),
        }
    }

    fn passed(version: &str) -> Suite {
        Suite {
            release: "0.1.0-00000000000000ab".to_string(),
            version: version.to_string(),
            result: Verdict::Passed,
            finished_at: 1_766_000_000,
            summary: None,
            log: None,
            first_failure: None,
            retried_log: None,
        }
    }

    #[test]
    fn a_written_record_reads_back_the_same_whatever_its_summary_holds() {
        let mut record = Record {
            build: Some(Build {
                installed: "a".repeat(40),
                checkout: "b".repeat(40),
                builds_same: true,
            }),
            ..Record::default()
        };
        record.set_result(
            Provider::Codex,
            Suite {
                result: Verdict::Failed,
                summary: Some("a \"quoted\" \\ line\twith\ncontrols\u{1b}".to_string()),
                log: Some(PathBuf::from("/tmp/a log.txt")),
                first_failure: Some("case \"notice\"\n".to_string()),
                retried_log: Some(PathBuf::from("/tmp/a \\ retried log.txt")),
                ..passed("0.179.0")
            },
        );
        record.set_result(Provider::Claude, passed("2.1.353"));

        let read: Record = toml::from_str(&record.text()).expect("valid TOML");

        let suite = read
            .result_for(Provider::Codex, &pair("0.179.0"))
            .expect("Codex's result");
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
        assert!(
            read.result_for(Provider::Claude, &pair("2.1.353"))
                .is_some_and(|suite| suite.result == Verdict::Passed)
        );
        assert!(read.build.is_some_and(|build| build.builds_same));
    }

    #[test]
    fn an_unreachable_result_is_written_as_unreachable_under_its_provider_and_reads_back() {
        let mut record = Record::default();
        record.set_result(
            Provider::Claude,
            Suite {
                result: Verdict::Unreachable,
                summary: Some("Claude Code is not signed in".to_string()),
                log: Some(PathBuf::from("/tmp/live.log")),
                ..passed("2.1.353")
            },
        );

        let text = record.text();

        assert!(
            text.starts_with("[suites.\"claude\"]\n")
                && text.contains("result = \"unreachable\"\n"),
            "{text}"
        );
        let read: Record = toml::from_str(&text).expect("valid TOML");
        assert_eq!(
            read.result_for(Provider::Claude, &pair("2.1.353"))
                .map(|suite| suite.result),
            Some(Verdict::Unreachable)
        );
    }

    #[test]
    fn a_result_is_for_its_own_provider_and_pair_only() {
        let mut record = Record::default();
        record.set_result(Provider::Claude, passed("2.1.353"));

        assert!(
            record
                .result_for(Provider::Claude, &pair("2.1.353"))
                .is_some()
        );
        assert!(
            record
                .result_for(Provider::Claude, &pair("2.1.354"))
                .is_none()
        );
        assert!(
            record
                .result_for(Provider::Codex, &pair("2.1.353"))
                .is_none()
        );
    }

    #[test]
    fn a_record_from_before_results_per_provider_reads_as_no_result_and_keeps_its_build() {
        let text = "[suite]\nrelease = \"0.1.0-00000000000000ab\"\nclaude_code = \"2.1.353\"\n\
                    result = \"passed\"\nfinished_at = 1766000000\n\n\
                    [build]\ninstalled = \"a\"\ncheckout = \"b\"\nbuilds_same = true\n";
        let temp = Temp::new();
        temp.write("home/.local/state/babylon/upkeep.toml", text);

        let read = read(&temp.join("home"));

        for provider in Provider::ALL {
            assert!(read.result_for(provider, &pair("2.1.353")).is_none());
        }
        assert!(read.builds_same("a", "b"));
    }

    #[test]
    fn a_provider_s_result_that_cannot_be_read_leaves_the_others() {
        // A newer Babylon's result, with a verdict this one does not know.
        let text = "[suites.claude]\nrelease = \"0.1.0-00000000000000ab\"\nversion = \"2.1.353\"\n\
                    result = \"passed\"\nfinished_at = 1766000000\n\n\
                    [suites.codex]\nrelease = \"0.1.0-00000000000000ab\"\nversion = \"0.179.0\"\n\
                    result = \"skipped\"\nfinished_at = 1766000000\n";

        let read: Record = toml::from_str(text).expect("valid TOML");

        assert!(read.result_for(Provider::Codex, &pair("0.179.0")).is_none());
        assert!(
            read.result_for(Provider::Claude, &pair("2.1.353"))
                .is_some()
        );
    }

    #[test]
    fn a_half_written_record_reads_as_empty() {
        let temp = Temp::new();
        temp.write(
            "home/.local/state/babylon/upkeep.toml",
            "[suites.claude]\nrelease = \"0.1.0-00000000000000ab\"\nversion = \"2.1",
        );

        let read = read(&temp.join("home"));

        assert!(
            read.result_for(Provider::Claude, &pair("2.1.353"))
                .is_none()
        );
        assert!(read.build.is_none());
    }

    #[test]
    fn a_build_answer_counts_only_for_the_commits_it_compared() {
        let record = Record {
            build: Some(Build {
                installed: "a".to_string(),
                checkout: "b".to_string(),
                builds_same: true,
            }),
            ..Record::default()
        };
        assert!(record.builds_same("a", "b"));
        assert!(!record.builds_same("a", "c"));
        assert!(!record.builds_same("c", "b"));
    }
}

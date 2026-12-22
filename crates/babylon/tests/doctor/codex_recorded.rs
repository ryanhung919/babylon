//! The `codex-hooks` check at session start, reading what Codex answered
//! upkeep (ADR 0019, as amended by ADR 0021). Session start starts no
//! program, so it cannot ask Codex whether it trusts Babylon's managed hook
//! entries; upkeep asks, and records the answer in the upkeep record with
//! the modification times of `~/.codex/hooks.json` and
//! `~/.codex/config.toml` as they were when it asked. Session start
//! reports a recorded answer that is not "trusted" only while the files
//! give nothing to report and neither has changed since.
//!
//! Each record here is written by hand, in the format upkeep writes.

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::codex_asked::trusting_codex;
use super::codex_hooks::{approved_codex_hooks, codex_notice, failure};
use super::support::Home;
use super::{doctor, healthy, section, session_start, stub};

const HOOKS: &str = ".codex/hooks.json";
const CONFIG: &str = ".codex/config.toml";
const RECORD: &str = ".local/state/babylon/upkeep.toml";

/// What only the owner can do about an entry Codex does not trust.
const APPROVE: &str =
    "only the owner can act: run `CODEX_HOME=~/.codex codex` and choose \"Trust all and continue\"";

/// When `path` was last modified, in nanoseconds since 1970.
fn modified(path: &Path) -> u128 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .expect("the modification time")
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_nanos()
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
}

/// The problem Codex answered upkeep with: the `PreToolUse` entry is
/// `modified`.
fn modified_entry(home: &Home) -> String {
    format!(
        "Codex reports the managed hook entry for `PreToolUse` in {} as `modified`, not \
         `trusted`, and skips it",
        home.join(HOOKS).display()
    )
}

/// Gives the upkeep record a Codex answer `answer`, with `fields` after it,
/// asked about both files as they are now, in place of any answer before
/// it. The suite results the record holds are kept.
fn recorded(home: &Home, answer: &str, fields: &str) {
    let before = home.read(RECORD);
    let kept = before.split("\n[hooks.codex]").next().unwrap_or_default();
    let file = |relative: &str| {
        let path = home.join(relative);
        format!(
            "\n[[hooks.codex.files]]\npath = \"{}\"\nmodified = {}\n",
            path.display(),
            modified(&path)
        )
    };
    home.write(
        RECORD,
        &format!(
            "{kept}\n[hooks.codex]\nasked_at = {}\nanswer = \"{answer}\"\n{fields}{}{}",
            seconds_now(),
            file(HOOKS),
            file(CONFIG)
        ),
    );
}

/// Records that Codex does not trust the `PreToolUse` entry.
fn recorded_not_trusted(home: &Home) {
    recorded(
        home,
        "not trusted",
        &format!(
            "\n[[hooks.codex.problems]]\nproblem = \"{}\"\nfix = \"{}\"\n",
            modified_entry(home).replace('"', "\\\""),
            APPROVE.replace('"', "\\\"")
        ),
    );
}

/// The notice for the recorded problem.
fn reported(home: &Home) -> String {
    format!(
        "Babylon is unhealthy (codex-hooks): when upkeep last asked, {}. \
         `~/.local/bin/babylon doctor` says what is wrong and what fixes it.",
        modified_entry(home)
    )
}

#[track_caller]
fn assert_session_starts_silent(home: &Home) {
    for out in [
        session_start(home, &home.join("Projects/dragunov")),
        super::codex_hooks::codex_session_start(home),
    ] {
        assert_eq!(
            (out.code, out.stdout.as_str(), out.stderr.as_str()),
            (Some(0), "", ""),
            "{out:?}"
        );
    }
}

/// Sets the modification time of `relative` to one in 2020.
fn touched_long_ago(home: &Home, relative: &str) {
    let status = std::process::Command::new("/usr/bin/touch")
        .args(["-t", "202001010000"])
        .arg(home.join(relative))
        .status()
        .expect("touch runs");
    assert!(status.success());
}

#[test]
fn a_recorded_answer_that_is_not_trusted_is_reported_at_session_start_while_the_files_are_unchanged()
 {
    let (home, _) = healthy();
    approved_codex_hooks(&home);
    recorded_not_trusted(&home);

    assert_eq!(super::notice(&home), reported(&home));
    assert_eq!(codex_notice(&home), reported(&home));
}

#[test]
fn a_recorded_answer_is_silent_once_either_file_changed_since() {
    for changed in [HOOKS, CONFIG] {
        let (home, _) = healthy();
        approved_codex_hooks(&home);
        recorded_not_trusted(&home);

        // The owner approved the entry again, or edited the file: the
        // answer is about files that are no longer there.
        touched_long_ago(&home, changed);

        assert_session_starts_silent(&home);
    }
}

#[test]
fn a_recorded_trusted_or_unanswered_answer_is_silent() {
    let (home, _) = healthy();
    approved_codex_hooks(&home);

    // The answer decides, whatever else the table holds.
    let problems = format!(
        "\n[[hooks.codex.problems]]\nproblem = \"{}\"\nfix = \"start Codex\"\n",
        modified_entry(&home)
    );

    recorded(&home, "trusted", &problems);
    assert_session_starts_silent(&home);

    recorded(
        &home,
        "not answered",
        &format!("reason = \"`codex` was not found\"\n{problems}"),
    );
    assert_session_starts_silent(&home);
}

#[test]
fn what_the_files_say_comes_first_and_the_record_adds_nothing() {
    let (home, _) = healthy();
    approved_codex_hooks(&home);
    // No trust record for either entry: the files say so.
    home.write(CONFIG, "");
    recorded_not_trusted(&home);

    let notice = codex_notice(&home);

    assert!(
        notice.contains("holds no trust record for them") && !notice.contains("upkeep"),
        "{notice}"
    );
}

#[test]
fn doctor_asks_codex_itself_and_not_the_record() {
    let (home, _) = healthy();
    approved_codex_hooks(&home);
    trusting_codex(&home);
    recorded_not_trusted(&home);

    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        "ok    codex-hooks"
    );

    // A Codex that cannot be asked is what doctor reports, not the record.
    stub(&home, "codex", "exit 1");
    let text = section(&doctor(&home, &[]), "codex-hooks");
    assert!(
        text.starts_with(&failure(&[])) && !text.contains("upkeep"),
        "{text}"
    );
}

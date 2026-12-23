//! Telling a live case whose session got no answer from the provider's
//! model (signed out, at a usage limit, offline) from one that failed: such
//! a case tested nothing, and `babylon upkeep` records a run in which every
//! case that did not pass was of this kind as unreachable (ADR 0019).
//!
//! Which endings count is data, `no-answer.toml`, one list per provider;
//! this module only compares a session with it.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

use super::one_line;

const ENDINGS: &str = include_str!("no-answer.toml");

/// One entry of `no-answer.toml`, which says what each field means.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ending {
    reason: String,
    #[serde(default)]
    events: Vec<Value>,
    stderr: Option<String>,
    #[serde(default)]
    at_deadline: bool,
    quote: Option<String>,
}

/// What a session that did not succeed left behind.
#[derive(Clone, Copy)]
pub(super) struct Ended<'a> {
    /// Whether it was stopped because its time ran out.
    pub(super) at_deadline: bool,
    pub(super) events: &'a [Value],
    pub(super) stderr: &'a str,
}

/// Why a session of `provider` got no answer, in the owner's words; `None`
/// when it ended in no way placed in `no-answer.toml`, which is a failure.
pub(super) fn no_answer(provider: &str, ended: Ended) -> Option<String> {
    placed_in(ENDINGS, provider, ended)
}

fn placed_in(endings: &str, provider: &str, ended: Ended) -> Option<String> {
    let mut providers: BTreeMap<String, Vec<Ending>> =
        toml::from_str(endings).expect("no-answer.toml is as its first lines say");
    providers
        .remove(provider)
        .unwrap_or_else(|| panic!("no-answer.toml places no ending of `{provider}`; add them"))
        .iter()
        .find_map(|ending| ending.fits(ended))
}

impl Ending {
    /// The reason, with the provider's own message, when `ended` fits.
    fn fits(&self, ended: Ended) -> Option<String> {
        if self.at_deadline != ended.at_deadline {
            return None;
        }
        if let Some(start) = &self.stderr {
            let said = ended.events.is_empty()
                && ended
                    .stderr
                    .lines()
                    .any(|line| text_fits(start, line.trim()));
            return said.then(|| self.reason.clone());
        }
        let found = self
            .events
            .iter()
            .map(|wanted| {
                let last = ended
                    .events
                    .iter()
                    .rev()
                    .find(|event| ended.at_deadline || event["type"] == wanted["type"])?;
                fits(wanted, last).then_some(last)
            })
            .collect::<Option<Vec<_>>>()?;
        // An entry that asks for nothing fits nothing.
        let first = found.first()?;
        let said = self
            .quote
            .as_ref()
            .and_then(|path| first.pointer(path)?.as_str())
            .map(one_line)
            .filter(|said| !said.is_empty());
        Some(match said {
            Some(said) => format!("{} ({said})", self.reason),
            None => self.reason.clone(),
        })
    }
}

/// Whether `found` has everything `wanted` asks for.
fn fits(wanted: &Value, found: &Value) -> bool {
    match (wanted, found) {
        (Value::Object(wanted), _) => wanted
            .iter()
            .all(|(key, wanted)| found.get(key).is_some_and(|found| fits(wanted, found))),
        (Value::Array(any), _) => any.iter().any(|wanted| fits(wanted, found)),
        (Value::String(wanted), Value::String(found)) => text_fits(wanted, found),
        _ => wanted == found,
    }
}

fn text_fits(wanted: &str, found: &str) -> bool {
    let (wanted, found) = (wanted.replace('’', "'"), found.replace('’', "'"));
    match wanted.strip_suffix('*') {
        Some(start) => found.starts_with(start),
        None => found == wanted,
    }
}

// ---------------------------------------------------------------------------
// Not live: endings as the providers wrote them, fields read nowhere left out.
// ---------------------------------------------------------------------------

/// The JSON events of `lines`, one per line.
fn events(lines: &str) -> Vec<Value> {
    lines
        .lines()
        .map(|line| serde_json::from_str(line).expect("an event is JSON"))
        .collect()
}

/// Why a session that wrote `lines` and `stderr` got no answer, by the
/// entries in `endings`.
fn placed(
    endings: &str,
    provider: &str,
    at_deadline: bool,
    lines: &str,
    stderr: &str,
) -> Option<String> {
    let events = &events(lines);
    placed_in(
        endings,
        provider,
        Ended {
            at_deadline,
            events,
            stderr,
        },
    )
}

fn failed(provider: &str, lines: &str, stderr: &str) -> Option<String> {
    placed(ENDINGS, provider, false, lines, stderr)
}

fn stopped(provider: &str, lines: &str) -> Option<String> {
    placed(ENDINGS, provider, true, lines, "")
}

/// How Claude Code 2.1.353 ends a session whose request failed with an
/// error of `kind`.
fn claude_error(kind: &str, said: &str) -> String {
    format!(
        r#"{{"type":"system","subtype":"init"}}
{{"type":"assistant","error":"{kind}","message":{{"content":[{{"type":"text","text":"{said}"}}]}}}}
{{"type":"result","is_error":true,"terminal_reason":"api_error","api_error_status":null,"result":"{said}"}}"#
    )
}

#[test]
fn a_claude_code_session_that_got_no_answer_is_named_so() {
    for (kind, said, reason) in [
        (
            "authentication_failed",
            "Not logged in · Please run /login",
            "Claude Code is not signed in",
        ),
        (
            "rate_limit",
            "You've hit your session limit · resets 3:45pm",
            "Claude Code is at a usage limit (You've hit your session limit · resets 3:45pm)",
        ),
        (
            "server_error",
            "API Error: Connection refused (ECONNREFUSED)",
            "Claude Code could not reach Claude (API Error: Connection refused (ECONNREFUSED))",
        ),
        ("overloaded", "", "Claude Code could not reach Claude"),
        (
            "billing_error",
            "Credit balance is too low",
            "Claude would not serve this account (Credit balance is too low)",
        ),
    ] {
        assert_eq!(
            failed("claude", &claude_error(kind, said), "").as_deref(),
            Some(reason),
            "{kind}"
        );
    }
}

#[test]
fn a_claude_code_session_that_ended_otherwise_is_a_failure() {
    for kind in [
        "invalid_request",
        "model_not_found",
        "unknown",
        "not_yet_known",
    ] {
        assert_eq!(failed("claude", &claude_error(kind, "x"), ""), None);
    }
    let signed_out = claude_error("authentication_failed", "x");
    for lines in [
        "",
        r#"{"type":"assistant","message":{}}
{"type":"result","is_error":true,"terminal_reason":"budget_exhausted","result":"over budget"}"#,
        &signed_out.replace("\"is_error\":true", "\"is_error\":false"),
        &signed_out.replace("api_error\"", "completed\""),
        // An error that a later answer followed.
        &signed_out.replace(
            "{\"type\":\"result\"",
            "{\"type\":\"assistant\",\"message\":{}}\n{\"type\":\"result\"",
        ),
    ] {
        assert_eq!(failed("claude", lines, ""), None, "{lines}");
    }
}

/// What a signed-out `codex exec` wrote to standard error (Codex 0.179.0).
const SIGNED_OUT: &str = "Reading additional input from stdin. Close stdin to start the turn.\n\
                          Error: Not logged in. Run `codex login` or set CODEX_API_KEY.\n";

/// How Codex 0.179.0 ended every session at the owner's usage limit.
const CODEX_LIMIT: &str = r#"{"type":"thread.started","thread_id":"x"}
{"type":"turn.started"}
{"type":"error","message":"You’ve hit your usage limit. Try again at Dec 27th, 2026 11:41 AM."}
{"type":"turn.failed","error":{"message":"You’ve hit your usage limit. Try again at Dec 27th, 2026 11:41 AM."}}"#;

#[test]
fn a_codex_session_that_got_no_answer_is_named_so() {
    assert_eq!(
        failed("codex", "", SIGNED_OUT).as_deref(),
        Some("Codex is not signed in")
    );
    let limit = Some(
        "Codex is at a usage limit (You’ve hit your usage limit. Try again at Dec 27th, 2026 \
         11:41 AM.)",
    );
    assert_eq!(failed("codex", CODEX_LIMIT, "").as_deref(), limit);
    assert_eq!(
        failed("codex", &CODEX_LIMIT.replace('’', "'"), ""),
        limit.map(|reason| reason.replace('’', "'"))
    );
}

#[test]
fn a_codex_session_that_ended_otherwise_is_a_failure() {
    let ran = "{\"type\":\"turn.started\"}\n{\"type\":\"turn.completed\"}";
    for (lines, stderr) in [
        ("", ""),
        ("", "Error: something else went wrong\n"),
        // It ran, whatever its standard error says.
        (ran, SIGNED_OUT),
        (
            &CODEX_LIMIT.replace("You’ve hit your usage limit", "The model is not supported"),
            "",
        ),
    ] {
        assert_eq!(failed("codex", lines, stderr), None, "{lines} {stderr}");
    }
}

#[test]
fn a_session_stopped_while_it_waited_for_its_model_is_told_from_one_that_hung() {
    let retrying = "{\"type\":\"system\",\"subtype\":\"init\"}\n\
                    {\"type\":\"system\",\"subtype\":\"api_retry\",\"attempt\":8}";
    let waiting = r#"{"type":"turn.started"}
{"type":"error","message":"Reconnecting... waiting for network (Connection failed)"}"#;
    assert_eq!(
        stopped("claude", retrying).as_deref(),
        Some(
            "Claude Code was still retrying its request to Claude when the session's time ran out"
        )
    );
    assert_eq!(
        stopped("codex", waiting).as_deref(),
        Some(
            "Codex was still waiting for the network when the session's time ran out \
             (Reconnecting... waiting for network (Connection failed))"
        )
    );

    // The model answered after the wait, then the session hung.
    let answered = "\n{\"type\":\"assistant\"}";
    assert_eq!(stopped("claude", &format!("{retrying}{answered}")), None);
    assert_eq!(stopped("codex", &format!("{waiting}{answered}")), None);
    assert_eq!(stopped("claude", ""), None);
    // The same last event, in a session that ended by itself.
    assert_eq!(failed("codex", waiting, ""), None);
}

/// A provider Babylon does not know yet needs entries and no code.
#[test]
fn another_providers_endings_are_placed_by_entries_alone() {
    let endings = r#"
        [[other]]
        reason = "Other is out of credit"
        events = [{ type = "end", code = [402, 429] }]
        quote = "/detail"
    "#;
    let place = |lines: &str| placed(endings, "other", false, lines, "");
    assert_eq!(
        place(r#"{"type":"end","code":429,"detail":"try later"}"#).as_deref(),
        Some("Other is out of credit (try later)")
    );
    assert_eq!(place(r#"{"type":"end","code":500}"#), None);
}

//! Telling a live case whose session got no answer from Claude (signed
//! out, at a usage limit, offline) from one that failed: such a case tested
//! nothing, and `babylon upkeep` records a run in which every case that did
//! not pass was of this kind as unreachable, not failed (ADR 0019).

use std::time::Duration;

use serde_json::{Value, json};

use super::one_line;

/// How a case whose session got no answer from Claude fails: one line,
/// `UNREACHABLE <case>: <reason>`. `babylon upkeep` looks for it at the
/// start of a line in the suite's log (`unreachable` in `src/upkeep.rs`)
/// and records a run in which every case that did not pass said it as
/// unreachable rather than failed, so both must write it alike.
pub(super) const UNREACHABLE: &str = "UNREACHABLE";

/// The kinds of API error, as an assistant message's `error` names them
/// (`SDKAssistantMessageError` in the Agent SDK reference), that mean the
/// request never got an answer: Claude could not be reached or would not
/// serve this account just now. The others the reference lists,
/// `invalid_request`, `model_not_found` and `max_output_tokens`, are
/// answers to a request the suite got wrong, so they stay failures. So
/// does `unknown`, and any kind not named here: a lost connection ends as
/// `server_error` (Claude Code 2.1.353), so `unknown` is no ending anyone
/// has seen mean "no answer".
const NO_ANSWER: &[&str] = &[
    "authentication_failed",
    "oauth_org_not_allowed",
    "account_on_hold",
    "billing_error",
    "rate_limit",
    "overloaded",
    "server_error",
    "cloud_credential_error",
];

/// Why a session got no answer from Claude, in the owner's words, from its
/// events; `None` when it got one, or when how it ended is not a shape
/// placed here, which then stays a failure like any other.
///
/// Claude Code ends a turn whose API request failed with a result that has
/// `is_error` true and `terminal_reason` `"api_error"`, and the assistant
/// message it makes up for the failure names the kind of error in `error`
/// (both in the Agent SDK reference). A session started signed out, on
/// Claude Code 2.1.353, ends so with `error` `"authentication_failed"` and
/// the result "Not logged in · Please run /login". One whose connection was
/// refused ends, after ten retries, with `error` `"server_error"` and the
/// result's `api_error_status` null, which the reference says is a request
/// that got no HTTP response.
pub(super) fn no_answer(events: &[Value]) -> Option<String> {
    let result = events
        .iter()
        .rev()
        .find(|event| event["type"] == json!("result"))?;
    if result["is_error"] != json!(true) || result["terminal_reason"] != json!("api_error") {
        return None;
    }
    let kind = events
        .iter()
        .rev()
        .filter(|event| event["type"] == json!("assistant"))
        .find_map(|event| event["error"].as_str())?;
    if !NO_ANSWER.contains(&kind) {
        return None;
    }
    let said = one_line(result["result"].as_str().unwrap_or(""));
    // `get` tells a status written as null from one not written at all.
    let no_response = result.get("api_error_status") == Some(&Value::Null);
    Some(match kind {
        "authentication_failed" => "Claude Code is not signed in".to_string(),
        "rate_limit" if said.is_empty() => "Claude Code is at a usage limit".to_string(),
        // Claude's message names the limit and when it resets.
        "rate_limit" => format!("Claude Code is at a usage limit ({said})"),
        "server_error" if no_response && said.is_empty() => {
            "Claude Code could not connect to Claude".to_string()
        }
        "server_error" if no_response => {
            format!("Claude Code could not connect to Claude ({said})")
        }
        _ if said.is_empty() => format!("Claude Code's request failed ({kind})"),
        _ => format!("Claude Code said: {said}"),
    })
}

/// Why a session stopped at its `deadline` got no answer from Claude: the
/// last of its events says Claude Code was waiting to retry its request
/// (a `system` event of subtype `api_retry`), as it does for about three
/// minutes when it cannot connect. `None` for any other session, which
/// then fails as one that ran past its deadline.
pub(super) fn still_retrying(events: &[Value], deadline: Duration) -> Option<String> {
    let last = events.last()?;
    if last["type"] != json!("system") || last["subtype"] != json!("api_retry") {
        return None;
    }
    let attempt = match (last["attempt"].as_u64(), last["max_retries"].as_u64()) {
        (Some(attempt), Some(most)) => format!(" (attempt {attempt} of {most})"),
        _ => String::new(),
    };
    Some(format!(
        "Claude Code was still retrying its request to Claude{attempt} when the session's {} \
         minutes ran out",
        deadline.as_secs() / 60
    ))
}

/// The output of a session whose connection was refused, as Claude Code
/// 2.1.353 wrote it (fields read nowhere here left out): ten retries, then
/// the made-up assistant message and the result.
fn connection_refused() -> Vec<Value> {
    let said = "API Error: Connection refused — a firewall or proxy may be blocking it \
                (ECONNREFUSED)";
    let mut events = vec![json!({"type": "system", "subtype": "init"})];
    events.extend((1..=10).map(|attempt| {
        json!({"type": "system", "subtype": "api_retry", "attempt": attempt, "max_retries": 10,
               "retry_delay_ms": 2087, "error_status": null, "error": "unknown"})
    }));
    events.push(
        json!({"type": "assistant", "error": "server_error", "message": {"content": [
            {"type": "text", "text": said}
        ]}}),
    );
    events.push(
        json!({"type": "result", "subtype": "success", "is_error": true,
                       "terminal_reason": "api_error", "api_error": "connection_failed",
                       "api_error_status": null, "num_turns": 1, "total_cost_usd": 0,
                       "result": said}),
    );
    events
}

/// Not live: telling a session Claude never answered from one that ran,
/// over events written by hand.
#[test]
fn a_session_claude_gave_no_answer_is_told_from_one_that_ran() {
    // The ending of a session, as Claude Code writes it: the assistant
    // message it makes up, with `error` when the request failed, then the
    // result.
    let ended = |error: Option<&str>, terminal_reason: &str, is_error: bool, said: &str| {
        let mut assistant = json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": said}
        ]}});
        if let Some(error) = error {
            assistant["error"] = json!(error);
        }
        vec![
            json!({"type": "system", "subtype": "init", "claude_code_version": "2.1.353"}),
            assistant,
            json!({"type": "result", "subtype": "success", "is_error": is_error,
                   "terminal_reason": terminal_reason, "api_error_status": null,
                   "num_turns": 1, "total_cost_usd": 0, "result": said}),
        ]
    };

    // As a signed-out session on Claude Code 2.1.353 ended.
    assert_eq!(
        no_answer(&ended(
            Some("authentication_failed"),
            "api_error",
            true,
            "Not logged in · Please run /login"
        ))
        .as_deref(),
        Some("Claude Code is not signed in")
    );
    assert_eq!(
        no_answer(&ended(
            Some("rate_limit"),
            "api_error",
            true,
            "You've hit your session limit · resets 3:45pm"
        ))
        .as_deref(),
        Some("Claude Code is at a usage limit (You've hit your session limit · resets 3:45pm)")
    );
    assert_eq!(
        no_answer(&ended(Some("overloaded"), "api_error", true, "")).as_deref(),
        Some("Claude Code's request failed (overloaded)")
    );

    // A session that ran, and endings not placed here, are not.
    for events in [
        ended(None, "completed", false, "ok"),
        ended(None, "budget_exhausted", true, "over budget"),
        ended(Some("authentication_failed"), "completed", true, "ok"),
        ended(Some("authentication_failed"), "api_error", false, "ok"),
        ended(Some("model_not_found"), "api_error", true, "no such model"),
        ended(Some("invalid_request"), "api_error", true, "bad request"),
        ended(Some("a_kind_not_yet_known"), "api_error", true, "something"),
        ended(
            Some("unknown"),
            "api_error",
            true,
            "Unable to connect to API",
        ),
        ended(None, "api_error", true, "Not logged in · Please run /login"),
        Vec::new(),
    ] {
        assert_eq!(no_answer(&events), None, "{events:?}");
    }
}

/// Not live: a lost connection, as Claude Code 2.1.353 ended one.
#[test]
fn a_lost_connection_is_named_so_and_an_unknown_error_is_a_failure() {
    let refused = connection_refused();
    assert_eq!(
        no_answer(&refused).as_deref(),
        Some(
            "Claude Code could not connect to Claude (API Error: Connection refused — a \
             firewall or proxy may be blocking it (ECONNREFUSED))"
        )
    );

    // A server error that came with a status was an answer, of a kind.
    let mut answered = refused.clone();
    answered[12]["api_error_status"] = json!(529);
    assert_eq!(
        no_answer(&answered).as_deref(),
        Some(
            "Claude Code said: API Error: Connection refused — a firewall or proxy may be \
             blocking it (ECONNREFUSED)"
        )
    );

    // The same ending with an error of kind `unknown` is a failure.
    let mut unknown = refused;
    unknown[11]["error"] = json!("unknown");
    assert_eq!(no_answer(&unknown), None);
}

/// Not live: a session stopped at its deadline while Claude Code was still
/// retrying, told from one stopped for another reason.
#[test]
fn a_session_stopped_while_claude_code_retried_is_told_from_one_that_hung() {
    let deadline = Duration::from_secs(240);
    let refused = connection_refused();
    // Stopped after the eighth retry: the init event, then eight.
    assert_eq!(
        still_retrying(&refused[..9], deadline).as_deref(),
        Some(
            "Claude Code was still retrying its request to Claude (attempt 8 of 10) when the \
             session's 4 minutes ran out"
        )
    );

    // A retry that was answered, then a session that hung.
    let mut answered = refused[..9].to_vec();
    answered.push(json!({"type": "assistant", "message": {"content": [
        {"type": "text", "text": "Running the command."}
    ]}}));
    let started = refused[..1].to_vec();
    for events in [answered, refused, started, Vec::new()] {
        assert_eq!(still_retrying(&events, deadline), None, "{events:?}");
    }
}

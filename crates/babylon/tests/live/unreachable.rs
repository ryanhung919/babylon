//! Telling a live case whose session got no answer from Claude (signed
//! out, at a usage limit, offline) from one that failed: such a case tested
//! nothing, and `babylon upkeep` records a run in which every case that did
//! not pass was of this kind as unreachable, not failed (ADR 0019).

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
/// answers to a request the suite got wrong, so they stay failures.
const NO_ANSWER: &[&str] = &[
    "authentication_failed",
    "oauth_org_not_allowed",
    "account_on_hold",
    "billing_error",
    "rate_limit",
    "overloaded",
    "server_error",
    "cloud_credential_error",
    "unknown",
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
/// the result "Not logged in · Please run /login".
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
    Some(match kind {
        "authentication_failed" => "Claude Code is not signed in".to_string(),
        "rate_limit" if said.is_empty() => "Claude Code is at a usage limit".to_string(),
        // Claude's message names the limit and when it resets.
        "rate_limit" => format!("Claude Code is at a usage limit ({said})"),
        _ if said.is_empty() => format!("Claude Code's request failed ({kind})"),
        _ => format!("Claude Code said: {said}"),
    })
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
        no_answer(&ended(
            Some("unknown"),
            "api_error",
            true,
            "Unable to connect to API. Check your internet connection"
        ))
        .as_deref(),
        Some("Claude Code said: Unable to connect to API. Check your internet connection")
    );
    assert_eq!(
        no_answer(&ended(Some("server_error"), "api_error", true, "")).as_deref(),
        Some("Claude Code's request failed (server_error)")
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
        ended(None, "api_error", true, "Not logged in · Please run /login"),
        Vec::new(),
    ] {
        assert_eq!(no_answer(&events), None, "{events:?}");
    }
}

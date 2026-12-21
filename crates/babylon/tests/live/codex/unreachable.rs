//! Telling a live Codex case whose session got no answer from the model
//! (signed out, offline) from one that failed: such a case tested nothing,
//! and `babylon upkeep` records a run in which every case that did not pass
//! was of this kind as unreachable, not failed (ADR 0019).
//!
//! Only endings seen on Codex 0.179.0 are placed here, as "Running Codex
//! headless" in `docs/hooks.md` records them. A session at a usage limit
//! was not seen, so it stays a failure like any other ending.

use std::time::Duration;

use serde_json::{Value, json};

use super::one_line;

/// What `codex exec` writes to standard error, and nothing to standard
/// output, when it exits 1 at once because its `CODEX_HOME` holds no
/// `auth.json` (Codex 0.179.0).
const NOT_LOGGED_IN: &str = "Error: Not logged in.";

/// How the message of a JSON `error` event starts while Codex waits for a
/// connection: after five reconnections over WebSockets it falls back to
/// HTTPS, then writes this every half minute or so, and never ends by
/// itself (Codex 0.179.0, its connections refused by a proxy).
const WAITING_FOR_NETWORK: &str = "Reconnecting... waiting for network";

/// Why a session that ended got no answer, from whether it `succeeded`,
/// its JSON `events` and its standard error; `None` when it got one, or
/// when how it ended is not a shape placed here.
pub(super) fn no_answer(succeeded: bool, events: &[Value], stderr: &str) -> Option<String> {
    let signed_out = !succeeded
        && events.is_empty()
        && stderr
            .lines()
            .any(|line| line.trim_start().starts_with(NOT_LOGGED_IN));
    signed_out.then(|| "Codex is not signed in".to_string())
}

/// Why a session stopped at its `deadline` got no answer: the last of its
/// events says Codex was waiting for a connection. `None` for any other
/// session, which then fails as one that ran past its deadline.
pub(super) fn still_reconnecting(events: &[Value], deadline: Duration) -> Option<String> {
    let last = events.last()?;
    let message = last["message"].as_str()?;
    if last["type"] != json!("error") || !message.starts_with(WAITING_FOR_NETWORK) {
        return None;
    }
    Some(format!(
        "Codex could not connect to its model and was still waiting for the network when the \
         session's {} minutes ran out ({})",
        deadline.as_secs() / 60,
        one_line(message)
    ))
}

/// The JSON output of a session whose connections were refused, as Codex
/// 0.179.0 wrote it before it was stopped.
fn connection_refused() -> Vec<Value> {
    let refused = "stream disconnected before completion: Connection refused (os error 61)";
    let mut events = vec![
        json!({"type": "thread.started", "thread_id": "01a29768-3a0a-7ed0-aeeb-40e03a1f70db"}),
        json!({"type": "turn.started"}),
    ];
    events.extend((2..=5).map(|attempt| {
        json!({"type": "error", "message": format!("Reconnecting... {attempt}/5 ({refused})")})
    }));
    events.push(
        json!({"type": "item.completed", "item": {"id": "item_0", "type": "error",
        "message": format!("Falling back from WebSockets to HTTPS transport. {refused}"),
        "severity": "warning"}}),
    );
    events.extend((0..9).map(|_| {
        json!({"type": "error", "message":
            "Reconnecting... waiting for network (Connection failed: error sending request)"})
    }));
    events
}

/// What a signed-out `codex exec` wrote to standard error (Codex 0.179.0).
const SIGNED_OUT_STDERR: &str = "Reading additional input from stdin. Close stdin to start the \
                                 turn.\nError: Not logged in. Run `codex login` or set \
                                 CODEX_API_KEY.\n";

/// Not live: a signed-out session, as Codex 0.179.0 ended one, told from
/// one that ended otherwise.
#[test]
fn a_signed_out_codex_session_is_named_so_and_any_other_ending_is_not() {
    assert_eq!(
        no_answer(false, &[], SIGNED_OUT_STDERR).as_deref(),
        Some("Codex is not signed in")
    );

    let ran = vec![
        json!({"type": "thread.started", "thread_id": "x"}),
        json!({"type": "turn.started"}),
        json!({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}),
    ];
    for (succeeded, events, stderr) in [
        // A session that ran, whatever its standard error says.
        (true, ran.clone(), SIGNED_OUT_STDERR),
        (true, Vec::new(), SIGNED_OUT_STDERR),
        // One that failed after it started a turn.
        (false, ran.clone(), SIGNED_OUT_STDERR),
        // Failures that were never seen to mean no answer.
        (false, Vec::new(), "Error: something else went wrong\n"),
        (false, Vec::new(), ""),
        (false, connection_refused(), ""),
    ] {
        assert_eq!(
            no_answer(succeeded, &events, stderr),
            None,
            "{succeeded} {events:?} {stderr:?}"
        );
    }
}

/// Not live: a session stopped at its deadline while Codex waited for the
/// network, told from one stopped for another reason.
#[test]
fn a_codex_session_stopped_while_waiting_for_the_network_is_told_from_one_that_hung() {
    let deadline = Duration::from_secs(240);
    assert_eq!(
        still_reconnecting(&connection_refused(), deadline).as_deref(),
        Some(
            "Codex could not connect to its model and was still waiting for the network when \
             the session's 4 minutes ran out (Reconnecting... waiting for network (Connection \
             failed: error sending request))"
        )
    );

    let refused = connection_refused();
    // Stopped while still reconnecting over WebSockets: not seen to last.
    let early = refused[..4].to_vec();
    // The network came back, then the session hung.
    let mut answered = refused.clone();
    answered.push(json!({"type": "item.completed", "item": {"id": "item_1",
        "type": "agent_message", "text": "Running the command."}}));
    let started = refused[..2].to_vec();
    for events in [early, answered, started, Vec::new()] {
        assert_eq!(still_reconnecting(&events, deadline), None, "{events:?}");
    }
}

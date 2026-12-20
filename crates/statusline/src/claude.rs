//! The Claude Code adapter: reads the JSON payload Claude Code passes on
//! standard input into a readout, and renders it with the text emitter.
//! Which payload field feeds which value is listed under Sources in
//! `docs/statusline.md`.

use std::path::Path;

use serde_json::Value;

use crate::rules::{self, Cache, Quota, Readout};
use crate::text;

/// Renders one payload as the two lines Claude Code shows. A pure function:
/// `now` is in seconds since the Unix epoch, `offset_seconds` is the local
/// timezone's offset from UTC and `width` the terminal's width in columns,
/// if known. Malformed or empty input renders placeholders.
pub fn render(payload: &str, now: i64, offset_seconds: i32, width: Option<usize>) -> String {
    let lines = rules::lines(&readout(payload), now, offset_seconds);
    text::emit(&lines, width)
}

/// Reads a payload into a readout. A field that is missing, null or of the
/// wrong type is unknown; fields the statusline does not show are ignored.
/// A payload that is not a JSON object leaves everything unknown.
pub fn readout(payload: &str) -> Readout {
    let payload: Value = match serde_json::from_str(payload) {
        Ok(value @ Value::Object(_)) => value,
        _ => return Readout::default(),
    };
    let text = |path: &[&str]| {
        field(&payload, path)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let repository = text(&["workspace", "repo", "name"]).or_else(|| {
        let project_dir = field(&payload, &["workspace", "project_dir"])?.as_str()?;
        let folder = Path::new(project_dir).file_name()?;
        Some(folder.to_string_lossy().into_owned())
    });
    Readout {
        model: text(&["model", "display_name"]),
        effort: text(&["effort", "level"]),
        repository,
        worktree: text(&["workspace", "git_worktree"]),
        context_remaining: field(&payload, &["context_window", "remaining_percentage"])
            .and_then(Value::as_f64),
        five_hour: quota(field(&payload, &["rate_limits", "five_hour"])),
        seven_day: quota(field(&payload, &["rate_limits", "seven_day"])),
        cache: match field(&payload, &["prompt_cache", "expires_at"]).and_then(epoch_seconds) {
            Some(at) => Cache::ExpiresAt(at),
            None => Cache::Unknown,
        },
    }
}

/// Follows a path of object keys into the payload.
fn field<'a>(payload: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(payload, |value, key| value.get(key))
}

/// `rate_limits.five_hour` or `rate_limits.seven_day`.
fn quota(window: Option<&Value>) -> Quota {
    Quota {
        used_percent: window
            .and_then(|window| window.get("used_percentage"))
            .and_then(Value::as_f64),
        resets_at: window
            .and_then(|window| window.get("resets_at"))
            .and_then(epoch_seconds),
    }
}

/// A time in whole seconds since the Unix epoch, written as an integer or,
/// with its fraction dropped, as a float.
fn epoch_seconds(value: &Value) -> Option<i64> {
    // `as i64` drops the fraction, and saturates a float too big to fit.
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|seconds| seconds as i64))
}

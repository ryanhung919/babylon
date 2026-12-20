//! The Claude Code adapter: reads the JSON payload Claude Code passes on
//! standard input into a readout, and renders it with the text emitter.
//! Which payload field feeds which value is listed under Sources in
//! `docs/statusline.md`.

use std::path::Path;

use jiff::tz::TimeZone;
use serde_json::Value;

use crate::json::field;
use crate::rules::{self, Cache, Quota, Readout};
use crate::text;

/// Renders one payload as the two lines Claude Code shows. A pure function:
/// `now` is in seconds since the Unix epoch, `timezone` is the local
/// timezone and `width` the terminal's width in columns, if known.
/// Malformed or empty input renders placeholders.
pub fn render(payload: &str, now: i64, timezone: &TimeZone, width: Option<usize>) -> String {
    let lines = rules::lines(&readout(payload), now, timezone);
    text::emit(&lines, width)
}

/// Reads a payload into a readout. A field that is missing, null or of the
/// wrong type is unknown; fields the statusline does not show are ignored.
pub fn readout(payload: &str) -> Readout {
    // Anything but JSON leaves everything unknown. JSON that is not an
    // object has no fields, so it does too.
    let Ok(payload) = serde_json::from_str::<Value>(payload) else {
        return Readout::default();
    };
    let text = |path: &[&str]| {
        field(&payload, path)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    // A repository name that shows nothing, empty or made only of control
    // characters, is as good as absent: the folder names the repository.
    let repository = text(&["workspace", "repo", "name"])
        .filter(|name| !rules::strip_controls(name).is_empty())
        .or_else(|| {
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

/// A time in seconds since the Unix epoch, whole or with a fraction, which
/// is dropped.
fn epoch_seconds(value: &Value) -> Option<i64> {
    // `floor` drops the fraction. `as` turns the float into an integer,
    // stopping a time too far out for an `i64` at its largest or smallest
    // value, which the rules treat like any other far-off or past time.
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|seconds| seconds.floor() as i64))
}

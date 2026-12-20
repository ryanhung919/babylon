//! The Codex adapter: reads the thread snapshot Codex passes with each
//! resource read into a readout, and renders it with the UI tree emitter.
//! Which snapshot field feeds which value is listed under Sources in
//! `docs/statusline.md`. The transport, an MCP server on standard input and
//! output, is in [`server`].

pub mod server;

use std::path::Path;

use jiff::tz::TimeZone;
use serde_json::Value;

use crate::names::Names;
use crate::rules::{self, Cache, Quota, Readout};
use crate::tree;

/// The five-hour and seven-day windows' lengths, in minutes.
const FIVE_HOUR_MINUTES: i64 = 5 * 60;
const SEVEN_DAY_MINUTES: i64 = 7 * 24 * 60;

/// The most UTF-8 text Codex accepts across a tree's strings. A tree over it
/// is an invalid response, after which Codex stops reading.
const TEXT_LIMIT: usize = 16 * 1024;

/// Renders one snapshot, given as JSON text, as the tree Codex shows. A
/// pure function apart from `names_of`: `now` is in seconds since the Unix
/// epoch, `timezone` is the local timezone, and `names_of` names the
/// repository and linked worktree of a working directory (in the binary,
/// [`crate::names::names_of`]). Malformed or empty input renders the
/// placeholder tree.
pub fn tree(
    snapshot: &str,
    now: i64,
    timezone: &TimeZone,
    names_of: impl Fn(&Path) -> Names,
) -> Value {
    let snapshot = serde_json::from_str::<Value>(snapshot).ok();
    tree_of(snapshot.as_ref(), now, timezone, names_of)
}

/// As [`tree`], for a snapshot already parsed, or `None` when the read
/// carried none.
pub fn tree_of(
    snapshot: Option<&Value>,
    now: i64,
    timezone: &TimeZone,
    names_of: impl Fn(&Path) -> Names,
) -> Value {
    let readout = match snapshot {
        Some(snapshot) => readout(snapshot, names_of),
        None => unknown(),
    };
    let tree = tree::emit(&rules::lines(&readout, now, timezone));
    if text_bytes(&tree) <= TEXT_LIMIT {
        tree
    } else {
        // Telemetry strings too long for Codex: show nothing of them rather
        // than a tree Codex would reject.
        tree::emit(&rules::lines(&unknown(), now, timezone))
    }
}

/// A readout with every value unknown. Codex never reports a cache, so its
/// group is not shown at all.
fn unknown() -> Readout {
    Readout {
        cache: Cache::NotReported,
        ..Readout::default()
    }
}

/// Reads a snapshot into a readout. A field that is missing, null or of the
/// wrong type is unknown; fields the statusline does not show are ignored.
pub fn readout(snapshot: &Value, names_of: impl Fn(&Path) -> Names) -> Readout {
    let text = |path: &[&str]| {
        field(snapshot, path)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    // Only an absolute working directory names anything: a relative one
    // would be read against this process's own directory.
    let names = field(snapshot, &["thread", "workspace", "cwd"])
        .and_then(Value::as_str)
        .map(Path::new)
        .filter(|cwd| cwd.is_absolute())
        .map(names_of)
        .unwrap_or_default();
    let codex_limit = field(snapshot, &["account", "rate_limits"])
        .and_then(Value::as_array)
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry.get("limit_id").and_then(Value::as_str) == Some("codex"))
        });
    Readout {
        model: text(&["thread", "model", "display_name"]),
        effort: text(&["thread", "model", "reasoning_level"]),
        repository: names.repository,
        worktree: names.worktree,
        context_remaining: field(snapshot, &["thread", "usage", "context", "used_percentage"])
            .and_then(Value::as_f64)
            .map(|used| 100.0 - used),
        five_hour: quota(codex_limit, FIVE_HOUR_MINUTES),
        seven_day: quota(codex_limit, SEVEN_DAY_MINUTES),
        cache: Cache::NotReported,
    }
}

/// Follows a path of object keys into the snapshot.
fn field<'a>(snapshot: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(snapshot, |value, key| value.get(key))
}

/// The window of the `codex` rate limit entry that is `minutes` long,
/// whether Codex reports it as the primary or the secondary limit.
fn quota(entry: Option<&Value>, minutes: i64) -> Quota {
    let window = entry.and_then(|entry| {
        ["primary_limit", "secondary_limit"]
            .into_iter()
            .filter_map(|key| entry.get(key))
            .find(|window| window.get("window_minutes").and_then(Value::as_i64) == Some(minutes))
    });
    Quota {
        used_percent: window
            .and_then(|window| window.get("used_percent"))
            .and_then(Value::as_f64),
        resets_at: window
            .and_then(|window| window.get("resets_at"))
            .and_then(Value::as_i64),
    }
}

/// The UTF-8 bytes of every string in a tree's `children`, which is the
/// text Codex counts against its limit.
fn text_bytes(tree: &Value) -> usize {
    match tree {
        Value::String(text) => text.len(),
        Value::Object(element) => element.get("children").map_or(0, text_bytes),
        Value::Array(children) => children.iter().map(text_bytes).sum(),
        _ => 0,
    }
}

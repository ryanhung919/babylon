//! What Claude Code adds to commits and pull requests of its own accord, as
//! its `attribution` setting and the older `includeCoAuthoredBy` say.

use std::path::Path;

use serde_json::Value;

use super::{read_json, user_settings};

/// A part of the attribution that Claude Code adds.
pub struct Added {
    /// The key in `attribution` that holds its text.
    pub key: &'static str,
    /// What it is added to.
    pub to: &'static str,
}

const PARTS: [Added; 2] = [
    Added {
        key: "commit",
        to: "commits",
    },
    Added {
        key: "pr",
        to: "pull requests",
    },
];

/// The parts of the attribution that Claude Code adds with the user-level
/// settings as they are. With no settings it adds both. None when the file
/// cannot be read as JSON: what Claude Code makes of it is not known.
pub fn attribution_added(home: &Path) -> Vec<&'static Added> {
    let Ok(settings) = read_json(&user_settings(home)) else {
        return Vec::new();
    };
    added_with(&settings.unwrap_or_default())
}

/// The same for the parsed `settings`. `false` for `attribution` turns all
/// of it off, and an empty text its part. A part without a text gets the
/// default one, unless `includeCoAuthoredBy` is `false` and neither part has
/// a text: Claude Code ignores that setting once one has.
fn added_with(settings: &Value) -> Vec<&'static Added> {
    let attribution = &settings["attribution"];
    if *attribution == Value::Bool(false) {
        return Vec::new();
    }
    let text = |part: &Added| attribution[part.key].as_str();
    let is_off = settings["includeCoAuthoredBy"] == Value::Bool(false)
        && PARTS.iter().all(|part| text(part).is_none());
    let added = PARTS.iter().filter(|part| text(part) != Some(""));
    added.filter(|_| !is_off).collect()
}

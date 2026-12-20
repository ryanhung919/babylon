//! Reading the JSON each provider sends: the Claude Code payload and the
//! Codex thread snapshot.

use serde_json::Value;

/// Follows a path of object keys into a JSON value. `None` when a key is
/// missing or a value on the way is not an object.
pub(crate) fn field<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |value, key| value.get(key))
}

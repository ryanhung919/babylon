//! The UI tree emitter: writes the two lines as the JSON UI tree Codex lays
//! out in its footer (ADR 0020). Only elements and properties of UI
//! extensions version 1 are used: `col`, `row` and `text` with its `color`.
//!
//! The tree is a `col` of two rows, one per line. Each row does not wrap,
//! and holds one `text` element per group with a `│` between them; the row's
//! gap of one column puts the spaces around each `│`. A value in warning or
//! critical is a `text` element of its own, coloured `yellow` or `red`.
//! The tree has no width to fit, so drop ranks are ignored: Codex cuts a row
//! wider than its footer at the right end.

use serde_json::{Value, json};

use crate::rules::{Group, Lines, Part, Tone};

/// Separates the groups of a line. The row's gap puts a space either side.
const GROUP_SEPARATOR: &str = "│";
/// Separates a quota from its reset time.
const RESET_TIME_SEPARATOR: &str = " · ";

/// Writes both lines as one tree.
pub fn emit(lines: &Lines) -> Value {
    let first = lines.first.iter().map(segment).collect();
    let second = lines.second.iter().map(group).collect();
    json!({"type": "col", "props": {"gap": 0}, "children": [row(first), row(second)]})
}

/// A line: a row that does not wrap, with [`GROUP_SEPARATOR`] between its
/// groups. A bare string between two elements is an item of its own.
fn row(groups: Vec<Value>) -> Value {
    let mut children = Vec::with_capacity(groups.len() * 2);
    for (index, group) in groups.into_iter().enumerate() {
        if index > 0 {
            children.push(json!(GROUP_SEPARATOR));
        }
        children.push(group);
    }
    json!({"type": "row", "props": {"gap": 1, "wrap": "nowrap"}, "children": children})
}

/// A segment of line 1, such as the model.
fn segment(segment: &Part) -> Value {
    json!({"type": "text", "children": [segment.text]})
}

/// A group of line 2: its label, value, time left and reset time as one
/// `text` element. Text in the default colour is one string; a toned value
/// is a coloured `text` element between the strings before and after it.
fn group(group: &Group) -> Value {
    let before = match group.label {
        Some(label) => format!("{label} "),
        None => String::new(),
    };
    let mut after = String::new();
    if let Some(time_left) = &group.time_left {
        after.push(' ');
        after.push_str(&time_left.text);
    }
    if let Some(reset_time) = &group.reset_time {
        after.push_str(RESET_TIME_SEPARATOR);
        after.push_str(&reset_time.text);
    }
    let colour = match group.tone {
        Tone::Default => None,
        Tone::Warning => Some("yellow"),
        Tone::Critical => Some("red"),
    };
    let children = match colour {
        None => vec![json!(format!("{before}{}{after}", group.value))],
        Some(colour) => [
            (!before.is_empty()).then(|| json!(before)),
            Some(json!({"type": "text", "props": {"color": colour}, "children": [group.value]})),
            (!after.is_empty()).then(|| json!(after)),
        ]
        .into_iter()
        .flatten()
        .collect(),
    };
    json!({"type": "text", "children": children})
}

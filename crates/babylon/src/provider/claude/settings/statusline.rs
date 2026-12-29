//! Claude Code's statusline slot: the `statusLine` setting of the
//! user-level settings (ADR 0008, ADR 0020).
//!
//! The setting is one value at the top level of the settings object:
//!
//! ```json
//! "statusLine": {
//!   "type": "command",
//!   "command": "~/.local/bin/statusline claude",
//!   "refreshInterval": 60
//! }
//! ```
//!
//! It is Babylon's only if it is an object whose `command` is exactly the
//! managed statusline command; the same rule as for a managed hook entry.
//! Its other options, such as `padding`, are the owner's: install puts
//! back only what the statusline needs ([`completed`]).
//! What install and uninstall may do with it is decided in
//! [`crate::statusline_slot`], for every provider alike. This module reads
//! the setting out of the settings text and makes the edit that was
//! decided, as text, so the rest of the file stays byte for byte as it
//! was. Each edit is then checked a second way, by parsing, before the
//! caller may write it.

use serde::Serialize;
use serde_json::Value;

use crate::json_edit::{self, Lookup, Member, Span};
use crate::provider::hook_entries::{LOST, STEP_LIMIT, as_value, render};
use crate::statusline_slot::{OnInstall, OnUninstall, Planned, Slot, on_install, on_uninstall};

/// The managed statusline command: what Claude Code runs for each render,
/// through the stable symlink. Like the managed hook command it starts
/// with `~`, which the shell Claude Code hands it to reads as the home
/// directory, so it is the same text on every machine.
///
/// A release that changes this text must still take the old text for
/// Babylon's. Otherwise install would see its own earlier statusline as
/// the owner's, and with `--replace-statusline` save it as the original.
const MANAGED_STATUSLINE_COMMAND: &str = "~/.local/bin/statusline claude";

/// How often Claude Code runs the statusline again while a session is
/// idle, in seconds, so that the cache countdown advances
/// (`docs/statusline.md`, Refresh).
const REFRESH_INTERVAL_SECONDS: u32 = 60;

/// The setting's name.
const KEY: &str = "statusLine";

/// The setting's value as Claude Code's settings spell it. Fields are
/// written in this order.
#[derive(Serialize)]
struct StatusLine {
    r#type: &'static str,
    command: &'static str,
    #[serde(rename = "refreshInterval")]
    refresh_interval: u32,
}

/// Babylon's statusline, as install writes it.
const WANTED: StatusLine = StatusLine {
    r#type: "command",
    command: MANAGED_STATUSLINE_COMMAND,
    refresh_interval: REFRESH_INTERVAL_SECONDS,
};

/// Whether a `statusLine` value is Babylon's: an object whose `command` is
/// exactly the managed statusline command.
fn is_babylons(value: &Value) -> bool {
    value.get("command").and_then(Value::as_str) == Some(MANAGED_STATUSLINE_COMMAND)
}

/// Babylon's statusline as the owner has it in `value`, with what it needs
/// put back: the type, and an interval where there is none. Every other
/// option stays, an interval of the owner's too.
fn completed(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(options) = value.as_object_mut() {
        options.insert("type".to_string(), Value::from(WANTED.r#type));
        options
            .entry("refreshInterval")
            .or_insert(Value::from(WANTED.refresh_interval));
    }
    value
}

/// The members of the settings object in `text`.
struct Located {
    root: Span,
    members: Vec<Member>,
}

impl Located {
    fn read(text: &str) -> Result<Located, String> {
        let root = json_edit::root(text).ok_or(LOST)?;
        if json_edit::kind(text, &root) != Some(b'{') {
            return Err("it does not hold a JSON object".to_string());
        }
        let members = json_edit::members(text, &root).ok_or(LOST)?;
        Ok(Located { root, members })
    }

    /// The position of the `statusLine` member. The last one counts when
    /// the key is written twice, as it does for Claude Code.
    fn setting(&self) -> Option<usize> {
        self.members.iter().rposition(|member| member.key == KEY)
    }

    /// The `statusLine` setting's value in `text`, parsed, and as spelled.
    fn value<'a>(&self, text: &'a str) -> Result<Option<(Value, &'a str)>, String> {
        let Some(index) = self.setting() else {
            return Ok(None);
        };
        let spelled = text.get(self.members[index].value.clone()).ok_or(LOST)?;
        let value = serde_json::from_str(spelled).map_err(|_| LOST.to_string())?;
        Ok(Some((value, spelled)))
    }

    fn spans(&self) -> Vec<Span> {
        self.members
            .iter()
            .map(|member| member.span.clone())
            .collect()
    }
}

/// What the statusline slot holds in the settings `text`.
fn slot(text: &str, located: &Located) -> Result<Slot, String> {
    let Some((value, spelled)) = located.value(text)? else {
        return Ok(Slot::Empty);
    };
    Ok(if is_babylons(&value) {
        Slot::Babylons {
            as_wanted: value == completed(&value),
        }
    } else {
        Slot::Other(spelled.to_string())
    })
}

/// Whether the settings `text` holds Babylon's statusline. Text that
/// cannot be read as settings holds none.
pub(super) fn is_registered(text: &str) -> bool {
    Located::read(text)
        .and_then(|located| slot(text, &located))
        .is_ok_and(|slot| matches!(slot, Slot::Babylons { .. }))
}

/// The text with `value`, which is JSON text, in place of the `statusLine`
/// setting's value. `None` when there is no such setting.
fn with_value(text: &str, located: &Located, value: &str) -> Option<String> {
    let index = located.setting()?;
    json_edit::replace(text, &located.members[index].value, value)
}

/// The text with Babylon's statusline in the `statusLine` setting, laid
/// out as the file lays out its other members.
fn with_babylons(text: &str, located: &Located) -> Option<String> {
    let unit = json_edit::indent_unit(text);
    match located.setting() {
        Some(index) => {
            let member = &located.members[index];
            let indent = json_edit::indentation(text, member.span.start);
            json_edit::replace(text, &member.value, &render(&WANTED, &unit, indent))
        }
        None => json_edit::append(text, &located.root, &located.spans(), &unit, |indent| {
            format!("{}: {}", Value::from(KEY), render(&WANTED, &unit, indent))
        }),
    }
}

/// The text with Babylon's statusline [`completed`] where it stands. Only
/// the options that are missing or wrong are written.
fn with_completed(text: &str, located: &Located, wanted: &Value) -> Option<String> {
    let mut text = text.to_string();
    let start = located.members[located.setting()?].value.start;
    for key in ["type", "refreshInterval"] {
        let wanted = wanted.get(key)?;
        // An edit moves the end of the value, never its start.
        let object = start..start + json_edit::root(text.get(start..)?)?.end;
        text = match json_edit::member(&text, &object, key)? {
            Lookup::Found(member) => {
                let spelled = text.get(member.value.clone())?;
                if serde_json::from_str::<Value>(spelled).ok()? == *wanted {
                    continue;
                }
                json_edit::replace(&text, &member.value, &wanted.to_string())?
            }
            Lookup::Absent => {
                let members = json_edit::members(&text, &object)?;
                let spans: Vec<Span> = members.into_iter().map(|member| member.span).collect();
                let unit = json_edit::indent_unit(&text);
                json_edit::append(&text, &object, &spans, &unit, |_| {
                    format!("{}: {wanted}", Value::from(key))
                })?
            }
        };
    }
    Some(text)
}

/// The text with no `statusLine` setting at all. Every member with the
/// key goes: taking out only the one that counts would bring an earlier
/// one back to life.
fn without_setting(text: &str) -> Result<String, String> {
    let mut text = text.to_string();
    for _ in 0..STEP_LIMIT {
        let located = Located::read(&text)?;
        let Some(index) = located.setting() else {
            return Ok(text);
        };
        text = json_edit::remove(&text, &located.root, &located.spans(), index).ok_or(LOST)?;
    }
    Err(LOST.to_string())
}

/// The second opinion on a planned edit of the setting, by parsing instead
/// of by position: `planned` must hold `expected` as its `statusLine`
/// (`None`: no such setting), and apart from that setting say exactly what
/// `original` says.
fn check(original: &str, planned: &str, expected: Option<&Value>) -> Result<(), String> {
    const UNSAFE: &str =
        "Babylon's edit of its `statusLine` did not pass its own check, so it was not changed";
    let parse = |text: &str| match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(settings)) => Ok(settings),
        _ => Err(UNSAFE.to_string()),
    };
    let mut before = parse(original)?;
    let mut after = parse(planned)?;
    let found = after.remove(KEY);
    before.remove(KEY);
    if found.as_ref() == expected && before == after {
        Ok(())
    } else {
        Err(UNSAFE.to_string())
    }
}

/// Plans the settings text after install: Babylon's statusline in the
/// setting, unless one that is not Babylon's is there and `replace` does
/// not allow replacing it.
pub(super) fn plan_install(original: &str, replace: bool) -> Result<Planned<OnInstall>, String> {
    let located = Located::read(original)?;
    let step = on_install(slot(original, &located)?, replace);
    let text = match step {
        OnInstall::Leave | OnInstall::Keep => original.to_string(),
        OnInstall::Rewrite => {
            let (value, _) = located.value(original)?.ok_or(LOST)?;
            let wanted = completed(&value);
            let text = with_completed(original, &located, &wanted).ok_or(LOST)?;
            check(original, &text, Some(&wanted))?;
            text
        }
        OnInstall::Take { .. } => {
            let text = with_babylons(original, &located).ok_or(LOST)?;
            check(original, &text, Some(&as_value(&WANTED)))?;
            text
        }
    };
    Ok(Planned { text, step })
}

/// Whether `text` can be put back as a `statusLine` value: it must be one
/// JSON value. Says what is wrong when it is not.
pub(super) fn check_restorable(text: &str) -> Result<(), String> {
    serde_json::from_str::<Value>(text)
        .map(drop)
        .map_err(|error| format!("is not valid JSON ({error})"))
}

/// Plans the settings text after uninstall. `saved` is the saved original,
/// which [`check_restorable`] has passed. Babylon's statusline gives way
/// to it, or is taken out when nothing is saved; a statusline that is not
/// Babylon's stays.
pub(super) fn plan_uninstall(
    original: &str,
    saved: Option<&str>,
) -> Result<Planned<OnUninstall>, String> {
    let located = Located::read(original)?;
    let step = on_uninstall(&slot(original, &located)?, saved);
    let text = match &step {
        OnUninstall::Leave => original.to_string(),
        OnUninstall::Restore(value) => {
            let expected: Value = serde_json::from_str(value).map_err(|_| LOST.to_string())?;
            let text = with_value(original, &located, value).ok_or(LOST)?;
            check(original, &text, Some(&expected))?;
            text
        }
        OnUninstall::Remove => {
            let text = without_setting(original)?;
            check(original, &text, None)?;
            text
        }
    };
    Ok(Planned { text, step })
}

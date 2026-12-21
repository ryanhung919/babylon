//! Babylon's managed hook entries in a file that holds a `hooks` object
//! (ADR 0008, ADR 0021): what Claude Code's settings and Codex's hooks file
//! agree on, written once for both.
//!
//! Both keep hooks as `hooks -> <event name> -> [group] -> hooks ->
//! [handler]`: each event has a list of groups, a group has an optional
//! `matcher` and a list of handlers, and a handler says what to run.
//! Babylon registers one handler per row of a provider's hook table, in a
//! group of its own, at the end of the event's list.
//!
//! A handler is Babylon's only if its `command` is exactly one of the
//! provider's owned strings ([`Owned`]). Nothing else marks it, so nothing
//! else is ever added, changed or removed here.
//!
//! The file is edited as text ([`crate::json_edit`]), one small splice at a
//! time, so every byte outside Babylon's entries stays as it was, and every
//! group that is not Babylon's keeps its place in its list. Before anything
//! is written the result is checked a second, independent way: it is
//! parsed, and with Babylon's entries taken out of both it must equal the
//! original. If the text surgery ever misjudged a file, the file is left
//! alone.
//!
//! A provider brings the rest ([`Entries`]): its hook table, its owned
//! strings, and where its file is.

use std::path::Path;

use serde_json::Value;

use super::protocol::Hook;
use crate::files::{self, Updated, when_whole};

mod inspect;
mod report;
mod text;

pub use inspect::{Finding, findings_in, inspect, is_other_form, other_forms_in, read_json};
pub use report::{other_form, problems};
pub use text::{LOST, as_value, plan_register, plan_unregister, render, wanted_group};

/// More splices than any real file needs; reaching it means the planner is
/// going round in circles, and the file is left alone.
pub const STEP_LIMIT: usize = 200;

/// Which handlers in a file are Babylon's (ADR 0008): those whose command
/// is exactly one of these strings.
pub struct Owned {
    /// The managed command string: what install writes.
    pub command: &'static str,
    /// The exact strings older releases wrote. A handler holding one is
    /// Babylon's, and is never what install leaves behind.
    pub former: &'static [&'static str],
}

impl Owned {
    /// Whether a handler that runs `command` is Babylon's.
    pub fn owns(&self, command: &str) -> bool {
        command == self.command || self.former.contains(&command)
    }

    /// Whether `handler` is Babylon's: an object whose `command` is
    /// exactly one of the owned strings.
    pub fn owns_handler(&self, handler: &Value) -> bool {
        handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| self.owns(command))
    }
}

/// One provider's managed hook entries: what is registered, and how a
/// handler is known to be Babylon's.
pub struct Entries {
    /// The provider's hook table: one managed hook entry per row.
    pub hooks: &'static [Hook],
    /// The command strings that make a handler Babylon's.
    pub owned: Owned,
    /// What the provider's file is called in a message, as in "cannot
    /// change the Claude Code settings".
    pub file: &'static str,
}

/// The text a missing file is treated as.
pub const EMPTY: &str = "{}\n";

/// What [`Entries::edit`] did to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edited {
    /// The file already held what the edit wants. Nothing was written.
    Unchanged,
    /// The file was replaced.
    Rewritten,
    /// There was no file, and one was made.
    Created,
}

impl Edited {
    /// Whether anything was written.
    pub fn is_change(self) -> bool {
        self != Edited::Unchanged
    }
}

/// Checks that what was read from a file is a whole JSON text, and returns
/// the text to start from. `None` is no file at all, which starts as `{}`.
///
/// A file that exists and is empty, blank or not JSON is never taken for
/// "no hooks": a program that writes the file in place empties it first,
/// so that is how the file looks for a moment while the owner's settings
/// are on their way back into it. The error says what was found;
/// [`when_whole`] decides how long to wait for better.
pub fn whole(bytes: Option<&[u8]>) -> Result<&str, String> {
    let Some(bytes) = bytes else {
        return Ok(EMPTY);
    };
    // A write cut off in the middle of a character is not UTF-8.
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_string())?;
    if text.trim().is_empty() {
        return Err("it is empty (if it is meant to be, put `{}` in it)".to_string());
    }
    serde_json::from_str::<Value>(text)
        .map_err(|error| format!("it is not valid JSON ({error})"))?;
    Ok(text)
}

/// A handler that has a command, found in a parsed file, with the event
/// and group it stands in.
pub struct FoundHandler<'a> {
    pub event: &'a str,
    pub group: &'a Value,
    pub handler: &'a Value,
    pub command: &'a str,
    /// Where the group stands in its event's list, counted from zero.
    pub group_index: usize,
    /// Where the handler stands in its group's `hooks`, counted from zero.
    /// Every member of the list counts, with a command or without.
    pub handler_index: usize,
}

impl FoundHandler<'_> {
    /// Whether this handler is written as `wanted`, a managed hook entry's
    /// group, says: the same matcher and the same handler, and, alone in
    /// its group, the whole group is Babylon's and must equal `wanted`.
    pub fn is_written_as(&self, wanted: &Value) -> bool {
        let alone = self
            .group
            .get("hooks")
            .and_then(Value::as_array)
            .is_some_and(|handlers| handlers.len() == 1);
        self.group.get("matcher") == wanted.get("matcher")
            && Some(self.handler) == wanted.get("hooks").and_then(|hooks| hooks.get(0))
            && (!alone || self.group == wanted)
    }
}

/// Every handler in a parsed file that has a command, in the order
/// written.
pub fn handlers(file: &Value) -> Vec<FoundHandler<'_>> {
    let mut found = Vec::new();
    let events = file.get("hooks").and_then(Value::as_object);
    for (event, groups) in events.into_iter().flatten() {
        for (group_index, group) in groups.as_array().into_iter().flatten().enumerate() {
            let handlers = group.get("hooks").and_then(Value::as_array);
            for (handler_index, handler) in handlers.into_iter().flatten().enumerate() {
                if let Some(command) = handler.get("command").and_then(Value::as_str) {
                    found.push(FoundHandler {
                        event,
                        group,
                        handler,
                        command,
                        group_index,
                        handler_index,
                    });
                }
            }
        }
    }
    found
}

/// Every handler of Babylon's in a parsed file, in the order written.
fn managed_in<'a>(file: &'a Value, owned: &Owned) -> Vec<FoundHandler<'a>> {
    handlers(file)
        .into_iter()
        .filter(|found| owned.owns(found.command))
        .collect()
}

/// A parsed file with every handler of Babylon's taken out, and with them
/// every group, event and `hooks` left empty.
fn stripped(mut file: Value, owned: &Owned) -> Value {
    let Some(root) = file.as_object_mut() else {
        return file;
    };
    if let Some(events) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for groups in events.values_mut().filter_map(Value::as_array_mut) {
            for group in groups.iter_mut() {
                if let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                    handlers.retain(|handler| !owned.owns_handler(handler));
                }
            }
            groups.retain(|group| {
                group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .is_none_or(|handlers| !handlers.is_empty())
            });
        }
        events.retain(|_, groups| groups.as_array().is_none_or(|groups| !groups.is_empty()));
        if events.is_empty() {
            root.remove("hooks");
        }
    }
    file
}

/// The second opinion on a planned edit, by parsing instead of by position:
/// apart from Babylon's handlers, `planned` must say exactly what
/// `original` says, and its handlers of Babylon's must be exactly the hook
/// table's, each running the managed command string (`registered`), or
/// none. A handler left running a former command fails it.
fn check(original: &str, planned: &str, entries: &Entries, registered: bool) -> Result<(), String> {
    const UNSAFE: &str = "Babylon's edit of it did not pass its own check, so it was not changed";
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|_| UNSAFE.to_string());
    let before = parse(original)?;
    let after = parse(planned)?;
    let owned = &entries.owned;
    let found = managed_in(&after, owned);
    let as_wanted = if registered {
        found.len() == entries.hooks.len()
            && entries.hooks.iter().all(|hook| {
                let wanted = as_value(&wanted_group(hook, owned.command));
                found
                    .iter()
                    .any(|found| found.event == hook.event && found.is_written_as(&wanted))
            })
    } else {
        found.is_empty()
    };
    if as_wanted && stripped(before, owned) == stripped(after, owned) {
        Ok(())
    } else {
        Err(UNSAFE.to_string())
    }
}

impl Entries {
    /// Says which file a problem is about.
    fn about(&self, path: &Path, problem: String) -> String {
        format!("cannot change {} {}: {problem}", self.file, path.display())
    }

    /// Checks, without changing anything, that the file at `path` could be
    /// edited into what `plan` makes of it, and returns its text as it is
    /// now (`{}` when there is no file). A file that is not whole JSON is
    /// waited for, as an edit would, and then refused; so is a file that
    /// the plan would change and that cannot be written, or whose folder
    /// takes no new file ([`files::check_folder_writable`]).
    pub fn editable(
        &self,
        path: &Path,
        plan: impl Fn(&str) -> Result<String, String>,
    ) -> Result<String, String> {
        when_whole(|not_whole| {
            let target = files::follow_symlinks(path)?;
            let seen = files::read(&target)?;
            let original =
                whole(seen.as_deref()).inspect_err(|_| not_whole.saw(seen.as_deref()))?;
            let planned = plan(original)?;
            let rewritten = match seen.as_deref() {
                Some(bytes) => bytes != planned.as_bytes(),
                // A missing file is not created just to hold `{}`.
                None => planned != EMPTY,
            };
            if rewritten {
                if seen.is_some() {
                    files::check_writable(&target)?;
                }
                // The one folder that need not be there yet is the
                // provider's own, on a machine it has never run on, where
                // install makes it.
                let made_by_install =
                    target == path && path.parent().is_some_and(|folder| !folder.exists());
                if !made_by_install {
                    files::check_folder_writable(&target)?;
                }
            }
            Ok(original.to_string())
        })
        .map_err(|problem| self.about(path, problem))
    }

    /// Edits the file at `path` into what `plan` makes of its text, keeping
    /// the file as it was in `backup`, and says what that did. `plan` runs
    /// again whenever the file was not whole or changed underneath the
    /// edit. The caller holds Babylon's lock.
    pub fn edit(
        &self,
        path: &Path,
        backup: &Path,
        mut plan: impl FnMut(&str) -> Result<String, String>,
    ) -> Result<Edited, String> {
        // Whether the last look found no file: the look whose plan was
        // written.
        let mut missing = false;
        let updated = when_whole(|not_whole| {
            files::update(path, backup, |bytes| {
                // An error here stops `update` before it writes anything,
                // so a file that is not whole never reaches the backup.
                let original = whole(bytes).inspect_err(|_| not_whole.saw(bytes))?;
                let planned = plan(original)?;
                missing = bytes.is_none();
                // A missing file is not created just to hold `{}`.
                let unchanged = missing && planned == EMPTY;
                Ok((!unchanged).then_some(planned))
            })
        })
        .map_err(|problem| self.about(path, problem))?;
        Ok(match updated {
            Updated::Unchanged => Edited::Unchanged,
            Updated::Rewritten if missing => Edited::Created,
            Updated::Rewritten => Edited::Rewritten,
        })
    }

    /// The events that have a managed hook entry in the file at `path`, in
    /// the order written. Empty when the file is missing or cannot be read
    /// as JSON: that is someone else's problem to report.
    pub fn registered_events(&self, path: &Path) -> Vec<String> {
        let Ok(Some(bytes)) = files::read(path) else {
            return Vec::new();
        };
        let Ok(file) = serde_json::from_slice::<Value>(&bytes) else {
            return Vec::new();
        };
        self.events_in(&file)
    }

    /// The events that have a managed hook entry in a parsed file, each
    /// once, in the order written.
    pub fn events_in(&self, file: &Value) -> Vec<String> {
        let mut events: Vec<String> = Vec::new();
        for found in managed_in(file, &self.owned) {
            if !events.iter().any(|known| known == found.event) {
                events.push(found.event.to_string());
            }
        }
        events
    }
}

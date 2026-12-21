//! Babylon's managed hook entries and its statusline in Claude Code's
//! settings (ADR 0008).
//!
//! Claude Code keeps hooks in a settings file as
//! `hooks -> <event name> -> [group] -> hooks -> [handler]`: each event has
//! a list of groups, a group has an optional `matcher` and a list of
//! handlers, and a handler says what to run. Babylon registers one handler
//! per row of the hook table, in a group of its own.
//!
//! A handler is Babylon's only if its `command` is exactly the managed
//! command string, or exactly the one the next release writes
//! ([`NAMED_COMMAND`]). Nothing else marks it, so nothing else is ever
//! added, changed or removed here. The statusline is the `statusLine` setting of
//! the user-level file, which has rules of its own (see `statusline`).
//!
//! The file is edited as text ([`crate::json_edit`]), one small splice at a
//! time, so every byte outside Babylon's entries stays as it was. Before
//! anything is written the result is checked a second, independent way: it
//! is parsed, and with Babylon's entries taken out of both it must equal
//! the original. If the text surgery ever misjudged a file, the file is
//! left alone.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::registration::{Elsewhere, Registered, Unregistered};
use super::HOOKS;
use crate::files::{self, Updated, when_whole};
use crate::statusline_slot::{OnInstall, OnUninstall, SavedOriginal, StatuslineSlot};

mod inspect;
mod statusline;
mod text;

pub use inspect::{Finding, inspect_elsewhere, inspect_user, other_forms};
use text::{as_value, plan_register, plan_unregister, wanted_group};

/// The user-level settings file's path inside the home directory.
const USER_SETTINGS: &str = ".claude/settings.json";

/// The settings files Claude Code also reads in a project folder.
const PROJECT_SETTINGS: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];

/// More splices than any real file needs; reaching it means the planner is
/// going round in circles, and the file is left alone.
const STEP_LIMIT: usize = 200;

/// The user-level settings file.
pub fn user_settings(home: &Path) -> PathBuf {
    home.join(USER_SETTINGS)
}

/// The managed command string: the one command every managed hook entry
/// runs, through the stable symlink. It is the same text on every machine.
///
/// Claude Code hands a hook command to a shell (`sh -c`), and a shell reads
/// a leading `~` as the home directory. The home directory's own path is
/// therefore never written into the settings: they stay right when the
/// home directory is renamed or the file is copied to another machine, and
/// a space in that path cannot split the command, because the shell keeps
/// what it puts in place of `~` as one word.
pub const MANAGED_COMMAND: &str = "~/.local/bin/babylon hook";

/// The managed command string the next release writes, which names its
/// provider (ADR 0021). This release already answers it, and owns it: it
/// is a second exact string that makes a handler Babylon's. Install
/// rewrites it to [`MANAGED_COMMAND`] where it stands and uninstall
/// removes it.
///
/// A managed command string changes over two releases, and this is the
/// first of the two. Rollback moves the symlinks and leaves the settings
/// alone (ADR 0008), so after a rollback from the next release this one
/// runs over settings that hold the named string. If it did not own it,
/// its uninstall would remove the program and leave the entries, and
/// Claude Code would then block every tool call.
///
/// It is matched whole, like the managed command string, never as the
/// start of a longer command (ADR 0008).
pub const NAMED_COMMAND: &str = "~/.local/bin/babylon hook claude";

/// Which handlers in a settings file are Babylon's (ADR 0008): those whose
/// command is exactly one of these strings.
pub(super) struct Owned {
    /// The managed command string: what install writes.
    pub(super) command: &'static str,
    /// The exact strings other releases write. A handler holding one is
    /// Babylon's, and is never what install leaves behind.
    pub(super) others: &'static [&'static str],
}

/// The handlers that are Babylon's in Claude Code's settings.
const OWNED: Owned = Owned {
    command: MANAGED_COMMAND,
    others: &[NAMED_COMMAND],
};

impl Owned {
    /// Whether a handler that runs `command` is Babylon's.
    fn owns(&self, command: &str) -> bool {
        command == self.command || self.others.contains(&command)
    }

    /// Whether `handler` is Babylon's: an object whose `command` is
    /// exactly one of the owned strings.
    fn owns_handler(&self, handler: &Value) -> bool {
        handler
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|command| self.owns(command))
    }
}

/// The text a missing settings file is treated as.
const EMPTY: &str = "{}\n";

/// Checks that what was read from a settings file is a whole JSON text, and
/// returns the text to start from. `None` is no file at all, which starts
/// as `{}`.
///
/// A file that exists and is empty, blank or not JSON is never taken for
/// "no settings": a program that writes the file in place empties it first,
/// so that is how the file looks for a moment while the owner's settings
/// are on their way back into it. The error says what was found;
/// [`when_whole`] decides how long to wait for better.
fn whole(bytes: Option<&[u8]>) -> Result<&str, String> {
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

/// A handler that has a command, found in parsed settings, with the event
/// and group it stands in.
struct FoundHandler<'a> {
    event: &'a str,
    group: &'a Value,
    handler: &'a Value,
    command: &'a str,
}

impl FoundHandler<'_> {
    /// Whether this handler is written as `wanted`, a managed hook entry's
    /// group, says: the same matcher and the same handler, and, alone in
    /// its group, the whole group is Babylon's and must equal `wanted`.
    fn is_written_as(&self, wanted: &Value) -> bool {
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

/// Every handler in parsed settings that has a command, in the order
/// written.
fn handlers(settings: &Value) -> Vec<FoundHandler<'_>> {
    let mut found = Vec::new();
    let events = settings.get("hooks").and_then(Value::as_object);
    for (event, groups) in events.into_iter().flatten() {
        for group in groups.as_array().into_iter().flatten() {
            let handlers = group.get("hooks").and_then(Value::as_array);
            for handler in handlers.into_iter().flatten() {
                if let Some(command) = handler.get("command").and_then(Value::as_str) {
                    found.push(FoundHandler {
                        event,
                        group,
                        handler,
                        command,
                    });
                }
            }
        }
    }
    found
}

/// Every handler of Babylon's in parsed settings, in the order written.
fn managed_in<'a>(settings: &'a Value, owned: &Owned) -> Vec<FoundHandler<'a>> {
    handlers(settings)
        .into_iter()
        .filter(|found| owned.owns(found.command))
        .collect()
}

/// Parsed settings with every handler of Babylon's taken out, and with
/// them every group, event and `hooks` left empty.
fn stripped(mut settings: Value, owned: &Owned) -> Value {
    let Some(root) = settings.as_object_mut() else {
        return settings;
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
    settings
}

/// The second opinion on a planned edit, by parsing instead of by position:
/// apart from Babylon's handlers, `planned` must say exactly what
/// `original` says, and its handlers of Babylon's must be exactly the hook
/// table's, each running the managed command string (`registered`), or
/// none. A handler left running another of the owned strings fails it.
fn check(original: &str, planned: &str, owned: &Owned, registered: bool) -> Result<(), String> {
    const UNSAFE: &str = "Babylon's edit of it did not pass its own check, so it was not changed";
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|_| UNSAFE.to_string());
    let before = parse(original)?;
    let after = parse(planned)?;
    let found = managed_in(&after, owned);
    let as_wanted = if registered {
        found.len() == HOOKS.len()
            && HOOKS.iter().all(|hook| {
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

/// Says which file a problem is about.
fn about(path: &Path, problem: String) -> String {
    format!(
        "cannot change the Claude Code settings {}: {problem}",
        path.display()
    )
}

/// The user-level settings text after install: the managed hook entries
/// registered, then the statusline. Also returns how many surplus hook
/// entries went and what was decided about the statusline.
fn plan_registered(original: &str, replace: bool) -> Result<(String, usize, OnInstall), String> {
    let hooks = plan_register(original, &OWNED)?;
    let planned = statusline::plan_install(&hooks.text, replace)?;
    Ok((planned.text, hooks.duplicates, planned.step))
}

/// The user-level settings text after uninstall: every managed hook entry
/// out, then the statusline restored or taken out if it is Babylon's.
/// `saved` is the saved original, if a usable one exists.
fn plan_unregistered(original: &str, saved: Option<&str>) -> Result<(String, OnUninstall), String> {
    let hooks = plan_unregister(original, &OWNED)?;
    let planned = statusline::plan_uninstall(&hooks.text, saved)?;
    Ok((planned.text, planned.step))
}

/// Checks, without changing anything, that [`register`] would be able to
/// edit the user-level settings and to save the statusline it replaces.
pub fn check_registrable(home: &Path, slot: &StatuslineSlot) -> Result<(), String> {
    let path = user_settings(home);
    editable(&path, |original| {
        let (text, _, step) = plan_registered(original, slot.replace)?;
        slot.saved.check_can_follow(&step)?;
        Ok(text)
    })
    .map(drop)
}

/// Merges the managed hook entries and Babylon's statusline into the
/// user-level settings, in one rewrite. `backup` receives the settings as
/// they were, if they are rewritten. The caller holds Babylon's lock.
///
/// A statusline that is replaced is saved first, in `slot.saved`: if that
/// fails, the settings are not written.
pub fn register(home: &Path, backup: &Path, slot: &StatuslineSlot) -> Result<Registered, String> {
    let path = user_settings(home);
    // A first install on a machine where Claude Code has never run.
    if let Some(folder) = path.parent()
        && fs::symlink_metadata(&path).is_err()
    {
        files::create_folder(folder, 0o755)?;
    }
    let mut duplicates = 0;
    let mut decided = OnInstall::Leave;
    // `edit` may plan more than once, when another program changes the
    // file meanwhile.
    let rewritten = edit(&path, backup, |original| {
        let (text, surplus, step) = plan_registered(original, slot.replace)?;
        slot.saved.follow(&step)?;
        duplicates = surplus;
        decided = step;
        Ok(text)
    })?;
    Ok(Registered {
        rewritten,
        duplicates,
        statusline: decided,
    })
}

/// Removes every managed hook entry from the user-level settings, and
/// Babylon's statusline if it is still there: the original saved in
/// `saved` goes back in its place. The saved original is then forgotten,
/// whatever was decided ([`SavedOriginal::settle`]).
///
/// A saved original that cannot be read does not stop this. Uninstall is
/// how a broken Babylon is taken off a machine, so Babylon's statusline is
/// then taken out with nothing in its place, and the outcome says why.
pub fn unregister(
    home: &Path,
    backup: &Path,
    saved: &SavedOriginal,
) -> Result<Unregistered, String> {
    let restorable = saved.to_restore(statusline::check_restorable);
    let mut decided = OnUninstall::Leave;
    edit(&user_settings(home), backup, |settings| {
        let (text, step) = plan_unregistered(settings, restorable.original())?;
        decided = step;
        Ok(text)
    })?;
    Ok(Unregistered {
        original: saved.settle(restorable, &decided),
        statusline: decided,
        unsearched: None,
        foreign_entry: None,
    })
}

/// Removes every managed hook entry from the settings file at `path`, one
/// that [`removable_elsewhere`] found, with the same edit and the same
/// check as [`unregister`] makes for them, and says whether the file was
/// rewritten. `backup` receives the file as it was. The caller holds
/// Babylon's lock.
///
/// A project's `statusLine` is not touched: Babylon registers its
/// statusline in the user-level settings only.
pub fn unregister_at(path: &Path, backup: &Path) -> Result<bool, String> {
    edit(path, backup, |original| {
        plan_unregister(original, &OWNED).map(|plan| plan.text)
    })
}

/// Checks, without changing anything, that [`unregister`] would be able to
/// edit the user-level settings.
pub fn check_unregistrable(home: &Path, saved: &SavedOriginal) -> Result<(), String> {
    let restorable = saved.to_restore(statusline::check_restorable);
    editable(&user_settings(home), |settings| {
        plan_unregistered(settings, restorable.original()).map(|(text, _)| text)
    })
    .map(drop)
}

/// Checks, without changing anything, that every managed hook entry could
/// be taken out of the settings file at `path`, and returns the events
/// that have one: none when there is no file, or nothing of Babylon's in
/// it.
///
/// A file that is not whole JSON is waited for, as an edit would, and then
/// refused: it may be on its way to holding an entry, so it is never taken
/// for a file without one.
fn removable_at(path: &Path) -> Result<Vec<String>, String> {
    let original = editable(path, |original| {
        plan_unregister(original, &OWNED).map(|plan| plan.text)
    })?;
    // `editable` has parsed this text once already.
    let settings = serde_json::from_str::<Value>(&original).unwrap_or(Value::Null);
    Ok(events_in(&settings))
}

/// Checks, without changing anything, that the settings file at `path`
/// could be edited into what `plan` makes of it, and returns its text as
/// it is now (`{}` when there is no file). A file that is not whole JSON
/// is waited for, as an edit would, and then refused; so is a file that
/// the plan would change and that cannot be written, or whose folder
/// takes no new file ([`files::check_folder_writable`]).
fn editable(path: &Path, plan: impl Fn(&str) -> Result<String, String>) -> Result<String, String> {
    when_whole(|not_whole| {
        let target = files::follow_symlinks(path)?;
        let seen = files::read(&target)?;
        let original = whole(seen.as_deref()).inspect_err(|_| not_whole.saw(seen.as_deref()))?;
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
            // The one folder that need not be there yet is Claude Code's
            // own, on a machine it has never run on: install makes it.
            let made_by_install =
                target == path && path.parent().is_some_and(|folder| !folder.exists());
            if !made_by_install {
                files::check_folder_writable(&target)?;
            }
        }
        Ok(original.to_string())
    })
    .map_err(|problem| about(path, problem))
}

/// Edits the settings file at `path` into what `plan` makes of its text,
/// keeping the file as it was in `backup`. Returns whether the file was
/// rewritten. `plan` runs again whenever the file was not whole or changed
/// underneath the edit.
fn edit(
    path: &Path,
    backup: &Path,
    mut plan: impl FnMut(&str) -> Result<String, String>,
) -> Result<bool, String> {
    let updated = when_whole(|not_whole| {
        files::update(path, backup, |bytes| {
            // An error here stops `update` before it writes anything, so a
            // file that is not whole never reaches the backup.
            let original = whole(bytes).inspect_err(|_| not_whole.saw(bytes))?;
            let planned = plan(original)?;
            // A missing file is not created just to hold `{}`.
            let unchanged = bytes.is_none() && planned == EMPTY;
            Ok((!unchanged).then_some(planned))
        })
    })
    .map_err(|problem| about(path, problem))?;
    Ok(updated == Updated::Rewritten)
}

/// Whether the user-level settings hold Babylon's statusline. A file that
/// is missing or cannot be read as settings holds none.
pub fn statusline_registered(home: &Path) -> bool {
    files::read(&user_settings(home))
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| statusline::is_registered(&text))
}

/// What install, without `--replace-statusline`, would do with the
/// `statusLine` of the user-level settings: what `babylon doctor` reports.
/// Only reads. `Ok(None)` when the file cannot be read as JSON at all,
/// which the hooks check reports; a missing file holds no statusline.
pub fn statusline_on_install(home: &Path) -> Result<Option<OnInstall>, String> {
    let Ok(bytes) = files::read(&user_settings(home)) else {
        return Ok(None);
    };
    let Ok(text) = whole(bytes.as_deref()) else {
        return Ok(None);
    };
    statusline::plan_install(text, false).map(|planned| Some(planned.step))
}

/// The events that have a managed hook entry in the settings file at
/// `path`, in the order written. Empty when the file is missing or cannot
/// be read as settings: that is someone else's problem to report.
pub fn registered_events(path: &Path) -> Vec<String> {
    let Ok(Some(bytes)) = files::read(path) else {
        return Vec::new();
    };
    let Ok(settings) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    events_in(&settings)
}

/// The events that have a managed hook entry in parsed settings, each
/// once, in the order written.
fn events_in(settings: &Value) -> Vec<String> {
    let mut events: Vec<String> = Vec::new();
    for found in managed_in(settings, &OWNED) {
        if !events.iter().any(|known| known == found.event) {
            events.push(found.event.to_string());
        }
    }
    events
}

/// Looks for managed hook entries in the settings files Claude Code reads
/// from each of `folders` (a project's shared and local settings). Claude
/// Code merges those with the user-level file, so an entry there is a
/// second registration of the same hook.
pub fn registered_elsewhere(home: &Path, folders: &[PathBuf]) -> Vec<Elsewhere> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let events = registered_events(&path);
        if !events.is_empty() {
            found.push(Elsewhere { path, events });
        }
    }
    found
}

/// The project settings files in `folders` that hold a managed hook entry,
/// for `babylon uninstall`, which takes the entries out: a handler whose
/// command is exactly the managed one, or the named one, is Babylon's
/// wherever it stands (ADR 0008).
///
/// Unlike [`registered_elsewhere`] this never guesses. A file that cannot
/// be read as settings, or could not be edited safely, is an error naming
/// it, and the caller changes nothing.
pub fn removable_elsewhere(home: &Path, folders: &[PathBuf]) -> Result<Vec<Elsewhere>, String> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let events = removable_at(&path)?;
        if !events.is_empty() {
            found.push(Elsewhere { path, events });
        }
    }
    Ok(found)
}

/// Every project settings file in `folders` that exists, each once, leaving
/// out the user-level file: a session started in the home directory reads
/// that as its project file too, which is one registration, not two.
fn project_files(home: &Path, folders: &[PathBuf]) -> Vec<PathBuf> {
    let user = fs::canonicalize(user_settings(home)).ok();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut found = Vec::new();
    for folder in folders {
        for name in PROJECT_SETTINGS {
            let path = folder.join(name);
            let Ok(real) = fs::canonicalize(&path) else {
                continue;
            };
            if Some(&real) == user.as_ref() || seen.contains(&real) {
                continue;
            }
            seen.push(real);
            found.push(path);
        }
    }
    found
}

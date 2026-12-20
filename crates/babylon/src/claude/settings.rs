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
//! command string. Nothing else marks it, so nothing else is ever added,
//! changed or removed here. The statusline is the `statusLine` setting of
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
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::HOOKS;
use crate::files::{self, Updated};
use crate::statusline_slot::{OnInstall, OnUninstall, SavedOriginal};

mod inspect;
mod statusline;
mod text;

pub use inspect::{Finding, inspect_elsewhere, inspect_user, other_forms};
use text::{as_value, is_managed, plan_register, plan_unregister, wanted_group};

/// The user-level settings file's path inside the home directory.
const USER_SETTINGS: &str = ".claude/settings.json";

/// The settings files Claude Code also reads in a project folder.
const PROJECT_SETTINGS: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];

/// More splices than any real file needs; reaching it means the planner is
/// going round in circles, and the file is left alone.
const STEP_LIMIT: usize = 200;

/// How long Babylon keeps re-reading a settings file that is not whole
/// before it refuses to touch it. A program that writes the file in place
/// leaves it empty, or cut off, for a few milliseconds.
const SETTLE_WAIT: Duration = Duration::from_secs(1);

/// The pause between two of those reads.
const SETTLE_RETRY: Duration = Duration::from_millis(25);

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

/// Filled in by an attempt of [`when_whole`] that found the settings file
/// not whole.
#[derive(Default)]
pub(crate) struct NotWhole {
    /// What the file held.
    seen: Option<Vec<u8>>,
}

impl NotWhole {
    /// Records that the file held `bytes` and was not whole.
    pub(crate) fn saw(&mut self, bytes: Option<&[u8]>) {
        self.seen = Some(bytes.unwrap_or_default().to_vec());
    }
}

/// Runs `attempt`, and runs it again for as long as it reports that the
/// settings file it read was not whole, up to [`SETTLE_WAIT`]. `attempt`
/// reports that by calling [`NotWhole::saw`] before it returns its error.
///
/// When the wait runs out, the error says which it was. A file that
/// changed meanwhile, or is empty as a program writing in place leaves
/// it, may be another program's write in progress. A file that held the
/// same text all along is damaged: no write is going to finish it.
pub(crate) fn when_whole<T>(
    mut attempt: impl FnMut(&mut NotWhole) -> Result<T, String>,
) -> Result<T, String> {
    let started = Instant::now();
    let mut first: Option<Vec<u8>> = None;
    let mut changed = false;
    loop {
        let mut not_whole = NotWhole::default();
        let result = attempt(&mut not_whole);
        let Err(problem) = result else {
            return result;
        };
        let Some(seen) = not_whole.seen else {
            return Err(problem);
        };
        let first = first.get_or_insert_with(|| seen.clone());
        changed |= *first != seen;
        if started.elapsed() >= SETTLE_WAIT {
            let blank = std::str::from_utf8(&seen).is_ok_and(|text| text.trim().is_empty());
            return Err(if changed || blank {
                format!(
                    "{problem}; a file looks like that while another program is writing it, \
                     and it was still not whole a second later, so it was left as it is"
                )
            } else {
                format!(
                    "{problem}; it was still the same a second later, so it is not a write in \
                     progress but a damaged file, and it was left as it is"
                )
            });
        }
        thread::sleep(SETTLE_RETRY);
    }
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

/// Every managed handler in parsed settings, in the order written.
fn managed_in<'a>(settings: &'a Value, command: &str) -> Vec<FoundHandler<'a>> {
    handlers(settings)
        .into_iter()
        .filter(|found| found.command == command)
        .collect()
}

/// Parsed settings with every managed handler taken out, and with them
/// every group, event and `hooks` left empty.
fn stripped(mut settings: Value, command: &str) -> Value {
    let Some(root) = settings.as_object_mut() else {
        return settings;
    };
    if let Some(events) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for groups in events.values_mut().filter_map(Value::as_array_mut) {
            for group in groups.iter_mut() {
                if let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                    handlers.retain(|handler| !is_managed(handler, command));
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
/// apart from managed hook entries, `planned` must say exactly what
/// `original` says, and its managed hook entries must be exactly the hook
/// table's (`registered`) or none.
fn check(original: &str, planned: &str, command: &str, registered: bool) -> Result<(), String> {
    const UNSAFE: &str = "Babylon's edit of it did not pass its own check, so it was not changed";
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|_| UNSAFE.to_string());
    let before = parse(original)?;
    let after = parse(planned)?;
    let found = managed_in(&after, command);
    let as_wanted = if registered {
        found.len() == HOOKS.len()
            && HOOKS.iter().all(|hook| {
                let wanted = as_value(&wanted_group(hook, command));
                found
                    .iter()
                    .any(|found| found.event == hook.event && found.is_written_as(&wanted))
            })
    } else {
        found.is_empty()
    };
    if as_wanted && stripped(before, command) == stripped(after, command) {
        Ok(())
    } else {
        Err(UNSAFE.to_string())
    }
}

/// What taking the managed hook entries out of a settings file did.
pub struct Outcome {
    /// Whether the settings file was rewritten.
    pub rewritten: bool,
}

/// What [`register`] did.
pub struct Registered {
    /// Whether the settings file was rewritten.
    pub rewritten: bool,
    /// How many surplus copies of a managed hook entry were taken out of
    /// the file.
    pub duplicates: usize,
    /// What was done about the statusline.
    pub statusline: OnInstall,
}

/// What [`unregister`] did.
pub struct Unregistered {
    /// What was done about the statusline.
    pub statusline: OnUninstall,
    /// Why the saved original could not be put back, when Babylon's
    /// statusline was taken out with nothing in its place because of it.
    pub original_lost: Option<String>,
    /// Why the saved original, now back in the settings, could not be
    /// removed from where it was kept.
    pub original_left: Option<String>,
}

/// How install treats the statusline slot of the user-level settings.
pub struct StatuslineSlot<'a> {
    /// Whether the owner authorized replacing a statusline that is not
    /// Babylon's (`--replace-statusline`).
    pub replace: bool,
    /// Where the statusline Babylon replaces is kept.
    pub saved: &'a SavedOriginal,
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
    let hooks = plan_register(original, MANAGED_COMMAND)?;
    let planned = statusline::plan_install(&hooks.text, replace)?;
    Ok((planned.text, hooks.duplicates, planned.step))
}

/// The user-level settings text after uninstall: every managed hook entry
/// out, then the statusline restored or taken out if it is Babylon's.
/// `saved` is the saved original, if a usable one exists.
fn plan_unregistered(original: &str, saved: Option<&str>) -> Result<(String, OnUninstall), String> {
    let hooks = plan_unregister(original, MANAGED_COMMAND)?;
    let planned = statusline::plan_uninstall(&hooks.text, saved)?;
    Ok((planned.text, planned.step))
}

/// Checks, without changing anything, that [`register`] would be able to
/// edit the user-level settings. `replace` is as in [`StatuslineSlot`].
pub fn check_registrable(home: &Path, replace: bool) -> Result<(), String> {
    let path = user_settings(home);
    editable(&path, |original| {
        plan_registered(original, replace).map(|(text, ..)| text)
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
    // file meanwhile. Each time the saved original follows what that plan
    // replaces, so it is always the statusline the rewrite took out.
    let rewritten = edit(&path, backup, |original| {
        let (text, surplus, step) = plan_registered(original, slot.replace)?;
        if let OnInstall::Take { original } = &step {
            slot.saved.set(original.as_deref())?;
        }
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

/// The saved original if it can be put back into the settings, or why it
/// cannot.
fn restorable(saved: &SavedOriginal) -> Result<Option<String>, String> {
    let Some(text) = saved.read()? else {
        return Ok(None);
    };
    statusline::check_restorable(&text)
        .map_err(|problem| format!("{} {problem}", saved.path().display()))?;
    Ok(Some(text))
}

/// Removes every managed hook entry from the user-level settings, and
/// Babylon's statusline if it is still there: the original saved in
/// `saved` goes back in its place, and is then forgotten.
///
/// A saved original that cannot be read does not stop this. Uninstall is
/// how a broken Babylon is taken off a machine, so Babylon's statusline is
/// then taken out with nothing in its place, and the outcome says why.
pub fn unregister(
    home: &Path,
    backup: &Path,
    saved: &SavedOriginal,
) -> Result<Unregistered, String> {
    let (original, unusable) = match restorable(saved) {
        Ok(original) => (original, None),
        Err(problem) => (None, Some(problem)),
    };
    let mut decided = OnUninstall::Leave;
    edit(&user_settings(home), backup, |settings| {
        let (text, step) = plan_unregistered(settings, original.as_deref())?;
        decided = step;
        Ok(text)
    })?;
    // Only now that the original is back in the settings. A run killed
    // before this line leaves it in both places.
    let original_left = match &decided {
        OnUninstall::Restore(_) => saved.forget().err(),
        OnUninstall::Leave | OnUninstall::Remove => None,
    };
    Ok(Unregistered {
        original_lost: unusable.filter(|_| decided == OnUninstall::Remove),
        original_left,
        statusline: decided,
    })
}

/// Removes every managed hook entry from the settings file at `path`, one
/// that [`removable_elsewhere`] found, with the same edit and the same
/// check as [`unregister`] makes for them. `backup` receives the file as it
/// was. The caller holds Babylon's lock.
///
/// A project's `statusLine` is not touched: Babylon registers its
/// statusline in the user-level settings only.
pub fn unregister_at(path: &Path, backup: &Path) -> Result<Outcome, String> {
    let rewritten = edit(path, backup, |original| {
        plan_unregister(original, MANAGED_COMMAND).map(|plan| plan.text)
    })?;
    Ok(Outcome { rewritten })
}

/// Checks, without changing anything, that [`unregister`] would be able to
/// edit the user-level settings.
pub fn check_unregistrable(home: &Path, saved: &SavedOriginal) -> Result<(), String> {
    let original = restorable(saved).unwrap_or(None);
    editable(&user_settings(home), |settings| {
        plan_unregistered(settings, original.as_deref()).map(|(text, _)| text)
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
        plan_unregister(original, MANAGED_COMMAND).map(|plan| plan.text)
    })?;
    // `editable` has parsed this text once already.
    let settings = serde_json::from_str::<Value>(&original).unwrap_or(Value::Null);
    Ok(events_in(&settings))
}

/// Checks, without changing anything, that the settings file at `path`
/// could be edited into what `plan` makes of it, and returns its text as
/// it is now (`{}` when there is no file). A file that is not whole JSON
/// is waited for, as an edit would, and then refused; so is a read-only
/// file that the plan would change.
fn editable(path: &Path, plan: impl Fn(&str) -> Result<String, String>) -> Result<String, String> {
    when_whole(|not_whole| {
        let target = files::follow_symlinks(path)?;
        let seen = files::read(&target)?;
        let original = whole(seen.as_deref()).inspect_err(|_| not_whole.saw(seen.as_deref()))?;
        let planned = plan(original)?;
        if seen
            .as_deref()
            .is_some_and(|bytes| bytes != planned.as_bytes())
        {
            files::check_writable(&target)?;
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
    for found in managed_in(settings, MANAGED_COMMAND) {
        if !events.iter().any(|known| known == found.event) {
            events.push(found.event.to_string());
        }
    }
    events
}

/// A settings file other than the user-level one that holds a managed hook
/// entry.
pub struct Elsewhere {
    pub path: PathBuf,
    pub events: Vec<String>,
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
/// command is exactly the managed one is Babylon's wherever it stands
/// (ADR 0008).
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that is not whole and changes while Babylon waits may be
    /// another program's write in progress, so the refusal says so.
    #[test]
    fn a_file_that_keeps_changing_but_never_becomes_whole_may_be_a_write_in_progress() {
        let mut writes = 0;
        let result: Result<(), String> = when_whole(|not_whole| {
            writes += 1;
            let text = format!("{{\"half\": {writes}");
            whole(Some(text.as_bytes()))
                .inspect_err(|_| not_whole.saw(Some(text.as_bytes())))
                .map(drop)
        });
        let problem = result.expect_err("never whole");
        assert!(
            problem.ends_with(
                "; a file looks like that while another program is writing it, and it was \
                 still not whole a second later, so it was left as it is"
            ),
            "{problem}"
        );
    }
}

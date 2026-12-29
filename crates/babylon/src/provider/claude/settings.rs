//! Babylon's managed hook entries and its statusline in Claude Code's
//! settings (ADR 0008).
//!
//! Claude Code keeps hooks in a settings file, in the `hooks` object Codex's
//! hooks file also has. Finding Babylon's entries there, and the
//! text-preserving edit that adds, repairs and removes them, are written
//! once for both ([`hook_entries`]). This module says what is Claude
//! Code's own: where its settings are, which command strings make a handler
//! Babylon's ([`MANAGED_COMMAND`], [`FORMER_COMMAND`]), the project files it
//! also reads, and the statusline, the `statusLine` setting of the
//! user-level file, which has rules of its own (see `statusline`) and goes
//! in the same rewrite as the hook entries.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::hook_entries::{
    self, Entries, Finding, Owned, handlers, is_other_form, plan_register, plan_unregister,
    read_json, whole,
};
use super::super::registration::{Elsewhere, OtherForm, Registered, Unregistered};
use super::HOOKS;
use crate::files;
use crate::statusline_slot::{OnInstall, OnUninstall, SavedOriginal, StatuslineSlot};

mod attribution;
mod hooks_switch;
mod layers;
mod md_excludes;
mod project_instructions;
mod statusline;

pub use attribution::attribution_added;
pub use hooks_switch::{hooks_turned_off, hooks_turned_off_in};
pub use layers::Layers;
pub use md_excludes::md_excludes;
pub use project_instructions::project_instructions;

/// The user-level settings file's path inside the home directory.
const USER_SETTINGS: &str = ".claude/settings.json";

/// The settings files Claude Code also reads in a project folder.
const PROJECT_SETTINGS: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];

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
///
/// It names its provider, as every provider's does (ADR 0021): `babylon
/// hook` answers a payload as the provider named, and guesses none.
pub const MANAGED_COMMAND: &str = "~/.local/bin/babylon hook claude";

/// The managed command string of the releases before ADR 0021, which named
/// no provider. Settings written by one of them still hold it, so it is a
/// second exact string that makes a handler Babylon's: install rewrites it
/// to [`MANAGED_COMMAND`] where it stands, uninstall removes it, and
/// `babylon hook` with no provider still answers it as Claude Code's.
///
/// It is matched whole, like the managed command string, never as the
/// start of a longer command (ADR 0008).
pub const FORMER_COMMAND: &str = "~/.local/bin/babylon hook";

/// Babylon's managed hook entries in Claude Code's settings: one for each
/// row of its hook table, and the command strings that make a handler
/// Babylon's.
pub(in crate::provider) const ENTRIES: Entries = Entries {
    hooks: HOOKS,
    owned: Owned {
        command: MANAGED_COMMAND,
        former: &[FORMER_COMMAND],
    },
    file: "the Claude Code settings",
};

/// The user-level settings text after install: the managed hook entries
/// registered, then the statusline. Also returns how many surplus hook
/// entries went and what was decided about the statusline.
fn plan_registered(original: &str, replace: bool) -> Result<(String, usize, OnInstall), String> {
    let hooks = plan_register(original, &ENTRIES)?;
    let planned = statusline::plan_install(&hooks.text, replace)?;
    Ok((planned.text, hooks.duplicates, planned.step))
}

/// The user-level settings text after uninstall: every managed hook entry
/// out, then the statusline restored or taken out if it is Babylon's.
/// `saved` is the saved original, if a usable one exists.
fn plan_unregistered(original: &str, saved: Option<&str>) -> Result<(String, OnUninstall), String> {
    let hooks = plan_unregister(original, &ENTRIES)?;
    let planned = statusline::plan_uninstall(&hooks.text, saved)?;
    Ok((planned.text, planned.step))
}

/// Checks, without changing anything, that [`register`] would be able to
/// edit the user-level settings and to save the statusline it replaces.
pub fn check_registrable(home: &Path, slot: &StatuslineSlot) -> Result<(), String> {
    let path = user_settings(home);
    ENTRIES
        .editable(&path, |original| {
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
    let edited = ENTRIES.edit(&path, backup, |original| {
        let (text, surplus, step) = plan_registered(original, slot.replace)?;
        slot.saved.follow(&step)?;
        duplicates = surplus;
        decided = step;
        Ok(text)
    })?;
    Ok(Registered {
        rewritten: edited.is_change(),
        duplicates,
        statusline: decided,
        // Claude Code runs an entry in its user-level settings as written.
        approval: None,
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
    ENTRIES.edit(&user_settings(home), backup, |settings| {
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
    ENTRIES
        .edit(path, backup, |original| {
            plan_unregister(original, &ENTRIES).map(|plan| plan.text)
        })
        .map(hook_entries::Edited::is_change)
}

/// Checks, without changing anything, that [`unregister`] would be able to
/// edit the user-level settings.
pub fn check_unregistrable(home: &Path, saved: &SavedOriginal) -> Result<(), String> {
    let restorable = saved.to_restore(statusline::check_restorable);
    ENTRIES
        .editable(&user_settings(home), |settings| {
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
    let original = ENTRIES.editable(path, |original| {
        plan_unregister(original, &ENTRIES).map(|plan| plan.text)
    })?;
    // `editable` has parsed this text once already.
    let settings = serde_json::from_str::<Value>(&original).unwrap_or(Value::Null);
    Ok(ENTRIES.events_in(&settings))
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

/// Whether the user-level settings hold a managed hook entry at all.
pub fn hooks_registered(home: &Path) -> bool {
    !ENTRIES.registered_events(&user_settings(home)).is_empty()
}

/// Looks for managed hook entries in the settings files Claude Code reads
/// from each of `folders` (a project's shared and local settings). Claude
/// Code merges those with the user-level file, so an entry there is a
/// second registration of the same hook.
pub fn registered_elsewhere(home: &Path, folders: &[PathBuf]) -> Vec<Elsewhere> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let events = ENTRIES.registered_events(&path);
        if !events.is_empty() {
            found.push(Elsewhere { path, events });
        }
    }
    found
}

/// The project settings files in `folders` that hold a managed hook entry,
/// for `babylon uninstall`, which takes the entries out: a handler whose
/// command is exactly the managed one, or the former one, is Babylon's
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

/// What is wrong with the managed hook entries in the user-level settings.
/// The error says why the file cannot be read.
pub fn inspect_user(home: &Path) -> Result<Vec<Finding>, String> {
    hook_entries::inspect(&user_settings(home), &ENTRIES, home)
}

/// The handlers in the user-level settings, then in the project settings
/// files in `folders`, that run `babylon hook` under another spelling of
/// the managed command or a former one.
pub fn other_forms(home: &Path, folders: &[PathBuf]) -> Vec<OtherForm> {
    let paths = std::iter::once(user_settings(home)).chain(project_files(home, folders));
    hook_entries::other_forms_in(paths, &ENTRIES.owned, home)
}

/// The project settings files in `folders` that run `babylon hook` in any
/// spelling, with what each holds. A file that cannot be read as JSON is
/// left out: what Claude Code makes of it is not Babylon's to report.
pub fn inspect_elsewhere(home: &Path, folders: &[PathBuf]) -> Vec<(PathBuf, Vec<Finding>)> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let Ok(Some(settings)) = read_json(&path) else {
            continue;
        };
        let findings: Vec<Finding> = handlers(&settings)
            .into_iter()
            .filter_map(|found| {
                let (event, command) = (found.event.to_string(), found.command.to_string());
                if ENTRIES.owned.owns(&command) {
                    Some(Finding::Elsewhere { event, command })
                } else if is_other_form(&command, home, &ENTRIES.owned) {
                    Some(Finding::OtherForm { event, command })
                } else {
                    None
                }
            })
            .collect();
        if !findings.is_empty() {
            found.push((path, findings));
        }
    }
    found
}

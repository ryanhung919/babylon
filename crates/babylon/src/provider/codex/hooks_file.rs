//! Babylon's managed hook entries in Codex's hooks file,
//! `~/.codex/hooks.json` (ADR 0021).
//!
//! Codex keeps hooks in the `hooks` object Claude Code's settings also
//! have, so finding Babylon's entries and the text-preserving edit that
//! adds, repairs and removes them are the shared ones ([`hook_entries`]).
//! This module says what is Codex's own: where the file is, which command
//! string makes a handler Babylon's, and what becomes of a file install
//! had to create.
//!
//! Codex runs an entry only once the owner has approved it, and keys that
//! approval by the entry's position in the file (`docs/hooks.md`, "Trust").
//! Babylon's group therefore goes last in each event's list, where it
//! moves no other entry, and Babylon writes no approval of its own:
//! [`Entered::approval_owed`] tells the owner one is owed.
//!
//! [`hook_entries`]: super::super::hook_entries

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::hook_entries::{
    Edited, Entries, FoundHandler, Owned, handlers, other_forms_in, plan_register, plan_unregister,
};
use super::super::registration::OtherForm;
use super::trust::{Standing, Trust};
use super::{FOLDER, HOOKS, config_file};
use crate::files;

/// The hooks file's name in Codex's folder.
const HOOKS_FILE: &str = "hooks.json";

/// Where the hooks file as it was before Babylon's last change to it is
/// kept, inside the home directory.
const BACKUP: &str = ".local/state/babylon/codex-hooks.backup.json";

/// The created note's path inside the home directory: an empty file that
/// stands while the hooks file is one install created and has held
/// Babylon's entries ever since. Only then may uninstall remove the hooks
/// file ([`forget_created`]).
const CREATED: &str = ".local/state/babylon/codex-hooks.created";

/// The managed command string: the one command every managed hook entry of
/// Codex's runs, through the stable symlink. It is the same text on every
/// machine: Codex hands a hook command to a shell, which reads the leading
/// `~` as the home directory.
///
/// It names its provider, as every provider's does (ADR 0021).
pub const MANAGED_COMMAND: &str = "~/.local/bin/babylon hook codex";

/// Babylon's managed hook entries in Codex's hooks file: one for each row
/// of its hook table. No release wrote them under another command.
pub(in crate::provider) const ENTRIES: Entries = Entries {
    hooks: HOOKS,
    owned: Owned {
        command: MANAGED_COMMAND,
        former: &[],
    },
    file: "the Codex hooks file",
};

/// Codex's user-level hooks file.
pub fn hooks_file(home: &Path) -> PathBuf {
    hooks_file_in(&home.join(FOLDER))
}

/// The hooks file in a Codex home folder.
pub fn hooks_file_in(folder: &Path) -> PathBuf {
    folder.join(HOOKS_FILE)
}

/// The hooks file's text with the managed hook entries registered.
fn registered(original: &str) -> Result<String, String> {
    plan_register(original, &ENTRIES).map(|plan| plan.text)
}

/// The hooks file's text with every managed hook entry taken out.
fn unregistered(original: &str) -> Result<String, String> {
    plan_unregister(original, &ENTRIES).map(|plan| plan.text)
}

/// Checks, without changing anything, that [`register`] would be able to
/// edit the hooks file.
pub fn check_registrable(home: &Path) -> Result<(), String> {
    ENTRIES.editable(&hooks_file(home), registered).map(drop)
}

/// Checks, without changing anything, that [`unregister`] would be able to
/// edit the hooks file.
pub fn check_unregistrable(home: &Path) -> Result<(), String> {
    ENTRIES.editable(&hooks_file(home), unregistered).map(drop)
}

/// What [`register`] did.
pub struct Entered {
    /// Whether the hooks file was written.
    pub changed: bool,
    /// How many surplus copies of a managed hook entry were taken out.
    pub duplicates: usize,
    /// Whether the enforcement entry was already there as it is now, so an
    /// approval of it still holds.
    guard_kept: bool,
}

impl Entered {
    /// What install tells the owner after it added or changed an entry:
    /// Codex skips the entry, without a word, until the owner approves it.
    /// `None` when the file was left as it is, and nothing new is owed.
    pub fn approval_owed(&self, home: &Path) -> Option<String> {
        self.changed.then(|| {
            format!(
                "Babylon's managed hook entries in {} are new or changed, and Codex skips them \
                 until you approve them: choose \"Trust all and continue\" when Codex next \
                 starts. Until then {}\n",
                hooks_file(home).display(),
                self.until_approved(home)
            )
        })
    }

    /// What happens in Codex until the owner approves what is new. Without
    /// an approved [`GUARD`] entry nothing is guarded. With one, but no
    /// approved [`BOUNDARY`] entry, the gate runs and never learns that the
    /// model saw what it delivered. Each is said alone only when the trust
    /// records show it.
    fn until_approved(&self, home: &Path) -> &'static str {
        match self.guard_and_boundary(home) {
            Some((false, _)) => "Codex runs unguarded",
            Some((true, false)) if self.guard_kept => {
                "the `PreToolUse` entry you approved before runs without the `PreModelRequest` \
                 entry, so Babylon refuses Codex's file changes in every project whose \
                 instructions Codex did not load itself when the session started"
            }
            _ => {
                "Codex runs unguarded; or, if a `PreToolUse` entry you approved before still runs \
                 without the `PreModelRequest` entry, Babylon refuses Codex's file changes in \
                 every project whose instructions Codex did not load itself when the session \
                 started"
            }
        }
    }

    /// Whether a trust record stands for the [`GUARD`] entry and for the
    /// [`BOUNDARY`] entry, as the files are now. `None` when they cannot be
    /// read.
    fn guard_and_boundary(&self, home: &Path) -> Option<(bool, bool)> {
        let path = hooks_file(home);
        let text = files::read(&path).ok()??;
        let file = serde_json::from_slice(&text).ok()?;
        let trust = Trust::read(&config_file(home)).ok()?;
        let resolved = fs::canonicalize(&path).ok();
        let runs = |event| {
            let files = [Some(path.as_path()), resolved.as_deref()];
            trust.hooks_off().is_none()
                && placed(&file, event).is_some_and(|entry| {
                    trust
                        .standing_at(files, event, entry.group_index, entry.handler_index)
                        .is_some_and(|(standing, _)| standing == Standing::Trusted)
                })
        };
        Some((runs(GUARD), runs(BOUNDARY)))
    }
}

/// The event whose entry refuses a tool call.
const GUARD: &str = "PreToolUse";

/// The event whose entry says the model was sent what a refusal held.
const BOUNDARY: &str = "PreModelRequest";

/// Babylon's handler under `event` in a parsed hooks file.
fn placed<'a>(file: &'a Value, event: &str) -> Option<FoundHandler<'a>> {
    handlers(file)
        .into_iter()
        .find(|found| found.event == event && ENTRIES.owned.owns(found.command))
}

/// Whether Babylon's enforcement entry stands in both texts, at the same
/// place and written the same.
fn guard_kept(before: &str, after: &str) -> bool {
    let (Ok(before), Ok(after)) = (
        serde_json::from_str::<Value>(before),
        serde_json::from_str::<Value>(after),
    ) else {
        return false;
    };
    let entry = |file| {
        placed(file, GUARD).map(|entry| {
            let place = (entry.group_index, entry.handler_index);
            (
                place,
                entry.group.get("matcher").cloned(),
                entry.handler.clone(),
            )
        })
    };
    entry(&before).is_some() && entry(&before) == entry(&after)
}

/// Whether the hooks file's text holds a managed hook entry.
fn holds_entries(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|file| !ENTRIES.events_in(&file).is_empty())
}

/// Registers the managed hook entries in the hooks file, creating it where
/// there is none, and keeps the file as it was in the state folder. The
/// caller holds Babylon's lock, and has made sure Codex's folder exists.
///
/// A file install creates is remembered in the created note, written after
/// the file. An install killed between the two leaves a file and no note,
/// which uninstall then leaves behind: the other order could leave a note
/// for a file the owner writes later, and that file would be removed.
///
/// The note stands only for a file that still holds Babylon's entries. A
/// file found without them is not the one install left (the owner deleted
/// that one and wrote another, or took the entries out by hand), so the
/// note is dropped. A file reached through a symlink is never noted: the
/// owner made the link, and the arrangement stays the owner's.
pub fn register(home: &Path) -> Result<Entered, String> {
    let path = hooks_file(home);
    let nothing_there = fs::symlink_metadata(&path).is_err();
    let mut duplicates = 0;
    let mut held = false;
    let mut kept = false;
    // `edit` may plan more than once, when another program changes the
    // file meanwhile: what is kept describes the plan that was written.
    let edited = ENTRIES.edit(&path, &home.join(BACKUP), |original| {
        let plan = plan_register(original, &ENTRIES)?;
        held = holds_entries(original);
        duplicates = plan.duplicates;
        kept = guard_kept(original, &plan.text);
        Ok(plan.text)
    })?;
    let note = home.join(CREATED);
    if edited == Edited::Created && nothing_there {
        // Not written, the file is left behind by uninstall: the safe side,
        // and no reason to fail an install whose hooks are in place.
        let _ = files::put(&note, b"", 0o600);
    } else if !held {
        let _ = fs::remove_file(&note);
    }
    Ok(Entered {
        changed: edited.is_change(),
        duplicates,
        guard_kept: kept,
    })
}

/// Takes every managed hook entry out of the hooks file, then removes the
/// file if install created it and nothing else is left in it. A machine
/// without the file is left as it is. The caller holds Babylon's lock.
///
/// A file that is not whole JSON is an error, as for Claude Code's
/// settings: Babylon's entries may be in the text still to land, and they
/// name a program uninstall is about to remove.
pub fn unregister(home: &Path) -> Result<(), String> {
    let path = hooks_file(home);
    ENTRIES.edit(&path, &home.join(BACKUP), unregistered)?;
    forget_created(home, &path);
    Ok(())
}

/// Removes the hooks file at `path` if the created note says install made
/// it and it now holds nothing, then drops the note: with Babylon's
/// entries out, the file is install's no longer.
///
/// Every doubt leaves the file: no note, a symlink, a file that cannot be
/// read, and anything in it that is not Babylon's, a `description`
/// included. A file left behind holds `{}`, which Codex reads as no hooks.
/// The file is read and then removed, and a hook the owner writes into it
/// in between is lost: the same instant the edit itself cannot close (ADR
/// 0008).
fn forget_created(home: &Path, path: &Path) {
    let note = home.join(CREATED);
    if fs::symlink_metadata(&note).is_err() {
        return;
    }
    let plain = fs::symlink_metadata(path).is_ok_and(|file| file.is_file());
    let empty = files::read(path)
        .ok()
        .flatten()
        .is_some_and(|bytes| holds_nothing(&bytes));
    if plain && empty {
        // Left in place, it is an empty file Codex still reads.
        let _ = fs::remove_file(path);
    }
    let _ = fs::remove_file(&note);
}

/// Whether a hooks file's bytes say nothing at all: `{}`, or a `hooks`
/// object with no event in it and no other key beside it.
fn holds_nothing(bytes: &[u8]) -> bool {
    let Ok(Value::Object(file)) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    file.iter().all(|(key, value)| {
        key == "hooks" && value.as_object().is_some_and(serde_json::Map::is_empty)
    })
}

/// Whether the hooks file holds a managed hook entry at all. A file that
/// is missing or cannot be read holds none.
pub fn is_registered(home: &Path) -> bool {
    !ENTRIES.registered_events(&hooks_file(home)).is_empty()
}

/// The handlers in the hooks file that run `babylon hook` under another
/// spelling of the managed command: none of them is a managed hook entry
/// (ADR 0008), so uninstall leaves each. A file that is missing or cannot
/// be read as JSON holds none.
pub fn other_forms(home: &Path) -> Vec<OtherForm> {
    other_forms_in([hooks_file(home)], &ENTRIES.owned, home)
}

#[cfg(test)]
mod tests {
    use super::super::HOOK_ARGUMENTS;
    use super::*;

    /// The managed command string is what Codex's hooks file holds, and
    /// the hook arguments are what the self-test runs the candidate with
    /// before install activates it. If the two drifted, the self-test
    /// would pass a release on a command the hooks file does not hold.
    #[test]
    fn the_managed_command_is_the_stable_symlink_followed_by_exactly_the_hook_arguments() {
        // Each written by hand.
        assert_eq!(MANAGED_COMMAND, "~/.local/bin/babylon hook codex");
        assert_eq!(HOOK_ARGUMENTS, ["hook", "codex"]);
        // And the one in terms of the other, so neither is changed alone.
        let mut words = MANAGED_COMMAND.split(' ');
        assert_eq!(words.next(), Some("~/.local/bin/babylon"));
        assert_eq!(words.collect::<Vec<_>>(), HOOK_ARGUMENTS);
    }

    /// Only a file that says nothing may be removed. Each case by hand.
    #[test]
    fn only_a_file_with_no_event_and_no_other_key_holds_nothing() {
        for nothing in ["{}", "{}\n", " {\n  \"hooks\": {}\n}\n"] {
            assert!(holds_nothing(nothing.as_bytes()), "{nothing:?}");
        }
        for something in [
            "",
            "null",
            "[]",
            "{not json",
            r#"{"description": "mine"}"#,
            r#"{"description": "mine", "hooks": {}}"#,
            r#"{"hooks": {"Stop": []}}"#,
            r#"{"hooks": []}"#,
            r#"{"hooks": null}"#,
            "\u{ff}",
        ] {
            assert!(!holds_nothing(something.as_bytes()), "{something:?}");
        }
        assert!(!holds_nothing(&[0xff, 0xfe]));
    }
}

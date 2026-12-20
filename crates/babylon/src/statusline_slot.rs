//! A provider's statusline slot: the one place in its configuration that
//! says which statusline it shows, and what install and uninstall may do
//! with it (ADR 0008, ADR 0020).
//!
//! The rules are the same for every provider, so they are written here
//! once. A provider's own module reads its configuration into a [`Slot`],
//! asks [`on_install`] or [`on_uninstall`] what to do, and makes that edit
//! in its own file format. This module knows no file format: a statusline
//! that is not Babylon's is carried as the text the provider's file spells
//! it with, and is kept in a [`SavedOriginal`] as that text.
//!
//! The rules:
//!
//! - A statusline that is not Babylon's is replaced only when the owner
//!   authorized it, with `--replace-statusline`.
//! - What Babylon replaces is saved first, and only then. An install that
//!   finds Babylon's statusline already there leaves the saved original
//!   alone, so it survives repeated installs and upgrades.
//! - Uninstall puts the saved original back only while the slot still
//!   holds Babylon's statusline. One the owner configured later stays.
//! - Uninstall is the last thing to need the saved original, which may
//!   hold a secret, so it forgets it afterwards whatever it decided. The
//!   one exception is a saved original that was needed and could not be
//!   read: that file is left for the owner.
//!
//! The saved original's own rules are [`SavedOriginal`]'s, for every
//! provider: when it is checked ([`SavedOriginal::check_can_follow`]),
//! written ([`SavedOriginal::follow`]), read back
//! ([`SavedOriginal::to_restore`]) and forgotten
//! ([`SavedOriginal::settle`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::files;

/// What a provider's statusline slot holds.
#[derive(Debug, PartialEq, Eq)]
pub enum Slot {
    /// No statusline is set.
    Empty,
    /// Babylon's statusline. `as_wanted` is false when it is spelled some
    /// other way than install writes it, as after an edit by hand.
    Babylons { as_wanted: bool },
    /// A statusline that is not Babylon's: its value, as the provider's
    /// file spells it.
    Other(String),
}

/// What install does with a slot.
#[derive(Debug, PartialEq, Eq)]
pub enum OnInstall {
    /// It holds Babylon's statusline, as wanted: nothing to do.
    Leave,
    /// It holds Babylon's statusline, spelled another way: write it as
    /// wanted. Nothing is replaced, so the saved original stays as it is.
    Rewrite,
    /// It holds someone else's statusline and the owner did not authorize
    /// replacing it: it stays.
    Keep,
    /// Babylon takes the slot. `original` is what was there before, which
    /// is saved before Babylon's statusline is written: `None` when the
    /// slot was empty, so that nothing saved earlier is left to restore.
    Take { original: Option<String> },
}

/// What install does with `slot`. `replace` is the owner's authorization
/// to replace a statusline that is not Babylon's.
pub fn on_install(slot: Slot, replace: bool) -> OnInstall {
    match slot {
        Slot::Empty => OnInstall::Take { original: None },
        Slot::Babylons { as_wanted: true } => OnInstall::Leave,
        Slot::Babylons { as_wanted: false } => OnInstall::Rewrite,
        Slot::Other(original) if replace => OnInstall::Take {
            original: Some(original),
        },
        Slot::Other(_) => OnInstall::Keep,
    }
}

/// What uninstall does with a slot.
#[derive(Debug, PartialEq, Eq)]
pub enum OnUninstall {
    /// It does not hold Babylon's statusline: it stays as it is.
    Leave,
    /// It holds Babylon's statusline and an original is saved: put that
    /// back.
    Restore(String),
    /// It holds Babylon's statusline and nothing is saved: empty it.
    Remove,
}

/// What uninstall does with `slot`, given the saved original if there is a
/// usable one.
pub fn on_uninstall(slot: &Slot, saved: Option<&str>) -> OnUninstall {
    match (slot, saved) {
        (Slot::Empty | Slot::Other(_), _) => OnUninstall::Leave,
        (Slot::Babylons { .. }, Some(original)) => OnUninstall::Restore(original.to_string()),
        (Slot::Babylons { .. }, None) => OnUninstall::Remove,
    }
}

/// A provider's configuration text planned by install or uninstall, and
/// what was decided about the statusline slot to get there.
pub struct Planned<Step> {
    pub text: String,
    pub step: Step,
}

/// The line install prints about the statusline, or nothing when there is
/// nothing the owner needs to know. `configuration` is the provider's file
/// and `saved` where the original is kept.
pub fn install_report(step: &OnInstall, configuration: &Path, saved: &SavedOriginal) -> String {
    match step {
        OnInstall::Take { original: Some(_) } => format!(
            "replaced the statusline in {} with Babylon's; the one that was there is kept at {} \
             and `babylon uninstall` puts it back\n",
            configuration.display(),
            saved.path.display()
        ),
        OnInstall::Keep => format!(
            "left the statusline in {} as it is, because it is not Babylon's; `babylon install \
             --replace-statusline` replaces it and keeps a copy for `babylon uninstall` to put \
             back\n",
            configuration.display()
        ),
        OnInstall::Take { original: None } | OnInstall::Leave | OnInstall::Rewrite => String::new(),
    }
}

/// The line uninstall prints about the statusline, or nothing when there
/// is nothing the owner needs to know. `configuration` is the provider's
/// file.
pub fn uninstall_report(step: &OnUninstall, configuration: &Path) -> String {
    match step {
        OnUninstall::Restore(_) => format!(
            "put back the statusline that was in {} before Babylon's\n",
            configuration.display()
        ),
        OnUninstall::Leave | OnUninstall::Remove => String::new(),
    }
}

/// The warnings uninstall gives about the saved original, one for each
/// thing in `settled` the owner needs to know. `configuration` is the
/// provider's file.
pub fn uninstall_warnings(settled: &Settled, configuration: &Path) -> Vec<String> {
    let lost = settled.lost.as_ref().map(|problem| {
        format!(
            "the statusline Babylon replaced could not be put back, because {problem}; \
             Babylon's statusline was taken out of {} with nothing in its place, and that \
             file was left as it is",
            configuration.display()
        )
    });
    let left = settled
        .left
        .as_ref()
        .map(|problem| format!("a saved statusline that is no longer needed was left: {problem}"));
    lost.into_iter().chain(left).collect()
}

/// How install treats one provider's statusline slot.
pub struct StatuslineSlot<'a> {
    /// Whether the owner authorized replacing a statusline that is not
    /// Babylon's (`--replace-statusline`).
    pub replace: bool,
    /// Where the statusline Babylon replaces is kept.
    pub saved: &'a SavedOriginal,
}

/// The statusline a provider showed before Babylon's, kept in a file of
/// its own under `~/.local/state/babylon/` so that uninstall can put it
/// back. The file holds the value's text exactly as the provider's file
/// spelled it, and nothing else.
pub struct SavedOriginal {
    path: PathBuf,
}

impl SavedOriginal {
    /// Removes what a killed check or write left beside the saved
    /// original. Best effort: the path always has a usable name.
    pub fn clear_leftovers(&self) {
        let _ = files::clear_leftovers(&self.path);
    }

    /// The saved original kept at `path`.
    pub fn at(path: PathBuf) -> SavedOriginal {
        SavedOriginal { path }
    }

    /// The saved text without the space around it, or `None` when nothing
    /// is saved. A file that cannot be the text of a value (unreadable,
    /// not UTF-8, or blank) is an error that says what was found; it is
    /// never taken for a statusline.
    fn read(&self) -> Result<Option<String>, String> {
        let Some(bytes) = files::read(&self.path)? else {
            return Ok(None);
        };
        let about = |problem: &str| format!("{} {problem}", self.path.display());
        let text = String::from_utf8(bytes).map_err(|_| about("is not UTF-8 text"))?;
        if text.trim().is_empty() {
            return Err(about("is empty"));
        }
        Ok(Some(text.trim().to_string()))
    }

    /// The saved original as uninstall may use it: read, and passed by
    /// `check`, which says what is wrong with a text that is not one value
    /// in the provider's file format.
    ///
    /// A saved original that cannot be used does not stop uninstall, which
    /// is how a broken Babylon is taken off a machine: it counts as none,
    /// and [`SavedOriginal::settle`] says afterwards whether that lost the
    /// owner anything.
    pub fn to_restore(&self, check: impl FnOnce(&str) -> Result<(), String>) -> Restorable {
        let read = self.read().and_then(|saved| match saved {
            Some(text) => match check(&text) {
                Ok(()) => Ok(Some(text)),
                Err(problem) => Err(format!("{} {problem}", self.path.display())),
            },
            None => Ok(None),
        });
        match read {
            Ok(original) => Restorable {
                original,
                unusable: None,
            },
            Err(problem) => Restorable {
                original: None,
                unusable: Some(problem),
            },
        }
    }

    /// Makes the saved original follow what an install's plan replaces:
    /// where the plan takes the slot, what was in it is saved, or whatever
    /// was saved is forgotten if the slot was empty (a file left by a run
    /// that was killed must never be put back later). Any other plan
    /// replaces nothing and leaves the saved original alone.
    ///
    /// The caller holds Babylon's lock, and calls this inside the plan,
    /// each time the edit is planned and before the provider's file is
    /// written: the saved original is then always what that rewrite took
    /// out, and a run killed in between leaves the original in both
    /// places, never in neither. If this fails, the plan fails, and the
    /// provider's file is not written.
    ///
    /// Whatever the plan, the leftovers of a killed run beside the saved
    /// original are cleared first: [`SavedOriginal::check_can_follow`]
    /// makes a file there to try the folder, and most plans never write
    /// the saved original, which is what would clear it otherwise.
    pub fn follow(&self, step: &OnInstall) -> Result<(), String> {
        files::clear_leftovers(&self.path)?;
        match step {
            OnInstall::Take { original } => self.set(original.as_deref()),
            OnInstall::Leave | OnInstall::Rewrite | OnInstall::Keep => Ok(()),
        }
    }

    /// Checks, without changing anything, that [`SavedOriginal::follow`]
    /// could do what `step` asks of it. An install asks before its first
    /// change, so that it never stops half-way on this.
    pub fn check_can_follow(&self, step: &OnInstall) -> Result<(), String> {
        match step {
            OnInstall::Take { .. } => self.check_settable(),
            OnInstall::Leave | OnInstall::Rewrite | OnInstall::Keep => Ok(()),
        }
    }

    /// Finishes with the saved original once uninstall has written what it
    /// `decided` into the provider's file, and not before: a run killed
    /// before this leaves the original in both places.
    ///
    /// The saved original is forgotten whatever was decided. Uninstall is
    /// the last thing to need it, also when the slot is no longer
    /// Babylon's, and it may hold a secret. It is left only when it was
    /// needed and could not be used: Babylon's statusline was then taken
    /// out with nothing in its place, and the file is the owner's only
    /// copy of what was there.
    pub fn settle(&self, restorable: Restorable, decided: &OnUninstall) -> Settled {
        // A killed run's leftovers go whatever was decided, as in
        // `follow`.
        self.clear_leftovers();
        let lost = restorable
            .unusable
            .filter(|_| *decided == OnUninstall::Remove);
        let left = match lost {
            Some(_) => None,
            None => self.forget().err(),
        };
        Settled { lost, left }
    }

    /// Makes `original` the saved original, atomically, in a file only the
    /// owner can read: a statusline command may carry a secret. `None`
    /// forgets whatever is saved.
    fn set(&self, original: Option<&str>) -> Result<(), String> {
        match original {
            Some(text) => files::put(&self.path, text.as_bytes(), 0o600).map(drop),
            None => self.forget(),
        }
    }

    /// Checks, leaving nothing behind, that [`SavedOriginal::set`] can
    /// work: nothing but a regular file stands at the path, and it and its
    /// folder, where they exist, can be written to. The answer comes from
    /// trying ([`files::check_folder_writable`]), as for a provider's own
    /// file: permission bits do not say whether a write will work.
    fn check_settable(&self) -> Result<(), String> {
        let unusable = |problem: String| {
            format!(
                "{problem}, so the statusline Babylon replaces could not be kept at {}; nothing \
                 was changed",
                self.path.display()
            )
        };
        match fs::symlink_metadata(&self.path) {
            Ok(metadata) if !metadata.is_file() => {
                return Err(unusable(format!(
                    "{} is not a regular file",
                    self.path.display()
                )));
            }
            Ok(_) => files::check_writable(&self.path)
                .map(drop)
                .map_err(unusable)?,
            Err(_) => {}
        }
        if self.path.parent().is_some_and(|folder| !folder.exists()) {
            // No folder yet: install creates it before anything else.
            return Ok(());
        }
        files::check_folder_writable(&self.path).map_err(unusable)
    }

    /// Removes the saved original. Already gone is fine.
    fn forget(&self) -> Result<(), String> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("cannot remove {}: {error}", self.path.display())),
        }
    }
}

/// The saved original as uninstall found it
/// ([`SavedOriginal::to_restore`]).
pub struct Restorable {
    original: Option<String>,
    /// Why what is saved cannot be put back.
    unusable: Option<String>,
}

impl Restorable {
    /// The text to put back, if a usable one is saved.
    pub fn original(&self) -> Option<&str> {
        self.original.as_deref()
    }
}

/// What became of the saved original at the end of an uninstall
/// ([`SavedOriginal::settle`]).
#[derive(Debug, Default)]
pub struct Settled {
    /// Why the saved original could not be put back, when Babylon's
    /// statusline was taken out with nothing in its place because of it.
    /// The saved file is then left where it is, for the owner to read.
    pub lost: Option<String>,
    /// Why the saved original could not be removed once uninstall had no
    /// more use for it.
    pub left: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other() -> Slot {
        Slot::Other("\"theirs\"".to_string())
    }

    /// The whole rule for install, one row for each slot and each answer
    /// to "may it be replaced".
    #[test]
    fn install_takes_an_empty_slot_and_someone_elses_only_when_authorized() {
        let theirs = || Some("\"theirs\"".to_string());
        for replace in [false, true] {
            assert_eq!(
                on_install(Slot::Empty, replace),
                OnInstall::Take { original: None }
            );
            assert_eq!(
                on_install(Slot::Babylons { as_wanted: true }, replace),
                OnInstall::Leave
            );
            assert_eq!(
                on_install(Slot::Babylons { as_wanted: false }, replace),
                OnInstall::Rewrite
            );
        }
        assert_eq!(on_install(other(), false), OnInstall::Keep);
        assert_eq!(
            on_install(other(), true),
            OnInstall::Take { original: theirs() }
        );
    }

    /// The whole rule for uninstall.
    #[test]
    fn uninstall_touches_the_slot_only_while_it_holds_babylons() {
        for saved in [None, Some("\"saved\"")] {
            assert_eq!(on_uninstall(&Slot::Empty, saved), OnUninstall::Leave);
            assert_eq!(on_uninstall(&other(), saved), OnUninstall::Leave);
        }
        for as_wanted in [false, true] {
            let ours = Slot::Babylons { as_wanted };
            assert_eq!(on_uninstall(&ours, None), OnUninstall::Remove);
            assert_eq!(
                on_uninstall(&ours, Some("\"saved\"")),
                OnUninstall::Restore("\"saved\"".to_string())
            );
        }
    }
}

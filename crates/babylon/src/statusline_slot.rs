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

/// The statusline a provider showed before Babylon's, kept in a file of
/// its own under `~/.local/state/babylon/` so that uninstall can put it
/// back. The file holds the value's text exactly as the provider's file
/// spelled it, and nothing else.
pub struct SavedOriginal {
    path: PathBuf,
}

impl SavedOriginal {
    /// The saved original kept at `path`.
    pub fn at(path: PathBuf) -> SavedOriginal {
        SavedOriginal { path }
    }

    /// Where it is kept.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The saved text, or `None` when nothing is saved. A file that cannot
    /// be the text of a value (unreadable, not UTF-8, or blank) is an
    /// error that says what was found; it is never taken for a statusline.
    pub fn read(&self) -> Result<Option<String>, String> {
        let Some(bytes) = files::read(&self.path)? else {
            return Ok(None);
        };
        let about = |problem: &str| format!("{} {problem}", self.path.display());
        let text = String::from_utf8(bytes).map_err(|_| about("is not UTF-8 text"))?;
        if text.trim().is_empty() {
            return Err(about("is empty"));
        }
        Ok(Some(text))
    }

    /// Makes `original` the saved original, atomically, in a file only the
    /// owner can read: a statusline command may carry a secret. `None`
    /// forgets whatever is saved.
    ///
    /// The caller holds Babylon's lock, and calls this before it writes
    /// Babylon's statusline over the original: a run killed in between
    /// leaves the original in both places, never in neither.
    pub fn set(&self, original: Option<&str>) -> Result<(), String> {
        match original {
            Some(text) => files::put(&self.path, text.as_bytes(), 0o600).map(drop),
            None => self.forget(),
        }
    }

    /// Checks, without changing anything, that [`SavedOriginal::set`] can
    /// work: nothing but a regular file stands at the path, and its folder,
    /// if it exists, can be written to. An install asks before its first
    /// change, so that it never stops half-way on this.
    pub fn check_settable(&self) -> Result<(), String> {
        let unusable = |problem: &str| {
            format!(
                "{} {problem}, so the statusline Babylon replaces could not be kept there; \
                 nothing was changed",
                self.path.display()
            )
        };
        match fs::symlink_metadata(&self.path) {
            Ok(metadata) if !metadata.is_file() => return Err(unusable("is not a regular file")),
            _ => {}
        }
        let Some(Ok(folder)) = self.path.parent().map(fs::metadata) else {
            // No folder yet: install creates it before anything else.
            return Ok(());
        };
        // 0o200 is the owner's write bit.
        if !folder.is_dir()
            || std::os::unix::fs::PermissionsExt::mode(&folder.permissions()) & 0o200 == 0
        {
            return Err(unusable("is in a folder that cannot be written to"));
        }
        Ok(())
    }

    /// Removes the saved original. Already gone is fine.
    pub fn forget(&self) -> Result<(), String> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("cannot remove {}: {error}", self.path.display())),
        }
    }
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

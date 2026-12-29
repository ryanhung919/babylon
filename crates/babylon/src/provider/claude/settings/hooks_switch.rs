//! `disableAllHooks`: the setting that has Claude Code run no hook, and no
//! statusline either, whatever else its settings register.
//!
//! The hooks documentation, read on 2026-12-30: Claude Code takes the
//! value that is left after settings precedence, so a file higher up that
//! says `false` turns the hooks on again.

use std::fs;
use std::path::{Path, PathBuf};

use super::layers::{managed_files, managed_folder, settings_in};
use super::{PROJECT_SETTINGS, user_settings};

const KEY: &str = "disableAllHooks";

/// The settings file that turns every hook off on this machine: the
/// user-level one, or a managed one, which overrules it.
pub fn hooks_turned_off(home: &Path) -> Option<PathBuf> {
    let files = std::iter::once(user_settings(home)).chain(managed_files(&managed_folder()));
    let (file, off) = switch(files)?;
    off.then_some(file)
}

/// The project settings files in `folders` that turn every hook off in
/// their project, each once. A project's local settings overrule its shared
/// ones. None when a managed file sets the switch, which then counts
/// everywhere, and never the user-level file, which a session in the home
/// directory reads as its project's too: both are [`hooks_turned_off`]'s.
pub fn hooks_turned_off_in(home: &Path, folders: &[PathBuf]) -> Vec<PathBuf> {
    if switch(managed_files(&managed_folder())).is_some() {
        return Vec::new();
    }
    let mut seen: Vec<PathBuf> = fs::canonicalize(user_settings(home)).into_iter().collect();
    let mut found = Vec::new();
    for folder in folders {
        let files = PROJECT_SETTINGS.map(|name| folder.join(name));
        if let Some((file, true)) = switch(files)
            && let Ok(real) = fs::canonicalize(&file)
            && !seen.contains(&real)
        {
            seen.push(real);
            found.push(file);
        }
    }
    found
}

/// The value of the switch that counts among `files`, lowest first, and
/// the file it is in. `None` when no file sets it.
fn switch(
    files: impl IntoIterator<Item = PathBuf, IntoIter: DoubleEndedIterator>,
) -> Option<(PathBuf, bool)> {
    files.into_iter().rev().find_map(|file| {
        let off = settings_in(&file)?.get(KEY)?.as_bool()?;
        Some((file, off))
    })
}

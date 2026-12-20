//! Codex, the second provider Babylon registers its statusline with (ADR
//! 0020). Babylon touches one file of Codex's, `~/.codex/config.toml`, and
//! in it only its own MCP server entry and the statusline selection (see
//! `config`). A machine without a `~/.codex` folder has no Codex, and
//! nothing is created there.
//!
//! Codex rewrites that file itself, by writing a new one and renaming it
//! over the old. So every edit here is the compare-and-replace edit used
//! for Claude Code's settings ([`files::update`]): the file is read again
//! just before the rename, and the edit is planned again if it changed.

use std::path::{Path, PathBuf};

use crate::claude::settings::{NotWhole, when_whole};
use crate::files::{self, Updated};
use crate::statusline_slot::{OnInstall, OnUninstall, SavedOriginal};

mod config;

pub use config::SERVER;
use config::Wanted;

/// Codex's folder inside the home directory, and its configuration.
const FOLDER: &str = ".codex";
const CONFIG: &str = ".codex/config.toml";

/// The statusline's stable symlink inside the home directory.
const STATUSLINE: &str = ".local/bin/statusline";

/// Codex's configuration file.
pub fn config_file(home: &Path) -> PathBuf {
    home.join(CONFIG)
}

/// Whether Codex is installed: it keeps a folder in the home directory.
pub fn is_present(home: &Path) -> bool {
    home.join(FOLDER).is_dir()
}

/// The server entry for this home directory. Its path must be text, to be
/// written into TOML.
fn wanted(home: &Path) -> Result<Wanted, String> {
    let program = home.join(STATUSLINE);
    match program.to_str() {
        Some(program) => Ok(Wanted::running(program.to_string())),
        None => Err(format!(
            "{} is not UTF-8 text, so Codex's configuration cannot name it",
            program.display()
        )),
    }
}

fn about(path: &Path, problem: String) -> String {
    format!(
        "cannot change the Codex configuration {}: {problem}",
        path.display()
    )
}

/// What was read from the configuration as text: `None` for no file. A
/// file that is not UTF-8 or not TOML is not whole, and is reported to
/// `not_whole` so that it is read again (it may be on its way in).
fn whole<'a>(bytes: Option<&'a [u8]>, not_whole: &mut NotWhole) -> Result<Option<&'a str>, String> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "it is not UTF-8 text".to_string())
        .and_then(|text| config::check_whole(text).map(|()| text));
    text.map(Some).inspect_err(|_| not_whole.saw(Some(bytes)))
}

/// Edits the configuration into what `plan` makes of its text, keeping
/// the file as it was in `backup`. `plan` runs again whenever the file was
/// not whole or changed underneath the edit; `None` leaves the file alone.
fn edit(
    path: &Path,
    backup: &Path,
    mut plan: impl FnMut(Option<&str>) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    let updated =
        when_whole(|not_whole| files::update(path, backup, |bytes| plan(whole(bytes, not_whole)?)))
            .map_err(|problem| about(path, problem))?;
    Ok(updated == Updated::Rewritten)
}

/// Checks, without changing anything, that [`register`] would be able to
/// edit the configuration and to save the selection it replaces.
pub fn check_registrable(home: &Path, replace: bool, saved: &SavedOriginal) -> Result<(), String> {
    let path = config_file(home);
    let wanted = wanted(home)?;
    when_whole(|not_whole| {
        let target = files::follow_symlinks(&path)?;
        let seen = files::read(&target)?;
        let original = whole(seen.as_deref(), not_whole)?;
        let planned = config::plan_install(original.unwrap_or(""), &wanted, replace)?;
        if original.is_some_and(|original| original != planned.text) {
            files::check_writable(&target)?;
        }
        if matches!(planned.step, OnInstall::Take { .. }) {
            saved.check_settable()?;
        }
        Ok(())
    })
    .map_err(|problem| about(&path, problem))
}

/// What [`register`] did.
pub struct Registered {
    /// Whether the configuration was rewritten.
    pub rewritten: bool,
    /// What was done about the selection.
    pub statusline: OnInstall,
}

/// Adds Babylon's server entry to Codex's configuration and selects it,
/// in one rewrite. A selection that is replaced is saved first, in
/// `saved`: if that fails, the configuration is not written. The caller
/// holds Babylon's lock.
pub fn register(
    home: &Path,
    backup: &Path,
    replace: bool,
    saved: &SavedOriginal,
) -> Result<Registered, String> {
    let wanted = wanted(home)?;
    let mut decided = OnInstall::Leave;
    let rewritten = edit(&config_file(home), backup, |original| {
        let planned = config::plan_install(original.unwrap_or(""), &wanted, replace)?;
        // The saved original follows what this plan replaces, also when
        // the edit is planned a second time.
        if let OnInstall::Take { original } = &planned.step {
            saved.set(original.as_deref())?;
        }
        decided = planned.step;
        Ok(Some(planned.text))
    })?;
    Ok(Registered {
        rewritten,
        statusline: decided,
    })
}

/// What [`unregister`] did.
pub struct Unregistered {
    /// What was done about the selection.
    pub statusline: OnUninstall,
    /// Why the saved original could not be put back, when Babylon's
    /// selection was taken out with nothing in its place because of it.
    /// The saved file is then left where it is, for the owner to read.
    pub original_lost: Option<String>,
    /// Why the saved original could not be removed once uninstall had no
    /// more use for it.
    pub original_left: Option<String>,
    /// Whether a `babylon-statusline` server entry that is not Babylon's
    /// was left in the configuration.
    pub foreign_entry: bool,
}

/// Takes Babylon's server entry out of Codex's configuration, and
/// Babylon's selection if it is still there: the original saved in `saved`
/// goes back in its place. A machine without the file is left as it is.
///
/// The saved original is forgotten afterwards whatever was decided:
/// uninstall is the last thing to need it, also when the selection is no
/// longer Babylon's. The one exception is a saved original that could not
/// be read when it was needed.
pub fn unregister(
    home: &Path,
    backup: &Path,
    saved: &SavedOriginal,
) -> Result<Unregistered, String> {
    let (original, unusable) = match saved.read() {
        Ok(Some(text)) => match config::saved_value(text.trim()) {
            Ok(_) => (Some(text.trim().to_string()), None),
            Err(problem) => (None, Some(format!("{} {problem}", saved.path().display()))),
        },
        Ok(None) => (None, None),
        Err(problem) => (None, Some(problem)),
    };
    // A path that is not text was never written into the file.
    let wanted = Wanted::running(home.join(STATUSLINE).to_string_lossy().into_owned());
    let mut decided = OnUninstall::Leave;
    let mut foreign_entry = false;
    edit(&config_file(home), backup, |text| {
        let Some(text) = text else {
            return Ok(None);
        };
        let planned = config::plan_uninstall(text, &wanted, original.as_deref())?;
        decided = planned.step;
        foreign_entry = planned.foreign_entry;
        Ok(Some(planned.text))
    })?;
    let original_lost = unusable.filter(|_| decided == OnUninstall::Remove);
    // Only now that the configuration is written. A run killed before
    // this line leaves the original in both places.
    let original_left = match original_lost {
        Some(_) => None,
        None => saved.forget().err(),
    };
    Ok(Unregistered {
        statusline: decided,
        original_lost,
        original_left,
        foreign_entry,
    })
}

/// Whether Codex's configuration holds Babylon's server entry or
/// selection. A file that is missing or cannot be read holds neither.
pub fn is_registered(home: &Path) -> bool {
    let wanted = Wanted::running(home.join(STATUSLINE).to_string_lossy().into_owned());
    files::read(&config_file(home))
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| config::is_registered(&text, &wanted))
}

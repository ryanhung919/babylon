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

use crate::files::{self, NotWhole, Updated, when_whole};
use crate::install;
use crate::statusline_slot::{OnInstall, OnUninstall, SavedOriginal, Settled, StatuslineSlot};

mod config;

pub use config::SERVER;
use config::Wanted;

/// Codex's folder inside the home directory, and its configuration.
const FOLDER: &str = ".codex";
const CONFIG: &str = ".codex/config.toml";

/// Codex's configuration file.
pub fn config_file(home: &Path) -> PathBuf {
    home.join(CONFIG)
}

/// Whether Codex is installed: it keeps a folder in the home directory.
pub fn is_present(home: &Path) -> bool {
    home.join(FOLDER).is_dir()
}

/// The server entry for this home directory, to look for and never to
/// write: a path that is not text was never written into the file, so
/// its nearest text finds nothing.
fn sought(home: &Path) -> Wanted {
    let program = install::statusline_symlink(home);
    Wanted::running(program.to_string_lossy().into_owned())
}

/// The server entry for this home directory. Its path must be text, to be
/// written into TOML.
fn wanted(home: &Path) -> Result<Wanted, String> {
    let program = install::statusline_symlink(home);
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
/// file that is not UTF-8 or not TOML is not whole. The caller says what
/// that means: it may be on its way in, and worth reading again.
fn as_text(bytes: Option<&[u8]>) -> Result<Option<&str>, String> {
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_string())?;
    config::check_whole(text)?;
    Ok(Some(text))
}

/// Edits the configuration into what `plan` makes of its bytes, keeping
/// the file as it was in `backup`. `plan` runs again whenever it reported
/// the file as not whole or the file changed underneath the edit; `None`
/// leaves the file alone.
fn edit(
    path: &Path,
    backup: &Path,
    mut plan: impl FnMut(Option<&[u8]>, &mut NotWhole) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    let updated =
        when_whole(|not_whole| files::update(path, backup, |bytes| plan(bytes, not_whole)))
            .map_err(|problem| about(path, problem))?;
    Ok(updated == Updated::Rewritten)
}

/// Checks, without changing anything, that [`register`] would be able to
/// edit the configuration and to save the selection it replaces.
pub fn check_registrable(home: &Path, slot: &StatuslineSlot) -> Result<(), String> {
    let path = config_file(home);
    let wanted = wanted(home)?;
    when_whole(|not_whole| {
        let target = files::follow_symlinks(&path)?;
        let seen = files::read(&target)?;
        let original = as_text(seen.as_deref()).inspect_err(|_| not_whole.saw(seen.as_deref()))?;
        let planned = config::plan_install(original.unwrap_or(""), &wanted, slot.replace)?;
        if original != Some(planned.text.as_str()) {
            // The edit writes a new file beside the configuration and
            // renames it into place. A symlink that leads nowhere has no
            // file yet, and may have no folder.
            if original.is_some() {
                files::check_writable(&target)?;
            }
            files::check_folder_writable(target.parent().unwrap_or(Path::new("/")))?;
        }
        slot.saved.check_can_follow(&planned.step)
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
/// `slot.saved`: if that fails, the configuration is not written. The
/// caller holds Babylon's lock.
pub fn register(home: &Path, backup: &Path, slot: &StatuslineSlot) -> Result<Registered, String> {
    let wanted = wanted(home)?;
    let mut decided = OnInstall::Leave;
    let rewritten = edit(&config_file(home), backup, |bytes, not_whole| {
        let original = as_text(bytes).inspect_err(|_| not_whole.saw(bytes))?;
        let planned = config::plan_install(original.unwrap_or(""), &wanted, slot.replace)?;
        slot.saved.follow(&planned.step)?;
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
    /// What became of the saved original.
    pub original: Settled,
    /// Whether a `babylon-statusline` server entry that is not Babylon's
    /// was left in the configuration.
    pub foreign_entry: bool,
    /// Why the configuration was left as it is although Babylon's entries
    /// may be in it: it could not be read, or it names Babylon's server
    /// and is not whole TOML. The saved original is then left too.
    pub unsearched: Option<String>,
}

impl Unregistered {
    /// The configuration was left alone, because of `problem`.
    fn unsearched(problem: String) -> Unregistered {
        Unregistered {
            statusline: OnUninstall::Leave,
            original: Settled::default(),
            foreign_entry: false,
            unsearched: Some(problem),
        }
    }
}

/// Takes Babylon's server entry out of Codex's configuration, and
/// Babylon's selection if it is still there: the original saved in `saved`
/// goes back in its place. A machine without the file is left as it is.
///
/// Uninstall is how a broken Babylon is taken off a machine, so a file
/// that cannot be searched for Babylon's entries does not stop it:
///
/// - a file that is not whole TOML and does not name Babylon's server
///   holds nothing of Babylon's, and is passed over;
/// - one that does name it is waited for, as a write in progress, and
///   then left with the reason in [`Unregistered::unsearched`];
/// - so is one that cannot be read at all.
///
/// An error is left for a file that was read and understood but could not
/// be rewritten: Babylon's entries are in it for certain.
///
/// The saved original is forgotten afterwards whatever was decided
/// ([`SavedOriginal::settle`]), but not beside a configuration left
/// unsearched: that one may still hold Babylon's selection.
pub fn unregister(
    home: &Path,
    backup: &Path,
    saved: &SavedOriginal,
) -> Result<Unregistered, String> {
    let path = config_file(home);
    let readable = files::follow_symlinks(&path).and_then(|target| files::read(&target));
    if let Err(problem) = readable {
        return Ok(Unregistered::unsearched(problem));
    }
    let restorable = saved.to_restore(|text| config::saved_value(text).map(drop));
    let wanted = sought(home);
    let mut decided = OnUninstall::Leave;
    let mut foreign_entry = false;
    // Whether the last look at the file found it naming Babylon's server
    // and not whole.
    let mut damaged = false;
    let edited = edit(&path, backup, |bytes, not_whole| {
        damaged = false;
        let text = match as_text(bytes) {
            Ok(Some(text)) => text,
            Ok(None) => return Ok(None),
            Err(_) if !config::names_server(bytes.unwrap_or_default()) => return Ok(None),
            Err(problem) => {
                damaged = true;
                not_whole.saw(bytes);
                return Err(problem);
            }
        };
        let planned = config::plan_uninstall(text, &wanted, restorable.original())?;
        foreign_entry = planned.foreign_entry;
        decided = planned.planned.step;
        Ok(Some(planned.planned.text))
    });
    match edited {
        Err(problem) if damaged => return Ok(Unregistered::unsearched(problem)),
        edited => edited?,
    };
    Ok(Unregistered {
        original: saved.settle(restorable, &decided),
        statusline: decided,
        foreign_entry,
        unsearched: None,
    })
}

/// Whether Codex's configuration holds Babylon's server entry, and with
/// it perhaps Babylon's selection. A file that is missing or cannot be
/// read holds neither.
pub fn is_registered(home: &Path) -> bool {
    let wanted = sought(home);
    files::read(&config_file(home))
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| config::is_registered(&text, &wanted))
}

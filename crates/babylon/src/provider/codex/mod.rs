//! Codex: its hook adapter (ADR 0021) and its statusline (ADR 0020).
//! Babylon touches two files of Codex's. In `~/.codex/hooks.json` it keeps
//! its managed hook entries (see `hooks_file`). In `~/.codex/config.toml`
//! it keeps only its own MCP server entry and the statusline selection
//! (see `config`), and it reads, never writes, the trust records Codex
//! keeps there. A machine without a `~/.codex` folder has no Codex, and
//! nothing is created there.
//!
//! Codex rewrites its configuration itself, by writing a new one and
//! renaming it over the old. So every edit here is the compare-and-replace
//! edit used for Claude Code's settings ([`files::update`]): the file is
//! read again just before the rename, and the edit is planned again if it
//! changed.

use std::path::{Path, PathBuf};

use super::registration::{Registered, Unregistered};
use crate::files::{self, NotWhole, Updated, when_whole};
use crate::install;
use crate::statusline_slot::{OnInstall, OnUninstall, SavedOriginal, Settled, StatuslineSlot};

mod app_server;
mod config;
#[cfg(test)]
pub(super) mod contract;
mod declaration;
pub mod discovery_config;
mod fixtures;
pub mod health;
mod hooks;
pub mod hooks_file;
mod trust;
pub mod version;

use config::{SERVER, Wanted};
pub use declaration::{CAPABILITIES, dialect};
pub use fixtures::RECORDED;
pub use hooks::{HOOK_ARGUMENTS, HOOKS, NAMESPACE, answer, parse};

/// Codex's folder inside the home directory.
const FOLDER: &str = ".codex";

/// Where Codex reads the Markdown it gives agents, below the home directory
/// and below a repository.
pub const OWN_PROMPTS: &[&str] = &[
    ".codex/AGENTS.md",
    ".codex/AGENTS.override.md",
    ".codex/skills",
    ".agents/skills",
];
pub const REPOSITORY_PROMPTS: &[&str] = &["AGENTS.md", "AGENTS.override.md", ".agents/skills"];

/// The name of Codex's program, as it is found on `PATH`.
pub const PROGRAM: &str = "codex";

/// Codex's own folder: the one it reads when `CODEX_HOME` names no other,
/// and the only one Babylon registers in.
pub fn folder(home: &Path) -> PathBuf {
    home.join(FOLDER)
}

/// The folder `CODEX_HOME` names, when it is set and not empty: Codex
/// started with it reads its configuration there instead of in `~/.codex`.
/// Orca sets it for each account, to a folder of its own that it rebuilds
/// from `~/.codex` (`docs/statusline.md`).
pub fn home_in_environment() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Codex's configuration file.
pub fn config_file(home: &Path) -> PathBuf {
    config_in(&home.join(FOLDER))
}

/// The configuration file in a Codex home folder.
pub fn config_in(folder: &Path) -> PathBuf {
    folder.join("config.toml")
}

/// Whether Codex is installed: it keeps a folder in the home directory.
pub fn is_present(home: &Path) -> bool {
    home.join(FOLDER).is_dir()
}

/// The line install prints on a machine without Codex.
pub const NOT_INSTALLED: &str = "Codex is not installed (there is no ~/.codex), so Babylon's hooks \
                                 and statusline were not registered with it\n";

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
    let text = utf8(bytes)?;
    config::check_whole(text)?;
    Ok(Some(text))
}

/// The configuration's bytes as text.
fn utf8(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_string())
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
/// edit the hooks file and the configuration, and to save the selection it
/// replaces.
pub fn check_registrable(home: &Path, slot: &StatuslineSlot) -> Result<(), String> {
    hooks_file::check_registrable(home)?;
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
            files::check_folder_writable(&target)?;
        }
        slot.saved.check_can_follow(&planned.step)
    })
    .map_err(|problem| about(&path, problem))
}

/// Registers the managed hook entries in Codex's hooks file, then adds
/// Babylon's server entry to Codex's configuration and selects it, in one
/// rewrite of each file. A selection that is replaced is saved first, in
/// `slot.saved`: if that fails, the configuration is not written. The
/// caller holds Babylon's lock.
///
/// `backup` receives the configuration as it was. The hooks file keeps a
/// copy of its own (see `hooks_file`).
pub fn register(home: &Path, backup: &Path, slot: &StatuslineSlot) -> Result<Registered, String> {
    let wanted = wanted(home)?;
    let hooks = hooks_file::register(home)?;
    let mut decided = OnInstall::Leave;
    let rewritten = edit(&config_file(home), backup, |bytes, not_whole| {
        let original = as_text(bytes).inspect_err(|_| not_whole.saw(bytes))?;
        let planned = config::plan_install(original.unwrap_or(""), &wanted, slot.replace)?;
        slot.saved.follow(&planned.step)?;
        decided = planned.step;
        Ok(Some(planned.text))
    })?;
    Ok(Registered {
        rewritten: rewritten || hooks.changed,
        duplicates: hooks.duplicates,
        statusline: decided,
        approval: hooks.approval_owed(home),
    })
}

/// What [`unregister`] reports for a configuration left alone because of
/// `problem`: it could not be read, or it names Babylon's server and is
/// not whole TOML. The saved original is then left too.
fn unsearched(problem: String) -> Unregistered {
    Unregistered {
        statusline: OnUninstall::Leave,
        original: Settled::default(),
        foreign_entry: None,
        unsearched: Some(format!(
            "{problem}; Babylon's entries may still be in that file, where they name a \
             `statusline` that is now gone: delete its `[mcp_servers.{SERVER}]` table and a \
             `status_line_provider` that names `{SERVER}` by hand"
        )),
    }
}

/// Takes the managed hook entries out of Codex's hooks file, then
/// Babylon's server entry out of Codex's configuration, and Babylon's
/// selection if it is still there: the original saved in `saved` goes back
/// in its place. A machine without either file is left as it is.
///
/// The hook entries go first, and a hooks file they cannot be taken out of
/// is an error that stops uninstall with the executables in place: an
/// enforcement entry left naming a program that is gone would block every
/// tool call in Codex (ADR 0005).
///
/// The configuration holds nothing that can block a call. Uninstall is how
/// a broken Babylon is taken off a machine, so a configuration that cannot
/// be searched for Babylon's entries does not stop it:
///
/// - a file that is not whole TOML, or is empty, is waited for, as
///   another program's write in progress ([`searchable`]);
/// - one that stays so and does not name Babylon's server holds nothing
///   of Babylon's, and is passed over;
/// - one that stays so and does name it is left with the reason in
///   [`Unregistered::unsearched`], as a warning for the owner;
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
    hooks_file::unregister(home)?;
    // Cleared first, so that the early returns below leave nothing a
    // killed run left beside the saved original either.
    saved.clear_leftovers();
    let path = config_file(home);
    let readable = files::follow_symlinks(&path).and_then(|target| files::read(&target));
    if let Err(problem) = readable {
        return Ok(unsearched(problem));
    }
    let restorable = saved.to_restore(check_restorable);
    let wanted = sought(home);
    let mut decided = OnUninstall::Leave;
    let mut foreign_entry = false;
    let mut unwhole = None;
    let edited = edit(&path, backup, |bytes, not_whole| {
        let Some(text) = searchable(bytes, not_whole, &mut unwhole)? else {
            return Ok(None);
        };
        let planned = config::plan_uninstall(text, &wanted, restorable.original())?;
        foreign_entry = planned.foreign_entry;
        decided = planned.planned.step;
        Ok(Some(planned.planned.text))
    });
    match (edited, unwhole) {
        (Err(problem), Some(Unwhole::NamesServer)) => {
            return Ok(unsearched(problem));
        }
        // Waited for, and still not whole: passed over, as it holds
        // nothing of Babylon's.
        (Err(_), Some(Unwhole::Nameless)) => {}
        (edited, _) => {
            edited?;
        }
    }
    Ok(Unregistered {
        original: saved.settle(restorable, &decided),
        statusline: decided,
        // A `babylon-statusline` server entry that is not Babylon's.
        foreign_entry: foreign_entry.then(|| {
            format!(
                "{} has an MCP server named `{SERVER}` that is not the entry Babylon registers, \
                 so it was left in place; if it runs Babylon's statusline it will fail now that \
                 Babylon is gone, so delete it by hand",
                path.display()
            )
        }),
        unsearched: None,
    })
}

/// Whether the text of a saved original can go back into the
/// configuration, for [`SavedOriginal::to_restore`].
fn check_restorable(text: &str) -> Result<(), String> {
    config::saved_value(text).map(drop)
}

/// What a configuration that uninstall found not whole has in it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unwhole {
    /// Babylon's server name: Babylon's entries may be in the file.
    NamesServer,
    /// Nothing that names Babylon's server.
    Nameless,
}

/// The configuration's text for uninstall to search for Babylon's
/// entries, from what one look at the file found. `None` is no file.
///
/// A file that is not whole TOML is an error, reported to `not_whole` so
/// that the file is read again for a moment ([`when_whole`]): it may be
/// another program's write in progress, with Babylon's entries still to
/// land in it. An empty file is not whole either, since a program that
/// writes in place empties the file first. `unwhole` says what such a
/// file has in it. It is set on every look, and describes the last one.
fn searchable<'a>(
    bytes: Option<&'a [u8]>,
    not_whole: &mut NotWhole,
    unwhole: &mut Option<Unwhole>,
) -> Result<Option<&'a str>, String> {
    *unwhole = None;
    let problem = match as_text(bytes) {
        Ok(Some(text)) if text.trim().is_empty() => "it is empty".to_string(),
        Ok(text) => return Ok(text),
        Err(problem) => problem,
    };
    *unwhole = Some(match config::names_server(bytes.unwrap_or_default()) {
        true => Unwhole::NamesServer,
        false => Unwhole::Nameless,
    });
    not_whole.saw(bytes);
    Err(problem)
}

/// Checks, without changing anything, that [`unregister`] would be able
/// to edit the hooks file, and to rewrite the configuration, if it would
/// rewrite it at all.
///
/// A hooks file that is not whole JSON is refused, as Claude Code's
/// settings are. The configuration is read as [`unregister`] reads it. A file that would be left as
/// it is passes, whatever state it is in: one that holds nothing of
/// Babylon's, and one that cannot be read or is not whole, which
/// [`unregister`] leaves with a warning. The error is for a file that
/// holds Babylon's entries and cannot be rewritten, so that uninstall can
/// stop before its first change and not after Claude Code's settings. It
/// tells the owner what to put right, or to delete by hand.
pub fn check_unregistrable(home: &Path, saved: &SavedOriginal) -> Result<(), String> {
    hooks_file::check_unregistrable(home)?;
    let path = config_file(home);
    let restorable = saved.to_restore(check_restorable);
    let wanted = sought(home);
    let mut unwhole = None;
    let checked = when_whole(|not_whole| {
        let read =
            files::follow_symlinks(&path).and_then(|target| Ok((files::read(&target)?, target)));
        let Ok((seen, target)) = read else {
            return Ok(());
        };
        let Some(text) = searchable(seen.as_deref(), not_whole, &mut unwhole)? else {
            return Ok(());
        };
        let planned = config::plan_uninstall(text, &wanted, restorable.original())?;
        if planned.planned.text != text {
            files::check_writable(&target)?;
            files::check_folder_writable(&target)?;
        }
        Ok(())
    });
    match checked {
        Err(_) if unwhole.is_some() => Ok(()),
        checked => checked.map_err(|problem| {
            format!(
                "{}; nothing was uninstalled. Put that right, or take Babylon's entries out of \
                 that file by hand (its `[mcp_servers.{SERVER}]` table and a \
                 `status_line_provider` that names `{SERVER}`), then run `babylon uninstall` again",
                about(&path, problem)
            )
        }),
    }
}

/// What a Codex configuration holds of Babylon's, as `babylon doctor`
/// reports it.
pub struct Found {
    /// Whether it holds Babylon's server entry for this home directory.
    pub entry: bool,
    /// Whether the owner set `enabled = false` on that entry, with which
    /// Codex does not start the server.
    pub turned_off: bool,
    /// What install, without `--replace-statusline`, would do with the
    /// selection.
    pub selection: OnInstall,
}

/// Reads the Codex configuration at `path` for what it holds of Babylon's
/// entries for `home`, and only reads. `Ok(None)`: there is no such file.
/// An error says why install could not register Babylon's entries in it.
pub fn found(path: &Path, home: &Path) -> Result<Option<Found>, String> {
    let wanted = wanted(home)?;
    let Some(bytes) = files::read(path)? else {
        return Ok(None);
    };
    let text = as_text(Some(&bytes))?.unwrap_or_default();
    config::found(text, &wanted).map(Some)
}

/// Whether Codex's configuration holds Babylon's server entry or
/// Babylon's selection. A file that is missing or cannot be read holds
/// neither.
pub fn is_registered(home: &Path) -> bool {
    let wanted = sought(home);
    files::read(&config_file(home))
        .ok()
        .flatten()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|text| config::is_registered(&text, &wanted))
}

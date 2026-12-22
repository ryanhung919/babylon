//! Reading Claude Code's `claudeMdExcludes` setting: the instruction files
//! and rules it does not load, as glob patterns over absolute paths.
//!
//! The memory documentation, `code.claude.com/docs/en/memory`, "Exclude
//! specific CLAUDE.md files", and the settings reference,
//! `claudeMdExcludes`, read on 2026-12-22: an array of glob patterns or
//! absolute paths, matched against a file's absolute path, set at any
//! settings layer, and the arrays of every layer merge. It applies to the
//! project's `CLAUDE.md` files and rules, never to managed ones.
//!
//! Read from every settings file a hook can see, as ADR 0007 asks, so
//! Babylon never loads what Claude Code excludes: the user settings, the
//! project's `.claude/settings.json` and `.claude/settings.local.json` at
//! the worktree's top folder, and the managed settings (`layers`).

use super::layers::Layers;

/// The setting's name in a settings file.
const SETTING: &str = "claudeMdExcludes";

/// Every pattern `layers` give, lowest layer first: user, project, local,
/// managed. The arrays merge, so every pattern counts whichever layer gives
/// it. A value that is not an array gives none; an entry that is not a
/// string is passed over.
pub fn md_excludes(layers: &Layers) -> Vec<String> {
    let every_layer = layers
        .user
        .iter()
        .chain(&layers.project)
        .chain(&layers.managed);
    every_layer
        .filter_map(|settings| settings.get(SETTING)?.as_array())
        .flatten()
        .filter_map(|pattern| Some(pattern.as_str()?.to_string()))
        .collect()
}

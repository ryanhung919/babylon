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
//! Read from the user settings and the managed settings (the file and its
//! drop-ins), as #26 asks. Not read, so invisible to Babylon: a
//! `--settings` file given at launch, managed settings an MDM profile or
//! the server delivers, and a project's own `.claude/settings.json` and
//! `.claude/settings.local.json`.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::project_instructions::{managed_files, managed_folder};

/// The setting's name in a settings file.
pub const SETTING: &str = "claudeMdExcludes";

/// Every pattern the user and managed settings give, the user's first. A
/// file that is missing or not JSON gives none, and so does a value that
/// is not an array; an entry that is not a string is passed over.
pub fn md_excludes(home: &Path) -> Vec<String> {
    let mut files = vec![super::user_settings(home)];
    files.extend(managed_files(&managed_folder()));
    files.iter().flat_map(|file| in_file(file)).collect()
}

fn in_file(path: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(settings) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    settings
        .get(SETTING)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pattern| Some(pattern.as_str()?.to_string()))
        .collect()
}

//! The settings files Claude Code merges that a hook can see, each read and
//! parsed once, for the settings that shape its dialect.
//!
//! The managed settings documentation, read on 2026-12-22:
//! `managed-settings.json`, then each `*.json` file of
//! `managed-settings.d/` beside it, in alphabetical order, each overriding
//! the one before. Not read, so invisible to a hook: a `--settings` file
//! given at launch, and managed settings an MDM profile or the server
//! delivers. That is a known limitation (`docs/hooks.md`).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::PROJECT_SETTINGS;

/// The folder holding the managed settings file and its drop-in folder.
#[cfg(target_os = "macos")]
const MANAGED_FOLDER: &str = "/Library/Application Support/ClaudeCode";
#[cfg(not(target_os = "macos"))]
const MANAGED_FOLDER: &str = "/etc/claude-code";

/// In a debug build, the folder the tests put managed settings in instead
/// of [`MANAGED_FOLDER`], which they must never write to or depend on. A
/// release build, which `just install` makes, does not read it.
#[cfg(debug_assertions)]
const MANAGED_FOLDER_IN_TESTS: &str = "BABYLON_TEST_CLAUDE_MANAGED_FOLDER";

/// The settings files, lowest layer first. One that is missing or not JSON
/// is left out: it sets nothing.
pub struct Layers {
    pub(super) user: Option<Value>,
    /// The project's settings, then its local ones.
    pub(super) project: Vec<Value>,
    /// In the order Claude Code merges them.
    pub(super) managed: Vec<Value>,
}

impl Layers {
    /// The settings on this machine for a project whose worktree's top
    /// folder is `worktree`.
    pub fn read(home: &Path, worktree: &Path) -> Layers {
        Layers {
            user: settings_in(&super::user_settings(home)),
            project: PROJECT_SETTINGS
                .iter()
                .filter_map(|name| settings_in(&worktree.join(name)))
                .collect(),
            managed: managed_files(&managed_folder())
                .iter()
                .filter_map(|file| settings_in(file))
                .collect(),
        }
    }
}

/// The settings file at `path`, `None` when it is missing or not JSON.
pub(super) fn settings_in(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub(super) fn managed_folder() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(folder) = std::env::var_os(MANAGED_FOLDER_IN_TESTS) {
        return PathBuf::from(folder);
    }
    PathBuf::from(MANAGED_FOLDER)
}

/// The managed settings files in `folder`, in the order Claude Code merges
/// them: `managed-settings.json`, then the drop-ins by name, hidden files
/// and names not ending in `.json` left out.
pub(super) fn managed_files(folder: &Path) -> Vec<PathBuf> {
    let mut drop_ins: Vec<PathBuf> = fs::read_dir(folder.join("managed-settings.d"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.starts_with('.') && name.ends_with(".json"))
        })
        .collect();
    drop_ins.sort();
    let mut files = vec![folder.join("managed-settings.json")];
    files.extend(drop_ins);
    files
}

#[cfg(test)]
mod tests {
    use super::managed_files;
    use crate::testing::Temp;

    #[test]
    fn managed_drop_ins_follow_the_file_by_name_hidden_and_other_files_left_out() {
        let temp = Temp::new();
        for name in ["20-b.json", ".hidden.json", "10-a.json", "notes.txt"] {
            temp.write(&format!("managed-settings.d/{name}"), "{}");
        }
        assert_eq!(
            managed_files(temp.path()),
            [
                temp.join("managed-settings.json"),
                temp.join("managed-settings.d/10-a.json"),
                temp.join("managed-settings.d/20-b.json"),
            ]
        );
    }
}

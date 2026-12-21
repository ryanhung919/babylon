//! Reading Claude Code's Project instructions setting, which says whether
//! `CLAUDE.md`, `AGENTS.md` or both are project instructions (ADR 0007).
//!
//! The memory documentation, `code.claude.com/docs/en/memory`, "Choose
//! which instruction files load", read on 2026-12-22: the setting is
//! `pluginConfigs."cc-plugin-agents-md@builtin".options.instructionFiles`,
//! under the plugin ID `agents-md@builtin` before Claude Code 2.1.285. It
//! is read from the user settings, a `--settings` file or the managed
//! settings, and ignored in a project's settings. The settings
//! documentation, "Settings precedence": a managed value wins over the
//! user's. The managed settings documentation: `managed-settings.json`,
//! then each `*.json` file of `managed-settings.d/` beside it, in
//! alphabetical order, each overriding the one before.
//!
//! Not read, so invisible to a hook: a `--settings` file, and managed
//! settings an MDM profile or the server delivers. That is a known
//! limitation; #26 documents the launch flags. A value Babylon does not
//! know is read as unset.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::declaration::InstructionFiles;

/// The plugin IDs the setting sits under, the current one first.
const PLUGIN_IDS: [&str; 2] = ["cc-plugin-agents-md@builtin", "agents-md@builtin"];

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

/// The setting as Claude Code would resolve it on this machine.
pub fn project_instructions(home: &Path) -> InstructionFiles {
    let managed = managed_files(&managed_folder())
        .iter()
        .rev()
        .find_map(|file| in_file(file));
    managed
        .or_else(|| in_file(&super::user_settings(home)))
        .unwrap_or(InstructionFiles::ClaudeMdOrAgentsMd)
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

/// The setting in the settings file at `path`, when it is set there to a
/// value Babylon knows. A file that is missing or not JSON sets nothing.
fn in_file(path: &Path) -> Option<InstructionFiles> {
    let text = fs::read_to_string(path).ok()?;
    let settings: Value = serde_json::from_str(&text).ok()?;
    let configs = settings.get("pluginConfigs")?;
    PLUGIN_IDS.iter().find_map(|id| {
        configs
            .get(id)?
            .get("options")?
            .get("instructionFiles")?
            .as_str()
            .and_then(InstructionFiles::named)
    })
}

#[cfg(test)]
mod tests {
    use super::{InstructionFiles, in_file, managed_files};
    use crate::testing::Temp;

    fn setting(id: &str, value: &str) -> String {
        format!(r#"{{"pluginConfigs":{{"{id}":{{"options":{{"instructionFiles":"{value}"}}}}}}}}"#)
    }

    #[test]
    fn each_value_is_read_under_either_plugin_id_the_current_one_first() {
        let temp = Temp::new();
        for (value, expected) in [
            (
                "claude-md-or-agents-md",
                InstructionFiles::ClaudeMdOrAgentsMd,
            ),
            (
                "claude-md-and-agents-md",
                InstructionFiles::ClaudeMdAndAgentsMd,
            ),
            ("claude-md", InstructionFiles::ClaudeMd),
            ("managed-only", InstructionFiles::ManagedOnly),
        ] {
            for id in ["cc-plugin-agents-md@builtin", "agents-md@builtin"] {
                let file = temp.write("settings.json", &setting(id, value));
                assert_eq!(in_file(&file), Some(expected), "{id} {value}");
            }
        }
        let both = temp.write(
            "settings.json",
            r#"{"pluginConfigs":{
                "agents-md@builtin":{"options":{"instructionFiles":"claude-md"}},
                "cc-plugin-agents-md@builtin":{"options":{"instructionFiles":"managed-only"}}}}"#,
        );
        assert_eq!(in_file(&both), Some(InstructionFiles::ManagedOnly));
    }

    #[test]
    fn a_missing_file_bad_json_or_an_unknown_value_sets_nothing() {
        let temp = Temp::new();
        assert_eq!(in_file(&temp.join("missing.json")), None);
        assert_eq!(in_file(&temp.write("bad.json", "{")), None);
        let unknown = temp.write(
            "unknown.json",
            &setting("cc-plugin-agents-md@builtin", "everything"),
        );
        assert_eq!(in_file(&unknown), None);
        let number = temp.write(
            "number.json",
            r#"{"pluginConfigs":{"cc-plugin-agents-md@builtin":{"options":{"instructionFiles":3}}}}"#,
        );
        assert_eq!(in_file(&number), None);
    }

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

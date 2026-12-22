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
//! user's. A value Babylon does not know is read as unset.

use serde_json::Value;

use super::super::declaration::InstructionFiles;
use super::layers::Layers;

/// The plugin IDs the setting sits under, the current one first.
const PLUGIN_IDS: [&str; 2] = ["cc-plugin-agents-md@builtin", "agents-md@builtin"];

/// The setting as Claude Code would resolve it from `layers`.
pub fn project_instructions(layers: &Layers) -> InstructionFiles {
    let mut highest_first = layers.managed.iter().rev().chain(&layers.user);
    highest_first
        .find_map(set_in)
        .unwrap_or(InstructionFiles::ClaudeMdOrAgentsMd)
}

/// The setting in one settings file, when it is set there to a value
/// Babylon knows.
fn set_in(settings: &Value) -> Option<InstructionFiles> {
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
    use std::path::Path;

    use super::super::layers::settings_in;
    use super::{InstructionFiles, set_in};
    use crate::testing::Temp;

    fn in_file(path: &Path) -> Option<InstructionFiles> {
        set_in(&settings_in(path)?)
    }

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
}

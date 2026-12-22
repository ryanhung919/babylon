//! What Codex's configuration says about running hook entries
//! (`docs/hooks.md`, "Trust"): the owner's approval of each, and whether
//! hooks are on at all.
//!
//! Codex runs a hook entry only when `config.toml` holds a trust record at
//! the entry's position. Babylon reads these records and never writes one:
//! approving is the owner's (ADR 0021). Nothing here computes the hash a
//! record holds, so a record that stands at the right position for an
//! entry that has since changed reads as trusted. `babylon doctor` asks
//! Codex itself for that.

use std::path::Path;

use toml::{Table, Value};

use super::{config, utf8};
use crate::files;

/// How Codex's configuration stands towards one hook entry.
#[derive(Debug, PartialEq, Eq)]
pub enum Standing {
    /// A trust record with a hash stands at the entry's position.
    Trusted,
    /// No trust record stands there, or it holds no hash: Codex skips the
    /// entry.
    Untrusted,
    /// The record is there and says `enabled = false`: Codex skips the
    /// entry.
    Off,
}

/// A Codex configuration, read for what it says about hooks.
pub struct Trust {
    doc: Table,
}

impl Trust {
    /// Reads the configuration at `config`. A missing file trusts nothing.
    /// The error says why the file cannot be read.
    pub fn read(config: &Path) -> Result<Trust, String> {
        let Some(bytes) = files::read(config)? else {
            return Ok(Trust { doc: Table::new() });
        };
        Ok(Trust {
            doc: config::parse(utf8(&bytes)?)?,
        })
    }

    /// The key under `[features]` that turns every hook off, when one is
    /// set to `false`. Codex reads `codex_hooks` as the former name of
    /// `hooks`.
    pub fn hooks_off(&self) -> Option<&'static str> {
        let features = self.doc.get("features")?;
        ["hooks", "codex_hooks"]
            .into_iter()
            .find(|key| features.get(key).and_then(Value::as_bool) == Some(false))
    }

    /// How the configuration stands towards the hook entry whose trust
    /// record is keyed `key`.
    pub fn standing(&self, key: &str) -> Standing {
        let record = self
            .doc
            .get("hooks")
            .and_then(|hooks| hooks.get("state"))
            .and_then(|state| state.get(key))
            .and_then(Value::as_table);
        match record {
            Some(record) if record.get("trusted_hash").is_some_and(Value::is_str) => {
                match record.get("enabled").and_then(Value::as_bool) {
                    Some(false) => Standing::Off,
                    _ => Standing::Trusted,
                }
            }
            _ => Standing::Untrusted,
        }
    }
}

impl Trust {
    /// How the configuration stands towards the handler at `handler` in the
    /// group at `group` of `event`'s list, and the key of the record that
    /// says so. `files` are the paths of the hooks file a record counts
    /// under. `None` when there is no such record.
    pub fn standing_at(
        &self,
        files: [Option<&Path>; 2],
        event: &str,
        group: usize,
        handler: usize,
    ) -> Option<(Standing, String)> {
        files.into_iter().flatten().find_map(|file| {
            let key = key(file, event, group, handler);
            match self.standing(&key) {
                Standing::Untrusted => None,
                standing => Some((standing, key)),
            }
        })
    }
}

/// The key of the trust record for the handler at `handler` in the group
/// at `group` of `event`'s list, both counted from zero, in the hooks file
/// at `file`. Codex writes the event in snake case.
pub fn key(file: &Path, event: &str, group: usize, handler: usize) -> String {
    format!("{}:{}:{group}:{handler}", file.display(), snake_case(event))
}

/// `PreToolUse` as `pre_tool_use`.
fn snake_case(event: &str) -> String {
    let mut snake = String::new();
    for letter in event.chars() {
        if letter.is_ascii_uppercase() && !snake.is_empty() {
            snake.push('_');
        }
        snake.push(letter.to_ascii_lowercase());
    }
    snake
}

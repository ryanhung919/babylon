//! The roles subagents take in a new project, for Claude Code and for Codex.
//!
//! The project owns the catalog and the generator that writes both providers'
//! files from it. It is given those files written already, since a machine
//! may have nothing that runs the generator: `scripts/scaffold-roles.sh`.

use std::fs;
use std::io::ErrorKind;

use super::Project;
use super::overlay::{File, Layer};

const CATALOG: File = File {
    path: "docs/agents/roles.toml",
    text: include_str!("overlays/base/agents/roles.toml"),
};

/// What every project gets beside the base layer.
pub const ROLES: Layer = Layer {
    files: &[
        File {
            path: "scripts/sync_agents.py",
            text: include_str!("../../../../scripts/sync_agents.py"),
        },
        CATALOG,
        File {
            path: ".claude/agents/implementer.md",
            text: include_str!("overlays/base/agents/claude/implementer.md"),
        },
        File {
            path: ".claude/agents/reviewer.md",
            text: include_str!("overlays/base/agents/claude/reviewer.md"),
        },
        File {
            path: ".claude/agents/scout.md",
            text: include_str!("overlays/base/agents/claude/scout.md"),
        },
        File {
            path: ".codex/config.toml",
            text: include_str!("overlays/base/agents/config.toml"),
        },
        File {
            path: ".codex/agents/implementer.toml",
            text: include_str!("overlays/base/agents/codex/implementer.toml"),
        },
        File {
            path: ".codex/agents/reviewer.toml",
            text: include_str!("overlays/base/agents/codex/reviewer.toml"),
        },
        File {
            path: ".codex/agents/scout.toml",
            text: include_str!("overlays/base/agents/codex/scout.toml"),
        },
    ],
    ..Layer::EMPTY
};

/// Whether the project's catalog is another one than it is given. Its roles
/// are then the owner's, and those of the catalog given do not belong there.
pub fn owner_has_a_catalog(project: &Project) -> Result<bool, String> {
    let path = project.folder.join(CATALOG.path);
    match fs::read(&path) {
        Ok(text) => Ok(text != CATALOG.text.as_bytes()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

/// Whether the generator writes this file from the catalog.
pub fn comes_from_the_catalog(file: &File) -> bool {
    [".claude/agents/", ".codex/agents/"]
        .iter()
        .any(|folder| file.path.starts_with(folder))
}

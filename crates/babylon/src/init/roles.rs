//! The roles subagents take in a new project, for Claude Code and for Codex.
//!
//! The project owns the catalog and the generator that writes both providers'
//! files from it. It is given those files written already, since a machine
//! may have nothing that runs the generator: `scripts/scaffold-roles.sh`.

use super::overlay::{File, Layer};

/// What every project gets beside the base layer.
pub const ROLES: Layer = Layer {
    files: &[
        File {
            path: "scripts/sync_agents.py",
            text: include_str!("../../../../scripts/sync_agents.py"),
        },
        File {
            path: "docs/agents/roles.toml",
            text: include_str!("overlays/base/agents/roles.toml"),
        },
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

//! What Claude Code's hooks can do and which instruction files it loads by
//! itself, declared as data for the resolver core (ADR 0022). Each value
//! names its source.

use crate::resolver::{
    Capabilities, DecisionClass, Dialect, EventClass, Exclusion, Group, Held, Imports, Limit,
    NativeHeld, Root, Rules, StartSource, Take, Unit, When,
};

use DecisionClass::{Allow, AllowWithContext, Notice, Refuse};

pub const CAPABILITIES: Capabilities = Capabilities {
    // ADR 0022, Capabilities: `PreToolUse` fires for every tool.
    intercepts_tools: true,
    // ADR 0022, Capabilities: 10,000 characters, on the context channel and
    // the refusal channel alike.
    context_limit: Limit {
        size: 10_000,
        unit: Unit::Characters,
    },
    refusal_limit: Limit {
        size: 10_000,
        unit: Unit::Characters,
    },
    // ADR 0022, Capabilities: `Read`, `Grep` and `Glob`.
    structured_tools: true,
    // ADR 0022, Capabilities: a subagent's payloads carry `agent_id`.
    subagent_identity: true,
    // ADR 0022, Capabilities: the `source` of `SessionStart`.
    start_sources: &[
        StartSource::Startup,
        StartSource::Resume,
        StartSource::Clear,
        StartSource::Compact,
        StartSource::Fork,
    ],
    // ADR 0022, Capabilities: `PreCompact` and `PostCompact`.
    compaction_signals: true,
    // ADR 0022, Capabilities: a `SessionStart` with source `compact`.
    compact_sourced_start: true,
    // ADR 0022, Capabilities: `PostToolBatch`.
    response_boundary: true,
    // ADR 0007: `InstructionsLoaded` is not used at runtime.
    reports_loaded: false,
    // ADR 0022, Capabilities, "Events that carry a notice"; the hooks
    // reference (code.claude.com/docs/en/hooks): `PreToolUse` reads
    // `additionalContext` and `permissionDecision: "deny"` with a reason.
    carries: &[
        (EventClass::SessionStarted, &[Allow, Notice]),
        (EventClass::SubagentStarted, &[Allow, Notice]),
        (EventClass::ToolUse, &[Allow, AllowWithContext, Refuse]),
        (EventClass::ResponseBoundary, &[Allow, Notice]),
        (EventClass::ResponseFinished, &[Allow]),
        (EventClass::CompactionStarting, &[Allow]),
        (EventClass::CompactionFinished, &[Allow]),
        (EventClass::SessionEnded, &[Allow]),
    ],
};

pub const DIALECT: Dialect = Dialect {
    candidates: &[
        // ADR 0022, Dialect as data; ADR 0007.
        Group {
            names: &["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"],
            take: Take::Every,
            when: When::Always,
        },
        // ADR 0007: the Project instructions setting's default reads
        // `AGENTS.md` only where no file of the group above is present in
        // the directory or above. Reading the setting itself is #25.
        Group {
            names: &["AGENTS.md"],
            take: Take::Every,
            when: When::NoEarlierGroupInChain,
        },
    ],
    // ADR 0022, Dialect as data: every ancestor within the repository.
    root: Root::Repository,
    // ADR 0022, Dialect as data; ADR 0007: `@` imports.
    imports: Some(Imports::At),
    // ADR 0022, Dialect as data; ADR 0007: `.claude/rules` with `paths:`.
    rules: Some(Rules {
        directory: ".claude/rules",
        path_scoped: true,
    }),
    // ADR 0007: `claudeMdExcludes` from every settings layer, read by #25.
    exclusions: &[Exclusion::Patterns {
        setting: "claudeMdExcludes",
    }],
    // ADR 0022, Dialect as data: no budget.
    budget: None,
    // ADR 0022, Dialect as data; ADR 0007.
    native_held: NativeHeld {
        at_start: Held::CwdChain,
        after_compaction: Held::RootSet,
        subagent: Held::Nothing,
        after_clear: Held::Nothing,
    },
};

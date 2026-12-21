//! What Claude Code's hooks can do and which instruction files it loads by
//! itself, declared as data for the resolver core (ADR 0022). Each value
//! names a primary source:
//!
//! - the hooks reference, `code.claude.com/docs/en/hooks`, read on
//!   2026-12-22;
//! - the payloads recorded from Claude Code 2.1.352 in
//!   `tests/fixtures/claude-code/2.1.352/`;
//! - the facts ADRs 0002 and 0007 record as verified on Claude Code
//!   2.1.332.
//!
//! A value no source shows says "not verified", and is the one that
//! degrades towards refusal or re-delivery (ADR 0022).

use crate::resolver::{
    Capabilities, DecisionClass, Dialect, EventClass, Exclusion, Group, Held, Imports, Limit,
    NativeHeld, PerAgent, Root, Rules, StartSource, Take, Unit, When,
};

use DecisionClass::{Allow, AllowWithContext, Notice, Refuse};

pub const CAPABILITIES: Capabilities = Capabilities {
    // The recorded payloads: with matcher `*`, `PreToolUse` fired before
    // every tool called, the file tools, `Bash`, an MCP tool and
    // `WebFetch` alike.
    intercepts_tools: true,
    // The hooks reference, "JSON output": `additionalContext` is capped at
    // 10,000 characters; over the cap Claude Code saves it to a file and
    // gives the model a preview.
    context_limit: Limit {
        size: 10_000,
        unit: Unit::Characters,
    },
    // Not verified: the hooks reference states no cap on what a hook
    // writes to standard error when it blocks with exit status 2. The model
    // reads the reason after Claude Code's wrapper, `PreToolUse:<tool> hook
    // error: [<command>]: `, and Babylon's `babylon hook: ` prefix. So the
    // reason itself gets the context channel's 10,000 characters less
    // 1,000 left for both, as on Codex.
    refusal_limit: Limit {
        size: 9_000,
        unit: Unit::Characters,
    },
    // The recorded payloads: `Read` names a `file_path`; `Glob` and `Grep`
    // a `path`, or none for the working directory.
    structured_tools: true,
    // ADR 0002, verified on 2.1.332: a main agent's events carry no
    // `agent_id`, and a subagent's carry its own.
    subagent_identity: true,
    // The hooks reference, "SessionStart input": `source` is `startup`,
    // `resume`, `clear`, `compact` or `fork`.
    start_sources: &[
        StartSource::Startup,
        StartSource::Resume,
        StartSource::Clear,
        StartSource::Compact,
        StartSource::Fork,
    ],
    // The hooks reference: the `PreCompact` and `PostCompact` events.
    compaction_signals: true,
    compact_sourced_start: PerAgent {
        // The hooks reference, "SessionStart input": `"compact"` after
        // compaction.
        main: true,
        // Not verified: no fixture shows a subagent's compaction followed
        // by a session start, so none is relied on.
        subagent: false,
    },
    // ADR 0002, verified on 2.1.332: `PostToolBatch` closes every batch,
    // and fires before the next model request.
    response_boundary: true,
    // ADR 0007, verified on 2.1.332: `InstructionsLoaded` arrives after
    // the `PreToolUse` it would credit, and not at all for `AGENTS.md`
    // read through the Project instructions setting, so it is not used.
    reports_loaded: false,
    // The hooks reference: `additionalContext` is read from
    // `SessionStart`, `SubagentStart`, `PreToolUse` and `PostToolBatch`
    // ("Hook additionalContext output"), and exit status 2 blocks a
    // `PreToolUse` call with standard error as the reason ("Exit code
    // output"). `docs/hooks.md`: exit status 2 was seen to block.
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

/// What the Project instructions setting tells Claude Code to read. The
/// memory documentation, `code.claude.com/docs/en/memory`, "Choose which
/// instruction files load", read on 2026-12-22; the setting is read from
/// the user and managed settings ([`super::settings::project_instructions`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionFiles {
    /// `claude-md-or-agents-md`, the default: the `CLAUDE.md` files, or the
    /// `AGENTS.md` files when there is no `CLAUDE.md`, `.claude/CLAUDE.md`
    /// or `CLAUDE.local.md` in the working directory or above it.
    ClaudeMdOrAgentsMd,
    /// `claude-md-and-agents-md`: both, each directory's `CLAUDE.md` files
    /// first, and an `AGENTS.md` already loaded, by an import or a
    /// symlink, not read twice.
    ClaudeMdAndAgentsMd,
    /// `claude-md`: the `CLAUDE.md` files only.
    ClaudeMd,
    /// `managed-only`: the project's `CLAUDE.md` files and every
    /// `AGENTS.md` are excluded; only managed instructions load, and those
    /// are never part of a chain (ADR 0007).
    ManagedOnly,
}

impl InstructionFiles {
    /// The setting's value as the settings file spells it.
    pub fn named(value: &str) -> Option<InstructionFiles> {
        match value {
            "claude-md-or-agents-md" => Some(InstructionFiles::ClaudeMdOrAgentsMd),
            "claude-md-and-agents-md" => Some(InstructionFiles::ClaudeMdAndAgentsMd),
            "claude-md" => Some(InstructionFiles::ClaudeMd),
            "managed-only" => Some(InstructionFiles::ManagedOnly),
            _ => None,
        }
    }
}

// ADR 0022, Dialect as data; ADR 0007; the memory documentation, "When
// Claude Code reads AGENTS.md".
const CLAUDE_MD: Group = Group {
    names: &["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"],
    take: Take::Every,
    when: When::Always,
};

const AGENTS_MD: [&str; 2] = ["AGENTS.md", ".claude/AGENTS.md"];

/// The candidates under each value of the setting.
const OR_AGENTS_MD: &[Group] = &[
    CLAUDE_MD,
    Group {
        names: &AGENTS_MD,
        take: Take::Every,
        when: When::NoEarlierGroupInChain,
    },
];
const AND_AGENTS_MD: &[Group] = &[
    CLAUDE_MD,
    Group {
        names: &AGENTS_MD,
        take: Take::Every,
        when: When::NotAlreadyLoaded,
    },
];
const ONLY_CLAUDE_MD: &[Group] = &[CLAUDE_MD];

/// Claude Code's dialect under the Project instructions setting `files`.
pub fn dialect(files: InstructionFiles) -> Dialect {
    Dialect {
        candidates: match files {
            InstructionFiles::ClaudeMdOrAgentsMd => OR_AGENTS_MD,
            InstructionFiles::ClaudeMdAndAgentsMd => AND_AGENTS_MD,
            InstructionFiles::ClaudeMd => ONLY_CLAUDE_MD,
            // No root candidates. Rules are read by #26.
            InstructionFiles::ManagedOnly => &[],
        },
        // The glossary's Instruction chain: the versions that apply to a
        // target "inside one worktree"; ADR 0022's dialect table, Root:
        // every ancestor within the repository. So nothing above the
        // worktree, such as `~/.claude/CLAUDE.md`, is part of a chain.
        root: Root::Repository,
        // ADR 0022, Dialect as data; ADR 0007: `@` imports. The memory
        // documentation, "Import additional files": a relative path is
        // taken from the importing file, a backslash before each space
        // keeps it in the path, code spans and fenced code blocks are
        // skipped, and imports go at most four hops deep.
        imports: Some(Imports::At { hops: 4 }),
        // ADR 0022, Dialect as data; ADR 0007: `.claude/rules` with
        // `paths:`.
        rules: Some(Rules {
            directory: ".claude/rules",
            path_scoped: true,
        }),
        // ADR 0007: `claudeMdExcludes` from every settings layer, read by
        // #26.
        exclusions: &[Exclusion::Patterns {
            setting: "claudeMdExcludes",
        }],
        // No budget shared by the chain. The memory documentation,
        // `code.claude.com/docs/en/memory`, read on 2026-12-22, names
        // per-file limits instead: "Claude Code skips a file over 4 MiB"
        // ("My CLAUDE.md is too large"), and path-scoped rules and
        // `CLAUDE.md` files in subdirectories have a smaller limit of their
        // own, past which Claude receives only a file's start. #26 marks a
        // file over its limit as not held natively.
        budget: None,
        // ADR 0022, Dialect as data; ADR 0007.
        native_held: NativeHeld {
            at_start: Held::CwdChain,
            after_compaction: Held::RootSet,
            subagent: Held::Nothing,
            after_clear: Held::Nothing,
        },
    }
}

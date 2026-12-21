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

pub const DIALECT: Dialect = Dialect {
    candidates: &[
        // ADR 0022, Dialect as data; ADR 0007.
        Group {
            names: &["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"],
            take: Take::Every,
            when: When::Always,
        },
        // ADR 0007: the Project instructions setting reads `AGENTS.md` and
        // `.claude/AGENTS.md`; its default, only where no file of the
        // group above is present in the directory or above. Reading the
        // setting itself is #25.
        Group {
            names: &["AGENTS.md", ".claude/AGENTS.md"],
            take: Take::Every,
            when: When::NoEarlierGroupInChain,
        },
    ],
    // ADR 0007, Discovery dialects, "Target hierarchy, not session
    // directory": the walk goes up from the target, through every ancestor
    // within its repository; "User and managed scope": nothing above it,
    // such as `~/.claude/CLAUDE.md`, is part of a chain.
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
    // No size budget. Not verified: neither ADR 0007 nor the Claude Code
    // memory documentation it was written from names a limit on what
    // Claude Code loads from instruction files, so none is assumed. A
    // budget that exists would only make native-held credit too generous
    // for a file it cuts; #35 checks it live.
    budget: None,
    // ADR 0022, Dialect as data; ADR 0007.
    native_held: NativeHeld {
        at_start: Held::CwdChain,
        after_compaction: Held::RootSet,
        subagent: Held::Nothing,
        after_clear: Held::Nothing,
    },
};

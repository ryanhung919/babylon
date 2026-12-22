//! What Codex's hooks can do and which instruction files it loads by
//! itself, declared as data for the resolver core (ADR 0022). Each value
//! names its source: a section of `docs/codex-resolver-facts.md`, read in
//! Codex's source at `rust-v0.179.0`.

use super::discovery_config::DiscoveryConfig;
use crate::resolver::{
    Budget, Capabilities, DecisionClass, Dialect, EventClass, Exclusion, Group, Held, Limit,
    NativeHeld, OverBudget, PerAgent, Root, StartSource, Take, Unit, When,
};

use DecisionClass::{Allow, AllowWithContext, Notice, Refuse};

pub const CAPABILITIES: Capabilities = Capabilities {
    // Facts B2 and "Summary for the contract", Gate: `PreToolUse` fires
    // before every tool except hosted ones, such as web search.
    intercepts_tools: true,
    // Facts B3: `additionalContextLimit` defaults to 2,500 tokens of 4
    // bytes each. Babylon's entry does not raise it: changing the entry
    // would cost the owner a re-approval (ADR 0022).
    context_limit: Limit {
        size: 10_000,
        unit: Unit::Bytes,
    },
    // Facts B3: a refusal travels as the call's output, cut as a whole at
    // 10,000 bytes x 1.2 = 12,000 for a model Codex does not know; bundled
    // models allow more. The model reads it inside Codex's wrapper,
    // `Command blocked by PreToolUse hook: <reason>` or `Tool call blocked
    // by PreToolUse hook: <reason>. Tool: <tool_name>`, after Babylon's own
    // `babylon hook: ` prefix. So the reason itself gets 11,000 bytes,
    // leaving 1,000 for both wrappers. An owner who lowers
    // `tool_output_token_limit` lowers the real limit; Babylon does not read it.
    refusal_limit: Limit {
        size: 11_000,
        unit: Unit::Bytes,
    },
    // Facts B2 and "Differences from Claude Code": Codex reads and searches
    // through the shell; its only file tool is `apply_patch`, a write.
    structured_tools: false,
    // Facts B9: `agent_id` is the subagent's own; `session_id` is the
    // root's.
    subagent_identity: true,
    // Facts B7, B8: the main agent's `SessionStart` sources.
    start_sources: &[
        StartSource::Startup,
        StartSource::Resume,
        StartSource::Clear,
        StartSource::Compact,
        StartSource::Fork,
    ],
    // Facts B7: `PreCompact` and `PostCompact`, with `agent_id` for a
    // subagent.
    compaction_signals: true,
    // Facts B7: a compact-sourced `SessionStart` for the main agent; a
    // subagent gets `SubagentStart` and never one.
    compact_sourced_start: PerAgent {
        main: true,
        subagent: false,
    },
    // Facts B4, ADR 0022 "Response boundary on Codex": `PreModelRequest`
    // with `kind: "sampling"`.
    response_boundary: true,
    // Facts "Summary for the contract": Codex reports nothing it loaded.
    reports_loaded: false,
    // Facts B2: `PreToolUse` reads `additionalContext`. `docs/hooks.md`,
    // "Observed on Codex 0.179.0": exit status 2 with a reason on standard
    // error blocks a call, and `SessionStart` reads `additionalContext`. Facts B4:
    // `PreModelRequest` is an observer whose output is ignored. Facts B9:
    // `SubagentStart` carries no notice Babylon relies on.
    carries: &[
        (EventClass::SessionStarted, &[Allow, Notice]),
        (EventClass::SubagentStarted, &[Allow]),
        (EventClass::ToolUse, &[Allow, AllowWithContext, Refuse]),
        (EventClass::ResponseBoundary, &[Allow]),
        (EventClass::ResponseFinished, &[Allow]),
        (EventClass::CompactionStarting, &[Allow]),
        (EventClass::CompactionFinished, &[Allow]),
        (EventClass::SessionEnded, &[Allow]),
    ],
};

/// The candidate names Codex always tries first. Facts A1.
const ALWAYS: [&str; 2] = ["AGENTS.override.md", "AGENTS.md"];

/// Codex's dialect under its configuration `config`
/// ([`super::discovery_config::read`]).
pub fn dialect(config: DiscoveryConfig) -> Dialect {
    let mut names: Vec<String> = ALWAYS.iter().map(|name| (*name).to_string()).collect();
    // Facts A1: a fallback name that is empty, `.` or `..`, or holds `/` or
    // a NUL, is ignored, and so is a repeat.
    for name in config.fallbacks {
        let ignored = name.is_empty()
            || name == "."
            || name == ".."
            || name.contains(['/', '\0'])
            || names.contains(&name);
        if !ignored {
            names.push(name);
        }
    }
    Dialect {
        // Facts A1: in each directory, the first present of
        // `AGENTS.override.md`, `AGENTS.md` and
        // `project_doc_fallback_filenames`.
        candidates: vec![Group {
            names,
            take: Take::FirstPresent,
            when: When::Always,
        }],
        // Facts A2: the nearest `project_root_markers` entry, `.git` by
        // default, a file or a folder; the working directory alone when
        // none, or when the list is empty.
        root: Root::NearestMarker(config.markers),
        // Facts A5: no imports and no rules.
        imports: None,
        rules: None,
        // Facts A8: a project marked `trust_level = "untrusted"` has no
        // chain. Facts A4: `project_doc_max_bytes = 0` turns project
        // instructions off.
        exclusions: vec![
            Exclusion::UntrustedProject {
                untrusted: config.untrusted,
            },
            Exclusion::ZeroBudget,
        ],
        // Facts A4: `project_doc_max_bytes`, 32 KiB by default, shared by
        // the chain and consumed root first: the file that crosses it is
        // cut, and deeper ones skipped. A file empty after trimming takes
        // none of it.
        budget: Some(Budget {
            bytes: config.max_bytes,
            over: OverBudget::CutDeepestFirst,
        }),
        native_held: NativeHeld {
            // Facts A6: the chain for the session's working directory, held
            // whole where the budget allows.
            at_start: Held::CwdChain,
            // Facts B7, "Summary for the contract", After compaction: Codex
            // re-sends the chain it cached when the epoch began.
            after_compaction: Held::EpochStart,
            // Facts B9 and ADR 0022: a subagent and a clear are credited
            // nothing until a fixture proves otherwise.
            subagent: Held::Nothing,
            after_clear: Held::Nothing,
        },
    }
}

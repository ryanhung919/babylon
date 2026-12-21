//! Each adapter's declarations for the resolver core (ADR 0022), and the
//! agent every payload is read with, checked against ADR 0022's tables.
//! Every expected value is written by hand.

use std::path::Path;

use super::{Parsed, Provider, claude};
use crate::resolver::{
    Agent, Budget, DecisionClass, Dialect, Event, EventClass, EventKind, Exclusion, Held, Imports,
    Limit, NativeHeld, OverBudget, PerAgent, Root, Rules, StartSource, Take, Unit, When,
};

const ALL_SOURCES: [StartSource; 5] = [
    StartSource::Startup,
    StartSource::Resume,
    StartSource::Clear,
    StartSource::Compact,
    StartSource::Fork,
];

/// ADR 0022, Capabilities, one assertion per row.
#[test]
fn each_provider_declares_the_capabilities_adr_0022_lists() {
    let claude = Provider::Claude.capabilities();
    let codex = Provider::Codex.capabilities();

    assert!(claude.intercepts_tools);
    assert!(codex.intercepts_tools);

    assert_eq!(
        claude.context_limit,
        Limit {
            size: 10_000,
            unit: Unit::Characters
        }
    );
    // Not verified: the context channel's cap, less 1,000 for Claude
    // Code's wrapper and Babylon's prefix.
    assert_eq!(
        claude.refusal_limit,
        Limit {
            size: 9_000,
            unit: Unit::Characters
        }
    );
    assert_eq!(
        codex.context_limit,
        Limit {
            size: 10_000,
            unit: Unit::Bytes
        }
    );
    // 12,000 bytes for the whole tool output, less 1,000 for Codex's
    // wrapper and Babylon's prefix.
    assert_eq!(
        codex.refusal_limit,
        Limit {
            size: 11_000,
            unit: Unit::Bytes
        }
    );

    assert!(claude.structured_tools);
    assert!(!codex.structured_tools);

    assert!(claude.subagent_identity);
    assert!(codex.subagent_identity);

    assert_eq!(claude.start_sources, ALL_SOURCES);
    assert_eq!(codex.start_sources, ALL_SOURCES);

    assert!(claude.compaction_signals);
    assert!(codex.compaction_signals);
    // A compact-sourced start for the main agent only, on both.
    let main_only = PerAgent {
        main: true,
        subagent: false,
    };
    assert_eq!(claude.compact_sourced_start, main_only);
    assert_eq!(codex.compact_sourced_start, main_only);

    assert!(claude.response_boundary);
    assert!(codex.response_boundary);

    assert!(!claude.reports_loaded);
    assert!(!codex.reports_loaded);

    // Both are governed today (ADR 0022).
    assert!(claude.governed());
    assert!(codex.governed());
}

/// Which decisions each kind of event can carry, as a grid of allow,
/// allow with context, refuse and notice, written out by hand for each
/// provider.
#[test]
fn each_provider_declares_which_decisions_each_event_can_carry() {
    let grid = |provider: Provider| -> Vec<(EventClass, [bool; 4])> {
        EventClass::ALL
            .into_iter()
            .map(|event| {
                let carries = DecisionClass::ALL
                    .map(|decision| provider.capabilities().can_carry(event, decision));
                (event, carries)
            })
            .collect()
    };
    let (yes, no) = (true, false);
    //                                         allow, context, refuse, notice
    assert_eq!(
        grid(Provider::Claude),
        [
            (EventClass::SessionStarted, [yes, no, no, yes]),
            (EventClass::SubagentStarted, [yes, no, no, yes]),
            (EventClass::ToolUse, [yes, yes, yes, no]),
            (EventClass::ResponseBoundary, [yes, no, no, yes]),
            (EventClass::ResponseFinished, [yes, no, no, no]),
            (EventClass::CompactionStarting, [yes, no, no, no]),
            (EventClass::CompactionFinished, [yes, no, no, no]),
            (EventClass::SessionEnded, [yes, no, no, no]),
        ]
    );
    assert_eq!(
        grid(Provider::Codex),
        [
            (EventClass::SessionStarted, [yes, no, no, yes]),
            (EventClass::SubagentStarted, [yes, no, no, no]),
            (EventClass::ToolUse, [yes, yes, yes, no]),
            (EventClass::ResponseBoundary, [yes, no, no, no]),
            (EventClass::ResponseFinished, [yes, no, no, no]),
            (EventClass::CompactionStarting, [yes, no, no, no]),
            (EventClass::CompactionFinished, [yes, no, no, no]),
            (EventClass::SessionEnded, [yes, no, no, no]),
        ]
    );
}

/// The candidate groups of `dialect`, as names, take and when.
fn groups(dialect: &Dialect) -> Vec<(Vec<&str>, &Take, &When)> {
    dialect
        .candidates
        .iter()
        .map(|group| {
            let names = group.names.iter().map(String::as_str).collect();
            (names, &group.take, &group.when)
        })
        .collect()
}

/// ADR 0022, Dialect as data, one assertion per row, as each provider's
/// defaults.
#[test]
fn each_provider_declares_the_dialect_adr_0022_describes() {
    let claude = claude::dialect(claude::InstructionFiles::ClaudeMdOrAgentsMd, Vec::new());
    assert_eq!(
        groups(&claude),
        [
            (
                vec!["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"],
                &Take::Every,
                &When::Always
            ),
            (
                vec!["AGENTS.md", ".claude/AGENTS.md"],
                &Take::Every,
                &When::NoEarlierGroupInChain
            ),
        ]
    );
    assert_eq!(claude.root, Root::Repository);
    assert_eq!(claude.imports, Some(Imports::At { hops: 4 }));
    assert_eq!(
        claude.rules,
        Some(Rules {
            directory: ".claude/rules",
            path_scoped: true,
            unscoped_at_top: true
        })
    );
    assert_eq!(
        claude.exclusions,
        [Exclusion::Patterns {
            setting: "claudeMdExcludes",
            patterns: Vec::new()
        }]
    );
    assert_eq!(
        claude.budget,
        Some(Budget {
            bytes: 4_194_304,
            over: OverBudget::SkipEachFileOver
        })
    );
    assert_eq!(
        claude.native_held,
        NativeHeld {
            at_start: Held::CwdChain,
            after_compaction: Held::RootSet,
            subagent: Held::Nothing,
            after_clear: Held::Nothing,
        }
    );

    let nowhere = Path::new("/nonexistent");
    let place = crate::resolver::Place {
        worktree: nowhere,
        target: nowhere,
        home: nowhere,
    };
    let codex = Provider::Codex.dialect(nowhere, &place);
    assert_eq!(
        groups(&codex),
        [(
            vec!["AGENTS.override.md", "AGENTS.md"],
            &Take::FirstPresent,
            &When::Always
        )]
    );
    assert_eq!(codex.root, Root::NearestMarker(vec![".git".to_string()]));
    assert_eq!(codex.imports, None);
    assert_eq!(codex.rules, None);
    assert_eq!(
        codex.exclusions,
        [
            Exclusion::UntrustedProject { untrusted: false },
            Exclusion::ZeroBudget
        ]
    );
    assert_eq!(
        codex.budget,
        Some(Budget {
            bytes: 32_768,
            over: OverBudget::CutDeepestFirst
        })
    );
    assert_eq!(
        codex.native_held,
        NativeHeld {
            at_start: Held::CwdChain,
            after_compaction: Held::EpochStart,
            subagent: Held::Nothing,
            after_clear: Held::Nothing,
        }
    );
}

/// The memory documentation, "Choose which instruction files load": each
/// value of Claude Code's Project instructions setting, as candidates.
#[test]
fn claude_codes_candidates_follow_its_project_instructions_setting() {
    use claude::InstructionFiles::{ClaudeMd, ClaudeMdAndAgentsMd, ManagedOnly};
    let claude_md = (
        vec!["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"],
        &Take::Every,
        &When::Always,
    );
    assert_eq!(
        groups(&claude::dialect(ClaudeMdAndAgentsMd, Vec::new())),
        [
            claude_md.clone(),
            (
                vec!["AGENTS.md", ".claude/AGENTS.md"],
                &Take::Every,
                &When::NotAlreadyLoaded
            ),
        ]
    );
    // Under `managed-only` a subdirectory's `CLAUDE.md` still loads on
    // demand.
    assert_eq!(
        groups(&claude::dialect(ManagedOnly, Vec::new())),
        [(claude_md.0.clone(), &Take::Every, &When::BelowTop)]
    );
    assert_eq!(groups(&claude::dialect(ClaudeMd, Vec::new())), [claude_md]);
}

/// Every registered hook has a reading of the same event and kind, so the
/// event install registers is read, and fails as it is registered to.
#[test]
fn every_registered_hook_is_read_with_its_registered_kind() {
    for provider in Provider::ALL {
        for hook in provider.hooks() {
            let payload = format!(
                r#"{{"hook_event_name":"{}","cwd":"/work","tool_name":"x","tool_input":{{}}}}"#,
                hook.event
            );
            let Parsed::Event { reading, .. } = provider.parse(payload.as_bytes()) else {
                panic!("{} is registered but not read", hook.event);
            };
            assert_eq!(
                (reading.event, reading.kind),
                (hook.event, hook.kind),
                "{}",
                provider.name()
            );
        }
    }
}

/// The event a session-start `payload` is read as, by `provider`.
fn session_start(provider: Provider, fields: &str) -> Event {
    let payload = format!(r#"{{"hook_event_name":"SessionStart","cwd":"/work"{fields}}}"#);
    match provider.parse(payload.as_bytes()) {
        Parsed::Event { event, .. } => event,
        _ => panic!("{payload} was not read"),
    }
}

/// Every event carries its agent: the provider's namespace, the session
/// and the subagent. A payload without a session id, or with one of the
/// wrong type, is still read until per-agent state needs one (ADR 0022).
#[test]
fn every_event_carries_its_agent_in_the_providers_namespace() {
    for provider in Provider::ALL {
        let named = session_start(provider, r#","session_id":"s-1","agent_id":"a-2""#);
        assert_eq!(
            named.agent,
            Agent {
                namespace: provider.name(),
                session: Some("s-1".to_string()),
                agent: Some("a-2".to_string()),
            }
        );
        let main = session_start(provider, r#","session_id":"s-1","agent_id":null"#);
        assert_eq!(main.agent.agent, None);
        let anonymous = session_start(provider, "");
        assert_eq!(
            anonymous.agent,
            Agent {
                namespace: provider.name(),
                session: None,
                agent: None,
            }
        );

        // Until #27 makes them required, one of the wrong type is read
        // as unknown, never as malformed.
        let wrong = session_start(provider, r#","session_id":7,"agent_id":["a"]"#);
        assert_eq!(wrong.agent, anonymous.agent);
    }
    assert_eq!(Provider::Claude.name(), "claude");
    assert_eq!(Provider::Codex.name(), "codex");
}

/// A session start says how it started. A source Babylon does not know,
/// one of the wrong type, or none, is read as unknown rather than refused.
#[test]
fn a_session_start_is_read_with_its_source() {
    let source = |provider: Provider, fields: &str| match session_start(provider, fields).kind {
        EventKind::SessionStarted { source } => source,
        other => panic!("{other:?} is not a session start"),
    };
    for provider in Provider::ALL {
        for (word, expected) in [
            ("startup", StartSource::Startup),
            ("resume", StartSource::Resume),
            ("clear", StartSource::Clear),
            ("compact", StartSource::Compact),
            ("fork", StartSource::Fork),
        ] {
            assert_eq!(
                source(provider, &format!(r#","source":"{word}""#)),
                Some(expected)
            );
        }
        assert_eq!(source(provider, r#","source":"teleport""#), None);
        assert_eq!(source(provider, r#","source":5"#), None);
        assert_eq!(source(provider, ""), None);
    }
}

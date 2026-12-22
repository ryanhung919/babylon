//! Capabilities (ADR 0022): what a provider's hooks can do, declared by its
//! adapter as data, and the core's rules over them. A capability is a
//! value, never a provider's name, so every rule here reads values only.

use super::decision::DecisionClass;
use super::event::{EventClass, StartSource, ToolClass};

/// What a provider's hooks can do, as its adapter declares it.
#[derive(Debug)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the contract declares more than the core reads today (ADR 0022)"
    )
)]
pub struct Capabilities {
    /// A tool call reaches Babylon before the tool runs.
    pub intercepts_tools: bool,
    /// The limit of the context channel: text attached to an allowed tool
    /// call.
    pub context_limit: Limit,
    /// The limit of the refusal channel: the text of a refused tool call.
    pub refusal_limit: Limit,
    /// The provider has structured read and search tools. Without them every
    /// file access is a shell command or a write.
    pub structured_tools: bool,
    /// A subagent's events carry its own id, beside the session's.
    pub subagent_identity: bool,
    /// The ways a main agent's session start says it started.
    pub start_sources: &'static [StartSource],
    /// Compaction is reported as it starts and as it finishes.
    pub compaction_signals: bool,
    /// A compaction is followed by a session start whose source is
    /// compaction, for the main agent and for a subagent.
    pub compact_sourced_start: PerAgent,
    /// The provider reports a response boundary (ADR 0002).
    pub response_boundary: bool,
    /// The provider reports, at runtime, which instructions it loaded.
    pub reports_loaded: bool,
    /// Which decisions each kind of event can carry. An event kind that is
    /// not listed carries nothing at all.
    pub carries: &'static [(EventClass, &'static [DecisionClass])],
}

/// Whether a capability holds for the main agent and for a subagent,
/// each stated on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerAgent {
    pub main: bool,
    pub subagent: bool,
}

/// A channel's size limit: how much text the model gets whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub size: usize,
    pub unit: Unit,
}

/// What a limit counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Characters,
    Bytes,
}

impl Unit {
    /// The size of `text` in this unit. A character above U+FFFF, such as
    /// an emoji, counts as two: a provider that counts UTF-16 units sees
    /// two, and counting too many only leaves room unused.
    pub fn size(self, text: &str) -> usize {
        match self {
            Unit::Characters => text.encode_utf16().count(),
            Unit::Bytes => text.len(),
        }
    }
}

/// The two ways text reaches the model on a tool call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Attached to an allowed tool call.
    Context,
    /// The text of a refused tool call.
    Refusal,
}

impl Capabilities {
    /// Whether an event of kind `event` can carry a decision of kind
    /// `decision`.
    pub fn can_carry(&self, event: EventClass, decision: DecisionClass) -> bool {
        self.carries
            .iter()
            .find(|(kind, _)| *kind == event)
            .is_some_and(|(_, decisions)| decisions.contains(&decision))
    }
}

impl Capabilities {
    /// How the chain is delivered on the first touch of a tool of class
    /// `tool`, for a governed provider. Only a write is refused once with
    /// the chain. Every other call is allowed with the chain attached, or
    /// refused as a write is where a tool call cannot carry context (ADR
    /// 0001).
    pub fn first_touch(&self, tool: ToolClass) -> Channel {
        if tool != ToolClass::Write
            && self.can_carry(EventClass::ToolUse, DecisionClass::AllowWithContext)
        {
            Channel::Context
        } else {
            Channel::Refusal
        }
    }

    /// The limit a delivery on `channel` stays within: the declared limit
    /// of that channel, so that nothing is ever left for the provider to
    /// truncate (ADR 0002).
    pub fn limit(&self, channel: Channel) -> Limit {
        match channel {
            Channel::Context => self.context_limit,
            Channel::Refusal => self.refusal_limit,
        }
    }

    /// Whether Babylon gates this provider: only when it intercepts tools,
    /// reports a response boundary and its tool call can carry a refusal.
    /// Without any of them the core refuses nothing and claims nothing,
    /// rather than refuse every operation forever. Nothing reports an
    /// ungoverned provider yet (ADR 0022).
    pub fn governed(&self) -> bool {
        self.intercepts_tools
            && self.response_boundary
            && self.can_carry(EventClass::ToolUse, DecisionClass::Refuse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERYTHING: &[DecisionClass] = &DecisionClass::ALL;
    const ALLOW_OR_REFUSE: &[DecisionClass] = &[DecisionClass::Allow, DecisionClass::Refuse];
    const ALLOW_WITH_CONTEXT: &[DecisionClass] =
        &[DecisionClass::Allow, DecisionClass::AllowWithContext];
    const ALLOW: &[DecisionClass] = &[DecisionClass::Allow];

    /// A stand-in provider with every capability: a context channel of 100
    /// characters and a refusal channel of 300 bytes, so that a test can
    /// tell which limit it got.
    fn full() -> Capabilities {
        Capabilities {
            intercepts_tools: true,
            context_limit: Limit {
                size: 100,
                unit: Unit::Characters,
            },
            refusal_limit: Limit {
                size: 300,
                unit: Unit::Bytes,
            },
            structured_tools: true,
            subagent_identity: true,
            start_sources: &[StartSource::Startup],
            compaction_signals: true,
            compact_sourced_start: PerAgent {
                main: true,
                subagent: true,
            },
            response_boundary: true,
            reports_loaded: false,
            carries: &[
                (EventClass::SessionStarted, &[DecisionClass::Allow]),
                (EventClass::ToolUse, EVERYTHING),
            ],
        }
    }

    /// The stand-in, but its tool call carries only `tool_use`.
    fn tool_use_carries(tool_use: &'static [DecisionClass]) -> Capabilities {
        // A table row borrowed for as long as the stand-in lives: leaked,
        // which is harmless in a test.
        let carries = Box::leak(Box::new([(EventClass::ToolUse, tool_use)]));
        Capabilities { carries, ..full() }
    }

    #[test]
    fn an_event_carries_only_what_its_row_lists_and_an_unlisted_event_carries_nothing() {
        let caps = full();
        assert!(caps.can_carry(EventClass::SessionStarted, DecisionClass::Allow));
        assert!(!caps.can_carry(EventClass::SessionStarted, DecisionClass::Notice));
        assert!(caps.can_carry(EventClass::ToolUse, DecisionClass::Refuse));
        assert!(!caps.can_carry(EventClass::SessionEnded, DecisionClass::Allow));
    }

    #[test]
    fn with_a_context_channel_only_a_write_is_refused_and_every_other_class_gets_context() {
        let caps = full();
        let channels: Vec<_> = [
            ToolClass::Read,
            ToolClass::Search,
            ToolClass::Write,
            ToolClass::Shell,
            ToolClass::Mcp,
            ToolClass::Other,
        ]
        .into_iter()
        .map(|tool| caps.first_touch(tool))
        .collect();
        assert_eq!(
            channels,
            [
                Channel::Context,
                Channel::Context,
                Channel::Refusal,
                Channel::Context,
                Channel::Context,
                Channel::Context,
            ]
        );
    }

    /// A missing context channel degrades towards refusal, never towards
    /// silence: every class is refused with the chain, and the delivery
    /// takes the refusal channel's limit.
    #[test]
    fn without_a_context_channel_every_class_is_refused_and_takes_the_refusal_limit() {
        let caps = tool_use_carries(ALLOW_OR_REFUSE);
        for tool in [
            ToolClass::Read,
            ToolClass::Search,
            ToolClass::Write,
            ToolClass::Shell,
            ToolClass::Mcp,
            ToolClass::Other,
        ] {
            assert_eq!(caps.first_touch(tool), Channel::Refusal, "{tool:?}");
        }
        assert_eq!(
            caps.limit(caps.first_touch(ToolClass::Read)),
            Limit {
                size: 300,
                unit: Unit::Bytes
            }
        );
    }

    /// The limit is the declared limit of the channel the delivery travels
    /// on.
    #[test]
    fn the_limit_follows_the_channel_used() {
        let caps = full();
        assert_eq!(
            caps.limit(caps.first_touch(ToolClass::Read)),
            Limit {
                size: 100,
                unit: Unit::Characters
            }
        );
        assert_eq!(
            caps.limit(caps.first_touch(ToolClass::Write)),
            Limit {
                size: 300,
                unit: Unit::Bytes
            }
        );
    }

    /// A provider is governed only when it intercepts tools, reports a
    /// response boundary and its tool call can carry a refusal. Missing any
    /// of them, it is not governed, and the core gates nothing there.
    #[test]
    fn without_interception_a_response_boundary_or_a_refusal_a_provider_is_not_governed() {
        assert!(full().governed());

        let no_interception = Capabilities {
            intercepts_tools: false,
            ..full()
        };
        assert!(!no_interception.governed());

        let no_boundary = Capabilities {
            response_boundary: false,
            ..full()
        };
        assert!(!no_boundary.governed());

        let no_refusal = tool_use_carries(ALLOW_WITH_CONTEXT);
        assert!(!no_refusal.governed());

        let allow_only = tool_use_carries(ALLOW);
        assert!(!allow_only.governed());
    }
}

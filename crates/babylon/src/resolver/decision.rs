//! Babylon's answers to an event (ADR 0022). An adapter writes each one in
//! its provider's format, and refuses one its capabilities say the event
//! cannot carry.

/// Babylon's answer to an event.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// No objection, and nothing to say.
    Allow,
    /// No objection, and text the model reads with the tool call: the
    /// instruction chain on a first touch.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the gate (#28) attaches the chain to a first touch"
        )
    )]
    AllowWithContext(String),
    /// The operation does not run, and the text says why.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the gate (#28) refuses a first touch")
    )]
    Refuse(String),
    /// No objection, and text for the agent that belongs to no tool call:
    /// at a session start, the health notice and the project index.
    Notice(String),
}

/// A decision without its text: the other key of the table of which
/// decisions each kind of event can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionClass {
    Allow,
    AllowWithContext,
    Refuse,
    Notice,
}

impl Decision {
    /// The decision without its text.
    pub fn class(&self) -> DecisionClass {
        match self {
            Decision::Allow => DecisionClass::Allow,
            Decision::AllowWithContext(_) => DecisionClass::AllowWithContext,
            Decision::Refuse(_) => DecisionClass::Refuse,
            Decision::Notice(_) => DecisionClass::Notice,
        }
    }
}

impl DecisionClass {
    /// Every decision, in the order the contract lists them.
    #[cfg(test)]
    pub const ALL: [DecisionClass; 4] = [
        DecisionClass::Allow,
        DecisionClass::AllowWithContext,
        DecisionClass::Refuse,
        DecisionClass::Notice,
    ];

    /// The decision's name in a message.
    pub fn name(self) -> &'static str {
        match self {
            DecisionClass::Allow => "an allow",
            DecisionClass::AllowWithContext => "an allow with context",
            DecisionClass::Refuse => "a refusal",
            DecisionClass::Notice => "a notice",
        }
    }
}

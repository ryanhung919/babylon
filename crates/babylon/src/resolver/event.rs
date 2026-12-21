//! Babylon's own events (ADR 0022): what an adapter reads a payload into.
//! Every event says which agent it is from, where it happened and what
//! kind of event it is. Nothing here says which provider sent it.

use std::path::PathBuf;

/// The agent an event comes from: `(namespace, session id, agent id |
/// main)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    /// The adapter's name for its provider, used as an opaque string: two
    /// providers' sessions never share state, whatever their ids.
    pub namespace: &'static str,
    /// The session's id. Optional until per-agent state needs it (#27):
    /// a payload without one, or with one of the wrong type, is still
    /// read. #27 makes it required.
    pub session: Option<String>,
    /// The subagent's own id; `None` for the main agent.
    pub agent: Option<String>,
}

/// Babylon's own event, whatever the provider.
#[derive(Debug)]
pub struct Event {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "per-agent state (#27) keys its state by it")
    )]
    pub agent: Agent,
    /// The working directory the event happened in.
    pub cwd: PathBuf,
    pub kind: EventKind,
}

/// What happened.
#[derive(Debug)]
pub enum EventKind {
    /// A session started. `source` is `None` when the payload did not say
    /// how, or said it in a way Babylon does not know: nothing is credited
    /// for an unknown start.
    SessionStarted {
        #[cfg_attr(
            not(test),
            expect(dead_code, reason = "context epochs (#32) start from it")
        )]
        source: Option<StartSource>,
    },
    /// A subagent started.
    #[expect(dead_code, reason = "read from payloads by the next pass of #64")]
    SubagentStarted,
    /// A tool is about to run.
    ToolUse { tool: Tool },
    /// The model has been sent everything emitted so far (ADR 0002).
    #[expect(dead_code, reason = "read from payloads by the next pass of #64")]
    ResponseBoundary,
    /// The model finished its response.
    #[expect(dead_code, reason = "read from payloads by the next pass of #64")]
    ResponseFinished,
    /// Compaction is about to start.
    #[expect(dead_code, reason = "read from payloads by the next pass of #64")]
    CompactionStarting,
    /// Compaction finished.
    #[expect(dead_code, reason = "read from payloads by the next pass of #64")]
    CompactionFinished,
    /// The session ended.
    #[expect(dead_code, reason = "read from payloads by the next pass of #64")]
    SessionEnded,
}

/// The kind of an event without what it carries: the key of the table of
/// which decisions each kind of event can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventClass {
    SessionStarted,
    SubagentStarted,
    ToolUse,
    ResponseBoundary,
    ResponseFinished,
    CompactionStarting,
    CompactionFinished,
    SessionEnded,
}

/// How a session started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartSource {
    /// A new session.
    Startup,
    /// An earlier session, taken up again.
    Resume,
    /// The conversation was cleared.
    Clear,
    /// The conversation was compacted.
    Compact,
    /// A copy of another session's conversation.
    Fork,
}

/// A tool call, sorted by what the gate needs to know (ADR 0001). The gate
/// looks at the class and never at the tool's name. Each path is as the
/// tool was given it, possibly relative to the working directory.
#[derive(Debug)]
pub enum Tool {
    /// A structured read of one path.
    Read { path: PathBuf },
    /// A structured search under a root; `None` searches the working
    /// directory.
    Search { root: Option<PathBuf> },
    /// A write naming paths: every file it creates, changes, moves or
    /// deletes.
    Write { paths: Vec<PathBuf> },
    /// A shell command.
    Shell {
        #[expect(
            dead_code,
            reason = "read by target resolution from path tokens and by command policy"
        )]
        command: String,
    },
    /// A tool an MCP server provides.
    Mcp {
        #[expect(dead_code, reason = "no decision depends on the server yet")]
        server: String,
        #[expect(dead_code, reason = "no decision depends on the tool yet")]
        tool: String,
    },
    /// Any other tool.
    Other {
        #[expect(dead_code, reason = "no decision depends on the tool yet")]
        name: String,
    },
}

/// The class of a tool call, without its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), expect(dead_code, reason = "the gate (#28) decides by it"))]
pub enum ToolClass {
    Read,
    Search,
    Write,
    Shell,
    Mcp,
    Other,
}

impl EventKind {
    /// The kind without what it carries.
    pub fn class(&self) -> EventClass {
        match self {
            EventKind::SessionStarted { .. } => EventClass::SessionStarted,
            EventKind::SubagentStarted => EventClass::SubagentStarted,
            EventKind::ToolUse { .. } => EventClass::ToolUse,
            EventKind::ResponseBoundary => EventClass::ResponseBoundary,
            EventKind::ResponseFinished => EventClass::ResponseFinished,
            EventKind::CompactionStarting => EventClass::CompactionStarting,
            EventKind::CompactionFinished => EventClass::CompactionFinished,
            EventKind::SessionEnded => EventClass::SessionEnded,
        }
    }
}

impl EventClass {
    /// Every kind of event, in the order the contract lists them.
    #[cfg(test)]
    pub const ALL: [EventClass; 8] = [
        EventClass::SessionStarted,
        EventClass::SubagentStarted,
        EventClass::ToolUse,
        EventClass::ResponseBoundary,
        EventClass::ResponseFinished,
        EventClass::CompactionStarting,
        EventClass::CompactionFinished,
        EventClass::SessionEnded,
    ];

    /// The kind's name in a message.
    pub fn name(self) -> &'static str {
        match self {
            EventClass::SessionStarted => "a session start",
            EventClass::SubagentStarted => "a subagent start",
            EventClass::ToolUse => "a tool call",
            EventClass::ResponseBoundary => "a response boundary",
            EventClass::ResponseFinished => "a finished response",
            EventClass::CompactionStarting => "a compaction starting",
            EventClass::CompactionFinished => "a finished compaction",
            EventClass::SessionEnded => "a session end",
        }
    }
}

impl Tool {
    /// The tool's class, without its arguments.
    #[cfg_attr(not(test), expect(dead_code, reason = "the gate (#28) decides by it"))]
    pub fn class(&self) -> ToolClass {
        match self {
            Tool::Read { .. } => ToolClass::Read,
            Tool::Search { .. } => ToolClass::Search,
            Tool::Write { .. } => ToolClass::Write,
            Tool::Shell { .. } => ToolClass::Shell,
            Tool::Mcp { .. } => ToolClass::Mcp,
            Tool::Other { .. } => ToolClass::Other,
        }
    }

    /// The paths the tool names, as it names them.
    fn paths(&self) -> Vec<&PathBuf> {
        match self {
            Tool::Read { path } => vec![path],
            Tool::Search { root } => root.iter().collect(),
            Tool::Write { paths } => paths.iter().collect(),
            Tool::Shell { .. } | Tool::Mcp { .. } | Tool::Other { .. } => Vec::new(),
        }
    }
}

impl Event {
    /// The paths the event touches, which its targets are taken from: the
    /// working directory, and every path a tool names, taken from the
    /// working directory when it is relative.
    pub fn touched_paths(&self) -> Vec<PathBuf> {
        let mut touched = vec![self.cwd.clone()];
        if let EventKind::ToolUse { tool } = &self.kind {
            // `join` keeps an absolute path as it is.
            touched.extend(tool.paths().into_iter().map(|path| self.cwd.join(path)));
        }
        touched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_use(tool: Tool) -> Event {
        Event {
            agent: Agent {
                namespace: "stand-in",
                session: None,
                agent: None,
            },
            cwd: PathBuf::from("/outside"),
            kind: EventKind::ToolUse { tool },
        }
    }

    /// A tool that names several files, as a patch does, touches each of
    /// them as well as the working directory: a relative one taken from
    /// it, an absolute one as it is. Scope is decided over all of them.
    #[test]
    fn every_path_a_tool_names_is_touched() {
        let write = tool_use(Tool::Write {
            paths: ["notes.txt", "/projects/a/b.rs", "../c.txt"]
                .map(PathBuf::from)
                .to_vec(),
        });
        assert_eq!(
            write.touched_paths(),
            [
                "/outside",
                "/outside/notes.txt",
                "/projects/a/b.rs",
                "/outside/../c.txt"
            ]
            .map(PathBuf::from)
        );

        let read = tool_use(Tool::Read {
            path: PathBuf::from("a/b.rs"),
        });
        assert_eq!(
            read.touched_paths(),
            ["/outside", "/outside/a/b.rs"].map(PathBuf::from)
        );

        let search = tool_use(Tool::Search {
            root: Some(PathBuf::from("/projects/a")),
        });
        assert_eq!(
            search.touched_paths(),
            ["/outside", "/projects/a"].map(PathBuf::from)
        );

        // A search with no root, and a shell command, touch only the
        // working directory.
        let here = tool_use(Tool::Search { root: None });
        assert_eq!(here.touched_paths(), [PathBuf::from("/outside")]);
        let shell = tool_use(Tool::Shell {
            command: "cat /projects/a/b.rs".to_string(),
        });
        assert_eq!(shell.touched_paths(), [PathBuf::from("/outside")]);
    }

    #[test]
    fn each_tool_and_event_has_its_class() {
        let tools = [
            Tool::Read {
                path: PathBuf::from("a"),
            },
            Tool::Search { root: None },
            Tool::Write { paths: Vec::new() },
            Tool::Shell {
                command: String::new(),
            },
            Tool::Mcp {
                server: "s".to_string(),
                tool: "t".to_string(),
            },
            Tool::Other {
                name: "o".to_string(),
            },
        ];
        assert_eq!(
            tools.iter().map(Tool::class).collect::<Vec<_>>(),
            [
                ToolClass::Read,
                ToolClass::Search,
                ToolClass::Write,
                ToolClass::Shell,
                ToolClass::Mcp,
                ToolClass::Other
            ]
        );
        assert_eq!(
            tool_use(Tool::Search { root: None }).kind.class(),
            EventClass::ToolUse
        );
        assert_eq!(
            EventKind::SessionStarted { source: None }.class(),
            EventClass::SessionStarted
        );
    }
}

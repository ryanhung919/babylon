//! Babylon's own events (ADR 0022): what an adapter reads a payload into.
//! Every event says which agent it is from, where it happened and what
//! kind of event it is. Nothing here says which provider sent it.

use std::path::PathBuf;

/// The agent an event comes from: `(namespace, session id, agent id |
/// main)`, the key of everything kept about it. Both ids name a file or a
/// folder of the agent's state, so an `Agent` exists only with ids that can
/// ([`Agent::new`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    namespace: &'static str,
    session: String,
    subagent: Option<String>,
}

/// The longest session or agent id taken. A file name holds 255 bytes, and
/// a state file's temporary name adds a few to the id. Providers' own ids
/// are about 36.
const ID_LIMIT: usize = 128;

impl Agent {
    /// The agent `subagent` of session `session`, or the session's main
    /// agent with `None`, of the provider whose adapter's name is
    /// `namespace`: two providers' sessions never share state, whatever
    /// their ids. The error names the id that cannot be used in a path.
    pub fn new(
        namespace: &'static str,
        session: String,
        subagent: Option<String>,
    ) -> Result<Agent, String> {
        check_id("session id", &session)?;
        if let Some(subagent) = &subagent {
            check_id("agent id", subagent)?;
        }
        Ok(Agent {
            namespace,
            session,
            subagent,
        })
    }

    pub fn namespace(&self) -> &'static str {
        self.namespace
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    /// The subagent's own id; `None` for the main agent.
    pub fn subagent(&self) -> Option<&str> {
        self.subagent.as_deref()
    }
}

/// Refuses an id that could name another place than a file of its own:
/// anything but visible ASCII characters, a `/`, or a `.` at the start.
fn check_id(what: &str, id: &str) -> Result<(), String> {
    let usable = (1..=ID_LIMIT).contains(&id.len())
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'/');
    if usable {
        Ok(())
    } else {
        Err(format!(
            "the {what} cannot be used: it must be 1 to {ID_LIMIT} visible ASCII characters, \
             with no `/` and no `.` at the start"
        ))
    }
}

/// Babylon's own event, whatever the provider.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct Event {
    /// `None` when the payload did not say, or in a way that cannot be
    /// used. Only an event that guards no operation is read without one:
    /// it still gives its notice, and keeps no state.
    pub agent: Option<Agent>,
    /// The working directory the event happened in.
    pub cwd: PathBuf,
    pub kind: EventKind,
    /// What ties a tool call to the boundary that answers it (ADR 0002): on
    /// a tool call its own receipt, on a response boundary those of the
    /// calls it says were answered. Empty when the payload does not say, and
    /// on any other event.
    pub receipts: Vec<String>,
}

/// What happened.
#[derive(Debug)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub enum EventKind {
    /// A session started. `source` is `None` when the payload did not say
    /// how, or said it in a way Babylon does not know: nothing is credited
    /// for an unknown start.
    SessionStarted { source: Option<StartSource> },
    /// A subagent started.
    SubagentStarted,
    /// A tool is about to run.
    ToolUse { tool: Tool },
    /// The model has been sent everything emitted so far (ADR 0002).
    ResponseBoundary,
    /// The model finished its response.
    ResponseFinished,
    /// Compaction is about to start.
    CompactionStarting,
    /// Compaction finished.
    CompactionFinished,
    /// The session ended.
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
#[cfg_attr(test, derive(PartialEq, Eq))]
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
        #[cfg_attr(
            not(test),
            expect(
                dead_code,
                reason = "read by target resolution from path tokens and by command policy"
            )
        )]
        command: String,
    },
    /// A tool an MCP server provides.
    Mcp {
        #[cfg_attr(
            not(test),
            expect(dead_code, reason = "no decision depends on the server yet")
        )]
        server: String,
        #[cfg_attr(
            not(test),
            expect(dead_code, reason = "no decision depends on the tool yet")
        )]
        tool: String,
    },
    /// Any other tool.
    Other {
        #[cfg_attr(
            not(test),
            expect(dead_code, reason = "no decision depends on the tool yet")
        )]
        name: String,
    },
}

/// The class of a tool call, without its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// The paths a file tool works on: those it names, or the working
    /// directory for a search that names none. None for any other event.
    pub fn file_targets(&self) -> Vec<PathBuf> {
        match &self.kind {
            EventKind::ToolUse {
                tool: Tool::Search { root: None },
            } => vec![self.cwd.clone()],
            EventKind::ToolUse { tool } => tool
                .paths()
                .into_iter()
                .map(|path| self.cwd.join(path))
                .collect(),
            _ => Vec::new(),
        }
    }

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
            agent: None,
            cwd: PathBuf::from("/outside"),
            kind: EventKind::ToolUse { tool },
            receipts: Vec::new(),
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

    /// Ids name files, so one that could name another place, or no file at
    /// all, makes no agent.
    #[test]
    fn an_id_that_cannot_name_a_file_of_its_own_is_refused() {
        let session = |id: &str| Agent::new("stand-in", id.to_string(), None);
        let subagent = |id: &str| Agent::new("stand-in", "s".to_string(), Some(id.to_string()));
        for id in [
            "a",
            "00000000-0000-0000-0000-000000000000",
            "a3e6f245608b1a0d7",
            "researcher@my-team",
            "a..b",
            &"x".repeat(128),
        ] {
            assert!(session(id).is_ok(), "session {id}");
            assert!(subagent(id).is_ok(), "subagent {id}");
        }
        for id in [
            "",
            ".",
            "..",
            ".hidden",
            "../other",
            "/etc/passwd",
            "a/b",
            "a b",
            "a\0b",
            "a\nb",
            "\u{e9}",
            &"x".repeat(129),
        ] {
            assert!(session(id).is_err(), "session {id:?}");
            assert!(subagent(id).is_err(), "subagent {id:?}");
        }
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

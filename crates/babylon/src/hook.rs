//! `babylon hook`: the one command every hook registration runs.
//!
//! The provider writes a payload to standard input; the event is read from
//! it. The adapter turns the payload into Babylon's own [`Event`], the
//! dispatcher decides scope before any other fallible work, and the
//! complete response is serialized before anything is written (ADR 0005,
//! 0011).
//!
//! What a failure does depends on the event's kind. An enforcement hook
//! fails closed: it exits with status 2, which Claude reads as "block this
//! call" whatever the registration says, with the reason on standard error
//! for the agent to read. A lifecycle hook fails open: it exits 0 and
//! prints nothing. A payload that cannot be read well enough to say which
//! event it is counts as enforcement, because a lifecycle event Claude
//! cannot block loses nothing by it, while an enforcement event let through
//! would run unguarded.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use crate::checkout;
use crate::claude::{self, Parsed};
use crate::projects::Resolver;

/// The exit status that blocks the operation an enforcement hook guards.
const BLOCK: u8 = 2;

/// Whether a hook's failure must stop the operation it guards (ADR 0005).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookKind {
    /// Guards an operation, so a failure blocks it: fails closed.
    Enforcement,
    /// Only tracks state or adds a notice, so a failure leaves the agent
    /// working: fails open.
    Lifecycle,
}

/// Babylon's own event, whatever the provider.
pub enum Event {
    /// A tool is about to run in `cwd`, the working directory.
    ToolUse { cwd: PathBuf, tool: Tool },
    /// A session started in `cwd`.
    SessionStart { cwd: PathBuf },
}

/// The kinds of tool call Babylon tells apart.
pub enum Tool {
    /// A tool that reads, writes or searches one file or folder. `path` is
    /// as the tool was given it, possibly relative to the working
    /// directory; `None` means the working directory itself.
    File { path: Option<PathBuf> },
    /// A shell command.
    Bash {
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

/// Babylon's answer to an event.
pub enum Decision {
    /// No objection, and nothing to say.
    Allow,
}

impl Event {
    /// The paths whose projects the event touches: the working directory,
    /// and the path a file tool names, taken from the working directory
    /// when it is relative.
    fn targets(&self) -> Vec<PathBuf> {
        match self {
            Event::ToolUse { cwd, tool } => {
                let mut targets = vec![cwd.clone()];
                if let Tool::File { path: Some(path) } = tool {
                    // `join` keeps an absolute `path` as it is.
                    targets.push(cwd.join(path));
                }
                targets
            }
            Event::SessionStart { cwd } => vec![cwd.clone()],
        }
    }
}

/// Runs `babylon hook` with the arguments after `hook`, and returns the exit
/// status.
pub fn main(args: &[OsString]) -> ExitCode {
    if let Some(arg) = args.first() {
        eprintln!(
            "babylon: unexpected argument `{}` for hook\n{}",
            arg.to_string_lossy(),
            crate::USAGE
        );
        return ExitCode::from(BLOCK);
    }

    let mut input = Vec::new();
    if let Err(error) = io::stdin().lock().read_to_end(&mut input) {
        return fail(
            None,
            &format!("cannot read the hook payload from standard input: {error}"),
        );
    }
    let (event, kind) = match claude::parse(&input) {
        Parsed::Event { event, kind } => (event, kind),
        Parsed::Unregistered => return ExitCode::SUCCESS,
        Parsed::Malformed { kind, problem } => {
            return fail(kind, &format!("cannot read the hook payload: {problem}"));
        }
    };
    // The input buffer can be large (a `Write` of a big file); nothing
    // after this needs it.
    drop(input);

    // Scope first: an operation that touches no project or greenfield
    // directory is none of Babylon's business, and nothing else is tried.
    match in_scope(&event) {
        Ok(true) => {}
        Ok(false) => return ExitCode::SUCCESS,
        Err(problem) => {
            return fail(
                Some(kind),
                &format!("cannot tell whether this operation is in a project: {problem}"),
            );
        }
    }

    let decision = decide(&event);
    // The whole response exists before the first byte is written, so a
    // failure part-way through can never leave half of it on standard
    // output.
    let response = claude::response(&decision);
    match write_response(&response) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            // Even for a lifecycle event: an exit status of 0 would make
            // Claude read whatever reached standard output as an answer.
            eprintln!("babylon hook: {problem}");
            ExitCode::from(BLOCK)
        }
    }
}

/// Whether any of the event's targets is in a project or a greenfield
/// directory. The registry is found through the install record only: hooks
/// never honour the development override (ADR 0009).
fn in_scope(event: &Event) -> Result<bool, String> {
    let home = crate::home()?;
    let checkout = checkout::locate(&home, None)?;
    let resolver = Resolver::load(&checkout, &home)?;
    Ok(event.targets().iter().any(|target| {
        let resolution = resolver.resolve(target);
        resolution.project.is_some() || resolution.greenfield.is_some()
    }))
}

/// Babylon's decision for an in-scope event. Nothing is decided yet.
fn decide(_event: &Event) -> Decision {
    Decision::Allow
}

/// The outcome of a failure: an enforcement event, or one whose kind is
/// unknown, is blocked with `problem` as the reason; a lifecycle event is
/// let through in silence.
fn fail(kind: Option<HookKind>, problem: &str) -> ExitCode {
    match kind {
        Some(HookKind::Lifecycle) => ExitCode::SUCCESS,
        Some(HookKind::Enforcement) | None => {
            eprintln!(
                "babylon hook: Babylon blocked this operation because its hook failed: {problem}"
            );
            ExitCode::from(BLOCK)
        }
    }
}

/// Writes the response in one go and flushes it.
fn write_response(response: &[u8]) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(response)
        .and_then(|()| stdout.flush())
        .map_err(|error| format!("cannot write the response to standard output: {error}"))
}

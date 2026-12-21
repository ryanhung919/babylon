//! `babylon hook`: the one command every hook registration runs.
//!
//! The provider is named on the command line, `babylon hook <provider>`,
//! and none is the default. `babylon hook` alone is the string Claude
//! Code's entries held before ADR 0021, still answered as Claude Code's. The provider writes a
//! payload to standard input, and the event is read from it. Its adapter,
//! reached only through [`Provider`], turns the payload into Babylon's own
//! [`Event`], the dispatcher decides scope before any other fallible work,
//! and the complete response is serialized before anything is written (ADR
//! 0005, 0011).
//!
//! What a failure does depends on the event's kind. An enforcement hook
//! fails closed: it blocks the operation, with a reason for the agent. A
//! lifecycle hook fails open, in silence. How either is said to the
//! provider is the adapter's business. A payload that cannot be read well
//! enough to say which event it is counts as enforcement, because a
//! lifecycle event the provider cannot block loses nothing by it, while an
//! enforcement event let through would run unguarded.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::ExitCode;

use crate::checkout::{self, Located};
use crate::health;
use crate::projects::{Resolver, Roots, SnapshotUse};
use crate::provider::{Parsed, Provider};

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
    /// A tool that reads, writes or searches files or folders: one for
    /// Claude Code's file tools, every file a patch names for Codex's
    /// `apply_patch`. Each path is as the tool was given it, possibly
    /// relative to the working directory; none means the working directory
    /// itself.
    File { paths: Vec<PathBuf> },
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
    /// No objection, and one line for the agent: the session-start health
    /// notice.
    Notice(String),
}

impl Event {
    /// The paths the event touches, which its targets are taken from: the
    /// working directory, and every path a file tool names, taken from the
    /// working directory when it is relative.
    fn touched_paths(&self) -> Vec<PathBuf> {
        match self {
            Event::ToolUse { cwd, tool } => {
                let mut touched = vec![cwd.clone()];
                if let Tool::File { paths } = tool {
                    // `join` keeps an absolute path as it is.
                    touched.extend(paths.iter().map(|path| cwd.join(path)));
                }
                touched
            }
            Event::SessionStart { cwd } => vec![cwd.clone()],
        }
    }
}

/// Runs `babylon hook` with the arguments after `hook`, and returns the exit
/// status.
pub fn main(args: &[OsString]) -> ExitCode {
    let provider = match provider(args) {
        Ok(provider) => provider,
        Err(problem) => {
            eprintln!("babylon: {problem}\n{}", crate::USAGE);
            // A usage error, as for every command.
            return ExitCode::from(2);
        }
    };

    let mut input = Vec::new();
    if let Err(error) = io::stdin().lock().read_to_end(&mut input) {
        return fail(
            provider,
            None,
            &format!("cannot read the hook payload from standard input: {error}"),
        );
    }
    let (event, hook) = match provider.parse(&input) {
        Parsed::Event { event, hook } => (event, hook),
        Parsed::Unregistered => return provider.silent(),
        Parsed::Malformed { kind, problem } => {
            return fail(
                provider,
                kind,
                &format!("cannot read the hook payload: {problem}"),
            );
        }
    };
    // The input buffer can be large (a `Write` of a big file); nothing
    // after this needs it.
    drop(input);

    // Scope first: an operation that touches no project or greenfield
    // directory is none of Babylon's business, and nothing else is tried.
    let installation = match read_installation() {
        Ok(installation) => installation,
        // Every tool call in every directory is blocked now, so a session
        // start says so, wherever it is: silence would only withhold why.
        // It still lets the session start.
        Err(problem) if matches!(event, Event::SessionStart { .. }) => {
            let home = crate::home().ok();
            let notice = health::broken_notice(&problem, home.as_deref());
            return provider.answer(&Decision::Notice(notice), hook);
        }
        Err(problem) => {
            return fail(
                provider,
                Some(hook.kind),
                &format!("cannot tell whether this operation is in a project: {problem}"),
            );
        }
    };
    if !in_scope(&event, &installation.resolver) {
        return provider.silent();
    }

    provider.answer(&decide(&event, installation), hook)
}

/// The provider the arguments after `hook` name. Every managed command
/// string names one (ADR 0021).
///
/// With no argument it is Claude Code. That is no default provider: it is
/// the former managed command string, which Claude Code's entries held
/// before ADR 0021. Settings written by an older release hold it until
/// install replaces it, a session started before that install keeps
/// running it, and a rollback leaves the settings as they are (ADR 0008).
/// A usage error there would block every tool call of that session, so it
/// stays answered.
///
/// A provider Babylon registers no hook with has nothing to answer, so
/// naming it is a usage error too.
fn provider(args: &[OsString]) -> Result<Provider, String> {
    let provider = match args {
        // The former managed command string of Claude Code's entries.
        [] => Provider::Claude,
        [name] => name
            .to_str()
            .and_then(Provider::named)
            .ok_or_else(|| unexpected(name))?,
        [_, extra, ..] => return Err(unexpected(extra)),
    };
    if provider.hooks().is_empty() {
        return Err(format!(
            "Babylon registers no hooks with `{name}` yet, so `babylon hook {name}` has nothing \
             to answer",
            name = provider.name()
        ));
    }
    Ok(provider)
}

/// The usage error for an argument `hook` does not take.
fn unexpected(arg: &OsString) -> String {
    format!("unexpected argument `{}` for hook", arg.to_string_lossy())
}

/// The Babylon installation a hook runs under, as it reads it before it
/// can decide scope: the home directory, the install record and the
/// registry.
struct Installation {
    home: PathBuf,
    installed: Located,
    resolver: Resolver,
}

/// Reads the registry, found through the install record only: hooks never
/// honour the development override (ADR 0009).
///
/// A valid live registry that differs from the last-known-good snapshot
/// replaces it. While the live registry is invalid or unreadable, a
/// compatible snapshot answers instead. When neither can be used this
/// fails, whatever the targets: without a registry nothing says where the
/// projects root is or which repositories are listed, so no target can be
/// shown to be outside every project.
fn read_installation() -> Result<Installation, String> {
    let home = crate::home()?;
    let installed = checkout::locate_installation(&home)?;
    let roots = Roots {
        checkout: &installed.checkout,
        home: &home,
    };
    let resolver = Resolver::load(
        roots,
        SnapshotUse::for_hook(installed.installation_id.as_ref()),
    )
    .map_err(|problem| match installed.installation_id {
        Some(_) => problem,
        // A snapshot is tagged with an installation identity, and is this
        // hook's to use only under an identity that names the release the
        // hook runs from. A record that names none, or another release's
        // (an install killed before it rewrote the record leaves that),
        // gives it nothing to fall back on. Without this the reason would
        // not say why.
        None => format!(
            "{problem}; and no last-known-good snapshot was consulted, because the install \
             record {} {}",
            checkout::record_path(&home).display(),
            checkout::why_untrusted(&installed)
        ),
    })?;
    Ok(Installation {
        home,
        installed,
        resolver,
    })
}

/// Whether any path the event touches is in a project or a greenfield
/// directory, or in the Babylon checkout.
fn in_scope(event: &Event, resolver: &Resolver) -> bool {
    event.touched_paths().iter().any(|path| {
        let resolution = resolver.resolve(path);
        resolution.project.is_some()
            || resolution.greenfield.is_some()
            || resolver.in_checkout(&resolution)
    })
}

/// Babylon's decision for an in-scope event. A session start says, in
/// one line, what is wrong with Babylon, if anything: only the checks cheap
/// enough for a hook run (ADR 0016, 0017). Nothing else is decided yet.
fn decide(event: &Event, installation: Installation) -> Decision {
    match event {
        Event::SessionStart { .. } => {
            let context = health::hook_context(
                installation.home,
                installation.installed,
                installation.resolver.source(),
            );
            match health::notice(&health::run(&context, health::Checks::SessionStart)) {
                Some(notice) => Decision::Notice(notice),
                None => Decision::Allow,
            }
        }
        Event::ToolUse { .. } => Decision::Allow,
    }
}

/// The outcome of a failure: an enforcement event, or one whose kind is
/// unknown, is blocked with `problem` as the reason; a lifecycle event is
/// let through in silence.
fn fail(provider: Provider, kind: Option<HookKind>, problem: &str) -> ExitCode {
    match kind {
        Some(HookKind::Lifecycle) => provider.silent(),
        Some(HookKind::Enforcement) | None => provider.block(&format!(
            "Babylon blocked this operation because its hook failed: {problem}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool that names several files, as a patch does, touches each of
    /// them as well as the working directory: a relative one taken from
    /// it, an absolute one as it is. Scope is decided over all of them.
    #[test]
    fn every_file_a_tool_names_is_touched() {
        let event = Event::ToolUse {
            cwd: PathBuf::from("/outside"),
            tool: Tool::File {
                paths: ["notes.txt", "/projects/a/b.rs", "../c.txt"]
                    .map(PathBuf::from)
                    .to_vec(),
            },
        };
        assert_eq!(
            event.touched_paths(),
            [
                "/outside",
                "/outside/notes.txt",
                "/projects/a/b.rs",
                "/outside/../c.txt"
            ]
            .map(PathBuf::from)
        );

        let search = Event::ToolUse {
            cwd: PathBuf::from("/outside"),
            tool: Tool::File { paths: Vec::new() },
        };
        assert_eq!(search.touched_paths(), [PathBuf::from("/outside")]);
    }
}

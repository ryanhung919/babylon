//! The `babylon` binary.
//!
//! Every command is non-interactive: it never reads from standard input to
//! ask a question. Exit status is 0 on success, 1 on a failure and 2 on a
//! usage error. Standard output carries only the command's result;
//! warnings and errors go to standard error.

mod checkout;
mod ls;
mod projects;
mod toml_problem;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use projects::Projects;

const USAGE: &str = "\
usage: babylon <command>

commands:
  ls [--json]   list the projects
  --version     print the version";

/// A command line that parsed.
enum Command {
    Version,
    Ls { json: bool },
}

fn main() -> ExitCode {
    // Skip the first argument, which is the program's own path.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let command = match parse(&args) {
        Ok(command) => command,
        Err(problem) => {
            eprintln!("babylon: {problem}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("babylon: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn parse(args: &[OsString]) -> Result<Command, String> {
    let Some((first, rest)) = args.split_first() else {
        return Err("no command given".to_string());
    };
    match first.to_str() {
        Some("--version") if rest.is_empty() => Ok(Command::Version),
        Some("ls") => {
            let mut json = false;
            for arg in rest {
                match arg.to_str() {
                    Some("--json") if !json => json = true,
                    _ => {
                        return Err(format!(
                            "unexpected argument `{}` for ls",
                            arg.to_string_lossy()
                        ));
                    }
                }
            }
            Ok(Command::Ls { json })
        }
        _ => Err(format!(
            "unknown command `{}`",
            args.iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        )),
    }
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Version => print(concat!("babylon ", env!("CARGO_PKG_VERSION"), "\n")),
        Command::Ls { json } => {
            let home = home()?;
            // `ls` is run by an agent, so it honours the development
            // override. Hooks never pass it.
            let dev_override = std::env::var_os(checkout::DEV_OVERRIDE)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from);
            let checkout = checkout::locate(&home, dev_override.as_deref())?;
            let projects = Projects::load(&checkout, &home)?;
            for warning in &projects.warnings {
                eprintln!("babylon: warning: {warning}");
            }
            print(&ls::render(&projects, json)?)
        }
    }
}

/// The home directory, from `HOME`.
fn home() -> Result<PathBuf, String> {
    std::env::home_dir()
        .filter(|home| home.is_absolute())
        .ok_or_else(|| "cannot find the home directory: HOME is not set".to_string())
}

/// Writes the complete output in one go. A failed write is a failure, not a
/// panic.
fn print(text: &str) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
        .map_err(|error| format!("cannot write to standard output: {error}"))
}

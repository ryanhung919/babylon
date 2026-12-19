//! The `babylon` binary.
//!
//! Every command is non-interactive: it never reads from standard input to
//! ask a question. Exit status is 0 on success, 1 on a failure and 2 on a
//! usage error. Standard output carries only the command's result;
//! warnings and errors go to standard error.

mod checkout;
mod claude;
mod files;
mod health;
mod hook;
mod install;
mod json_edit;
mod ls;
mod projects;
mod self_test;
#[cfg(test)]
mod testing;
mod toml_problem;
mod why;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use projects::{Projects, Resolver, Roots, SnapshotUse};

const USAGE: &str = "\
usage: babylon <command>

commands:
  ls [--json]                                list the projects
  why <path> [--json]                        say which project and worktree a path belongs to
  add <path> [--id ID] [--description TEXT]  list a repository as a project
  rm <id>                                    drop a listed project
  doctor [--json]                            check Babylon's health and say what fixes it
  install                                    install this build and register its hooks
  uninstall                                  remove the managed hook entries, then the installed build
  rollback                                   make the previous release the active one again
  --version                                  print the version
  hook                                       (internal) answer a Claude Code hook; the
                                             payload comes on standard input";

/// A command line that parsed.
enum Command {
    Version,
    Ls {
        json: bool,
    },
    Why {
        path: PathBuf,
        json: bool,
    },
    Add {
        path: PathBuf,
        id: Option<String>,
        description: Option<String>,
    },
    Rm {
        id: String,
    },
    Doctor {
        json: bool,
    },
    Install,
    Uninstall,
    Rollback,
}

fn main() -> ExitCode {
    // Skip the first argument, which is the program's own path.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // `hook` chooses its own exit statuses, which Claude Code reads, so it
    // is run apart from the other commands.
    if let Some((first, rest)) = args.split_first()
        && first == "hook"
    {
        return hook::main(rest);
    }
    let command = match parse(&args) {
        Ok(command) => command,
        Err(problem) => {
            eprintln!("babylon: {problem}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    // `doctor` exits 1 when a check fails, after printing its report.
    if let Command::Doctor { json } = command {
        return doctor(json);
    }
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
        Some(name @ ("ls" | "doctor")) => {
            let mut json = false;
            for arg in rest {
                match arg.to_str() {
                    Some("--json") if !json => json = true,
                    _ => {
                        return Err(format!(
                            "unexpected argument `{}` for {name}",
                            arg.to_string_lossy()
                        ));
                    }
                }
            }
            Ok(if name == "ls" {
                Command::Ls { json }
            } else {
                Command::Doctor { json }
            })
        }
        Some("why") => parse_why(rest),
        Some("add") => parse_add(rest),
        Some("rm") => parse_rm(rest),
        Some(name @ ("install" | "uninstall" | "rollback")) => match rest.first() {
            Some(extra) => Err(format!(
                "unexpected argument `{}` for {name}",
                extra.to_string_lossy()
            )),
            None if name == "install" => Ok(Command::Install),
            None if name == "uninstall" => Ok(Command::Uninstall),
            None => Ok(Command::Rollback),
        },
        _ => Err(format!(
            "unknown command `{}`",
            args.iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        )),
    }
}

/// `why` takes exactly one path and `--json`, in either order.
fn parse_why(rest: &[OsString]) -> Result<Command, String> {
    let mut path = None;
    let mut json = false;
    for arg in rest {
        if arg.to_str() == Some("--json") && !json {
            json = true;
        } else if path.is_none() && arg.to_str() != Some("--json") {
            path = Some(PathBuf::from(arg));
        } else {
            return Err(format!(
                "unexpected argument `{}` for why",
                arg.to_string_lossy()
            ));
        }
    }
    let path = path.ok_or_else(|| "why needs a path".to_string())?;
    Ok(Command::Why { path, json })
}

fn parse_add(args: &[OsString]) -> Result<Command, String> {
    let mut path = None;
    let mut id = None;
    let mut description = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some(flag @ ("--id" | "--description")) => {
                let slot = if flag == "--id" {
                    &mut id
                } else {
                    &mut description
                };
                if slot.is_some() {
                    return Err(format!("{flag} given twice"));
                }
                let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
                let value = value
                    .to_str()
                    .ok_or_else(|| format!("the value of {flag} is not valid UTF-8"))?;
                *slot = Some(value.to_string());
            }
            _ if path.is_none() && !arg.to_string_lossy().starts_with("--") => {
                path = Some(PathBuf::from(arg));
            }
            _ => {
                return Err(format!(
                    "unexpected argument `{}` for add",
                    arg.to_string_lossy()
                ));
            }
        }
    }
    let path = path.ok_or("add needs the path of a repository")?;
    Ok(Command::Add {
        path,
        id,
        description,
    })
}

fn parse_rm(args: &[OsString]) -> Result<Command, String> {
    let (id, rest) = args
        .split_first()
        .ok_or("rm needs the ID of a listed project")?;
    if let Some(extra) = rest.first() {
        return Err(format!(
            "unexpected argument `{}` for rm",
            extra.to_string_lossy()
        ));
    }
    let id = id
        .to_str()
        .ok_or_else(|| "the ID is not valid UTF-8".to_string())?;
    Ok(Command::Rm { id: id.to_string() })
}

fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Version => print(concat!("babylon ", env!("CARGO_PKG_VERSION"), "\n")),
        Command::Ls { json } => {
            let home = home()?;
            let located = agent_checkout(&home)?;
            let roots = Roots {
                checkout: &located.checkout,
                home: &home,
            };
            let projects = Projects::load(
                roots,
                SnapshotUse::for_command(located.installation_id.as_ref()),
            )?;
            for warning in projects.source.warning().iter().chain(&projects.warnings) {
                eprintln!("babylon: warning: {warning}");
            }
            print(&ls::render(&projects, json)?)
        }
        Command::Why { path, json } => {
            let home = home()?;
            let located = agent_checkout(&home)?;
            let roots = Roots {
                checkout: &located.checkout,
                home: &home,
            };
            let resolver = Resolver::load(
                roots,
                SnapshotUse::for_command(located.installation_id.as_ref()),
            )?;
            if let Some(warning) = resolver.source().warning() {
                eprintln!("babylon: warning: {warning}");
            }
            // A relative path is taken from the current directory.
            let path = std::path::absolute(&path)
                .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
            print(&why::render(&resolver.resolve(&path), json)?)
        }
        Command::Add {
            path,
            id,
            description,
        } => {
            let home = home()?;
            let checkout = agent_checkout(&home)?.checkout;
            let roots = Roots {
                checkout: &checkout,
                home: &home,
            };
            let added = projects::add(roots, &path, id.as_deref(), description.as_deref())?;
            print(&format!("added {}\t{}\n", added.id, added.path.display()))
        }
        Command::Rm { id } => {
            let home = home()?;
            let checkout = agent_checkout(&home)?.checkout;
            let roots = Roots {
                checkout: &checkout,
                home: &home,
            };
            projects::remove(roots, &id)?;
            print(&format!("removed {id}\n"))
        }
        // None of these honours the development override: what is
        // installed is found under the home directory alone.
        // Run apart, by `main`.
        Command::Doctor { .. } => Ok(()),
        Command::Install => print(&install::install(&home()?)?),
        Command::Uninstall => print(&install::uninstall(&home()?)?),
        Command::Rollback => print(&install::rollback(&home()?)?),
    }
}

/// Runs `babylon doctor`: every health check, with what fixes each
/// failure. Exit status 0 when all pass, 1 when any fails or the report
/// cannot be written.
fn doctor(json: bool) -> ExitCode {
    let home = match home() {
        Ok(home) => home,
        Err(problem) => {
            eprintln!("babylon: {problem}");
            return ExitCode::FAILURE;
        }
    };
    // Like `ls`, `doctor` honours the development override when Babylon
    // is not installed, to find the checkout.
    let context = health::doctor_context(home, dev_override().as_deref());
    let outcomes = health::run(&context, health::Checks::All);
    let report = if json {
        health::render_json(&outcomes)
    } else {
        Ok(health::render_text(&outcomes))
    };
    match report.and_then(|report| print(&report)) {
        Ok(()) if outcomes.iter().all(|outcome| outcome.passed) => ExitCode::SUCCESS,
        Ok(()) => ExitCode::FAILURE,
        Err(problem) => {
            eprintln!("babylon: {problem}");
            ExitCode::FAILURE
        }
    }
}

/// The Babylon checkout for a command an agent runs by hand (`ls`, `why`,
/// `add`, `rm`). Such a command honours the development override when
/// Babylon is not installed. The installation identity comes with the
/// checkout when the install record names it.
fn agent_checkout(home: &Path) -> Result<checkout::Located, String> {
    checkout::locate(home, dev_override().as_deref())
}

/// The development override, `BABYLON_ROOT`, when it is set and not empty.
/// This is the only place that reads it, and only commands a person or
/// agent runs by hand (`ls`, `why`, `add`, `rm`, `doctor`) call it. A hook
/// never does: it calls `checkout::locate` with `None` instead.
fn dev_override() -> Option<PathBuf> {
    std::env::var_os(checkout::DEV_OVERRIDE)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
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

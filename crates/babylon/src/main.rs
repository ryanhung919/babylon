//! The `babylon` binary.
//!
//! Every command is non-interactive: it never reads from standard input to
//! ask a question. Exit status is 0 on success, 1 on a failure and 2 on a
//! usage error. Standard output carries only the command's result;
//! warnings and errors go to standard error.

mod checkout;
mod eval;
mod files;
mod health;
mod hook;
mod init;
mod install;
mod json_edit;
mod ls;
mod nonce;
mod policy;
mod project_index;
mod projects;
mod prompts;
mod provider;
mod resolver;
mod run_with_deadline;
mod self_test;
mod spend;
mod statusline_slot;
#[cfg(test)]
mod testing;
mod toml_problem;
mod upkeep;
mod verify;
mod why;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use projects::{Declared, Ecosystem, Projects, Resolver, Roots, SnapshotUse};

const USAGE: &str = "\
usage: babylon <command>

commands:
  ls [--json]                                list the projects
  why <path> [--json]                        say which project and worktree a path belongs to,
      [--provider <claude|codex>             which package managers it declares and, for a
       --session ID [--agent ID]]            session, which chain versions its agent holds
  init <name> --python|--typescript|--rust   create a project under the projects root with its
      [--fastapi|--nextjs] [--local]         stack's own initializer, and push it to a new
      [--dry-run]                            private GitHub repository; --fastapi, with
                                             --python, starts it on FastAPI, and --nextjs,
                                             with --typescript, on Next.js; --local leaves
                                             GitHub out; with --dry-run, only print the
                                             steps left
  add <path> [--id ID] [--description TEXT]  list a repository as a project
  rm <id>                                    drop a listed project
  spend [--days N] [--json]                  show where the last 30 days' agent usage went, at
                                             API prices, from Claude Code's session logs
  eval <task.toml> --model M --effort E      have an agent do a closed ticket again, away from
      [--rules FILE] [--minutes N]           the real fix, and judge it with the tests that
      [--dollars N] [--json]                 came with the fix; it stops after 30 minutes or
                                             5 dollars unless told otherwise
  eval <task.toml> --check                   only say whether the ticket can be replayed
  compare <setups.toml> [--total N]          do that with two setups over a set of tickets, and
      [--final] [--runs N] [--at-once N]     say whether to keep the second; without --total,
      [--minutes N] [--dollars N] [--json]   in dollars, only show what it would run and cost
  prompts [--json] [path…]                   find wording in rules, skills and agent files that
                                             costs tokens without better results; without a
                                             path, in the owner's and this repository's
  verify [--minutes N] [--json]              run this repository's own check, or say that the
      [-- <command>…]                        same code already passed it; the check is the
                                             task named `check`, or the command given
  doctor [--json]                            check Babylon's health and say what fixes it
  install [--launchd] [--replace-statusline] install this build and register its hooks and its
                                             statusline; with --launchd, also load the upkeep
                                             job into launchd; with --replace-statusline, also
                                             replace a statusline that is not Babylon's, which
                                             uninstall puts back
  uninstall [--launchd]                      remove the managed hook entries, then the installed
                                             build; with --launchd, also unload the upkeep job
  rollback                                   make the previous release the active one again
  upkeep [--now]                             run the live suite when the installed release or
                                             Claude Code changed, and record the result
  --help                                     print this
  --version                                  print the version
  hook <claude|codex>                        (internal) answer a Claude Code or Codex hook;
                                             the payload comes on standard input";

/// A command line that parsed.
enum Command {
    Help,
    Version,
    Ls {
        json: bool,
    },
    Why {
        path: PathBuf,
        json: bool,
        /// The agent whose holdings are asked for, if any.
        agent: Option<resolver::Agent>,
    },
    Init {
        options: init::Options,
    },
    Add {
        path: PathBuf,
        id: Option<String>,
        description: Option<String>,
    },
    Rm {
        id: String,
    },
    Spend {
        days: u32,
        json: bool,
    },
    Eval {
        task: PathBuf,
        /// What does the ticket, or `None` to check only the task.
        run: Option<(eval::Setup, eval::Limits)>,
        json: bool,
    },
    Compare {
        setups: PathBuf,
        bounds: eval::compare::Bounds,
        json: bool,
    },
    Prompts {
        paths: Vec<PathBuf>,
        json: bool,
    },
    Verify {
        request: verify::Request,
        json: bool,
    },
    Doctor {
        json: bool,
    },
    Install {
        options: install::Options,
    },
    Uninstall {
        launchd: bool,
    },
    Rollback,
    Upkeep {
        now: bool,
    },
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // `hook` chooses its own exit statuses, which the provider reads, so
    // it is run apart from the other commands.
    if let Some((first, rest)) = args.split_first()
        && first == "hook"
    {
        return hook::main(rest);
    }
    match parse(&args) {
        Ok(command) => run(command),
        Err(problem) => {
            eprintln!("babylon: {problem}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn parse(args: &[OsString]) -> Result<Command, String> {
    let Some((first, rest)) = args.split_first() else {
        return Err("no command given".to_string());
    };
    match first.to_str() {
        Some("--help" | "-h" | "help") if rest.is_empty() => Ok(Command::Help),
        Some("--version") if rest.is_empty() => Ok(Command::Version),
        Some("ls") => parse_only_flag("ls", "--json", rest).map(|json| Command::Ls { json }),
        Some("doctor") => {
            parse_only_flag("doctor", "--json", rest).map(|json| Command::Doctor { json })
        }
        Some("spend") => parse_spend(rest),
        Some("eval") => parse_eval(rest),
        Some("compare") => parse_compare(rest),
        Some("prompts") => parse_prompts(rest),
        Some("verify") => parse_verify(rest),
        Some("why") => parse_why(rest),
        Some("init") => parse_init(rest),
        Some("add") => parse_add(rest),
        Some("rm") => parse_rm(rest),
        Some("install") => parse_install(rest),
        Some("uninstall") => parse_only_flag("uninstall", "--launchd", rest)
            .map(|launchd| Command::Uninstall { launchd }),
        Some("rollback") => no_more_arguments("rollback", rest).map(|()| Command::Rollback),
        Some("upkeep") => {
            parse_only_flag("upkeep", "--now", rest).map(|now| Command::Upkeep { now })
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

/// The arguments of the command `name`, whose only option is `flag`, given
/// at most once. Says whether it was given.
fn parse_only_flag(name: &str, flag: &str, rest: &[OsString]) -> Result<bool, String> {
    let mut given = false;
    for arg in rest {
        if arg.to_str() == Some(flag) && !given {
            given = true;
        } else {
            return Err(unexpected_argument(name, arg));
        }
    }
    Ok(given)
}

/// `eval` takes a task file with either `--check` alone, or the model and the
/// effort and what else a run may be given. Neither has a default: a stored
/// result has to say what produced it.
fn parse_eval(rest: &[OsString]) -> Result<Command, String> {
    let (mut task, mut check, mut json) = (None, false, false);
    let (mut model, mut effort, mut rules) = (None, None, None);
    let (mut minutes, mut dollars) = (None, None);
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        let named = match arg.to_str() {
            Some("--check") if !check => {
                check = true;
                continue;
            }
            Some("--json") if !json => {
                json = true;
                continue;
            }
            Some("--model") => &mut model,
            Some("--effort") => &mut effort,
            Some("--rules") => &mut rules,
            Some("--minutes") => &mut minutes,
            Some("--dollars") => &mut dollars,
            _ if task.is_none() && !arg.to_string_lossy().starts_with("--") => {
                task = Some(PathBuf::from(arg));
                continue;
            }
            _ => return Err(unexpected_argument("eval", arg)),
        };
        if named.is_some() {
            return Err(unexpected_argument("eval", arg));
        }
        let name = arg.to_string_lossy();
        let value = rest.next().ok_or_else(|| format!("{name} needs a value"))?;
        let value = value
            .to_str()
            .ok_or_else(|| format!("the value of {name} is not valid UTF-8"))?;
        *named = Some(value.to_string());
    }
    let task = task.ok_or("eval needs a task file")?;
    if check {
        let given = [&model, &effort, &rules, &minutes, &dollars];
        if json || given.iter().any(|value| value.is_some()) {
            return Err("eval takes nothing but the task file with --check".to_string());
        }
        return Ok(Command::Eval {
            task,
            run: None,
            json,
        });
    }
    let (Some(model), Some(effort)) = (model, effort) else {
        return Err("eval needs --model and --effort, or --check".to_string());
    };
    let limits = eval::Limits {
        minutes: limit("--minutes", minutes, eval::DEFAULT_MINUTES)?,
        dollars: limit("--dollars", dollars, eval::DEFAULT_DOLLARS)?,
    };
    let rules = rules.map(PathBuf::from);
    let setup = eval::Setup {
        model,
        effort,
        rules,
    };
    Ok(Command::Eval {
        task,
        run: Some((setup, limits)),
        json,
    })
}

/// `compare` takes the file with the setups, `--final`, `--json` and limits,
/// each at most once, in any order.
fn parse_compare(rest: &[OsString]) -> Result<Command, String> {
    let (mut setups, mut is_final, mut json) = (None, false, false);
    let (mut total, mut runs, mut at_once) = (None, None, None);
    let (mut minutes, mut dollars) = (None, None);
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        let named = match arg.to_str() {
            Some("--final") if !is_final => {
                is_final = true;
                continue;
            }
            Some("--json") if !json => {
                json = true;
                continue;
            }
            Some("--total") => &mut total,
            Some("--runs") => &mut runs,
            Some("--at-once") => &mut at_once,
            Some("--minutes") => &mut minutes,
            Some("--dollars") => &mut dollars,
            _ if setups.is_none() && !arg.to_string_lossy().starts_with("--") => {
                setups = Some(PathBuf::from(arg));
                continue;
            }
            _ => return Err(unexpected_argument("compare", arg)),
        };
        if named.is_some() {
            return Err(unexpected_argument("compare", arg));
        }
        let name = arg.to_string_lossy();
        let value = rest.next().ok_or_else(|| format!("{name} needs a value"))?;
        *named = Some(value.to_string_lossy().into_owned());
    }
    if json && total.is_none() {
        return Err("compare --json needs --total".to_string());
    }
    let count = |flag: &str, text: Option<String>, default: usize| match text {
        None => Ok(default),
        Some(text) => text
            .parse()
            .ok()
            .filter(|count| (1..=10).contains(count))
            .ok_or_else(|| format!("{flag} takes a whole number from 1 to 10, not `{text}`")),
    };
    let bounds = eval::compare::Bounds {
        runs: count("--runs", runs, eval::compare::DEFAULT_RUNS)?,
        at_once: count("--at-once", at_once, eval::compare::DEFAULT_AT_ONCE)?,
        each: eval::Limits {
            minutes: limit("--minutes", minutes, eval::DEFAULT_MINUTES)?,
            dollars: limit("--dollars", dollars, eval::DEFAULT_DOLLARS)?,
        },
        dollars: total
            .map(|total| limit("--total", Some(total), 0.0))
            .transpose()?,
        is_final,
    };
    Ok(Command::Compare {
        setups: setups.ok_or("compare needs a file with two setups")?,
        bounds,
        json,
    })
}

/// The limit that `flag` gives as `text`, or `default` without the flag.
fn limit(flag: &str, text: Option<String>, default: f64) -> Result<f64, String> {
    /// More than any run needs, and little enough to count in seconds.
    const MOST: f64 = 10_000.0;
    let Some(text) = text else {
        return Ok(default);
    };
    text.parse()
        .ok()
        .filter(|&value| value > 0.0 && value <= MOST)
        .ok_or_else(|| format!("{flag} takes a number above 0 and up to {MOST}, not `{text}`"))
}

/// `spend` takes `--days` with a whole number from 1 up, and `--json`, each
/// at most once, in either order.
fn parse_spend(rest: &[OsString]) -> Result<Command, String> {
    let mut days = None;
    let mut json = false;
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        match arg.to_str() {
            Some("--json") if !json => json = true,
            Some("--days") if days.is_none() => {
                let value = rest.next().ok_or("--days needs a value")?;
                let count = value.to_str().and_then(|value| value.parse().ok());
                days = Some(count.filter(|&days| days > 0).ok_or_else(|| {
                    format!(
                        "--days takes a whole number from 1 up, not `{}`",
                        value.to_string_lossy()
                    )
                })?);
            }
            _ => return Err(unexpected_argument("spend", arg)),
        }
    }
    Ok(Command::Spend {
        days: days.unwrap_or(spend::DEFAULT_DAYS),
        json,
    })
}

/// `prompts` takes any number of paths, and `--json` at most once.
fn parse_prompts(rest: &[OsString]) -> Result<Command, String> {
    let mut paths = Vec::new();
    let mut json = false;
    for arg in rest {
        match arg.to_str() {
            Some("--json") if !json => json = true,
            Some(flag) if flag.starts_with('-') => return Err(unexpected_argument("prompts", arg)),
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    Ok(Command::Prompts { paths, json })
}

/// `verify` takes `--minutes N` and `--json`, each at most once, then `--` and
/// the check, if one is given.
fn parse_verify(rest: &[OsString]) -> Result<Command, String> {
    let mut check = Vec::new();
    let mut minutes = None;
    let mut json = false;
    let mut args = rest.iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--json") if !json => json = true,
            Some("--minutes") if minutes.is_none() => {
                let value = args.next().ok_or("--minutes needs a value")?;
                minutes = Some(value.to_string_lossy().into_owned());
            }
            Some("--") => {
                for word in args.by_ref() {
                    let word = word.to_str().ok_or("the check is not valid UTF-8")?;
                    check.push(word.to_string());
                }
                if check.is_empty() {
                    return Err("verify needs a command after --".to_string());
                }
            }
            _ => return Err(unexpected_argument("verify", arg)),
        }
    }
    let minutes = limit("--minutes", minutes, verify::DEFAULT_MINUTES)?;
    Ok(Command::Verify {
        request: verify::Request { check, minutes },
        json,
    })
}

/// `install` takes `--launchd` and `--replace-statusline`, each at most
/// once, in either order.
fn parse_install(rest: &[OsString]) -> Result<Command, String> {
    let mut options = install::Options::default();
    for arg in rest {
        let given = match arg.to_str() {
            Some("--launchd") => &mut options.launchd,
            Some("--replace-statusline") => &mut options.replace_statusline,
            _ => return Err(unexpected_argument("install", arg)),
        };
        if *given {
            return Err(unexpected_argument("install", arg));
        }
        *given = true;
    }
    Ok(Command::Install { options })
}

/// The arguments of a command that takes none.
fn no_more_arguments(name: &str, rest: &[OsString]) -> Result<(), String> {
    match rest.first() {
        Some(extra) => Err(unexpected_argument(name, extra)),
        None => Ok(()),
    }
}

fn unexpected_argument(name: &str, arg: &OsString) -> String {
    format!("unexpected argument `{}` for {name}", arg.to_string_lossy())
}

/// `why` takes exactly one path, `--json`, and the agent to answer for, in
/// any order. `--provider` and `--session` name an agent only together.
fn parse_why(rest: &[OsString]) -> Result<Command, String> {
    let mut path = None;
    let mut json = false;
    let (mut provider, mut session, mut subagent) = (None, None, None);
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        let named = match arg.to_str() {
            Some("--json") if !json => {
                json = true;
                continue;
            }
            Some("--provider") => &mut provider,
            Some("--session") => &mut session,
            Some("--agent") => &mut subagent,
            Some("--json") => return Err(unexpected_argument("why", arg)),
            _ if path.is_none() => {
                path = Some(PathBuf::from(arg));
                continue;
            }
            _ => return Err(unexpected_argument("why", arg)),
        };
        if named.is_some() {
            return Err(unexpected_argument("why", arg));
        }
        let name = arg.to_string_lossy();
        let value = rest.next().ok_or_else(|| format!("{name} needs a value"))?;
        let value = value
            .to_str()
            .ok_or_else(|| format!("the value of {name} is not valid UTF-8"))?;
        *named = Some(value.to_string());
    }
    let path = path.ok_or_else(|| "why needs a path".to_string())?;
    let agent = match (provider, session, subagent) {
        (None, None, None) => None,
        (Some(name), Some(session), subagent) => {
            let provider = provider::Provider::named(&name)
                .ok_or_else(|| format!("there is no provider `{name}`"))?;
            Some(resolver::Agent::new(provider.name(), session, subagent)?)
        }
        _ => return Err("why needs --provider and --session together".to_string()),
    };
    Ok(Command::Why { path, json, agent })
}

/// `init` takes exactly one name, one profile flag and at most one flag for a
/// framework of that profile, with `--local` and `--dry-run`, in any order. A
/// name that is not UTF-8 is refused later, as any other invalid name.
fn parse_init(rest: &[OsString]) -> Result<Command, String> {
    let mut name = None;
    let mut profile = None;
    let mut framework: Option<init::Framework> = None;
    let (mut local, mut dry_run) = (false, false);
    for arg in rest {
        let text = arg.to_string_lossy();
        if let Some(asked) = init::Profile::ALL
            .into_iter()
            .find(|profile| profile.flag() == text)
        {
            if profile.is_some() {
                return Err(format!(
                    "init takes one profile, and {text} is a second one"
                ));
            }
            profile = Some(asked);
            continue;
        }
        if let Some(asked) = init::Framework::ALL
            .into_iter()
            .find(|framework| framework.flag() == text)
        {
            if framework.is_some() {
                return Err(format!(
                    "init takes one framework, and {text} is a second one"
                ));
            }
            framework = Some(asked);
            continue;
        }
        match &*text {
            "--local" if !local => local = true,
            "--dry-run" if !dry_run => dry_run = true,
            _ if name.is_none() && !text.starts_with('-') => name = Some(text.into_owned()),
            _ => return Err(unexpected_argument("init", arg)),
        }
    }
    let name = name.ok_or("init needs a name")?;
    let profile = profile.ok_or_else(|| {
        let flags = init::Profile::ALL.map(init::Profile::flag);
        format!("init needs a profile: {}", flags.join(" or "))
    })?;
    if let Some(framework) = framework.filter(|framework| framework.profile() != profile) {
        return Err(format!(
            "{} goes with {}, not with {}",
            framework.flag(),
            framework.profile().flag(),
            profile.flag()
        ));
    }
    Ok(Command::Init {
        options: init::Options {
            name,
            profile,
            framework,
            local,
            dry_run,
        },
    })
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
            _ => return Err(unexpected_argument("add", arg)),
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
    no_more_arguments("rm", rest)?;
    let id = id
        .to_str()
        .ok_or_else(|| "the ID is not valid UTF-8".to_string())?;
    Ok(Command::Rm { id: id.to_string() })
}

/// Runs a command that parsed and gives the exit status: 0 on success, 1
/// on a failure, whose message goes to standard error.
fn run(command: Command) -> ExitCode {
    let outcome = match command {
        Command::Help => print(&format!("{USAGE}\n")),
        Command::Version => print(concat!("babylon ", env!("CARGO_PKG_VERSION"), "\n")),
        Command::Ls { json } => ls(json),
        Command::Why { path, json, agent } => why(&path, json, agent),
        Command::Init { options } => init(options),
        Command::Spend { days, json } => spend(days, json),
        Command::Eval { task, run, json } => eval(&task, run, json),
        Command::Compare {
            setups,
            bounds,
            json,
        } => compare(&setups, &bounds, json),
        Command::Prompts { paths, json } => prompts(&paths, json),
        Command::Add {
            path,
            id,
            description,
        } => add(&path, id.as_deref(), description.as_deref()),
        Command::Rm { id } => rm(&id),
        // `verify` exits 1 when the check does not pass, after its report.
        Command::Verify { request, json } => match verify(request, json) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::FAILURE,
            Err(problem) => Err(problem),
        },
        // `doctor` exits 1 when a check fails, after printing its report.
        Command::Doctor { json } => return doctor(json),
        // None of these honours the development override: what is
        // installed is found under the home directory alone.
        // Only `--launchd` makes either of the first two start `launchctl`
        // (ADR 0019).
        Command::Install { options } => manage_installation(|home| install::install(home, options)),
        Command::Uninstall { launchd } => {
            manage_installation(|home| install::uninstall(home, launchd))
        }
        Command::Rollback => manage_installation(install::rollback),
        Command::Upkeep { now } => home().and_then(|home| print(&upkeep::upkeep(&home, now)?)),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            eprintln!("babylon: {problem}");
            ExitCode::FAILURE
        }
    }
}

fn ls(json: bool) -> Result<(), String> {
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

fn why(path: &Path, json: bool, agent: Option<resolver::Agent>) -> Result<(), String> {
    let home = home()?;
    let located = agent_checkout(&home)?;
    let resolver = agent_resolver(&home, &located)?;
    // A relative path is taken from the current directory.
    let path = std::path::absolute(path)
        .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
    let resolution = resolver.resolve(&path);
    let chains = why::chains(&resolution, &home);
    let installation = located.installation_id.as_ref();
    let view = agent.map(|agent| why::agent_view(agent, installation, &resolution, &chains, &home));
    let greenfield = resolver.greenfield_of(&resolution);
    let managers: Vec<Declared> = Ecosystem::ALL
        .into_iter()
        .filter_map(|ecosystem| resolver.declared(&resolution, ecosystem))
        .collect();
    print(&why::render(
        &resolution,
        greenfield.as_deref(),
        &managers,
        &chains,
        view.as_ref(),
        json,
    )?)
}

fn eval(task: &Path, run: Option<(eval::Setup, eval::Limits)>, json: bool) -> Result<(), String> {
    let home = home()?;
    let resolver = agent_resolver(&home, &agent_checkout(&home)?)?;
    let ready = eval::prepare(&home, &resolver, eval::Loaded::read(task)?)?;
    match run {
        None => print(&ready.usable()),
        Some((setup, limits)) => {
            let rules = setup.read_rules()?;
            let report = ready.run(&home, setup, &rules, limits)?;
            print(&eval::render(&report, json)?)
        }
    }
}

fn compare(setups: &Path, bounds: &eval::compare::Bounds, json: bool) -> Result<(), String> {
    let home = home()?;
    let checkout = agent_checkout(&home)?;
    let resolver = || agent_resolver(&home, &checkout);
    let compared = eval::compare::compare(&home, &resolver, setups, bounds)?;
    print(&eval::compare::render(&compared, json)?)
}

/// Says whether the check passed.
fn verify(request: verify::Request, json: bool) -> Result<bool, String> {
    let home = home()?;
    let resolver = agent_resolver(&home, &agent_checkout(&home)?)?;
    let here = std::env::current_dir()
        .map_err(|error| format!("cannot tell the current folder: {error}"))?;
    let report = verify::verify(&home, &resolver, &here, request)?;
    print(&verify::render(&report, json)?)?;
    Ok(report.verdict == verify::Verdict::Passed)
}

fn prompts(paths: &[PathBuf], json: bool) -> Result<(), String> {
    let here = std::env::current_dir()
        .map_err(|error| format!("cannot tell the current folder: {error}"))?;
    let worktree = babylon_shared::worktrees_above(&here).next();
    let root = worktree.as_ref().map(|worktree| worktree.root.as_path());
    let report = prompts::check(&home()?, root, paths)?;
    for problem in &report.unread {
        eprintln!("babylon: warning: {problem}");
    }
    print(&prompts::render(&report, json)?)
}

fn spend(days: u32, json: bool) -> Result<(), String> {
    let home = home()?;
    let resolver = agent_resolver(&home, &agent_checkout(&home)?)?;
    let report = spend::spend(&home, &resolver, days, SystemTime::now())?;
    for file in &report.unread {
        eprintln!("babylon: warning: {file}");
    }
    print(&spend::render(&report, json)?)
}

fn init(options: init::Options) -> Result<(), String> {
    let home = home()?;
    let resolver = agent_resolver(&home, &agent_checkout(&home)?)?;
    print(&init::init(options, &resolver)?)
}

fn add(path: &Path, id: Option<&str>, description: Option<&str>) -> Result<(), String> {
    let home = home()?;
    let checkout = agent_checkout(&home)?.checkout;
    let roots = Roots {
        checkout: &checkout,
        home: &home,
    };
    let added = projects::add(roots, path, id, description)?;
    print(&format!("added {}\t{}\n", added.id, added.path.display()))
}

fn rm(id: &str) -> Result<(), String> {
    let home = home()?;
    let checkout = agent_checkout(&home)?.checkout;
    let roots = Roots {
        checkout: &checkout,
        home: &home,
    };
    projects::remove(roots, id)?;
    print(&format!("removed {id}\n"))
}

/// Runs `install`, `uninstall` or `rollback` against the home directory
/// and prints the message it returns.
fn manage_installation(
    command: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<(), String> {
    print(&command(&home()?)?)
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
    let codex_home = provider::Provider::Codex.home_in_environment();
    // Like `ls`, `doctor` honours the development override when Babylon
    // is not installed, to find the checkout.
    let context = health::doctor_context(home, dev_override().as_deref(), codex_home);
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
/// `init`, `spend`, `add`, `rm`). Such a command honours the development override when
/// Babylon is not installed. The installation identity comes with the
/// checkout when the install record names it.
fn agent_checkout(home: &Path) -> Result<checkout::Located, String> {
    checkout::locate(home, dev_override().as_deref())
}

/// The resolver for such a command. A registry that had to be replaced by
/// its snapshot is a warning on standard error.
fn agent_resolver(home: &Path, located: &checkout::Located) -> Result<Resolver, String> {
    let roots = Roots {
        checkout: &located.checkout,
        home,
    };
    let resolver = Resolver::load(
        roots,
        SnapshotUse::for_command(located.installation_id.as_ref()),
    )?;
    if let Some(warning) = resolver.source().warning() {
        eprintln!("babylon: warning: {warning}");
    }
    Ok(resolver)
}

/// The development override, `BABYLON_ROOT`, when it is set and not empty.
/// This is the only place that reads it, and only commands a person or
/// agent runs by hand (`ls`, `why`, `init`, `spend`, `add`, `rm`, `doctor`)
/// call it. A hook never does: it calls `checkout::locate` with `None` instead.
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

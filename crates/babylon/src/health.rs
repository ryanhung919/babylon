//! Babylon's health (ADR 0016): one set of checks, which `babylon doctor`
//! runs in full and the `SessionStart` hook runs in part.
//!
//! Each check in [`CHECKS`] says whether it runs at session start. Those
//! that do must stay within the hook's performance budget (ADR 0017): they
//! read a few small files and look at a few symlinks, and never start a
//! program or walk a folder. The others (missing tools, the Claude Code
//! version, and the settings of every project) are `doctor`'s alone.
//!
//! A failing check gives one or more problems, each with its fix: a
//! command an agent can run without being asked anything, or a plain
//! statement that only the owner can act.

use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::checkout::{self, Located};
use crate::claude::settings::{self, Finding};
use crate::install;
use crate::projects::{self, Resolver, SnapshotUse, Source};

/// The committed file, inside the Babylon checkout, that holds the Claude
/// Code version Babylon was last verified against. Its one line that is not
/// a comment is the version; the live suite rewrites that line.
pub const VERIFIED: &str = "config/claude-code-verified.txt";

/// The command that shows the detail, named in the session-start notice. It
/// runs the stable symlink, which needs nothing on `PATH`.
const DOCTOR: &str = "~/.local/bin/babylon doctor";

/// The tools working on Babylon needs, besides Claude Code: the ones `just
/// setup` installs, and the two it needs already there.
const TOOLS: &[&str] = &[
    "git",
    "just",
    "rustup",
    "cargo",
    "cargo-nextest",
    "lefthook",
    "hyperfine",
];

/// The tools `just setup` cannot install: the owner does.
const OWNER_TOOLS: &[&str] = &["git", "just"];

/// How long `claude --version` may take before `doctor` gives up on it.
const VERSION_DEADLINE: Duration = Duration::from_secs(10);

/// One thing wrong, and what fixes it.
#[derive(Serialize)]
pub struct Problem {
    pub problem: String,
    pub fix: String,
}

/// What the checks look at, gathered once.
pub struct Context {
    pub home: PathBuf,
    /// The install record, as a hook finds it, or why it cannot be used.
    pub installed: Result<Located, String>,
    /// The Babylon checkout: the install record's, or for `doctor` run
    /// before Babylon is installed, the development override's.
    pub checkout: Option<PathBuf>,
    /// The registry: `Ok(None)` for the live one, `Ok(Some(warning))` in
    /// degraded mode, when the snapshot stands in, and `Err` when neither
    /// can be used.
    pub registry: Result<Option<String>, String>,
}

/// One health check.
pub struct Check {
    /// Its name in `doctor`'s output.
    pub name: &'static str,
    /// Whether the `SessionStart` hook runs it. Only checks that start no
    /// program and walk no folder may.
    pub at_session_start: bool,
    run: fn(&Context) -> Vec<Problem>,
}

/// Every health check, in the order `doctor` prints them.
pub const CHECKS: &[Check] = &[
    Check {
        name: "install-record",
        at_session_start: true,
        run: install_record,
    },
    Check {
        name: "symlinks",
        at_session_start: true,
        run: symlinks,
    },
    Check {
        name: "hooks",
        at_session_start: true,
        run: hooks,
    },
    Check {
        name: "registry",
        at_session_start: true,
        run: registry,
    },
    Check {
        name: "installed-build",
        at_session_start: true,
        run: installed_build,
    },
    Check {
        name: "project-settings",
        at_session_start: false,
        run: project_settings,
    },
    Check {
        name: "tools",
        at_session_start: false,
        run: tools,
    },
    Check {
        name: "claude-code-version",
        at_session_start: false,
        run: claude_code_version,
    },
];

/// One check's result.
#[derive(Serialize)]
pub struct Outcome {
    pub name: &'static str,
    pub passed: bool,
    pub problems: Vec<Problem>,
}

/// Runs every check, or with `session_start` only those that may run at
/// session start.
pub fn run(context: &Context, session_start: bool) -> Vec<Outcome> {
    CHECKS
        .iter()
        .filter(|check| check.at_session_start || !session_start)
        .map(|check| {
            let problems = (check.run)(context);
            Outcome {
                name: check.name,
                passed: problems.is_empty(),
                problems,
            }
        })
        .collect()
}

/// The context for `babylon doctor`. `dev_override` is the development
/// override's value: it names the checkout when there is no install
/// record, as for `ls`.
pub fn doctor_context(home: PathBuf, dev_override: Option<&Path>) -> Context {
    let installed = checkout::locate_installation(&home);
    let checkout = match &installed {
        Ok(located) => Some(located.checkout.clone()),
        Err(_) => dev_override.and_then(|path| std::path::absolute(path).ok()),
    };
    let registry = match &checkout {
        None => Err("no Babylon checkout is known, so the registry cannot be read".to_string()),
        Some(checkout) => {
            // The snapshot the hooks would fall back on: the install
            // record's, trusted when it names the release the hooks run,
            // whichever build `doctor` itself runs from.
            let active = install::active_release(&home);
            let trusted = installed
                .as_ref()
                .ok()
                .and_then(|located| located.recorded_id.as_deref())
                .filter(|id| {
                    checkout::release_of(id).is_some()
                        && checkout::release_of(id) == active.as_deref()
                });
            Resolver::load(checkout, &home, SnapshotUse::read(trusted))
                .map(|resolver| registry_state(resolver.source()))
        }
    };
    Context {
        home,
        installed,
        checkout,
        registry,
    }
}

/// The context for the `SessionStart` hook, from what it has already read
/// to decide scope.
pub fn hook_context(home: PathBuf, installed: Located, source: &Source) -> Context {
    Context {
        checkout: Some(installed.checkout.clone()),
        home,
        installed: Ok(installed),
        registry: Ok(registry_state(source)),
    }
}

fn registry_state(source: &Source) -> Option<String> {
    source.warning()
}

/// The session-start notice: one line naming the problem, or `None` when
/// every session-start check passes.
pub fn notice(outcomes: &[Outcome]) -> Option<String> {
    let failed: Vec<&Outcome> = outcomes.iter().filter(|outcome| !outcome.passed).collect();
    let first = failed.first()?.problems.first()?;
    let names: Vec<&str> = failed.iter().map(|outcome| outcome.name).collect();
    let count: usize = failed.iter().map(|outcome| outcome.problems.len()).sum();
    let more = match count {
        1 => String::new(),
        2 => " (and 1 more problem)".to_string(),
        _ => format!(" (and {} more problems)", count - 1),
    };
    let first = first.problem.replace(['\n', '\r'], " ");
    Some(format!(
        "Babylon is unhealthy ({}): {}{more}. `{DOCTOR}` says what is wrong and what fixes it.",
        names.join(", "),
        first.trim_end_matches('.')
    ))
}

/// `doctor`'s report: every check, and for a failing one each problem with
/// its fix.
pub fn render_text(outcomes: &[Outcome]) -> String {
    let mut out = String::new();
    for outcome in outcomes {
        let status = if outcome.passed { "ok  " } else { "FAIL" };
        out.push_str(&format!("{status}  {}\n", outcome.name));
        for problem in &outcome.problems {
            out.push_str(&format!("      problem: {}\n", problem.problem));
            out.push_str(&format!("      fix: {}\n", problem.fix));
        }
    }
    let failed: Vec<&str> = outcomes
        .iter()
        .filter(|outcome| !outcome.passed)
        .map(|outcome| outcome.name)
        .collect();
    if failed.is_empty() {
        out.push_str(&format!("healthy: all {} checks passed\n", outcomes.len()));
    } else {
        out.push_str(&format!(
            "unhealthy: {} of {} checks failed ({})\n",
            failed.len(),
            outcomes.len(),
            failed.join(", ")
        ));
    }
    out
}

/// `doctor --json`: `{"healthy", "checks": [{"name", "passed", "problems":
/// [{"problem", "fix"}]}]}` on one line.
pub fn render_json(outcomes: &[Outcome]) -> Result<String, String> {
    #[derive(Serialize)]
    struct Report<'a> {
        healthy: bool,
        checks: &'a [Outcome],
    }
    let report = Report {
        healthy: outcomes.iter().all(|outcome| outcome.passed),
        checks: outcomes,
    };
    serde_json::to_string(&report)
        .map(|text| text + "\n")
        .map_err(|error| format!("cannot write the report as JSON: {error}"))
}

/// `path` as one shell word.
fn shell_word(path: &Path) -> String {
    let text = path.display().to_string();
    let plain = !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-+,@%=:".contains(&byte));
    if plain {
        text
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// The fix that installs the checkout's build again.
fn install_fix(context: &Context) -> String {
    match &context.checkout {
        Some(checkout) => format!("run `cd {} && just install`", shell_word(checkout)),
        None => "run `just install` in the Babylon checkout".to_string(),
    }
}

fn problem(problem: String, fix: String) -> Problem {
    Problem { problem, fix }
}

// The checks.

/// The install record names an existing checkout and the installation of
/// the release the hooks run.
fn install_record(context: &Context) -> Vec<Problem> {
    let located = match &context.installed {
        Ok(located) => located,
        Err(problem) => return vec![self::problem(problem.clone(), install_fix(context))],
    };
    let record = checkout::record_path(&context.home);
    let mut problems = Vec::new();
    if !located.checkout.is_dir() {
        problems.push(problem(
            format!(
                "the install record {} names the canonical checkout {}, which is not a folder",
                record.display(),
                located.checkout.display()
            ),
            "run `just install` in the Babylon checkout where it now is".to_string(),
        ));
    }
    match &located.recorded_id {
        None => problems.push(problem(
            format!(
                "the install record {} names no installation identity",
                record.display()
            ),
            install_fix(context),
        )),
        Some(id) => {
            let active = install::active_release(&context.home);
            if let Some(active) = active
                && checkout::release_of(id) != Some(active.as_str())
            {
                problems.push(problem(
                    format!(
                        "the install record {} names installation `{id}`, which is not of \
                         release {active}, the one ~/.local/bin/babylon runs: an install or \
                         rollback stopped part-way",
                        record.display()
                    ),
                    install_fix(context),
                ));
            }
        }
    }
    problems
}

/// The stable symlinks lead into complete releases.
fn symlinks(context: &Context) -> Vec<Problem> {
    install::symlink_problems(&context.home)
        .into_iter()
        .map(|text| problem(text, install_fix(context)))
        .collect()
}

/// The user-level settings register each row of the hook table once, as
/// the table says, and nothing else runs Babylon's hook.
fn hooks(context: &Context) -> Vec<Problem> {
    let user = settings::user_settings(&context.home);
    let user = user.display();
    let findings = match settings::inspect_user(&context.home) {
        Ok(findings) => findings,
        Err(text) => {
            return vec![problem(
                format!("cannot read the Claude Code settings: {text}"),
                format!(
                    "repair {user} so that it is valid JSON; Claude Code cannot read it either"
                ),
            )];
        }
    };
    findings
        .into_iter()
        .map(|finding| match finding {
            Finding::Missing { event } => problem(
                format!("{user} has no Babylon hook entry for `{event}`"),
                install_fix(context),
            ),
            Finding::Repeated { event, count } => problem(
                format!("{user} registers Babylon's `{event}` hook {count} times"),
                format!("{}, which keeps one", install_fix(context)),
            ),
            Finding::Misshapen { event } => problem(
                format!(
                    "{user} registers Babylon's `{event}` hook with another matcher, timeout or \
                     failure rule than Babylon's hook table"
                ),
                install_fix(context),
            ),
            Finding::Stale { event } => problem(
                format!(
                    "{user} registers Babylon's hook for `{event}`, which Babylon no longer handles"
                ),
                install_fix(context),
            ),
            Finding::OtherForm { event, command } | Finding::Elsewhere { event, command } => {
                other_form(&user.to_string(), &event, &command)
            }
        })
        .collect()
}

/// A handler that runs Babylon's hook under another spelling.
fn other_form(path: &str, event: &str, command: &str) -> Problem {
    problem(
        format!(
            "{path} runs Babylon's hook for `{event}` as `{command}`, a spelling no `babylon \
             install` or `uninstall` recognises as Babylon's, so it outlives both"
        ),
        format!(
            "delete that handler from {path}; Babylon only ever changes a handler whose \
             command is exactly `{}`",
            settings::MANAGED_COMMAND
        ),
    )
}

/// The registry is live: not degraded, not unusable.
fn registry(context: &Context) -> Vec<Problem> {
    let fix = || match &context.checkout {
        Some(checkout) => format!(
            "repair {} as the problem says; Babylon goes back to it by itself once it is valid",
            checkout.join(projects::REGISTRY_PATH).display()
        ),
        None => install_fix(context),
    };
    match &context.registry {
        Ok(None) => Vec::new(),
        Ok(Some(warning)) => vec![problem(format!("degraded mode: {warning}"), fix())],
        Err(text) => vec![problem(
            format!("no usable registry, so every tool call is blocked: {text}"),
            fix(),
        )],
    }
}

/// The installed release is not older than the build in the checkout. Two
/// `stat` calls; the binaries are compared byte by byte only when the
/// checkout's build is the newer and the two are the same size.
fn installed_build(context: &Context) -> Vec<Problem> {
    let Ok(located) = &context.installed else {
        return Vec::new();
    };
    let built = located.checkout.join("target/release/babylon");
    let installed = context.home.join(".local/bin/babylon");
    // Missing either way is nothing to compare: the symlinks check reports
    // a missing installed binary.
    let (Ok(built_meta), Ok(installed_meta)) = (fs::metadata(&built), fs::metadata(&installed))
    else {
        return Vec::new();
    };
    let (Ok(built_time), Ok(installed_time)) = (built_meta.modified(), installed_meta.modified())
    else {
        return Vec::new();
    };
    if built_time <= installed_time {
        return Vec::new();
    }
    let same = built_meta.len() == installed_meta.len()
        && matches!((fs::read(&built), fs::read(&installed)), (Ok(a), Ok(b)) if a == b);
    if same {
        return Vec::new();
    }
    let release = install::active_release(&context.home)
        .map(|release| format!(" (release {release})"))
        .unwrap_or_default();
    vec![problem(
        format!(
            "the installed babylon{release} is older than the build in the checkout, {}",
            built.display()
        ),
        install_fix(context),
    )]
}

/// No project's own settings register Babylon's hook a second time. Reads
/// the settings of the checkout and of every project.
fn project_settings(context: &Context) -> Vec<Problem> {
    let Some(checkout) = &context.checkout else {
        return Vec::new();
    };
    let user = settings::user_settings(&context.home);
    let folders = install::project_folders(checkout, &context.home);
    let mut problems = Vec::new();
    for (path, findings) in settings::inspect_elsewhere(&context.home, &folders) {
        let shown = path.display().to_string();
        let mut events = Vec::new();
        for finding in findings {
            match finding {
                Finding::Elsewhere { event, .. } => events.push(event),
                Finding::OtherForm { event, command } => {
                    problems.push(other_form(&shown, &event, &command));
                }
                _ => {}
            }
        }
        if !events.is_empty() {
            problems.push(problem(
                format!(
                    "{shown} also registers Babylon's hook ({}), which {} already does, so \
                     Claude Code runs it twice",
                    events.join(", "),
                    user.display()
                ),
                format!(
                    "delete Babylon's hook entries from {shown}; `babylon install` and \
                     `uninstall` only ever edit {}",
                    user.display()
                ),
            ));
        }
    }
    problems
}

/// The folders a program is looked for in: `PATH`, then Cargo's own folder,
/// which `just` puts on `PATH` for its recipes.
fn search_path(home: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    folders.push(home.join(".cargo/bin"));
    folders
}

/// The program `name` as a search of `folders` finds it.
fn find_program(folders: &[PathBuf], name: &str) -> Option<PathBuf> {
    folders.iter().map(|folder| folder.join(name)).find(|path| {
        fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    })
}

/// Every tool working on Babylon needs is installed.
fn tools(context: &Context) -> Vec<Problem> {
    let folders = search_path(&context.home);
    let missing: Vec<&str> = TOOLS
        .iter()
        .copied()
        .filter(|tool| find_program(&folders, tool).is_none())
        .collect();
    if missing.is_empty() {
        return Vec::new();
    }
    let (owner, setup): (Vec<&str>, Vec<&str>) =
        missing.iter().partition(|tool| OWNER_TOOLS.contains(tool));
    let setup_fix = match &context.checkout {
        Some(checkout) => format!("run `cd {} && just setup`", shell_word(checkout)),
        None => "run `just setup` in the Babylon checkout".to_string(),
    };
    let fix = match (owner.is_empty(), setup.is_empty()) {
        (true, _) => setup_fix,
        (false, true) => format!(
            "only the owner can act: install {} (`just setup` needs them first)",
            owner.join(" and ")
        ),
        (false, false) => format!(
            "only the owner can act: install {} (`just setup` needs them first); then {setup_fix}",
            owner.join(" and ")
        ),
    };
    vec![problem(
        format!(
            "missing tools, on PATH or in ~/.cargo/bin: {}",
            missing.join(", ")
        ),
        fix,
    )]
}

/// The version in the verified-version file's text: its one line that is
/// neither blank nor a comment.
fn verified_version(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
}

/// The installed Claude Code is the version Babylon was last verified
/// against. Starts `claude --version`.
fn claude_code_version(context: &Context) -> Vec<Problem> {
    let Some(checkout) = &context.checkout else {
        return vec![problem(
            "the Claude Code version cannot be checked: no Babylon checkout is known, so the \
             last verified version cannot be read"
                .to_string(),
            install_fix(context),
        )];
    };
    let file = checkout.join(VERIFIED);
    let restore = format!(
        "run `git -C {} checkout -- {VERIFIED}` to restore it",
        shell_word(checkout)
    );
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) => {
            return vec![problem(
                format!(
                    "cannot read the last verified Claude Code version from {}: {error}",
                    file.display()
                ),
                restore,
            )];
        }
    };
    let Some(verified) = verified_version(&text) else {
        return vec![problem(
            format!("{} names no Claude Code version", file.display()),
            restore,
        )];
    };
    let Some(claude) = find_program(&search_path(&context.home), "claude") else {
        return vec![problem(
            format!(
                "Claude Code (`claude`) is not on PATH, so its version cannot be compared with \
                 {verified}, the last verified one"
            ),
            format!("run `{DOCTOR}` where `claude` is on PATH"),
        )];
    };
    let installed = match version_of(&claude) {
        Ok(version) => version,
        Err(text) => {
            return vec![problem(
                format!("cannot tell the Claude Code version: {text}"),
                format!(
                    "run `{} --version` to see what is wrong with it",
                    claude.display()
                ),
            )];
        }
    };
    if installed == verified {
        return Vec::new();
    }
    vec![problem(
        format!(
            "Claude Code {installed} is installed, and Babylon was last verified against {verified}"
        ),
        format!(
            "only the owner can act: verifying Babylon against Claude Code {installed} runs the \
             live suite, a headless Claude Code session that costs tokens; when it passes it \
             records the version in {}",
            file.display()
        ),
    )]
}

/// The version `claude --version` prints, the first word of its output.
fn version_of(claude: &Path) -> Result<String, String> {
    let shown = claude.display();
    let mut child = Command::new(claude)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("cannot run {shown}: {error}"))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < VERSION_DEADLINE => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "`{shown} --version` did not finish within {} seconds",
                    VERSION_DEADLINE.as_secs()
                ));
            }
            Err(error) => return Err(format!("cannot wait for {shown}: {error}")),
        }
    };
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut output);
    }
    if !status.success() {
        return Err(format!("`{shown} --version` failed ({status})"));
    }
    output
        .split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| format!("`{shown} --version` printed nothing"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verified_version_is_the_one_line_that_is_not_a_comment() {
        assert_eq!(verified_version("# note\n\n  2.1.352  \n"), Some("2.1.352"));
        assert_eq!(verified_version("# only a comment\n"), None);
    }

    #[test]
    fn the_committed_verified_version_is_the_one_the_fixtures_were_recorded_on() {
        let text = include_str!("../../../config/claude-code-verified.txt");
        assert_eq!(verified_version(text), Some("2.1.352"));
    }

    #[test]
    fn only_checks_that_start_no_program_and_walk_no_folder_run_at_session_start() {
        let at_start: Vec<&str> = CHECKS
            .iter()
            .filter(|check| check.at_session_start)
            .map(|check| check.name)
            .collect();
        assert_eq!(
            at_start,
            [
                "install-record",
                "symlinks",
                "hooks",
                "registry",
                "installed-build"
            ]
        );
    }

    #[test]
    fn a_path_becomes_one_shell_word() {
        assert_eq!(shell_word(Path::new("/a/b-c")), "/a/b-c");
        assert_eq!(shell_word(Path::new("/a b/it's")), r"'/a b/it'\''s'");
    }
}

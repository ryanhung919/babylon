//! Babylon's health (ADR 0016): one set of checks, which `babylon doctor`
//! runs in full and the `SessionStart` hook runs in part.
//!
//! Each check in [`CHECKS`] says whether it runs at session start. Those
//! that do must stay within the hook's performance budget (ADR 0017): they
//! read a few small files and look at a few symlinks, and never start a
//! program or walk a folder. The others (missing tools and the settings of
//! every project) are `doctor`'s alone. The Claude Code version check runs
//! in both, and starts `claude --version` only for `doctor`.
//!
//! A failing check gives one or more problems, each with its fix: a
//! command an agent can run without being asked anything, or a plain
//! statement that only the owner can act.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::checkout::{self, Located};
use crate::install::{self, SymlinkFix};
use crate::projects::{self, Resolver, Roots, SnapshotUse, Source};
use crate::provider::claude::settings::{self, Finding};
use crate::provider::codex;
use crate::statusline_slot::OnInstall;
use crate::upkeep;

mod claude_code;
mod upkeep_job;

pub use claude_code::version_of;

/// The command that shows the detail, named in the session-start notice. It
/// runs the stable symlink, which needs nothing on `PATH`.
const DOCTOR: &str = "~/.local/bin/babylon doctor";

/// The tools working on Babylon needs, besides Claude Code: the ones `just
/// setup` installs, and the two it needs already there. `just setup` also
/// installs `hyperfine`, but no recipe or check runs it, so it is not
/// required.
const TOOLS: &[&str] = &[
    "git",
    "just",
    "rustup",
    "cargo",
    "cargo-nextest",
    "lefthook",
];

/// The tools `just setup` cannot install: the owner does.
const OWNER_TOOLS: &[&str] = &["git", "just"];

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
    /// Whether there is no install record at all: Babylon is not
    /// installed. Then only the install-record check fails, for that one
    /// reason, and the checks that need an installation say nothing.
    pub not_installed: bool,
    /// The Babylon checkout: the install record's, or for `doctor` run
    /// before Babylon is installed, the development override's. `None`
    /// also when the install record names a folder that is not there, so
    /// no fix points into it.
    pub checkout: Option<PathBuf>,
    /// The registry, as the hooks would read it.
    pub registry: RegistryState,
    /// Whether a check may start a program: for `doctor`, not for the
    /// `SessionStart` hook.
    pub starts_programs: bool,
    /// The folder `CODEX_HOME` names in `doctor`'s environment: the Codex
    /// configuration a Codex started from there reads.
    pub codex_home: Option<PathBuf>,
}

/// Which registry the hooks would read, as `doctor` reports it.
pub enum RegistryState {
    /// No checkout is known, so there was no registry to read. The
    /// install-record check says why.
    Unread,
    /// The live registry is valid.
    Live,
    /// Degraded mode: the snapshot stands in for a live registry that
    /// cannot be used. `warning` says why, and which snapshot.
    Degraded { warning: String },
    /// Neither the live registry nor a snapshot can be used. `problem`
    /// says why.
    Unusable { problem: String },
}

impl RegistryState {
    /// The state of a registry that was read from `source`.
    fn of(source: &Source) -> RegistryState {
        source
            .warning()
            .map_or(RegistryState::Live, |warning| RegistryState::Degraded {
                warning,
            })
    }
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
        name: "claude-statusline",
        at_session_start: false,
        run: claude_statusline,
    },
    Check {
        name: "codex-statusline",
        at_session_start: false,
        run: codex_statusline,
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
        at_session_start: true,
        run: claude_code::claude_code_version,
    },
    Check {
        name: "upkeep-job",
        at_session_start: true,
        run: upkeep_job::upkeep_job,
    },
];

/// One check's result.
#[derive(Serialize)]
pub struct Outcome {
    pub name: &'static str,
    pub passed: bool,
    pub problems: Vec<Problem>,
}

/// Which checks to run.
#[derive(Clone, Copy, PartialEq)]
pub enum Checks {
    /// Every one, for `babylon doctor`.
    All,
    /// Only those that may run at session start.
    SessionStart,
}

/// Runs the `which` checks.
pub fn run(context: &Context, which: Checks) -> Vec<Outcome> {
    CHECKS
        .iter()
        .filter(|check| check.at_session_start || which == Checks::All)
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
/// record, as for `ls`. `codex_home` is what `CODEX_HOME` names.
pub fn doctor_context(
    home: PathBuf,
    dev_override: Option<&Path>,
    codex_home: Option<PathBuf>,
) -> Context {
    let installed = checkout::locate_installation(&home);
    let not_installed = checkout::record_missing(&home);
    let checkout = match &installed {
        Ok(located) => existing(&located.checkout),
        Err(_) => dev_override.and_then(|path| std::path::absolute(path).ok()),
    };
    let registry = match &checkout {
        // The install-record check has failed and says why; there is no
        // registry to report on apart from that.
        None => RegistryState::Unread,
        Some(checkout) => {
            // The snapshot the hooks would fall back on: the install
            // record's, trusted when it names the release the hooks run,
            // whichever build `doctor` itself runs from.
            let active = install::active_release(&home);
            let trusted = installed
                .as_ref()
                .ok()
                .and_then(|located| located.recorded_installation_id.as_ref())
                .filter(|id| active.as_deref().is_some_and(|active| id.is_of(active)));
            let roots = Roots {
                checkout,
                home: &home,
            };
            match Resolver::load(roots, SnapshotUse::for_command(trusted)) {
                Ok(resolver) => RegistryState::of(resolver.source()),
                Err(problem) => RegistryState::Unusable { problem },
            }
        }
    };
    Context {
        home,
        installed,
        not_installed,
        checkout,
        registry,
        starts_programs: true,
        codex_home,
    }
}

/// `checkout` when it is a folder.
fn existing(checkout: &Path) -> Option<PathBuf> {
    checkout.is_dir().then(|| checkout.to_path_buf())
}

/// The context for the `SessionStart` hook, from what it has already read
/// to decide scope.
pub fn hook_context(home: PathBuf, installed: Located, source: &Source) -> Context {
    Context {
        checkout: existing(&installed.checkout),
        home,
        installed: Ok(installed),
        not_installed: false,
        registry: RegistryState::of(source),
        starts_programs: false,
        codex_home: None,
    }
}

/// The session-start notice when the hook cannot tell which directories
/// are projects (`problem` says why): the install record is missing or
/// damaged, or there is neither a usable registry nor a snapshot. Every
/// tool call in every directory is blocked then, `doctor` included, so the
/// notice does not send the agent to it: it names the command the owner
/// runs from a terminal outside the agent. `home` is `None` when the home
/// directory itself is unknown.
pub fn broken_notice(problem: &str, home: Option<&Path>) -> String {
    let recovery = home.map_or(install::RECOVER_BY_UNINSTALL, install::recovery_command);
    let problem = problem.replace(['\n', '\r'], " ");
    format!(
        "Babylon is broken: {}. Babylon's hooks will block every tool call, in every directory, \
         until it is repaired, and the agent cannot repair it. The owner must run `{recovery}` \
         from a terminal outside the agent.",
        problem.trim_end_matches('.')
    )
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

/// Whether the user-level settings hold a managed hook entry at all: only
/// then does a broken registry block tool calls.
fn hooks_registered(context: &Context) -> bool {
    !settings::registered_events(&settings::user_settings(&context.home)).is_empty()
}

/// How many characters of a commit name are shown, as `git` shows them.
const SHORT_COMMIT: usize = 7;

fn short(commit: &str) -> &str {
    commit.get(..SHORT_COMMIT).unwrap_or(commit)
}

fn problem(problem: String, fix: String) -> Problem {
    Problem { problem, fix }
}

// The checks.

/// The install record names an existing checkout and the installation of
/// the release the hooks run.
fn install_record(context: &Context) -> Vec<Problem> {
    let record = checkout::record_path(&context.home);
    let located = match &context.installed {
        Ok(located) => located,
        Err(text) if context.not_installed => {
            let mut text = text.trim_end_matches('.').to_string();
            if hooks_registered(context) {
                text.push_str(&format!(
                    ", yet {} holds a managed hook entry, so every tool call is blocked",
                    settings::user_settings(&context.home).display()
                ));
            }
            return vec![problem(text, install_fix(context))];
        }
        // A record that cannot be read leaves the hooks blocking every tool
        // call, so the fix is one the owner runs outside the agent.
        Err(text) => {
            return vec![problem(
                format!("{text}; until it is repaired every tool call is blocked"),
                format!(
                    "only the owner can act, from a terminal outside the agent: run `{}`, or \
                     `just install` in the Babylon checkout; either writes the install record \
                     again",
                    install::recovery_command(&context.home)
                ),
            )];
        }
    };
    let mut problems = Vec::new();
    if context.checkout.is_none() {
        problems.push(problem(
            format!(
                "the install record {} names the canonical checkout {}, which no longer exists",
                record.display(),
                located.checkout.display()
            ),
            "run `just install` in the Babylon checkout where it is now, which records its new \
             place"
                .to_string(),
        ));
    }
    match &located.recorded_installation_id {
        None => problems.push(problem(
            format!(
                "the install record {} names no installation identity",
                record.display()
            ),
            install_fix(context),
        )),
        Some(id) => {
            // Only a release that is there to run is compared: a symlink
            // into a folder that is gone is the symlinks check's to report.
            if let Some(active) = install::active_complete_release(&context.home)
                && !id.is_of(&active)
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
    if context.not_installed {
        return Vec::new();
    }
    install::symlink_problems(&context.home)
        .into_iter()
        .map(|found| {
            let fix = match found.fix {
                SymlinkFix::Install => install_fix(context),
                SymlinkFix::Remove(path) => format!(
                    "run `rm {}`; nothing is lost, and the next install of a new build points \
                     it at the release active then",
                    shell_word(&path)
                ),
                SymlinkFix::MoveAway { path, then_install } => {
                    let then = if then_install {
                        format!(", then {}", install_fix(context))
                    } else {
                        String::new()
                    };
                    format!(
                        "only the owner can act: {} is not Babylon's, and Babylon never removes \
                         what it did not put there; move it somewhere else{then}",
                        shell_word(&path)
                    )
                }
            };
            problem(found.problem, fix)
        })
        .collect()
}

/// The user-level settings hold one managed hook entry for each row of the
/// hook table, as the table says, and nothing else runs `babylon hook`.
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
        // Not installed, no hook entry is missing: install adds them all.
        .filter(|finding| !(context.not_installed && matches!(finding, Finding::Missing { .. })))
        .map(|finding| match finding {
            Finding::Missing { event } => problem(
                format!("{user} has no managed hook entry for `{event}`"),
                install_fix(context),
            ),
            Finding::Repeated { event, count } => problem(
                format!("{user} holds {count} managed hook entries for `{event}`"),
                format!("{}, which keeps one", install_fix(context)),
            ),
            Finding::Misshapen { event } => problem(
                format!(
                    "the managed hook entry for `{event}` in {user} has another matcher, timeout \
                     or failure rule than Babylon's hook table"
                ),
                install_fix(context),
            ),
            Finding::Stale { event } => problem(
                format!(
                    "{user} holds a managed hook entry for `{event}`, which Babylon no longer handles"
                ),
                install_fix(context),
            ),
            Finding::OtherForm { event, command } | Finding::Elsewhere { event, command } => {
                other_form(&user.to_string(), &event, &command)
            }
        })
        .collect()
}

/// The user-level settings hold Babylon's statusline as install writes it.
/// A statusline that is not Babylon's, which install keeps unless the
/// owner passes `--replace-statusline`, is the owner's decision and
/// passes. Settings that cannot be read as JSON are the hooks check's to
/// report. Not installed, nothing is missing.
fn claude_statusline(context: &Context) -> Vec<Problem> {
    if context.not_installed {
        return Vec::new();
    }
    let user = settings::user_settings(&context.home);
    let user = user.display();
    let text = match settings::statusline_on_install(&context.home) {
        Ok(None | Some(OnInstall::Leave | OnInstall::Keep)) => return Vec::new(),
        Ok(Some(OnInstall::Take { .. })) => {
            format!("{user} has no `statusLine`, so Claude Code does not show Babylon's statusline")
        }
        Ok(Some(OnInstall::Rewrite)) => format!(
            "the `statusLine` in {user} runs Babylon's statusline but is not what install writes"
        ),
        Err(text) => {
            return vec![problem(
                format!("Babylon's statusline cannot be registered in {user}: {text}"),
                format!(
                    "repair {user} as the problem says, then {}",
                    install_fix(context)
                ),
            )];
        }
    };
    vec![problem(text, install_fix(context))]
}

/// Where Codex is installed, its configuration holds Babylon's server
/// entry and selection, as install writes them. A selection that is not
/// Babylon's, which install keeps unless the owner passes
/// `--replace-statusline`, is the owner's decision and passes, unless
/// Babylon's server entry was left beside it. Not installed, nothing is
/// missing.
///
/// When they are there, and `CODEX_HOME` names a folder, the
/// configuration Codex reads from that folder must hold them too. Orca
/// copies them in when it opens a Codex session; Babylon never writes
/// there.
fn codex_statusline(context: &Context) -> Vec<Problem> {
    if context.not_installed || !codex::is_present(&context.home) {
        return Vec::new();
    }
    let config = codex::config_file(&context.home);
    let shown = config.display();
    let found = match codex::found(&config, &context.home) {
        Ok(Some(found)) => found,
        Ok(None) => {
            return vec![problem(
                format!("there is no {shown}, so Codex does not show Babylon's statusline"),
                install_fix(context),
            )];
        }
        Err(text) => {
            return vec![problem(
                format!("Babylon's statusline cannot be registered in {shown}: {text}"),
                format!(
                    "repair {shown} as the problem says, then {}",
                    install_fix(context)
                ),
            )];
        }
    };
    // Install takes this entry out: Codex starts every server entry in
    // every session, and this one would run for a statusline not shown.
    if found.selection == OnInstall::Keep && found.entry {
        return vec![problem(
            format!(
                "{shown} holds Babylon's server entry `[mcp_servers.babylon-statusline]`, which \
                 Codex starts in every session though the selection is the owner's"
            ),
            format!("{}, which takes the entry out", install_fix(context)),
        )];
    }
    let selection = match found.selection {
        OnInstall::Leave | OnInstall::Keep => None,
        OnInstall::Take { .. } => Some("Babylon's selection `tui.status_line_provider`"),
        OnInstall::Rewrite => {
            Some("Babylon's selection `tui.status_line_provider` as install writes it")
        }
    };
    let entry = (!found.entry && found.selection != OnInstall::Keep)
        .then_some("Babylon's server entry `[mcp_servers.babylon-statusline]`");
    let lacks: Vec<&str> = entry.into_iter().chain(selection).collect();
    if lacks.is_empty() {
        let registered = found.entry && found.selection == OnInstall::Leave;
        return match &context.codex_home {
            // `CODEX_HOME` naming `~/.codex` itself finds the same file.
            Some(folder) if registered => codex_home_copy(context, folder),
            _ => Vec::new(),
        };
    }
    vec![problem(
        format!(
            "{shown} lacks {}, so Codex does not show Babylon's statusline",
            lacks.join(" and ")
        ),
        install_fix(context),
    )]
}

/// Where Orca keeps a Codex home folder for each account, inside the home
/// directory. Orca copies `~/.codex/config.toml` into it each time it
/// opens a Codex session (`docs/statusline.md`).
const ORCA_CODEX_ACCOUNTS: &str = "Library/Application Support/orca/codex-accounts";

/// The configuration in `folder`, which `CODEX_HOME` names, holds the
/// Babylon entries `~/.codex/config.toml` holds.
fn codex_home_copy(context: &Context, folder: &Path) -> Vec<Problem> {
    let copied = codex::found(&codex::config_in(folder), &context.home).is_ok_and(|found| {
        found.is_some_and(|found| found.entry && found.selection == OnInstall::Leave)
    });
    if copied {
        return Vec::new();
    }
    let config = codex::config_file(&context.home);
    let fix = if folder.starts_with(context.home.join(ORCA_CODEX_ACCOUNTS)) {
        format!(
            "only the owner can act: open a new Codex session in Orca, which copies them in \
             from {}; Babylon does not edit {}",
            config.display(),
            folder.display()
        )
    } else {
        format!(
            "only the owner can act: Babylon registers only in {}, so copy its entries into {} \
             or start Codex without `CODEX_HOME`",
            config.display(),
            codex::config_in(folder).display()
        )
    };
    vec![problem(
        format!(
            "`CODEX_HOME` is {}, and {} does not hold the Babylon entries {} holds, so Codex \
             started with it does not show Babylon's statusline",
            folder.display(),
            codex::config_in(folder).display(),
            config.display()
        ),
        fix,
    )]
}

/// A handler that runs `babylon hook` under another spelling: no managed
/// hook entry.
fn other_form(path: &str, event: &str, command: &str) -> Problem {
    problem(
        format!(
            "{path} runs `babylon hook` for `{event}` as `{command}`, a spelling no `babylon \
             install` or `uninstall` recognises as a managed hook entry, so it outlives both"
        ),
        format!(
            "delete that handler from {path}; Babylon only ever changes a handler whose \
             command is exactly `{}`",
            settings::MANAGED_COMMAND
        ),
    )
}

/// The registry is live: not degraded, not unusable. With no checkout
/// known the install-record check has failed, and this one says nothing.
fn registry(context: &Context) -> Vec<Problem> {
    let Some(checkout) = &context.checkout else {
        return Vec::new();
    };
    let fix = format!(
        "repair {} as the problem says; Babylon goes back to it by itself once it is valid",
        checkout.join(projects::REGISTRY_PATH).display()
    );
    match &context.registry {
        RegistryState::Unread | RegistryState::Live => Vec::new(),
        RegistryState::Degraded { warning } => {
            vec![problem(format!("degraded mode: {warning}"), fix)]
        }
        RegistryState::Unusable { problem: text } => {
            let blocked = if hooks_registered(context) {
                ", so every tool call is blocked"
            } else {
                ""
            };
            vec![problem(format!("no usable registry{blocked}: {text}"), fix)]
        }
    }
}

/// The installed release was built from the commit the canonical checkout
/// is at. A few small files are read: `HEAD` and the ref it names; no git
/// program runs. While a rollback is recorded, that is what is reported:
/// the build in the checkout is the one rolled back from. An install record
/// written before Babylon recorded the commit gives nothing to compare.
fn installed_build(context: &Context) -> Vec<Problem> {
    let (Ok(located), Some(checkout)) = (&context.installed, &context.checkout) else {
        return Vec::new();
    };
    if let Some(release) = &located.provenance.rolled_back_from {
        return vec![problem(
            format!(
                "release {release} was rolled back from; the build in the checkout is not \
                 installed"
            ),
            format!(
                "do not install the checkout's build again as it is: first find and fix what \
                 made release {release} roll back, in {checkout}; only once that build works, run \
                 `cd {checkout} && just install`, which clears this",
                checkout = shell_word(checkout)
            ),
        )];
    }
    let Some(installed) = &located.provenance.commit else {
        return Vec::new();
    };
    let Some(head) = checkout::head_commit(checkout) else {
        return Vec::new();
    };
    // A commit that changes no build input, as upkeep found, builds the
    // same program (ADR 0019).
    if head == *installed || upkeep::record::read(&context.home).builds_same(installed, &head) {
        return Vec::new();
    }
    vec![problem(
        format!(
            "the checkout is at {}, the installed build was made from {}",
            short(&head),
            short(installed)
        ),
        install_fix(context),
    )]
}

/// No project's own settings hold a managed hook entry as well. Reads
/// the settings of the checkout and of every project.
fn project_settings(context: &Context) -> Vec<Problem> {
    let Some(checkout) = &context.checkout else {
        return Vec::new();
    };
    let user = settings::user_settings(&context.home);
    let folders = install::project_folders(Roots {
        checkout,
        home: &context.home,
    });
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
                    "{shown} also holds a managed hook entry ({}), which {} already does, so \
                     Claude Code runs the hook twice",
                    events.join(", "),
                    user.display()
                ),
                format!(
                    "delete the managed hook entries from {shown}; `babylon install` only ever \
                     registers them in {}",
                    user.display()
                ),
            ));
        }
    }
    problems
}

/// The folders a program is looked for in: `PATH`, then Cargo's own folder,
/// which `just` puts on `PATH` for its recipes.
pub fn search_path(home: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    folders.push(home.join(".cargo/bin"));
    folders
}

/// The program `name` as a search of `folders` finds it.
pub fn find_program(folders: &[PathBuf], name: &str) -> Option<PathBuf> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
                "installed-build",
                "claude-code-version",
                "upkeep-job"
            ]
        );
    }

    #[test]
    fn a_path_becomes_one_shell_word() {
        assert_eq!(shell_word(Path::new("/a/b-c")), "/a/b-c");
        assert_eq!(shell_word(Path::new("/a b/it's")), r"'/a b/it'\''s'");
    }
}

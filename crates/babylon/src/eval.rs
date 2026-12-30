//! `babylon eval`: has an agent do a closed ticket again, and judges the
//! result with the tests that came with the real fix.
//!
//! A [`Task`] names the ticket, the commit that fixed it and those tests.
//! Before an agent starts, the tests must fail on the starting state and
//! pass on the fix; else they say nothing about the ticket, and it is
//! refused. The agent works in a clone that holds nothing of the fix
//! ([`repository`]), and neither it nor the tests can reach what is outside
//! their own folder ([`sandbox`]).

mod repository;
mod sandbox;

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::files;
use crate::nonce::nonce;
use crate::projects::Resolver;
use crate::provider::Provider;
use crate::resolver::{self, Place};
use crate::toml_problem;
use crate::upkeep::process::{Ended, Limit, run_whole_within};
use repository::{Judge, State};
pub use sandbox::{SHELL, Sandbox};

pub const DEFAULT_MINUTES: f64 = 30.0;
pub const DEFAULT_DOLLARS: f64 = 5.0;

/// How long the hidden tests may run, their build included.
const TESTS: Duration = Duration::from_secs(15 * 60);

/// How long a program over its limit is given to stop once asked to.
const GRACE: Duration = Duration::from_secs(10);

/// The task file as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    /// The ID of the project the ticket is in.
    project: String,
    ticket: u32,
    /// The commit that holds the fix.
    fix: String,
    /// The commit the work started from, the fix's first parent if not given.
    start: Option<String>,
    /// The files and folders with the tests that came with the fix.
    tests: Vec<String>,
    /// The shell command that runs those tests, from the worktree's top
    /// folder. It succeeds when the ticket is done.
    run: String,
}

/// What does the ticket.
#[derive(Clone, Serialize)]
pub struct Setup {
    pub model: String,
    pub effort: String,
    /// A file with what the agent is told besides the repository's own
    /// instructions.
    pub rules: Option<PathBuf>,
}

/// What a run may use before it is stopped.
#[derive(Clone, Copy, Serialize)]
pub struct Limits {
    pub minutes: f64,
    pub dollars: f64,
}

/// A run a provider is asked to start.
pub struct Assignment<'a> {
    /// The clone the agent works in.
    pub folder: &'a Path,
    pub prompt: &'a str,
    /// What the agent is told in its system prompt.
    pub instructions: &'a str,
    pub setup: &'a Setup,
    pub dollars: f64,
    pub sandbox: &'a Sandbox,
    /// Runs its first argument, a shell command, in the sandbox.
    pub wrapper: &'a Path,
}

/// What a provider reads from what its program printed during a run.
#[derive(Debug, PartialEq)]
pub struct Transcript {
    pub ending: Ending,
    /// In dollars, `None` when the run was stopped before it said.
    pub cost: Option<f64>,
    /// The tools called.
    pub calls: usize,
    /// The models that answered, by their full names.
    pub models: Vec<String>,
}

impl Transcript {
    /// The transcript of a provider that replays nothing.
    pub fn none() -> Transcript {
        Transcript {
            ending: Ending::Problem("it cannot replay a ticket".to_string()),
            cost: None,
            calls: 0,
            models: Vec::new(),
        }
    }
}

/// How the agent says its run ended.
#[derive(Debug, PartialEq)]
pub enum Ending {
    Done,
    CostLimit,
    /// Something other than the ticket went wrong, such as a login that has
    /// expired.
    Problem(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    /// Stopped at its limit: says nothing of whether the setup can do it.
    CostLimit,
    TimeLimit,
}

/// One run, as it is stored.
#[derive(Serialize)]
pub struct Report {
    pub project: String,
    pub ticket: u32,
    pub outcome: Outcome,
    /// What the outcome does not say, such as why the tests did not pass.
    pub note: Option<String>,
    pub cost: Option<f64>,
    pub seconds: u64,
    pub calls: usize,
    pub setup: Setup,
    pub limits: Limits,
    /// The models that answered, by their full names.
    pub models: Vec<String>,
    pub agent: &'static str,
    pub agent_version: String,
    pub babylon_version: &'static str,
    pub start: String,
    pub fix: String,
    pub tests: Vec<String>,
    pub run: String,
    /// When the agent started, in seconds since 1970.
    pub started: u64,
    /// The folder with this report, what the agent was told, its transcript,
    /// its change and what the tests printed.
    pub folder: PathBuf,
}

/// A task that was shown to be usable, ready for an agent.
pub struct Ready {
    task: Task,
    source: PathBuf,
    start: String,
    fix: String,
    judge: Judge,
    judging: Sandbox,
    /// The repository the agent works in, and what holds it there.
    clone: PathBuf,
    working: Sandbox,
    /// Holds everything the run writes, and is deleted with this.
    _scratch: Scratch,
}

/// How the hidden tests ended.
#[derive(PartialEq)]
enum Tests {
    Pass,
    Fail,
    /// They were stopped.
    NoEnd,
}

/// A temporary folder, deleted when this is dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            // A folder that may not be written to keeps what is in it.
            open_folders(&self.0);
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Lets the owner write to `folder` and every folder below it. It follows no
/// symlink: the downloads linked from a run are not its own.
fn open_folders(folder: &Path) {
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            open_folders(&entry.path());
        }
    }
}

impl Scratch {
    fn new() -> Result<Scratch, String> {
        let path = std::env::temp_dir().join(format!("babylon-eval-{:016x}", nonce()));
        files::create_folder(&path, 0o700)?;
        let resolved = path
            .canonicalize()
            .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
        Ok(Scratch(resolved))
    }

    fn folder(&self, name: &str) -> Result<PathBuf, String> {
        let path = self.0.join(name);
        files::create_folder(&path, 0o700)?;
        Ok(path)
    }
}

/// Reads the task at `path` and shows that its tests fail on the starting
/// state and pass on the fix. The error says why the ticket is unusable.
pub fn prepare(home: &Path, resolver: &Resolver, path: &Path) -> Result<Ready, String> {
    let task = read_task(path)?;
    let project = resolver
        .projects()
        .into_iter()
        .find(|project| project.id == task.project)
        .ok_or_else(|| format!("no project has the ID `{}`", task.project))?;
    let source = project.path;
    let fix = repository::commit(&source, &task.fix)?;
    let start = match &task.start {
        Some(start) => repository::commit(&source, start)?,
        None => repository::commit(&source, &format!("{fix}^1"))?,
    };
    let scratch = Scratch::new()?;
    let folder = scratch.folder("judge")?;
    let work = scratch.folder("work")?;
    let clone = work.join("repo");
    repository::clone_without(&source, &start, &fix, &task.tests, &clone)?;
    let judge = Judge::new(&source, &start, &fix, &task.tests, folder.join("repo"))?;
    let mut hidden = repository::folders(&source)?;
    let judging = Sandbox::new(home, &folder, &hidden)?;
    hidden.push(folder.clone());
    let working = Sandbox::new(home, &work, &hidden)?;

    let ready = Ready {
        task,
        source,
        start,
        fix,
        judge,
        judging,
        clone,
        working,
        _scratch: scratch,
    };
    for (state, expected, problem) in [
        (State::Start, false, "pass on the starting state already"),
        (State::Fix, true, "fail on the real fix"),
    ] {
        ready.judge.show(state)?;
        let log = folder.join("tests.txt");
        if (ready.run_tests(&log)? == Tests::Pass) != expected {
            return Err(format!(
                "ticket #{} cannot be replayed: its tests {problem}; they printed:\n{}",
                ready.task.ticket,
                last_lines(&log)
            ));
        }
    }
    Ok(ready)
}

fn read_task(path: &Path) -> Result<Task, String> {
    let shown = path.display();
    let text = fs::read_to_string(path).map_err(|error| format!("cannot read {shown}: {error}"))?;
    let task: Task = toml::from_str(&text)
        .map_err(|error| format!("{shown}: {}", toml_problem::describe(&text, &error)))?;
    if task.tests.is_empty() {
        return Err(format!("{shown}: `tests` names no file"));
    }
    Ok(task)
}

/// The end of what the tests printed, enough to see what went wrong.
fn last_lines(log: &Path) -> String {
    let text = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<_> = text.lines().collect();
    lines[lines.len().saturating_sub(15)..].join("\n")
}

impl Ready {
    /// Runs the hidden tests on what the judge's worktree holds. What they
    /// print goes to `log`.
    fn run_tests(&self, log: &Path) -> Result<Tests, String> {
        let mut command = self.judging.shell(&self.task.run);
        command.current_dir(self.judge.worktree());
        Ok(match run_to_file(&mut command, log, TESTS)? {
            Ended::Exited(status) if status.success() => Tests::Pass,
            Ended::Exited(_) => Tests::Fail,
            Ended::Stopped => Tests::NoEnd,
        })
    }

    /// Takes what the agent left in its clone to the judge, and keeps it as a
    /// patch in `folder`. Gives what is wrong with it, if anything: it does
    /// not make the run worthless.
    fn take_change(&self, folder: &Path) -> Result<Option<String>, String> {
        // The agent can replace its folder by a symlink to a repository that
        // it cannot read itself, such as the one with the fix.
        if self.clone.canonicalize().ok().as_ref() != Some(&self.clone) {
            self.judge.show(State::Start)?;
            return Ok(Some(
                "the agent replaced its folder, so nothing in it counts".into(),
            ));
        }
        let unread = self.judge.show(State::Change(&self.clone)).err();
        files::put(&folder.join("change.patch"), &self.judge.change()?, 0o600)?;
        Ok(unread.map(|problem| format!("not all the agent left could be read: {problem}")))
    }

    /// Lets an agent with `setup` do the ticket and judges what it left.
    pub fn run(self, home: &Path, setup: Setup, limits: Limits) -> Result<Report, String> {
        let provider = Provider::Claude;
        let program = Path::new(provider.program());
        let agent_version = provider.version(program)?;
        let instructions = instructions(home, provider, &self.clone, setup.rules.as_deref())?;
        let prompt = prompt(&self.source, self.task.ticket)?;

        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let folder = home.join(format!(
            ".local/state/babylon/evals/{}-{}/{started}-{:04x}",
            self.task.project,
            self.task.ticket,
            nonce() & 0xffff
        ));
        files::create_folder(&folder, 0o700)?;
        files::put(
            &folder.join("instructions.md"),
            instructions.as_bytes(),
            0o600,
        )?;

        let assignment = Assignment {
            folder: &self.clone,
            prompt: &prompt,
            instructions: &instructions,
            setup: &setup,
            dollars: limits.dollars,
            sandbox: &self.working,
            wrapper: &self.working.wrapper()?,
        };
        let mut command = provider
            .assign(program, &assignment)
            .ok_or_else(|| format!("{} cannot replay a ticket", provider.title()))?;
        let printed = folder.join("transcript.jsonl");
        let clock = Instant::now();
        let limit = Duration::from_secs_f64(limits.minutes * 60.0);
        let ended = run_to_file(&mut command, &printed, limit)?;
        let seconds = clock.elapsed().as_secs();
        let transcript = provider.transcript(&files::read(&printed)?.unwrap_or_default());

        let mut note = self.take_change(&folder)?;
        let outcome = match (ended, transcript.ending) {
            (Ended::Stopped, _) => Outcome::TimeLimit,
            (_, Ending::CostLimit) => Outcome::CostLimit,
            (_, Ending::Problem(problem)) => {
                return Err(format!(
                    "the agent did not finish, which says nothing of the setup: {problem}\n\
                     its transcript is in {}",
                    folder.display()
                ));
            }
            (_, Ending::Done) => {
                self.judge.show_tests()?;
                match self.run_tests(&folder.join("tests.txt"))? {
                    Tests::Pass => Outcome::Passed,
                    Tests::Fail => Outcome::Failed,
                    Tests::NoEnd => {
                        note = Some("the hidden tests did not end and were stopped".to_string());
                        Outcome::Failed
                    }
                }
            }
        };
        let report = Report {
            project: self.task.project,
            ticket: self.task.ticket,
            outcome,
            note,
            cost: transcript.cost,
            seconds,
            calls: transcript.calls,
            setup,
            limits,
            models: transcript.models,
            agent: provider.name(),
            agent_version,
            babylon_version: env!("CARGO_PKG_VERSION"),
            start: self.start,
            fix: self.fix,
            tests: self.task.tests,
            run: self.task.run,
            started,
            folder,
        };
        let text = json(&report)?;
        files::put(&report.folder.join("result.json"), text.as_bytes(), 0o600)?;
        Ok(report)
    }

    /// What `--check` prints.
    pub fn usable(&self) -> String {
        format!(
            "ticket #{} can be replayed: its tests fail on {} and pass on the fix {}\n",
            self.task.ticket,
            short(&self.start),
            short(&self.fix)
        )
    }
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// Runs `command` for at most `limit`, with all it prints in a new file at
/// `log`.
fn run_to_file(command: &mut Command, log: &Path, limit: Duration) -> Result<Ended, String> {
    let cannot = |error| format!("cannot write {}: {error}", log.display());
    let output = File::create(log).map_err(cannot)?;
    let errors = output.try_clone().map_err(cannot)?;
    command.stdin(Stdio::null()).stdout(output).stderr(errors);
    let limit = Limit {
        run: limit,
        grace: GRACE,
    };
    run_whole_within(command, limit).map_err(|error| {
        let program = command.get_program().to_string_lossy();
        format!("cannot run `{program}`: {error}")
    })
}

/// What the agent is told in its system prompt: the repository's own
/// instructions as the provider would read them at the start, then `rules`.
fn instructions(
    home: &Path,
    provider: Provider,
    clone: &Path,
    rules: Option<&Path>,
) -> Result<String, String> {
    let place = Place {
        worktree: clone,
        path: clone,
        home,
    };
    let mut text = String::new();
    let chain = resolver::chain(&provider.dialect(home, &place), &place);
    for part in chain
        .iter()
        .filter(|version| !version.path_scoped)
        .flat_map(|version| &version.parts)
    {
        text.push_str(&format!(
            "--- {} ---\n{}\n",
            part.path,
            String::from_utf8_lossy(&part.text)
        ));
    }
    if let Some(rules) = rules {
        let rules = fs::read_to_string(rules)
            .map_err(|error| format!("cannot read {}: {error}", rules.display()))?;
        text.push_str(&rules);
    }
    Ok(text)
}

/// What the agent is asked: the ticket as GitHub has it, without its
/// comments, which tell how it was fixed.
fn prompt(source: &Path, ticket: u32) -> Result<String, String> {
    let output = Command::new("gh")
        .args(["issue", "view", &ticket.to_string(), "--json", "title,body"])
        .current_dir(source)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run `gh`: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot read ticket #{ticket}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    #[derive(Deserialize)]
    struct Ticket {
        title: String,
        body: String,
    }
    let ticket: Ticket = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("cannot read what `gh` says of ticket #{ticket}: {error}"))?;
    Ok(format!(
        "Do the ticket below in the repository in the current folder. Leave the finished work \
         in the worktree; committing is optional. No one can answer questions, and there is no \
         network: GitHub and other tickets are out of reach, and dependencies are already \
         downloaded. The file tools refuse some files of the repository as sensitive, such as \
         `lefthook.yml`: change those with a shell command, which is allowed here.\n\n# {}\n\n{}",
        ticket.title, ticket.body
    ))
}

fn json(report: &Report) -> Result<String, String> {
    serde_json::to_string_pretty(report)
        .map(|text| text + "\n")
        .map_err(|error| format!("cannot write the report as JSON: {error}"))
}

/// Renders the report as the complete text to write to standard output.
pub fn render(report: &Report, as_json: bool) -> Result<String, String> {
    if as_json {
        return json(report);
    }
    let outcome = match report.outcome {
        Outcome::Passed => "passed",
        Outcome::Failed => "failed: the hidden tests do not pass",
        Outcome::CostLimit => "stopped at its cost limit, so not judged",
        Outcome::TimeLimit => "stopped at its time limit, so not judged",
    };
    let setup = &report.setup;
    let rules = setup.rules.as_ref().map_or_else(
        || "no added rules".to_string(),
        |rules| format!("rules {}", rules.display()),
    );
    let cost = report
        .cost
        .map_or_else(|| "cost unknown".to_string(), |cost| format!("${cost:.2}"));
    let note = report
        .note
        .as_ref()
        .map_or_else(String::new, |note| format!("note: {note}\n"));
    Ok(format!(
        "{} #{} {outcome}\n{note}\
         setup: {} {}, {}, {} effort, {rules}\n\
         {cost}, {} min {} s, {} tool calls\n\
         stored in {}\n",
        report.project,
        report.ticket,
        report.agent,
        report.agent_version,
        setup.model,
        setup.effort,
        report.seconds / 60,
        report.seconds % 60,
        report.calls,
        report.folder.display()
    ))
}

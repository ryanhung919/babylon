//! `babylon compare`: two setups over the same tickets.

use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;

use serde::{Deserialize, Serialize};

use super::verdict::{self, Decision, Pair, Terms, Trial, Verdict};
use super::{Limits, Outcome, Setup, prepare};
use crate::files;
use crate::projects::Resolver;
use crate::toml_problem;

pub const DEFAULT_RUNS: usize = 3;

/// Each run builds the project, so more would mostly wait for each other.
pub const DEFAULT_AT_ONCE: usize = 2;

/// The comparison as written. Its paths start from its own folder.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trials {
    /// The file with the tickets.
    tickets: PathBuf,
    baseline: Setup,
    candidate: Setup,
}

/// A fixed set of task files. Its paths start from its own folder.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    tickets: Vec<PathBuf>,
    /// Those that are only run to decide, so that a setup cannot be tuned to
    /// them.
    #[serde(default)]
    held_out: Vec<PathBuf>,
}

/// What a comparison may use.
pub struct Bounds {
    /// Of each ticket with each setup.
    pub runs: usize,
    pub at_once: usize,
    /// For one run.
    pub each: Limits,
    /// For all runs together, or nothing to only show what is planned.
    pub dollars: Option<f64>,
    /// Whether to run the held-out tickets too.
    pub is_final: bool,
}

/// A run that ended, as its line in the journal.
#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    ticket: String,
    /// The hash of its task file and its own tests: a run of a task that was changed since is
    /// no run of this one.
    task: u64,
    is_candidate: bool,
    outcome: Outcome,
    cost: Option<f64>,
    seconds: u64,
    folder: PathBuf,
}

/// One setup's share of the report.
#[derive(Serialize)]
pub struct Side {
    pub setup: Setup,
    pub passed: usize,
    pub runs: usize,
    /// Of the runs whose cost is known.
    pub cost: f64,
    pub cost_per_pass: Option<f64>,
}

#[derive(Serialize)]
pub struct Row {
    pub ticket: String,
    pub baseline: Vec<Outcome>,
    pub candidate: Vec<Outcome>,
}

#[derive(Serialize)]
pub struct Comparison {
    #[serde(flatten)]
    pub decision: Decision,
    pub baseline: Side,
    pub candidate: Side,
    pub tickets: Vec<Row>,
    /// One line a run, with the folder that holds it.
    pub journal: PathBuf,
}

/// What a comparison came to.
pub enum Compared {
    /// Nothing was started: what it would run and cost.
    Plan(String),
    Done(Box<Comparison>),
}

/// Makes a resolver: one cannot be shared by the runs made at once.
type NewResolver<'a> = dyn Fn() -> Result<Resolver, String> + Sync + 'a;

struct Task {
    name: String,
    hash: u64,
    path: PathBuf,
}

impl Task {
    fn read(set: &Path, task: &Path) -> Result<Task, String> {
        let path = beside(set, task);
        let mut text =
            fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        for (_, test) in super::read_task(&path)?.own_tests(&path)? {
            text.extend(test);
        }
        Ok(Task {
            name: task.with_extension("").to_string_lossy().into_owned(),
            hash: files::fnv1a64(&text),
            path,
        })
    }

    /// Its runs with one of the setups.
    fn done<'a>(&self, entries: &'a [Entry], is_candidate: bool) -> Vec<&'a Entry> {
        let entries = entries.iter();
        entries
            .filter(|entry| entry.ticket == self.name && entry.task == self.hash)
            .filter(|entry| entry.is_candidate == is_candidate)
            .collect()
    }
}

/// One run to make.
struct Next<'a> {
    task: &'a Task,
    is_candidate: bool,
}

pub fn compare(
    home: &Path,
    resolver: &NewResolver,
    path: &Path,
    bounds: &Bounds,
) -> Result<Compared, String> {
    let trials: Trials = read(path)?;
    let set_path = beside(path, &trials.tickets);
    let set: Set = read(&set_path)?;
    let named = |setup: Setup| Setup {
        rules: setup.rules.map(|rules| beside(path, &rules)),
        ..setup
    };
    let setups = [named(trials.baseline), named(trials.candidate)];
    let held_out = set.held_out.iter().filter(|_| bounds.is_final);
    let tasks: Vec<_> = set
        .tickets
        .iter()
        .chain(held_out)
        .map(|task| Task::read(&set_path, task))
        .collect::<Result<_, _>>()?;
    if tasks.is_empty() {
        return Err(format!("{} names no ticket", set_path.display()));
    }

    let mut journal = Journal::open(home, &setups, bounds)?;
    let runs = plan(&tasks, &journal.entries, bounds.runs);
    let Some(dollars) = bounds.dollars else {
        return Ok(Compared::Plan(describe(&runs, &journal.entries, bounds)));
    };
    eprint!("{}", describe(&runs, &journal.entries, bounds));
    let is_complete = make(home, resolver, &setups, runs, &mut journal, bounds, dollars)?;

    let trials = |task: &Task, is_candidate| -> Vec<Trial> {
        let entries = task.done(&journal.entries, is_candidate).into_iter();
        let trials = entries.map(|entry| Trial {
            outcome: entry.outcome,
            cost: entry.cost,
        });
        trials.take(bounds.runs).collect()
    };
    let pairs: Vec<_> = tasks
        .iter()
        .map(|task| Pair {
            ticket: &task.name,
            baseline: trials(task, false),
            candidate: trials(task, true),
        })
        .collect();
    let terms = Terms {
        is_complete,
        is_final: bounds.is_final && !set.held_out.is_empty(),
        is_same: content(&setups[0])? == content(&setups[1])?,
    };
    let [baseline, candidate] = setups;
    Ok(Compared::Done(Box::new(Comparison {
        decision: verdict::decide(&pairs, &terms),
        baseline: side(baseline, pairs.iter().flat_map(|pair| &pair.baseline)),
        candidate: side(candidate, pairs.iter().flat_map(|pair| &pair.candidate)),
        tickets: pairs
            .iter()
            .map(|pair| Row {
                ticket: pair.ticket.to_string(),
                baseline: pair.baseline.iter().map(|one| one.outcome).collect(),
                candidate: pair.candidate.iter().map(|one| one.outcome).collect(),
            })
            .collect(),
        journal: journal.path,
    })))
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let shown = path.display();
    let text = fs::read_to_string(path).map_err(|error| format!("cannot read {shown}: {error}"))?;
    toml::from_str(&text)
        .map_err(|error| format!("{shown}: {}", toml_problem::describe(&text, &error)))
}

fn beside(file: &Path, path: &Path) -> PathBuf {
    file.parent().unwrap_or(Path::new("")).join(path)
}

/// What a setup is, whatever its rules file is called.
fn content(setup: &Setup) -> Result<String, String> {
    let rules = match &setup.rules {
        None => String::new(),
        Some(rules) => fs::read_to_string(rules)
            .map_err(|error| format!("cannot read {}: {error}", rules.display()))?,
    };
    Ok(format!("{}\n{}\n{rules}", setup.model, setup.effort))
}

/// The runs left to make. Both setups take turns, and every ticket has a turn
/// before any has a second: what changes over the hours touches both alike,
/// and a comparison that is stopped early still says something of each.
fn plan<'a>(tasks: &'a [Task], done: &[Entry], runs: usize) -> VecDeque<Next<'a>> {
    let mut left = VecDeque::new();
    for nth in 0..runs {
        for task in tasks {
            for is_candidate in [false, true] {
                if task.done(done, is_candidate).len() <= nth {
                    left.push_back(Next { task, is_candidate });
                }
            }
        }
    }
    left
}

/// How many runs are left and what they may cost.
fn describe(runs: &VecDeque<Next>, done: &[Entry], bounds: &Bounds) -> String {
    let costs: Vec<f64> = done.iter().filter_map(|entry| entry.cost).collect();
    let count = runs.len();
    let expected = match costs.len() {
        0 => "no run of this comparison was made yet to tell what they cost".to_string(),
        known => format!(
            "about ${:.2}, as {known} runs made so far cost ${:.2} each",
            costs.iter().sum::<f64>() / known as f64 * count as f64,
            costs.iter().sum::<f64>() / known as f64
        ),
    };
    let limit = match bounds.dollars {
        Some(dollars) => format!("stops before ${dollars:.2}"),
        None => "nothing was started: --total DOLLARS starts them".to_string(),
    };
    format!(
        "{count} runs to make, {} at once\nexpected: {expected}\nat most: ${:.2}\n{limit}\n",
        bounds.at_once,
        bounds.each.dollars * count as f64,
    )
}

/// Makes `runs` until none is left or the next could pass `dollars`. Says
/// whether all were made.
fn make(
    home: &Path,
    resolver: &NewResolver,
    setups: &[Setup; 2],
    runs: VecDeque<Next>,
    journal: &mut Journal,
    bounds: &Bounds,
    dollars: f64,
) -> Result<bool, String> {
    struct Shared<'a> {
        runs: VecDeque<Next<'a>>,
        /// What was spent, with a whole limit for each run that has not
        /// ended or did not say.
        committed: f64,
        journal: &'a mut Journal,
        problem: Option<String>,
    }
    let each = bounds.each.dollars;
    let shared = Mutex::new(Shared {
        runs,
        committed: 0.0,
        journal,
        problem: None,
    });
    let lock = || {
        shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    };
    let work = || {
        loop {
            let next = {
                let mut shared = lock();
                if shared.problem.is_some() || shared.committed + each > dollars {
                    return;
                }
                let Some(next) = shared.runs.pop_front() else {
                    return;
                };
                shared.committed += each;
                next
            };
            let setup = setups[usize::from(next.is_candidate)].clone();
            let report = resolver()
                .and_then(|resolver| prepare(home, &resolver, &next.task.path))
                .and_then(|ready| ready.run(home, setup, bounds.each));
            let mut shared = lock();
            let entry = report.map(|report| Entry {
                ticket: next.task.name.clone(),
                task: next.task.hash,
                is_candidate: next.is_candidate,
                outcome: report.outcome,
                cost: report.cost,
                seconds: report.seconds,
                folder: report.folder,
            });
            if let Ok(entry) = &entry {
                shared.committed += entry.cost.unwrap_or(each) - each;
            }
            if let Err(problem) = entry.and_then(|entry| shared.journal.add(entry)) {
                shared.problem.get_or_insert(problem);
            }
        }
    };
    thread::scope(|scope| {
        for _ in 0..bounds.at_once {
            scope.spawn(work);
        }
    });
    let shared = shared
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match shared.problem {
        Some(problem) => Err(format!(
            "{problem}\nthe runs that ended are kept, and the same command goes on from there"
        )),
        None => Ok(shared.runs.is_empty()),
    }
}

/// The runs a comparison has made, so that one that was stopped goes on where
/// it was, and does not pay twice.
struct Journal {
    path: PathBuf,
    entries: Vec<Entry>,
}

impl Journal {
    /// That of the comparison of `setups`, as long as what they say and a
    /// run's limits stay the same. The agent may be updated meanwhile: the
    /// setups take turns, so that touches both.
    fn open(home: &Path, setups: &[Setup; 2], bounds: &Bounds) -> Result<Journal, String> {
        let limits = bounds.each;
        let key = format!(
            "{} {}\n{}\n\n{}",
            limits.minutes,
            limits.dollars,
            content(&setups[0])?,
            content(&setups[1])?
        );
        let folder = home.join(".local/state/babylon/evals/compared");
        files::create_folder(&folder, 0o700)?;
        let path = folder.join(format!("{:016x}.jsonl", files::fnv1a64(key.as_bytes())));
        let text = files::read(&path)?.unwrap_or_default();
        // A line that was cut short is a run that did not end.
        let entries = String::from_utf8_lossy(&text)
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        Ok(Journal { path, entries })
    }

    fn add(&mut self, entry: Entry) -> Result<(), String> {
        let cannot = |error: &dyn std::fmt::Display| {
            format!("cannot write {}: {error}", self.path.display())
        };
        let line = serde_json::to_string(&entry).map_err(|error| cannot(&error))?;
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.path)
            .and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()))
            .map_err(|error| cannot(&error))?;
        eprintln!(
            "{} with the {}: {}, {}, {} min",
            entry.ticket,
            if entry.is_candidate {
                "candidate"
            } else {
                "baseline"
            },
            word(entry.outcome),
            entry
                .cost
                .map_or("cost unknown".to_string(), |cost| format!("${cost:.2}")),
            entry.seconds / 60
        );
        self.entries.push(entry);
        Ok(())
    }
}

fn side<'a>(setup: Setup, trials: impl Iterator<Item = &'a Trial>) -> Side {
    let trials: Vec<_> = trials.collect();
    let passed = trials
        .iter()
        .filter(|one| one.outcome == Outcome::Passed)
        .count();
    let cost = trials.iter().filter_map(|one| one.cost).sum();
    Side {
        setup,
        passed,
        runs: trials.len(),
        cost,
        cost_per_pass: (passed > 0).then(|| cost / passed as f64),
    }
}

fn word(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Passed => "passed",
        Outcome::Failed => "failed",
        Outcome::CostLimit => "cost limit",
        Outcome::TimeLimit => "time limit",
    }
}

/// Renders the comparison as the complete text to write to standard output.
pub fn render(compared: &Compared, as_json: bool) -> Result<String, String> {
    let comparison = match compared {
        Compared::Plan(plan) => return Ok(plan.clone()),
        Compared::Done(comparison) => comparison,
    };
    if as_json {
        return super::json(comparison);
    }
    let decision = &comparison.decision;
    let mut out = String::from(match decision.verdict {
        Verdict::Keep => "keep the candidate\n",
        Verdict::Reject => "reject the candidate\n",
        Verdict::Inconclusive => "inconclusive\n",
    });
    for reason in &decision.reasons {
        out.push_str(&format!("  {reason}\n"));
    }
    for (name, side) in [
        ("baseline", &comparison.baseline),
        ("candidate", &comparison.candidate),
    ] {
        let per_pass = side
            .cost_per_pass
            .map_or("no run passed".to_string(), |cost| {
                format!("${cost:.2} for each run that passed")
            });
        out.push_str(&format!(
            "{name}: {}, {} effort: {} of {} runs passed, ${:.2}, {per_pass}\n",
            side.setup.model, side.setup.effort, side.passed, side.runs, side.cost
        ));
    }
    for (what, tickets) in [("lost", &decision.lost), ("gained", &decision.gained)] {
        if !tickets.is_empty() {
            out.push_str(&format!("{what}: {}\n", tickets.join(", ")));
        }
    }
    let marks = |outcomes: &[Outcome]| -> String {
        let marks = outcomes.iter().map(|outcome| match outcome {
            Outcome::Passed => 'P',
            Outcome::Failed => 'F',
            Outcome::CostLimit | Outcome::TimeLimit => '-',
        });
        marks.collect()
    };
    out.push_str("each run, baseline then candidate (P passed, F failed, - stopped):\n");
    for row in &comparison.tickets {
        out.push_str(&format!(
            "  {}: {} {}\n",
            row.ticket,
            marks(&row.baseline),
            marks(&row.candidate)
        ));
    }
    out.push_str(&format!("runs: {}\n", comparison.journal.display()));
    Ok(out)
}

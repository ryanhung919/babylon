//! The pipeline of `babylon init`: a list of steps, each of which tests for
//! its own result before it acts. A rerun therefore resumes where the last
//! run stopped, and a dry run is the same walk without the acting.

use std::cell::OnceCell;
use std::io::Write;
use std::process::{Command, Output, Stdio};

use super::Project;

/// One step. Its three functions are given the project the run creates.
#[derive(Clone, Copy)]
pub struct Step {
    /// What a failure calls it.
    pub name: &'static str,
    /// What it does, as a dry run prints it: one line.
    pub line: fn(&Project) -> String,
    /// Whether its result is there. An error stops the run, a dry run too.
    pub done: fn(&Project) -> Result<bool, String>,
    /// Makes its result. It is run only when `done` says no, which may be
    /// after an earlier run was stopped half-way through it.
    pub act: fn(&Project) -> Result<(), Problem>,
}

/// Why a step did not make its result.
pub enum Problem {
    /// Something failed that the same command may get past later.
    Failed(String),
    /// What was asked for cannot be done, whenever it is asked.
    Refused(String),
}

/// So that `?` turns a failure's text into a [`Problem`].
impl From<String> for Problem {
    fn from(text: String) -> Problem {
        Problem::Failed(text)
    }
}

/// Whether a walk acts.
#[derive(Clone, Copy)]
pub enum Walk {
    Act,
    DryRun,
}

/// Takes each of `steps` whose result is not there yet, in order, and
/// returns their lines. The first failure ends the walk.
pub fn walk(steps: &[Step], project: &Project, walk: Walk) -> Result<Vec<String>, String> {
    let mut taken = Vec::new();
    for step in steps {
        if take(step, project, walk).map_err(|problem| match problem {
            Problem::Refused(reason) => reason,
            Problem::Failed(problem) => stopped(step, &problem),
        })? {
            taken.push((step.line)(project));
        }
    }
    Ok(taken)
}

/// That `step` failed by `problem`, and what to do.
pub fn stopped(step: &Step, problem: &str) -> String {
    format!(
        "init stopped at the step `{}`: {problem}\n\
         Once that is fixed, run the same command again: it resumes at this step.",
        step.name
    )
}

/// Takes `step` unless its result is there. Says whether it was taken, or
/// would be.
fn take(step: &Step, project: &Project, walk: Walk) -> Result<bool, Problem> {
    if (step.done)(project)? {
        return Ok(false);
    }
    if let Walk::Act = walk {
        (step.act)(project)?;
        if !(step.done)(project)? {
            return Err(Problem::Failed(
                "it ran without an error, but its result is not there".to_string(),
            ));
        }
    }
    Ok(true)
}

/// Runs `command`, which must succeed.
pub fn run(command: &mut Command) -> Result<(), String> {
    read(command, "").map(|_| ())
}

/// Runs `command`, which must succeed, with `input` on standard input, and
/// returns what it printed. `input` is short: it is written before anything
/// is read.
pub fn read(command: &mut Command, input: &str) -> Result<String, String> {
    let output = output(command, input)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(failure(command, &output))
    }
}

/// The version `ask` is answered with, asked for only the first time.
pub fn ask_once(
    known: &OnceCell<String>,
    ask: impl Fn() -> Result<String, String>,
) -> Result<&str, String> {
    if known.get().is_none() {
        let said = ask()?;
        let version = said.split_whitespace().next().unwrap_or_default();
        let version = version.strip_prefix('v').unwrap_or(version);
        if !version.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(format!("this is no version: {said}"));
        }
        known.get_or_init(|| version.to_string());
    }
    known.get().map(String::as_str).ok_or_else(String::new)
}

/// Whether `command` succeeds, whatever it prints.
pub fn succeeds(command: &mut Command) -> Result<bool, String> {
    Ok(output(command, "")?.status.success())
}

/// Asks `command` a question: what it printed, without the line break, or
/// `None` when it ended with status 1, by which git says "there is none".
pub fn ask(command: &mut Command) -> Result<Option<String>, String> {
    let output = output(command, "")?;
    match output.status.code() {
        Some(0) => Ok(Some(
            String::from_utf8_lossy(&output.stdout)
                .trim_end()
                .to_string(),
        )),
        Some(1) => Ok(None),
        _ => Err(failure(command, &output)),
    }
}

/// Runs `command` to its end with only `input` on standard input, so that it
/// cannot prompt, and keeps what it prints.
fn output(command: &mut Command, input: &str) -> Result<Output, String> {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                // A program that ends without reading it says why itself.
                let _ = stdin.write_all(input.as_bytes());
            }
            child.wait_with_output()
        })
        .map_err(|error| format!("cannot run {}: {error}", spelled(command)))
}

/// That `command` failed, with everything it said.
fn failure(command: &Command, output: &Output) -> String {
    let mut text = format!("{} failed ({})", spelled(command), output.status);
    for said in [&output.stdout, &output.stderr] {
        let said = String::from_utf8_lossy(said);
        if !said.trim().is_empty() {
            text.push('\n');
            text.push_str(said.trim_end());
        }
    }
    text
}

/// `command` as one would type it.
fn spelled(command: &Command) -> String {
    let words: Vec<_> = std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|word| word.to_string_lossy())
        .collect();
    format!("`{}`", words.join(" "))
}

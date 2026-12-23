//! The pipeline of `babylon init`: a list of steps, each of which tests for
//! its own result before it acts. A rerun therefore resumes where the last
//! run stopped, and a dry run is the same walk without the acting.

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
    pub act: fn(&Project) -> Result<(), String>,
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
        if take(step, project, walk).map_err(|problem| {
            format!(
                "init stopped at the step `{}`: {problem}\n\
                 Once that is fixed, run the same command again: it resumes at this step.",
                step.name
            )
        })? {
            taken.push((step.line)(project));
        }
    }
    Ok(taken)
}

/// Takes `step` unless its result is there. Says whether it was taken, or
/// would be.
fn take(step: &Step, project: &Project, walk: Walk) -> Result<bool, String> {
    if (step.done)(project)? {
        return Ok(false);
    }
    if let Walk::Act = walk {
        (step.act)(project)?;
        if !(step.done)(project)? {
            return Err("it ran without an error, but its result is not there".to_string());
        }
    }
    Ok(true)
}

/// Runs `command`, which must succeed.
pub fn run(command: &mut Command) -> Result<(), String> {
    let output = output(command)?;
    if output.status.success() {
        Ok(())
    } else {
        Err(failure(command, &output))
    }
}

/// Whether `command` succeeds, whatever it prints.
pub fn succeeds(command: &mut Command) -> Result<bool, String> {
    Ok(output(command)?.status.success())
}

/// Asks `command` a question: what it printed, without the line break, or
/// `None` when it ended with status 1, by which git says "there is none".
pub fn ask(command: &mut Command) -> Result<Option<String>, String> {
    let output = output(command)?;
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

/// Runs `command` to its end with nothing on standard input, so that it
/// cannot prompt, and keeps what it prints.
fn output(command: &mut Command) -> Result<Output, String> {
    command
        .stdin(Stdio::null())
        .output()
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

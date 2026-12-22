//! Command policy (ADR 0012): refuses a package-manager command that
//! contradicts the manager declared where it runs, and names the command to
//! run instead.
//!
//! Which commands a line runs is read in `policy/commands.rs`, and which of
//! them are rivals is the table in `policy/rules.rs`. A false refusal stops
//! legitimate work, so whatever is not certain passes.

use std::iter;

use crate::projects::{Declared, Ecosystem};
use crate::resolver::Word;

mod commands;
mod rules;

use commands::calls;
use rules::{Command, RIVALS, Rival};

/// The most commands one refusal names. A line that holds more is refused
/// for the others once these are put right.
const NAMED: usize = 10;

/// The longest command written out, in bytes. A longer one is named without
/// its arguments.
const LONGEST: usize = 500;

/// Why the shell command `line` is refused, in one line, or `None` when it
/// is not. `declared` says which manager is declared where the line runs. It
/// is asked once for each ecosystem, and only when the line holds a command
/// that some manager there would refuse.
pub fn refusal(
    line: &str,
    mut declared: impl FnMut(Ecosystem) -> Option<Declared>,
) -> Option<String> {
    let mut known: Vec<(Ecosystem, Option<Declared>)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for call in calls(line) {
        let rivals = RIVALS.iter().filter(|rival| rival.program == call.program);
        for rival in rivals {
            let Some((written, instead)) = equivalent(rival, call.arguments()) else {
                continue;
            };
            let ecosystem = rival.declared.ecosystem();
            let at = known.iter().position(|(one, _)| *one == ecosystem);
            let at = at.unwrap_or_else(|| {
                known.push((ecosystem, declared(ecosystem)));
                known.len() - 1
            });
            let Some(there) = &known[at].1 else {
                continue;
            };
            if there.manager != rival.declared {
                continue;
            }
            let clause = format!(
                "run `{instead}`, not `{written}` ({} is declared here by {})",
                there.manager.name(),
                there.evidence
            );
            if !refused.contains(&clause) {
                refused.push(clause);
            }
        }
        if refused.len() >= NAMED {
            break;
        }
    }
    (!refused.is_empty()).then(|| {
        format!(
            "Babylon refused this command and nothing in it ran: {}.",
            refused.join("; ")
        )
    })
}

/// The command `rival` runs with `arguments`, as it is written, and the
/// command to run instead. `None` when it is no command the table has an
/// equivalent for, or does not install into the project.
fn equivalent(rival: &Rival, arguments: &[Word]) -> Option<(String, String)> {
    let (name, arguments) = arguments.split_first()?;
    let name = name.text();
    let command = rival.command(&name)?;
    let instead = translated(rival, command, arguments)?;
    let written = written(
        &format!("{} {name}", rival.program),
        arguments.iter().map(|word| word.raw),
    );
    Some((written, instead))
}

/// The equivalent of `command` with `arguments`: with all of them, or with
/// none when the table does not know one of its flags. `None` when a flag
/// says that it does not install into the project.
fn translated(rival: &Rival, command: &Command, arguments: &[Word]) -> Option<String> {
    let mut adds = false;
    let mut kept = Vec::new();
    let mut words = arguments.iter().peekable();
    while let Some(word) = words.next() {
        let text = word.text();
        if !text.starts_with('-') {
            if !is_own_folder(&text) {
                adds = true;
                kept.push((None, Some(word)));
            }
            continue;
        }
        if rival.exempts(&text) {
            return None;
        }
        let adds_value = rival.adds(&text);
        let takes_value = rival.takes_value(&text);
        let value = words.next_if(|next| takes_value && !next.text().starts_with('-'));
        if adds_value && value.is_some_and(|value| is_own_folder(&value.text())) {
            continue;
        }
        adds |= adds_value;
        kept.push((Some(text), value));
    }
    let instead = match &command.adding {
        Some(adding) if adds => adding,
        _ => &command.bare,
    };
    let mut words = Vec::new();
    for (flag, value) in kept {
        if let Some(flag) = flag {
            let known = instead.flags.iter().find(|(name, _)| *name == flag);
            let Some((_, flag)) = known else {
                return Some(instead.command.to_string());
            };
            words.extend((!flag.is_empty()).then_some(*flag));
        }
        words.extend(value.map(|value| value.raw));
    }
    Some(written(instead.command, words.into_iter()))
}

/// Whether what is to be installed is the folder the command runs in: `.`,
/// or with extras `.[dev]`. The project's own dependencies are installed
/// then, and none is added.
fn is_own_folder(target: &str) -> bool {
    matches!(target, "." | "./") || target.starts_with(".[")
}

/// `command` with `arguments`, or alone when that is too long or does not
/// fit in one line.
fn written<'a>(command: &'a str, arguments: impl Iterator<Item = &'a str>) -> String {
    let words: Vec<_> = iter::once(command).chain(arguments).collect();
    let line = words.join(" ");
    if line.len() > LONGEST || line.contains(char::is_control) {
        return command.to_string();
    }
    line
}

#[cfg(test)]
mod tests;

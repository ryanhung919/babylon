//! The text emitter: writes the two lines as terminal text, for any provider
//! that runs a command and shows what it prints (ADR 0020).

use crate::rules::{Lines, Tone};

/// Separates the groups of a line.
const GROUP_SEPARATOR: &str = " │ ";
/// Separates a quota from its reset time.
const RESET_TIME_SEPARATOR: &str = " · ";

/// Writes both lines, each ending in a newline. Only a value token is ever
/// coloured, in the terminal's own yellow or red. `width` is the terminal's width in columns, if known; fitting the
/// lines to it is not done yet, so both lines are always written in full.
pub fn emit(lines: &Lines, _width: Option<usize>) -> String {
    let first = lines.first.join(GROUP_SEPARATOR);
    let second: Vec<String> = lines
        .second
        .iter()
        .map(|group| {
            let value = coloured(&group.value, group.tone);
            match &group.reset_time {
                Some(reset_time) => {
                    format!("{} {value}{RESET_TIME_SEPARATOR}{reset_time}", group.label)
                }
                None => format!("{} {value}", group.label),
            }
        })
        .collect();
    let second = second.join(GROUP_SEPARATOR);
    format!("{first}\n{second}\n")
}

/// ANSI yellow, ANSI red and the default foreground. The terminal's palette
/// decides the actual colours; no hex values are ever written.
const YELLOW: &str = "\u{1b}[33m";
const RED: &str = "\u{1b}[31m";
const DEFAULT_FOREGROUND: &str = "\u{1b}[39m";

/// A value token in its tone's colour, back to the default foreground after.
fn coloured(value: &str, tone: Tone) -> String {
    match tone {
        Tone::Default => value.to_owned(),
        Tone::Warning => format!("{YELLOW}{value}{DEFAULT_FOREGROUND}"),
        Tone::Critical => format!("{RED}{value}{DEFAULT_FOREGROUND}"),
    }
}

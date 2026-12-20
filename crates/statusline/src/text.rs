//! The text emitter: writes the two lines as terminal text, for any provider
//! that runs a command and shows what it prints (ADR 0020).

use crate::rules::Lines;

/// Separates the groups of a line.
const GROUP_SEPARATOR: &str = " │ ";
/// Separates a quota from its reset time.
const RESET_TIME_SEPARATOR: &str = " · ";

/// Writes both lines, each ending in a newline, in the terminal's default
/// colour. `width` is the terminal's width in columns, if known; fitting the
/// lines to it is not done yet, so both lines are always written in full.
pub fn emit(lines: &Lines, _width: Option<usize>) -> String {
    let first = lines.first.join(GROUP_SEPARATOR);
    let second: Vec<String> = lines
        .second
        .iter()
        .map(|group| match &group.reset_time {
            Some(reset_time) => format!(
                "{} {}{RESET_TIME_SEPARATOR}{reset_time}",
                group.label, group.value
            ),
            None => format!("{} {}", group.label, group.value),
        })
        .collect();
    let second = second.join(GROUP_SEPARATOR);
    format!("{first}\n{second}\n")
}

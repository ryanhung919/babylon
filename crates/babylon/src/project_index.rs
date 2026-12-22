//! The project index: what tells an agent, as its session starts, which
//! projects exist and where. One line per project, as `babylon ls` prints
//! it. Discovery metadata only, never a repository's instructions.

use crate::ls;
use crate::projects::Project;
use crate::resolver::{Limit, Unit};

const HEADER: &str = "Babylon's project index: the projects on this machine, one per line, as ID, \
                      path and description.";

/// The longest description shown whole, in characters, so that one
/// repository's manifest cannot take the room of the other projects.
const LONGEST_DESCRIPTION: usize = 200;

/// `notice` followed by the index of `projects`, the two together within
/// `limit`. `notice` is kept as it is, and may be empty. When not every
/// project fits, the index ends by saying how many it leaves out. `None`
/// when there is no project, or `notice` leaves no room even to say that.
pub fn after(notice: &str, projects: &[Project], limit: Limit) -> Option<String> {
    if projects.is_empty() {
        return None;
    }
    let mut text = notice.to_string();
    if !notice.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(HEADER);
    let lines: Vec<String> = projects.iter().map(line).collect();

    let room = limit.size.checked_sub(size(&text, limit.unit))?;
    let needed: usize = lines.iter().map(|line| size(line, limit.unit)).sum();
    if needed <= room {
        text.extend(lines);
        return Some(text);
    }

    // The count that ends the index is at its longest when it is of every
    // project, so with that much set aside the real one always fits.
    let mut room = room.checked_sub(size(&left_out(lines.len()), limit.unit))?;
    let mut missing = 0;
    for line in &lines {
        match room.checked_sub(size(line, limit.unit)) {
            Some(rest) => {
                room = rest;
                text.push_str(line);
            }
            None => missing += 1,
        }
    }
    text.push_str(&left_out(missing));
    Some(text)
}

/// A project's line, with the newline that separates it from the one above.
fn line(project: &Project) -> String {
    let description = project.description.as_deref().map(shortened);
    format!("\n{}", ls::line(project, description.as_deref()))
}

/// `description`, cut with a `…` after [`LONGEST_DESCRIPTION`] characters.
fn shortened(description: &str) -> String {
    match description.char_indices().nth(LONGEST_DESCRIPTION) {
        Some((end, _)) => format!("{}…", &description[..end]),
        None => description.to_string(),
    }
}

/// The line that ends an index without `count` of the projects.
fn left_out(count: usize) -> String {
    let projects = match count {
        1 => "1 more project is".to_string(),
        _ => format!("{count} more projects are"),
    };
    format!(
        "\n{projects} left out to stay within the size limit. `~/.local/bin/babylon ls` lists \
         them all."
    )
}

/// How much of a limit counted in `unit` the text takes. A character above
/// U+FFFF, such as an emoji, counts as two: a provider that counts UTF-16
/// units sees two, and counting too many only leaves room unused.
fn size(text: &str, unit: Unit) -> usize {
    match unit {
        Unit::Characters => text.encode_utf16().count(),
        Unit::Bytes => text.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(id: &str) -> Project {
        Project {
            id: id.to_string(),
            path: format!("/p/{id}").into(),
            description: None,
        }
    }

    fn characters(size: usize) -> Limit {
        Limit {
            size,
            unit: Unit::Characters,
        }
    }

    /// Everything before the first project, written by hand.
    const START: &str = "Unhealthy.\n\nBabylon's project index: the projects on this machine, one \
                         per line, as ID, path and description.";

    #[test]
    fn at_the_exact_limit_every_project_is_listed_and_one_under_it_one_is_left_out() {
        let projects: Vec<Project> = ('a'..='z').map(|id| project(&id.to_string())).collect();
        let lines: String = ('a'..='z').map(|id| format!("\n{id}\t/p/{id}")).collect();
        let whole = format!("{START}{lines}");
        let exact = whole.chars().count();
        assert_eq!(
            after("Unhealthy.", &projects, characters(exact)),
            Some(whole)
        );
        let short = after("Unhealthy.", &projects, characters(exact - 1)).expect("an index");
        assert!(short.starts_with(&format!("{START}\na\t/p/a\n")), "{short}");
        assert!(short.contains(" more projects are left out "), "{short}");
        assert!(short.chars().count() < exact, "{short}");
    }

    /// The count of what is left out is the last thing to give way, and the
    /// notice never does: past that the caller sends it alone.
    #[test]
    fn with_room_for_no_project_the_index_is_the_count_and_with_less_there_is_none() {
        let projects = [project(&"a".repeat(300)), project(&"b".repeat(300))];
        let count_only = format!(
            "{START}\n2 more projects are left out to stay within the size limit. \
             `~/.local/bin/babylon ls` lists them all."
        );
        let size = count_only.chars().count();
        assert_eq!(
            after("Unhealthy.", &projects, characters(size)),
            Some(count_only)
        );
        assert_eq!(after("Unhealthy.", &projects, characters(size - 1)), None);
    }

    #[test]
    fn a_line_that_does_not_fit_makes_way_for_a_shorter_one_after_it() {
        let projects = [project(&"a".repeat(300)), project("bb")];
        let text = after("", &projects, characters(300)).expect("an index");
        assert!(
            text.contains("\nbb\t/p/bb\n1 more project is left out "),
            "{text}"
        );
    }

    #[test]
    fn with_no_project_there_is_no_index() {
        assert_eq!(after("Unhealthy.", &[], characters(10_000)), None);
    }

    #[test]
    fn a_character_outside_the_basic_plane_counts_as_two() {
        assert_eq!(size("é🦀", Unit::Characters), 3);
        assert_eq!(size("é🦀", Unit::Bytes), 6);
    }
}

//! The project index: what tells an agent, as its session starts, which
//! projects exist and where. One line per project, as `babylon ls` prints
//! it. Discovery metadata only, never a repository's instructions. Before
//! them stands the command that creates a project (ADR 0015), so that an
//! agent has it whether or not there is a project yet.

use crate::init::{Framework, Profile};
use crate::ls;
use crate::projects::Project;
use crate::resolver::{Limit, Unit};

/// The line that gives the command that creates a project. It starts the
/// index, so the size limit leaves it out only where a notice takes the room.
fn create() -> String {
    format!(
        "To create a project, run `~/.local/bin/babylon init <name> {} [{}] [--local] \
         [--dry-run]`: it sets up the whole repository as the owner wants it.",
        Profile::ALL.map(Profile::flag).join("|"),
        Framework::ALL.map(Framework::flag).join("|")
    )
}

const HEADER: &str = "\nBabylon's project index: the projects on this machine, one per line, as ID, \
                      path and description.";

/// The longest description shown whole, in characters, so that one
/// repository's manifest cannot take the room of the other projects.
const LONGEST_DESCRIPTION: usize = 200;

/// `notice`, then the command that creates a project, then the index of
/// `projects`, all within `limit`. `notice` is kept as it is, and may be
/// empty. When not every project fits, the index ends by saying how many it
/// leaves out. With no project, or no room even to say that, the command
/// ends the text. `None` when `notice` leaves no room for the command.
pub fn after(notice: &str, projects: &[Project], limit: Limit) -> Option<String> {
    let mut text = notice.to_string();
    if !notice.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(&create());
    let room = limit.size.checked_sub(limit.unit.size(&text))?;
    if let Some(index) = index(projects, room, limit.unit) {
        text.push_str(&index);
    }
    Some(text)
}

/// The index of `projects` within `room`, starting on a line of its own.
/// `None` when there is no project, or no room even for the count of what
/// is left out.
fn index(projects: &[Project], room: usize, unit: Unit) -> Option<String> {
    if projects.is_empty() {
        return None;
    }
    let mut text = HEADER.to_string();
    let lines: Vec<String> = projects.iter().map(line).collect();
    let room = room.checked_sub(unit.size(&text))?;
    let needed: usize = lines.iter().map(|line| unit.size(line)).sum();
    if needed <= room {
        text.extend(lines);
        return Some(text);
    }

    // The count that ends the index is at its longest when it is of every
    // project, so with that much set aside the real one always fits.
    let mut room = room.checked_sub(unit.size(&left_out(lines.len())))?;
    let mut missing = 0;
    for line in &lines {
        match room.checked_sub(unit.size(line)) {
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
    const START: &str = "Unhealthy.\n\nTo create a project, run `~/.local/bin/babylon init <name> \
                         --python|--typescript|--rust [--fastapi|--nextjs] [--local] \
                         [--dry-run]`: it sets up the whole repository as the owner \
                         wants it.\nBabylon's project index: the projects on this machine, one \
                         per line, as ID, path and description.";

    /// `START` without the index, written by hand.
    const COMMAND_ONLY: &str = "Unhealthy.\n\nTo create a project, run `~/.local/bin/babylon init \
                                <name> --python|--typescript|--rust [--fastapi|--nextjs] [--local] \
                                [--dry-run]`: it sets up the whole repository as the owner \
                                wants it.";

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

    /// The index gives way first, then the command, and the notice never
    /// does: past that the caller sends it alone.
    #[test]
    fn with_less_and_less_room_the_projects_then_the_index_then_the_command_give_way() {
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
        let command_only = Some(COMMAND_ONLY.to_string());
        assert_eq!(
            after("Unhealthy.", &projects, characters(size - 1)),
            command_only
        );
        let size = COMMAND_ONLY.chars().count();
        assert_eq!(
            after("Unhealthy.", &projects, characters(size)),
            command_only
        );
        assert_eq!(after("Unhealthy.", &projects, characters(size - 1)), None);
    }

    #[test]
    fn a_line_that_does_not_fit_makes_way_for_a_shorter_one_after_it() {
        let projects = [project(&"a".repeat(300)), project("bb")];
        let text = after("", &projects, characters(480)).expect("an index");
        assert!(
            text.contains("\nbb\t/p/bb\n1 more project is left out "),
            "{text}"
        );
    }

    #[test]
    fn with_no_project_the_command_that_creates_one_is_there_without_an_index() {
        assert_eq!(
            after("Unhealthy.", &[], characters(10_000)),
            Some(COMMAND_ONLY.to_string())
        );
    }

    #[test]
    fn a_character_outside_the_basic_plane_counts_as_two() {
        assert_eq!(Unit::Characters.size("é🦀"), 3);
        assert_eq!(Unit::Bytes.size("é🦀"), 6);
    }
}

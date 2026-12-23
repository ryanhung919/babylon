//! The project's `.gitignore`, which many initializers write and the owner
//! may have: it gains the lines it lacks, in an order in which none undoes
//! another, and none that would un-ignore a file of the owner's.

use std::path::{Path, PathBuf};

use super::Project;
use super::overlay::layers;
use super::pipeline::read;
use super::repository::{exists, git};
use crate::files;

pub const IGNORE: &str = ".gitignore";

/// The project's `.gitignore`. One that is a symlink is an error: Git does
/// not follow it, so whatever it led to, nothing would be ignored.
pub fn path(project: &Project) -> Result<PathBuf, String> {
    let path = project.folder.join(IGNORE);
    if path.is_symlink() {
        return Err(format!(
            "{} is a symlink, which Git does not follow, so it would ignore nothing",
            path.display()
        ));
    }
    Ok(path)
}

/// What `.gitignore` holds, if there is one, and what it should hold. `None`
/// when it lacks no line.
pub fn lacking(project: &Project) -> Result<Option<(Option<String>, String)>, String> {
    let existing = text(&path(project)?)?;
    let before = existing.as_deref().unwrap_or_default();
    let text = with_lines(project, before, layers(project).map(|layer| layer.ignored))?;
    Ok((text != before).then_some((existing, text)))
}

/// Takes up the `.gitignore` the initializer wrote in the folder `written`:
/// the owner's gains the lines it lacks, and where the owner has none, that
/// one becomes the project's with the initializer's other files.
///
/// The layers' lines go in with them. Afterwards a file that only the
/// initializer's lines ignore would pass for one the owner ignores, and
/// [`exposes`] would leave out the line that un-ignores it.
pub fn add_ignored(project: &Project, written: &Path) -> Result<(), String> {
    let written = written.join(IGNORE);
    let Some(lines) = text(&written)? else {
        return Ok(());
    };
    let layers = layers(project).map(|layer| layer.ignored);
    let path = path(project)?;
    let Some(existing) = text(&path)? else {
        let lines = without_exposing(project, "", &lines)?.join("\n") + "\n";
        let wanted = with_lines(project, &lines, layers)?;
        files::put(&written, wanted.as_bytes(), 0o644)?;
        return Ok(());
    };
    let texts = std::iter::once(lines.as_str()).chain(layers);
    let wanted = with_lines(project, &existing, texts)?;
    if wanted != existing {
        replace(&path, &existing, &wanted)?;
    }
    Ok(())
}

/// Writes `wanted` in the `.gitignore` at `path`, unless it no longer holds
/// `existing`, by which that was worked out.
pub fn replace(path: &Path, existing: &str, wanted: &str) -> Result<(), String> {
    if files::replace(path, existing.as_bytes(), wanted.as_bytes())? {
        Ok(())
    } else {
        Err(format!("{} was changed meanwhile", path.display()))
    }
}

fn text(path: &Path) -> Result<Option<String>, String> {
    files::read(path)?
        .map(String::from_utf8)
        .transpose()
        .map_err(|_| format!("{} is not UTF-8 text", path.display()))
}

/// The `.gitignore` text `existing` with the lines it lacks of each of
/// `texts`, in which a blank line stands between two lists.
fn with_lines<'a>(
    project: &Project,
    existing: &str,
    texts: impl IntoIterator<Item = &'a str>,
) -> Result<String, String> {
    let mut text = existing.to_string();
    for list in texts.into_iter().flat_map(|lines| lines.split("\n\n")) {
        let mut lines = without_exposing(project, &text, list)?;
        lines.retain(|line| !line.is_empty());
        add_lines(&mut text, existing, &lines);
    }
    Ok(text)
}

/// The lines of `list` without those that `text` lacks and that would
/// un-ignore a file of the owner's.
fn without_exposing<'a>(
    project: &Project,
    text: &str,
    list: &'a str,
) -> Result<Vec<&'a str>, String> {
    let mut lines = Vec::new();
    for line in list.lines().map(str::trim_end) {
        let is_new = line.starts_with('!') && !has(text, line);
        if !is_new || !exposes(project, line)? {
            lines.push(line);
        }
    }
    Ok(lines)
}

/// Whether the pattern `line`, which starts with `!`, would un-ignore a file
/// that is in the project. The commit would take that one in, and the owner,
/// or the machine, ignores it.
fn exposes(project: &Project, line: &str) -> Result<bool, String> {
    if !exists(project)? {
        return Ok(false);
    }
    let list = ["ls-files", "--others", "--exclude-standard", "-z"];
    let now = read(git(project).args(list), "")?;
    let with_it = read(git(project).args(list).args(["--exclude", line]), "")?;
    Ok(now != with_it)
}

/// Adds to the `.gitignore` text `text` the lines of `list` it lacks, at the
/// end, and nothing when it lacks no pattern.
///
/// The last pattern that matches a path decides, and one that starts with
/// `!` un-ignores. So a pattern goes before such a line that `text` has
/// already, where `list` has that line after it, or where it would ignore
/// again what `existing`, the text before any addition, un-ignores.
fn add_lines(text: &mut String, existing: &str, list: &[&str]) {
    if list
        .iter()
        .all(|line| line.starts_with('#') || has(text, line))
    {
        return;
    }
    let mut at_end = false;
    for (index, line) in list.iter().enumerate() {
        if has(text, line) {
            continue;
        }
        let later = &list[index..];
        // A comment stays with the pattern under it.
        let pattern = later.iter().find(|line| !line.starts_with('#'));
        let pattern = pattern.filter(|pattern| !pattern.starts_with('!'));
        let un_ignored = pattern.and_then(|pattern| {
            find_line(text, |line| {
                line.strip_prefix('!').is_some_and(|path| {
                    later.contains(&line) || (has(existing, line) && matches(pattern, path))
                })
            })
        });
        if let Some(position) = un_ignored {
            text.insert_str(position, &format!("{line}\n"));
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        // A blank line between what was there and this list.
        if !text.is_empty() && !at_end {
            text.push('\n');
        }
        at_end = true;
        text.push_str(line);
        text.push('\n');
    }
}

/// Whether the ignore pattern `pattern` may match `path`, which may be a
/// pattern itself. Of several `*`, only what is around them is compared.
fn matches(pattern: &str, path: &str) -> bool {
    let path = path.trim_matches('/');
    let anchored = pattern.trim_end_matches('/').contains('/');
    let pattern = pattern.trim_matches('/');
    // Without a slash before its end, it matches a name in any folder.
    let name = match path.rsplit_once('/') {
        Some((_, name)) if !anchored => name,
        _ => path,
    };
    match (pattern.split_once('*'), pattern.rsplit_once('*')) {
        (Some((start, _)), Some((_, end))) => name.starts_with(start) && name.ends_with(end),
        _ => name == pattern,
    }
}

fn has(text: &str, wanted: &str) -> bool {
    find_line(text, |line| line == wanted).is_some()
}

/// Where the first line of `text` that is `wanted` starts. Git ignores
/// blanks at the end of a line, and a carriage return.
fn find_line(text: &str, wanted: impl Fn(&str) -> bool) -> Option<usize> {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if wanted(line.trim_end()) {
            return Some(start);
        }
        start += line.len();
    }
    None
}

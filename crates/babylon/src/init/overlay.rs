//! The step that gives the project its files beside the initializer's.
//!
//! A layer is a list of files and of `.gitignore` lines; a project gets the
//! base layer, its profile's and its framework's. A file is added whole where
//! the project has none of that name and never changed after. `.gitignore`,
//! which many initializers write, alone gains the lines it lacks.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::pipeline::{Step, read};
use super::repository::{exists, git};
use super::{Project, actions, initializer};
use crate::files;

const IGNORE: &str = ".gitignore";

/// Files and `.gitignore` lines that belong together. Their texts are real
/// files under `overlays/<layer>/`.
pub struct Layer {
    pub files: &'static [File],
    /// Lists of `.gitignore` lines, with a blank line between two lists.
    pub ignored: &'static str,
    /// What it puts in the base layer's `justfile` before the recipes, the
    /// recipes, and what it puts in `scripts/setup.sh`.
    pub settings: &'static str,
    pub recipes: &'static str,
    pub install: &'static str,
    /// Puts what is the project's own in the text of a file, its own or the
    /// base layer's, in place of the words in capitals that stand for it.
    pub fill: fn(&Project, &str) -> Result<String, String>,
}

impl Layer {
    /// One that gives nothing, for a layer to name only what it has.
    pub const EMPTY: Layer = Layer {
        files: &[],
        ignored: "",
        settings: "",
        recipes: "",
        install: "",
        fill: |_, text| Ok(text.to_string()),
    };
}

pub struct File {
    /// Where it goes in the project. Its layer fills it as it does the text.
    pub path: &'static str,
    pub text: &'static str,
}

/// What every project gets, whatever its profile. A text whose own name an
/// agent, or git, would act on in this repository has another one here.
const BASE: Layer = Layer {
    files: &[
        File {
            path: ".worktreeinclude",
            text: include_str!("overlays/base/.worktreeinclude"),
        },
        File {
            path: ".github/workflows/ci.yml",
            text: include_str!("overlays/base/.github/workflows/ci.yml"),
        },
        File {
            path: "scripts/check-commit-msg.sh",
            text: include_str!("../../../../scripts/check-commit-msg.sh"),
        },
        File {
            path: "README.md",
            text: concat!(
                "# PROJECT_NAME\n\n",
                include_str!("overlays/base/project-guide.md")
            ),
        },
        File {
            path: "AGENTS.md",
            text: include_str!("overlays/base/project-agents.md"),
        },
        File {
            path: "CLAUDE.md",
            text: include_str!("overlays/base/project-claude.md"),
        },
        File {
            path: "justfile",
            text: include_str!("overlays/base/project-justfile"),
        },
        File {
            path: "scripts/setup.sh",
            text: include_str!("overlays/base/project-setup.sh"),
        },
        File {
            path: "lefthook.yml",
            text: include_str!("overlays/base/project-lefthook.yml"),
        },
    ],
    ignored: include_str!("overlays/base/gitignore"),
    fill: |project, text| {
        Ok(text
            .replace("PROJECT_GUIDE", "README.md")
            .replace("PROJECT_NOTES\n", "")
            .replace("PROJECT_NAME", &project.name))
    },
    ..Layer::EMPTY
};

pub const STEP: Step = Step {
    name: "overlay",
    line: |project| {
        let paths: Vec<String> = files(project)
            .filter_map(|file| filled(project, file.path).ok())
            .collect();
        format!(
            "add the files it lacks of {}, and the lines .gitignore lacks",
            paths.join(", ")
        )
    },
    done: |project| Ok(missing_files(project)?.is_empty() && ignore_file(project)?.is_none()),
    act: |project| {
        let scratch = initializer::new_scratch(project)?;
        let mut given = Vec::new();
        for file in missing_files(project)? {
            let filled_path = filled(project, file.path)?;
            let path = scratch.join(&filled_path);
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)
                    .map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
            }
            let text = actions::at_newest(project, filled(project, file.text)?)?;
            files::put(&path, text.as_bytes(), 0o644)?;
            given.push(filled_path);
        }
        let ignore = ignore_file(project)?;
        if let Some((None, wanted)) = &ignore {
            files::put(&scratch.join(IGNORE), wanted.as_bytes(), 0o644)?;
            given.push(IGNORE.to_string());
        }
        initializer::give(project, &given, IGNORE)?;
        if let Some((Some(existing), wanted)) = ignore {
            replace_ignore(&ignore_path(project)?, &existing, &wanted)?;
        }
        Ok(())
    },
};

fn layers(project: &Project) -> impl Iterator<Item = &'static Layer> {
    std::iter::once(&BASE).chain(project.layers())
}

fn files(project: &Project) -> impl Iterator<Item = &'static File> {
    layers(project).flat_map(|layer| layer.files)
}

/// `text`, a file's own or its path, for the project. The base layer comes
/// last: what the others put in one of its files may name the project.
fn filled(project: &Project, text: &str) -> Result<String, String> {
    project
        .layers()
        .chain([&BASE])
        .try_fold(text.to_string(), |text, layer| {
            let text = text
                .replace("PROJECT_SETTINGS\n", layer.settings)
                .replace("PROJECT_RECIPES\n", layer.recipes)
                .replace("PROJECT_INSTALL\n", layer.install);
            (layer.fill)(project, &text)
        })
}

/// The files of every layer that the project has nothing in place of.
fn missing_files(project: &Project) -> Result<Vec<&'static File>, String> {
    let mut missing = Vec::new();
    for file in files(project) {
        let path = project.folder.join(filled(project, file.path)?);
        // Of the entry itself: a symlink is kept, wherever it leads.
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => missing.push(file),
            Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
        }
    }
    Ok(missing)
}

/// The project's `.gitignore`. One that is a symlink is an error: Git does
/// not follow it, so whatever it led to, nothing would be ignored.
fn ignore_path(project: &Project) -> Result<PathBuf, String> {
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
fn ignore_file(project: &Project) -> Result<Option<(Option<String>, String)>, String> {
    let existing = ignore_text(&ignore_path(project)?)?;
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
    let Some(lines) = ignore_text(&written)? else {
        return Ok(());
    };
    let layers = layers(project).map(|layer| layer.ignored);
    let path = ignore_path(project)?;
    let Some(existing) = ignore_text(&path)? else {
        let lines = without_exposing(project, "", &lines)?.join("\n") + "\n";
        let wanted = with_lines(project, &lines, layers)?;
        files::put(&written, wanted.as_bytes(), 0o644)?;
        return Ok(());
    };
    let texts = std::iter::once(lines.as_str()).chain(layers);
    let wanted = with_lines(project, &existing, texts)?;
    if wanted != existing {
        replace_ignore(&path, &existing, &wanted)?;
    }
    Ok(())
}

/// Writes `wanted` in the `.gitignore` at `path`, unless it no longer holds
/// `existing`, by which that was worked out.
fn replace_ignore(path: &Path, existing: &str, wanted: &str) -> Result<(), String> {
    if files::replace(path, existing.as_bytes(), wanted.as_bytes())? {
        Ok(())
    } else {
        Err(format!("{} was changed meanwhile", path.display()))
    }
}

fn ignore_text(path: &Path) -> Result<Option<String>, String> {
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

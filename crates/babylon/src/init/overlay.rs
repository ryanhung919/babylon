//! The step that gives the project its files beside the initializer's.
//!
//! A layer is a list of files and of `.gitignore` lines; a project gets the
//! base layer and its profile's. A file is added whole where the project has
//! none of that name and never changed after. `.gitignore`, which many
//! initializers write, alone gains the lines it lacks.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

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

pub struct File {
    /// Where it goes in the project.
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
            text: include_str!("overlays/base/project-readme.md"),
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
    settings: "",
    recipes: "",
    install: "",
    fill: |project, text| Ok(text.replace("PROJECT_NAME", &project.name)),
};

pub const STEP: Step = Step {
    name: "overlay",
    line: |project| {
        let paths: Vec<&str> = files(project).map(|file| file.path).collect();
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
            let path = scratch.join(file.path);
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)
                    .map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
            }
            let text = actions::at_newest(project, filled(project, file)?)?;
            files::put(&path, text.as_bytes(), 0o644)?;
            given.push(file.path.to_string());
        }
        let ignore = ignore_file(project)?;
        if let Some((None, wanted)) = &ignore {
            files::put(&scratch.join(IGNORE), wanted.as_bytes(), 0o644)?;
            given.push(IGNORE.to_string());
        }
        initializer::give(project, &given, IGNORE)?;
        if let Some((Some(existing), wanted)) = ignore {
            files::replace(
                &ignore_path(project)?,
                existing.as_bytes(),
                wanted.as_bytes(),
            )?;
        }
        Ok(())
    },
};

fn layers(project: &Project) -> impl Iterator<Item = &'static Layer> {
    std::iter::once(&BASE).chain(project.profile.layers())
}

fn files(project: &Project) -> impl Iterator<Item = &'static File> {
    layers(project).flat_map(|layer| layer.files)
}

/// The text of `file` for the project. The profile's layers come first: what
/// they put in a file of the base layer may name the project.
fn filled(project: &Project, file: &File) -> Result<String, String> {
    let profile = project.profile.layers().iter();
    profile
        .chain([&BASE])
        .try_fold(file.text.to_string(), |text, layer| {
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
        let path = project.folder.join(file.path);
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
    let path = ignore_path(project)?;
    let existing = files::read(&path)?
        .map(String::from_utf8)
        .transpose()
        .map_err(|_| format!("{} is not UTF-8 text", path.display()))?;
    let mut text = existing.clone().unwrap_or_default();
    for layer in layers(project) {
        for list in layer.ignored.split("\n\n") {
            let mut lines = Vec::new();
            for line in list.lines() {
                let is_new = line.starts_with('!') && find_line(&text, line).is_none();
                if !is_new || !exposes(project, line)? {
                    lines.push(line);
                }
            }
            add_lines(&mut text, &lines);
        }
    }
    Ok((text != existing.as_deref().unwrap_or_default()).then_some((existing, text)))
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
/// `!` un-ignores. So a pattern that `list` has before such a line goes
/// before it in `text` too, where `text` has that line already.
fn add_lines(text: &mut String, list: &[&str]) {
    if list
        .iter()
        .all(|line| line.starts_with('#') || find_line(text, line).is_some())
    {
        return;
    }
    let mut at_end = false;
    for (index, line) in list.iter().enumerate() {
        if find_line(text, line).is_some() {
            continue;
        }
        let un_ignored = list[index..]
            .iter()
            .filter(|later| !line.starts_with('!') && later.starts_with('!'))
            .find_map(|later| find_line(text, later));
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

/// Where the first line of `text` that is `wanted` starts. Git ignores
/// blanks at the end of a line, and a carriage return.
fn find_line(text: &str, wanted: &str) -> Option<usize> {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if line.trim_end() == wanted {
            return Some(start);
        }
        start += line.len();
    }
    None
}

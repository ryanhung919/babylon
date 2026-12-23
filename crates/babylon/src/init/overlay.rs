//! The step that gives the project its files beside the initializer's.
//!
//! A layer is a list of files and of `.gitignore` lines; a project gets the
//! base layer, its profile's and its framework's. A file is added whole where
//! the project has none of that name and never changed after. `.gitignore`,
//! which many initializers write, alone gains the lines it lacks.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use super::pipeline::Step;
use super::{Project, actions};
use crate::files;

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
        let mut paths = paths(project).unwrap_or_default();
        paths.retain(|path| path != ".gitignore");
        format!(
            "add the files it lacks of {}, and the lines .gitignore lacks",
            paths.join(", ")
        )
    },
    done: |project| Ok(missing_files(project)?.is_empty() && ignore_file(project)?.is_none()),
    act: |project| {
        for file in missing_files(project)? {
            let path = project.folder.join(filled(project, file.path)?);
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)
                    .map_err(|error| format!("cannot create {}: {error}", folder.display()))?;
            }
            let text = actions::at_newest(project, filled(project, file.text)?)?;
            files::put(&path, text.as_bytes(), 0o644)?;
        }
        if let Some((existing, wanted)) = ignore_file(project)? {
            let path = ignore_path(project)?;
            match existing {
                Some(existing) => files::replace(&path, existing.as_bytes(), wanted.as_bytes())?,
                None => files::put(&path, wanted.as_bytes(), 0o644)?,
            };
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

/// Every path in the project that a layer gives something to.
pub fn paths(project: &Project) -> Result<Vec<String>, String> {
    files(project)
        .map(|file| file.path)
        .chain([".gitignore"])
        .map(|path| filled(project, path))
        .collect()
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
    let path = project.folder.join(".gitignore");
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
            add_lines(&mut text, list);
        }
    }
    Ok((text != existing.as_deref().unwrap_or_default()).then_some((existing, text)))
}

/// Adds to the `.gitignore` text `text` the lines of `list` it lacks, at the
/// end, and nothing when it lacks no pattern.
///
/// The last pattern that matches a path decides, and one that starts with
/// `!` un-ignores. So a pattern that `list` has before such a line goes
/// before it in `text` too, where `text` has that line already.
fn add_lines(text: &mut String, list: &str) {
    let list: Vec<&str> = list.lines().collect();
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

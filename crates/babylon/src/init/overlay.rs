//! The step that gives the project its files beside the initializer's.
//!
//! A layer is a list of files and of `.gitignore` lines; a project gets the
//! base layer, the roles of `roles.rs`, its profile's and its framework's. A
//! file is added whole where the project has none of that name and never
//! changed after. `.gitignore` alone gains the lines it lacks: `gitignore.rs`.

use std::fs;
use std::io::ErrorKind;

use super::gitignore::{self, IGNORE};
use super::pipeline::Step;
use super::roles::{self, ROLES};
use super::{Project, actions, initializer};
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
        let paths: Vec<String> = files(project)
            .filter_map(|file| filled(project, file.path).ok())
            .collect();
        format!(
            "add the files it lacks of {}, and the lines .gitignore lacks",
            paths.join(", ")
        )
    },
    done: |project| Ok(missing_files(project)?.is_empty() && gitignore::lacking(project)?.is_none()),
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
        let ignore = gitignore::lacking(project)?;
        if let Some((None, wanted)) = &ignore {
            files::put(&scratch.join(IGNORE), wanted.as_bytes(), 0o644)?;
            given.push(IGNORE.to_string());
        }
        initializer::give(project, &given, IGNORE)?;
        if let Some((Some(existing), wanted)) = ignore {
            gitignore::replace(&gitignore::path(project)?, &existing, &wanted)?;
        }
        Ok(())
    },
};

pub fn layers(project: &Project) -> impl Iterator<Item = &'static Layer> {
    [&BASE, &ROLES].into_iter().chain(project.layers())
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
    let own_catalog = roles::owner_has_a_catalog(project)?;
    for file in files(project) {
        if own_catalog && roles::comes_from_the_catalog(file) {
            continue;
        }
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

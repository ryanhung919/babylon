//! `babylon init`: provisions a new project under the projects root for one
//! profile (ADR 0015).
//!
//! The work is the list of steps in [`steps`], walked by [`pipeline`]. A
//! profile adds what only it needs from a file of its own, so a new one is
//! a [`Profile`] and that file, and so is a [`Framework`] on its profile.
//! Only [`name`] is used by a hook.

mod actions;
mod fastapi;
mod finish;
mod initializer;
pub mod name;
mod nextjs;
mod overlay;
mod pipeline;
mod python;
mod repository;
mod rust;
mod typescript;

use std::fs;
use std::path::{Path, PathBuf};

use crate::health::{find_program, path_folders};
use initializer::Initializer;
use overlay::Layer;
use pipeline::{Step, Walk};

/// The stack a project is provisioned for.
#[derive(Clone, Copy, PartialEq)]
pub enum Profile {
    Python,
    TypeScript,
    Rust,
}

impl Profile {
    pub const ALL: [Profile; 3] = [Profile::Python, Profile::TypeScript, Profile::Rust];

    /// The flag that asks for it on the command line.
    pub fn flag(self) -> &'static str {
        match self {
            Profile::Python => "--python",
            Profile::TypeScript => "--typescript",
            Profile::Rust => "--rust",
        }
    }

    /// The programs its steps run, besides the ones every profile needs.
    fn tools(self) -> &'static [&'static str] {
        match self {
            Profile::Python => &["uv"],
            Profile::TypeScript => &["fnm", "pnpm"],
            Profile::Rust => &["cargo", "curl", "rustup"],
        }
    }

    /// The stack's official initializer.
    fn initializer(self) -> Initializer {
        match self {
            Profile::Python => python::INITIALIZER,
            Profile::TypeScript => typescript::INITIALIZER,
            Profile::Rust => rust::INITIALIZER,
        }
    }

    /// The file in which its package manager records the exact versions.
    fn lockfile(self) -> &'static str {
        match self {
            Profile::Python => python::LOCKFILE,
            Profile::TypeScript => typescript::LOCKFILE,
            Profile::Rust => rust::LOCKFILE,
        }
    }

    /// The files it adds to those every project gets.
    fn layers(self) -> &'static [Layer] {
        match self {
            Profile::Python => &[python::LAYER],
            Profile::TypeScript => &[typescript::LAYER],
            Profile::Rust => &[rust::LAYER],
        }
    }

    /// The files it adds only where the project starts on no framework.
    fn plain_layers(self) -> &'static [Layer] {
        match self {
            Profile::Python => &[python::PLAIN],
            Profile::TypeScript => &[typescript::PLAIN],
            Profile::Rust => &[],
        }
    }

    /// The steps only it has that come before anything is created.
    fn first_steps(self) -> &'static [Step] {
        match self {
            Profile::Python => &[python::NAME],
            Profile::TypeScript => &[typescript::VERSIONS],
            Profile::Rust => &[rust::TOOLCHAIN],
        }
    }

    /// The steps only it has, which follow the ones every profile has.
    fn steps(self) -> &'static [Step] {
        match self {
            Profile::Python => &[python::DEPENDENCIES],
            Profile::TypeScript => &[typescript::MANIFEST_FIELDS, typescript::DEPENDENCIES],
            Profile::Rust => &[rust::DEPENDENCIES],
        }
    }
}

/// A framework a project can start on: one more layer on its profile, with
/// its own packages.
#[derive(Clone, Copy, PartialEq)]
pub enum Framework {
    FastApi,
    NextJs,
}

impl Framework {
    pub const ALL: [Framework; 2] = [Framework::FastApi, Framework::NextJs];

    /// The flag that asks for it on the command line.
    pub fn flag(self) -> &'static str {
        match self {
            Framework::FastApi => "--fastapi",
            Framework::NextJs => "--nextjs",
        }
    }

    /// The one profile it goes with.
    pub fn profile(self) -> Profile {
        match self {
            Framework::FastApi => Profile::Python,
            Framework::NextJs => Profile::TypeScript,
        }
    }

    /// The initializer that makes its project.
    fn initializer(self) -> Initializer {
        match self {
            Framework::FastApi => fastapi::INITIALIZER,
            Framework::NextJs => nextjs::INITIALIZER,
        }
    }

    /// The files it adds to its profile's, in place of a plain project's.
    fn layers(self) -> &'static [Layer] {
        match self {
            Framework::FastApi => &[fastapi::LAYER],
            Framework::NextJs => &[nextjs::LAYER],
        }
    }

    /// The steps only it has, which come before its profile's.
    fn steps(self) -> &'static [Step] {
        match self {
            Framework::FastApi => &[fastapi::DEPENDENCY],
            Framework::NextJs => &[],
        }
    }
}

/// What the command line asks for.
pub struct Options {
    pub name: String,
    pub profile: Profile,
    /// One of the profile's, if any.
    pub framework: Option<Framework>,
    /// Stop before any GitHub step.
    pub local: bool,
    /// Print the steps left and take none.
    pub dry_run: bool,
}

/// The project a run creates: what every step is given.
struct Project {
    name: String,
    folder: PathBuf,
    profile: Profile,
    framework: Option<Framework>,
    python: python::Latest,
    typescript: typescript::Latest,
    rust: rust::Latest,
    passed: finish::Passed,
}

impl Project {
    /// The projects root, where a step runs what it needs before the
    /// project's folder is there: `uv`, `pnpm` and `cargo` follow the
    /// settings of the folder they run in, and the one `babylon` was called
    /// from is another project's.
    fn root(&self) -> Result<&Path, String> {
        let root = self.folder.parent().unwrap_or(Path::new("/"));
        if !root.is_dir() {
            return Err(format!("{} is not a folder", root.display()));
        }
        Ok(root)
    }

    fn initializer(&self) -> Initializer {
        self.framework
            .map_or_else(|| self.profile.initializer(), Framework::initializer)
    }

    /// The files it is given besides those every project gets.
    fn layers(&self) -> impl Iterator<Item = &'static Layer> {
        let code = self
            .framework
            .map_or_else(|| self.profile.plain_layers(), Framework::layers);
        self.profile.layers().iter().chain(code)
    }
}

/// Creates the project `options` describe under `projects_root`, or says
/// what is left to do. Returns what to print.
pub fn init(options: Options, projects_root: &Path) -> Result<String, String> {
    let Options {
        name,
        profile,
        framework,
        ..
    } = options;
    name::check(&name).map_err(|reason| name::refusal(&name, &reason))?;
    if !options.local {
        return Err(
            "init cannot create the GitHub repository yet: give --local to create the \
                    project on this machine only"
                .to_string(),
        );
    }
    let project = Project {
        folder: projects_root.join(&name),
        name,
        profile,
        framework,
        python: python::Latest::default(),
        typescript: typescript::Latest::default(),
        rust: rust::Latest::default(),
        passed: finish::Passed::default(),
    };
    let walk = if options.dry_run {
        Walk::DryRun
    } else {
        Walk::Act
    };
    let taken = pipeline::walk(&steps(profile, framework), &project, walk)?;
    let named = format!("{}\t{}\n", project.name, project.folder.display());
    Ok(match walk {
        _ if taken.is_empty() => format!("nothing to do: {named}"),
        Walk::DryRun => taken.iter().map(|step| format!("{step}\n")).collect(),
        Walk::Act => format!("created {named}"),
    })
}

/// Every step of a run, in order.
fn steps(profile: Profile, framework: Option<Framework>) -> Vec<Step> {
    [
        &[PREFLIGHT],
        profile.first_steps(),
        &[FOLDER, repository::STEP, repository::IDENTITY],
        &[initializer::STEP, overlay::STEP],
        framework.map(Framework::steps).unwrap_or_default(),
        profile.steps(),
        &[finish::SETUP, finish::CHECK, finish::COMMIT],
    ]
    .concat()
}

/// The programs every profile's run needs.
const TOOLS: [&str; 2] = ["git", "just"];

/// Finds the tools the run needs and the owner's identity for its commit. A
/// missing one stops the run, a dry run too, so there is never anything left
/// for this step to do.
const PREFLIGHT: Step = Step {
    name: "preflight",
    line: |_| "find the tools the run needs".to_string(),
    done: |project| {
        let folders = path_folders();
        let missing: Vec<&str> = TOOLS
            .iter()
            .chain(project.profile.tools())
            .copied()
            .filter(|tool| find_program(&folders, tool).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(format!("not found on PATH: {}", missing.join(", ")));
        }
        // Where only the repository can tell, its own step asks again.
        repository::finds_identity(project)?;
        Ok(true)
    },
    act: |_| Ok(()),
};

/// Creates the project's folder. The projects root itself is never created.
const FOLDER: Step = Step {
    name: "folder",
    line: |project| format!("create the folder {}", project.folder.display()),
    done: |project| Ok(project.folder.is_dir()),
    act: |project| {
        fs::create_dir(&project.folder)
            .map_err(|error| format!("cannot create {}: {error}", project.folder.display()))?;
        Ok(())
    },
};

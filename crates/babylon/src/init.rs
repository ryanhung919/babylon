//! `babylon init`: provisions a new project under the projects root for one
//! profile (ADR 0015).
//!
//! The work is the list of steps in [`steps_left`], walked by [`pipeline`]. A
//! profile adds what only it needs from a file of its own, so a new one is
//! a [`Profile`] and that file, and so is a [`Framework`] on its profile.
//! A hook uses only [`name`] and what gives the command: [`Stack`] and
//! [`flags`].

mod actions;
mod fastapi;
mod finish;
mod github;
mod gitignore;
mod initializer;
mod marker;
pub mod name;
mod nextjs;
mod overlay;
mod pipeline;
mod python;
mod refusal;
mod repository;
mod roles;
mod rust;
mod toml_value;
mod typescript;

pub use repository::in_its_own_repository;

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use crate::health::{find_program, path_folders};
use crate::projects::Resolver;
use initializer::Initializer;
use marker::Commit;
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

/// What a project is provisioned for: a profile and one of its frameworks, if
/// any.
pub type Stack = (Profile, Option<Framework>);

/// The flags that ask for `stack` on the command line.
pub fn flags((profile, framework): Stack) -> String {
    let framework = framework.map(|framework| format!(" {}", framework.flag()));
    format!("{}{}", profile.flag(), framework.unwrap_or_default())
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
    github: github::GitHub,
    /// Whether this run has removed the marker.
    finished: Cell<bool>,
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

    /// Whether the initializer's work is there: its manifest comes last.
    fn has_manifest(&self) -> bool {
        self.folder.join(self.initializer().manifest).is_file()
    }

    /// The files it is given besides those every project gets.
    fn layers(&self) -> impl Iterator<Item = &'static Layer> {
        let code = self
            .framework
            .map_or_else(|| self.profile.plain_layers(), Framework::layers);
        self.profile.layers().iter().chain(code)
    }
}

/// Creates the project `options` describe under the projects root, or says
/// what is left to do. Returns what to print.
pub fn init(options: Options, resolver: &Resolver) -> Result<String, String> {
    let Options {
        name,
        profile,
        framework,
        ..
    } = options;
    name::check(&name).map_err(|reason| name::refusal(&name, &reason))?;
    let folder = resolver.projects_root().join(&name);
    refusal::check(&name, &folder, resolver)?;
    let project = Project {
        folder,
        name,
        profile,
        framework,
        python: python::Latest::default(),
        typescript: typescript::Latest::default(),
        rust: rust::Latest::default(),
        passed: finish::Passed::default(),
        github: github::GitHub::new(!options.local),
        finished: Cell::default(),
    };
    let named = format!("{}\t{}\n", project.name, project.folder.display());
    let nothing = format!("nothing to do: {named}");
    if options.dry_run {
        let steps = steps_left(&project)?;
        if steps.is_empty() {
            return Ok(nothing);
        }
        let left = pipeline::walk(&steps, &project, Walk::DryRun)?;
        return Ok(left.iter().map(|step| format!("{step}\n")).collect());
    }
    // One run at a time, from before it looks at the project to its end.
    let early = project.folder.is_dir().then(|| marker::lock(&project));
    let early = early.transpose()?;
    let mut steps = steps_left(&project)?;
    let _lock = match early {
        Some(lock) => lock,
        None => {
            pipeline::walk(project.github.first_steps(), &project, Walk::Act)?;
            pipeline::walk(profile.first_steps(), &project, Walk::Act)?;
            pipeline::walk(&[FOLDER], &project, Walk::Act)?;
            let lock = marker::lock(&project)?;
            // Another run may have come and gone while there was no folder
            // to lock.
            steps = steps_left(&project)?;
            lock
        }
    };
    if steps.is_empty() {
        return Ok(nothing);
    }
    // Before the last step removes what tells.
    let commit = marker::commit(&project)?;
    pipeline::walk(&steps, &project, Walk::Act)?;
    Ok(match commit {
        Commit::Owners(_) => {
            format!("ended the run, with the project as it was committed and not checked: {named}")
        }
        Commit::None | Commit::Inits => format!("created {named}"),
    })
}

/// The steps of the project's run after [`PREFLIGHT`], in order, without the
/// local ones once the project is committed: what it is since then is the
/// owner's doing. Where that commit is the owner's too, the run can only end.
/// None are left of a finished project. One that is not this command's to work
/// on is an error.
fn steps_left(project: &Project) -> Result<Vec<Step>, String> {
    marker::check(project)?;
    pipeline::walk(&[PREFLIGHT], project, Walk::DryRun)?;
    let commit = marker::commit(project)?;
    if let Commit::Owners(place) = commit
        && project.github.wanted
    {
        return Err(refusal::committed_by_owner(project, place)?);
    }
    let [before, after] = if commit != Commit::None {
        [Vec::new(), Vec::new()]
    } else {
        refusal::check_content(project)?;
        let local = local_steps(project);
        let manifest = refusal::established_by(project)
            .map_err(|problem| pipeline::stopped(&PREFLIGHT, &problem))?;
        if let Some(manifest) = manifest {
            let left = pipeline::walk(&local.concat(), project, Walk::DryRun);
            if !left.is_ok_and(|left| left.is_empty()) {
                return Err(refusal::established(project, &manifest));
            }
            if github::is_finished(project)? {
                return Ok(Vec::new());
            }
            [Vec::new(), Vec::new()]
        } else {
            local
        }
    };
    Ok([
        project.github.first_steps(),
        &before,
        &[marker::START],
        &after,
        project.github.steps(),
        &[marker::FINISH],
    ]
    .concat())
}

/// The steps that make the project on this machine: those before the marker
/// is written, and those after.
fn local_steps(project: &Project) -> [Vec<Step>; 2] {
    let Project {
        profile, framework, ..
    } = project;
    [
        [profile.first_steps(), &[FOLDER, repository::STEP]].concat(),
        [
            &[repository::IDENTITY, initializer::LEFTOVERS][..],
            &[initializer::STEP, overlay::STEP],
            &[finish::LOCKFILE],
            framework.map(Framework::steps).unwrap_or_default(),
            profile.steps(),
            &[finish::SETUP, finish::CHECK, finish::COMMIT],
        ]
        .concat(),
    ]
}

/// Finds the tools the run needs and the owner's identity for its commit, or,
/// once that is made, only those of the steps after it. A
/// missing one stops the run, a dry run too, so there is never anything left
/// for this step to do.
const PREFLIGHT: Step = Step {
    name: "preflight",
    line: |_| "find the tools the run needs".to_string(),
    done: |project| {
        let folders = path_folders();
        // Without git nothing tells, and it is named among the others.
        let has_git = find_program(&folders, "git").is_some();
        let is_past_commit = has_git && marker::commit(project)? != Commit::None;
        let mut needed = vec!["git"];
        if !is_past_commit {
            needed.push("just");
            needed.extend(project.profile.tools());
        }
        needed.extend(project.github.tools());
        let missing: Vec<&str> = needed
            .into_iter()
            .filter(|tool| find_program(&folders, tool).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(format!("not found on PATH: {}", missing.join(", ")));
        }
        // Where only the repository can tell, its own step asks again.
        Ok(is_past_commit || repository::finds_identity(project).map(|_| true)?)
    },
    act: |_| Ok(()),
};

/// Creates the project's folder. The projects root itself is never created.
const FOLDER: Step = Step {
    name: "folder",
    line: |project| format!("create the folder {}", project.folder.display()),
    done: |project| Ok(project.folder.is_dir()),
    act: |project| {
        match fs::create_dir(&project.folder) {
            // Another run was first, and the lock says which one goes on.
            Err(_) if project.folder.is_dir() => Ok(()),
            Err(error) => {
                Err(format!("cannot create {}: {error}", project.folder.display()).into())
            }
            Ok(()) => Ok(()),
        }
    },
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Of two runs that both found no folder, one makes it first. The other
    /// goes on to the lock, which tells it that it is second.
    #[test]
    fn a_folder_that_another_run_has_just_made_is_no_failure() {
        let made = |folder: &str| {
            let project = Project {
                name: "demo".to_string(),
                folder: Path::new(env!("CARGO_MANIFEST_DIR")).join(folder),
                profile: Profile::Rust,
                framework: None,
                python: python::Latest::default(),
                typescript: typescript::Latest::default(),
                rust: rust::Latest::default(),
                passed: finish::Passed::default(),
                github: github::GitHub::default(),
                finished: Cell::default(),
            };
            (FOLDER.act)(&project).is_ok()
        };
        assert!(made("src"));
        assert!(!made("Cargo.toml"));
    }
}

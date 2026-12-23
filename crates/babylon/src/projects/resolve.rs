//! Which project and worktree a path belongs to, whether it is in a
//! greenfield directory (ADR 0018), and which package managers it declares
//! (ADR 0012).
//!
//! Hooks ask this for every target of every tool call, so it stays cheap:
//! it reads the registry once, then answers each path with a handful of
//! filesystem lookups, none of them made twice for a folder that several
//! paths are in, plus one listing of the projects root for a repository that
//! is neither directly under the root nor listed (to find symlinks leading
//! to it). It never runs git. Worktree membership comes
//! from the git common directory, read from the `.git` folder or file on
//! disk by `babylon-shared` (ADR 0010).
//!
//! Only [`Resolver::projects`], which a session start asks once for the
//! project index, lists every project and reads manifests for descriptions.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::{fs, io};

use babylon_shared::{RealPath, RealPaths, Worktree, on_disk, real_path, worktree_at};
pub use babylon_shared::{WorktreeKind, main_checkout_of};

use super::evidence::{self, Declared, Ecosystem, Evidence, Found, PackageManager};
use super::registry::Registry;
use super::snapshot::{self, Source, Use};
use super::{Manifests, Project, Projects, Roots, manifest};
use crate::checkout;

/// Answers "where does this path belong?" for any number of paths, from one
/// reading of the registry.
pub struct Resolver {
    /// The projects root, with symlinks resolved.
    root: PathBuf,
    /// The registry as read, for its ignore list and for
    /// [`Resolver::projects`].
    registry: Registry,
    listed: Vec<Listed>,
    /// Filled in on first use. A `OnceCell` holds a value that is computed
    /// at most once, even though `resolve` only borrows the resolver.
    symlinked_children: OnceCell<Vec<SymlinkedChild>>,
    /// The Babylon checkout the registry was read from, as it is spelt.
    checkout: PathBuf,
    /// The same with symlinks resolved, and its repository's common
    /// directory when it is a git repository. Filled in on first use, which
    /// a path in a project never makes.
    real_checkout: OnceCell<(PathBuf, Option<PathBuf>)>,
    real_paths: RefCell<RealPaths>,
    /// Each folder looked at so far, with the worktree it is the top of.
    worktrees: RefCell<HashMap<PathBuf, Option<Worktree>>>,
    /// The live registry, or the snapshot standing in for it.
    source: Source,
}

/// A symlink directly under the projects root. If it leads to a repository,
/// that repository is a project under the symlink's name, as in
/// `babylon ls`.
struct SymlinkedChild {
    name: String,
    /// Where the symlink leads: device and file number (see
    /// `projects::location`).
    place: (u64, u64),
}

/// A registry entry, prepared for matching.
struct Listed {
    id: String,
    /// The entry's folder, with symlinks resolved.
    place: PathBuf,
    /// Its repository's common directory, or `None` when the folder does not
    /// exist or is not a git repository. Such an entry is no project, as in
    /// `babylon ls`.
    common_dir: Option<PathBuf>,
    package_manager: Option<PackageManager>,
}

/// The answer for one path.
pub struct Resolution {
    /// The path asked about, absolute and with symlinks resolved.
    pub path: PathBuf,
    /// The longest part of `path` that may exist. Nothing below it is
    /// looked for.
    there: PathBuf,
    pub project: Option<Membership>,
}

/// The project a path belongs to, and the worktree it is in.
pub struct Membership {
    pub id: String,
    /// The worktree's top folder, with symlinks resolved.
    pub worktree: PathBuf,
    pub kind: WorktreeKind,
    /// The repository's identity: its git common directory, with symlinks
    /// resolved, the same for every worktree of the repository.
    pub repository: PathBuf,
}

/// A greenfield directory as the place of a new project.
#[derive(Clone, Debug, PartialEq)]
pub struct Greenfield {
    /// The folder directly under the projects root. `None` for the root
    /// itself, where the project gets a folder that is not known.
    pub folder: Option<PathBuf>,
}

impl Greenfield {
    /// The name of the folder, where that is UTF-8.
    pub fn name(&self) -> Option<&str> {
        self.folder.as_ref()?.file_name()?.to_str()
    }

    /// Whether `babylon init` starts no project in the folder because of a
    /// repository directly in it, or because it cannot be listed. Reads the
    /// folder.
    pub fn is_closed(&self) -> bool {
        let folder = self.folder.as_ref();
        folder.is_some_and(|folder| !matches!(repository_below(folder), Ok(None)))
    }
}

/// The repository directly in `folder`, the first by name of several. A
/// symlink to one does not count: Git keeps it as a link.
pub fn repository_below(folder: &Path) -> Result<Option<PathBuf>, String> {
    let cannot_read = |error| format!("cannot read {}: {error}", folder.display());
    let entries = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        entries => entries.map_err(cannot_read)?,
    };
    let mut first = None;
    for entry in entries {
        let entry = entry.map_err(cannot_read)?;
        let is_folder = entry.file_type().map_err(cannot_read)?.is_dir();
        let path = entry.path();
        let is_first = first.as_ref().is_none_or(|first| path < *first);
        if is_folder && is_first && worktree_at(&path).is_some() {
            first = Some(path);
        }
    }
    Ok(first)
}

impl Resolver {
    /// Reads the registry from the Babylon checkout. `snapshot` says
    /// whether a compatible snapshot may stand in for a live registry that
    /// cannot be used (ADR 0009). Fails only when neither can be used; the
    /// error is one line.
    pub fn load(roots: Roots, snapshot: Use) -> Result<Resolver, String> {
        let (registry, source) = snapshot::load(roots, snapshot)?;
        let listed = registry
            .entries
            .iter()
            .map(|entry| {
                let place = real_path(&entry.path);
                let common_dir = worktree_at(&place).map(|worktree| worktree.common_dir);
                Listed {
                    id: entry.id.clone(),
                    place,
                    common_dir,
                    package_manager: entry.package_manager,
                }
            })
            .collect();
        Ok(Resolver {
            root: real_path(&registry.projects_root),
            registry,
            listed,
            symlinked_children: OnceCell::new(),
            checkout: roots.checkout.to_path_buf(),
            real_checkout: OnceCell::new(),
            real_paths: RefCell::default(),
            worktrees: RefCell::default(),
            source,
        })
    }

    /// The folder new projects are created in, as the registry spells it.
    pub fn projects_root(&self) -> &Path {
        &self.registry.projects_root
    }

    /// Why the registry leaves the name `name`, or the folder of that name,
    /// to no new project directly under the projects root, if it does not: it
    /// ignores the folder, or gives one of the two to another project.
    pub fn name_taken(&self, name: &str) -> Option<String> {
        if self.registry.ignore.iter().any(|ignored| ignored == name) {
            return Some("the registry ignores the folder of that name".to_string());
        }
        let place = real_path(&self.root.join(name));
        self.listed
            .iter()
            .find_map(|listed| match (listed.id == name, listed.place == place) {
                (true, false) => Some(format!(
                    "the registry gives it to the project at {}",
                    listed.place.display()
                )),
                (false, true) => Some(format!(
                    "the registry lists the folder of that name as the project `{}`",
                    listed.id
                )),
                _ => None,
            })
    }

    /// Every project, sorted by ID, with its description: what
    /// `babylon ls` lists, from the registry this resolver already read.
    pub fn projects(&self) -> Vec<Project> {
        Projects::find(&self.registry, Manifests::Read).projects
    }

    /// Which registry this resolver was built from.
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// Whether the resolved path is inside the Babylon checkout the
    /// registry was read from, or inside a linked worktree of it. That
    /// checkout is always in enforcement scope, whether or not the registry
    /// makes it a project (ADR 0009).
    pub fn in_checkout(&self, resolution: &Resolution) -> bool {
        let path = &resolution.path;
        let (checkout, common_dir) = self.real_checkout.get_or_init(|| {
            let checkout = real_path(&self.checkout);
            let common_dir = worktree_at(&checkout).map(|worktree| worktree.common_dir);
            (checkout, common_dir)
        });
        path.starts_with(checkout)
            || common_dir.as_ref().is_some_and(|common_dir| {
                resolution
                    .there
                    .ancestors()
                    .filter_map(|folder| self.worktree(folder))
                    .any(|worktree| &worktree.common_dir == common_dir)
            })
    }

    /// Resolves `path`, which should be absolute: a relative path is taken
    /// from this process's working directory. The path need not exist.
    pub fn resolve(&self, path: &Path) -> Resolution {
        let RealPath { path, there } = self.real_paths.borrow_mut().resolve(path, on_disk);
        // The nearest worktree that belongs to a project answers. A nearer
        // repository that is no project (a submodule, a nested `git init`,
        // a broken `.git`) is passed over, so a path inside a project is
        // never left out of it (ADR 0010: over-approximate).
        let project = there
            .ancestors()
            .filter_map(|folder| self.worktree(folder))
            .find_map(|worktree| self.project_of(worktree));
        Resolution {
            path,
            there,
            project,
        }
    }

    /// The worktree whose top is `folder`, looked up once.
    fn worktree(&self, folder: &Path) -> Option<Worktree> {
        if let Some(known) = self.worktrees.borrow().get(folder) {
            return known.clone();
        }
        let found = worktree_at(folder);
        self.worktrees
            .borrow_mut()
            .insert(folder.to_path_buf(), found.clone());
        found
    }

    /// The project whose repository `worktree` belongs to, if any.
    fn project_of(&self, worktree: Worktree) -> Option<Membership> {
        let id = self
            .listed_as(&worktree.common_dir)
            .map(|listed| listed.id.clone())
            .or_else(|| self.discovered_id(&worktree))?;
        Some(Membership {
            id,
            worktree: worktree.root,
            kind: worktree.kind,
            repository: worktree.common_dir,
        })
    }

    /// The listed project whose repository has this common directory.
    fn listed_as(&self, common_dir: &Path) -> Option<&Listed> {
        self.listed
            .iter()
            .find(|listed| listed.common_dir.as_deref() == Some(common_dir))
    }

    /// The ID of the project found by location: the name of a child of the
    /// projects root that is the repository's own folder (holding its
    /// `.git` folder), either directly or through a symlink, as
    /// `babylon ls` finds it. The name must not be ignored or used by a
    /// listed project.
    fn discovered_id(&self, worktree: &Worktree) -> Option<String> {
        if worktree.common_dir.file_name()? != ".git" {
            return None;
        }
        let repository = worktree.common_dir.parent()?;
        // The folder itself, when it sits directly under the root.
        let direct = (repository.parent() == Some(self.root.as_path()))
            .then(|| repository.file_name()?.to_str())
            .flatten();
        let usable = |name: &&str| {
            let ignored = self.registry.ignore.iter().any(|ignored| ignored == name);
            let taken = self
                .listed
                .iter()
                .any(|listed| listed.common_dir.is_some() && listed.id == *name);
            !ignored && !taken
        };
        // Any symlink directly under the root that leads to the folder.
        let linked = || {
            let place = super::location(repository);
            self.symlinked_children()
                .iter()
                .filter(|child| Some(child.place) == place)
                .map(|child| child.name.as_str())
                .find(usable)
        };
        direct.filter(usable).or_else(linked).map(str::to_string)
    }

    /// The symlinks directly under the projects root, sorted by name. Read
    /// from disk the first time they are needed, which is only for a
    /// repository not directly under the root and not listed.
    fn symlinked_children(&self) -> &[SymlinkedChild] {
        self.symlinked_children.get_or_init(|| {
            let Ok(children) = fs::read_dir(&self.root) else {
                return Vec::new();
            };
            let mut found: Vec<SymlinkedChild> = children
                .flatten()
                // The kind comes with the folder listing: no extra lookup.
                .filter(|child| child.file_type().is_ok_and(|kind| kind.is_symlink()))
                .filter_map(|child| {
                    let name = child.file_name().into_string().ok()?;
                    let place = super::location(&child.path())?;
                    Some(SymlinkedChild { name, place })
                })
                .collect();
            found.sort_by(|a, b| a.name.cmp(&b.name));
            found
        })
    }

    /// The greenfield directory `path` is in: the projects root itself, or
    /// the direct child of it that the path is in, unless that child is
    /// ignored, listed or has a manifest at its root. The child need not
    /// exist yet. A path in a project can be in one too: a repository
    /// directly under the projects root with no manifest yet.
    pub fn greenfield_of(&self, resolution: &Resolution) -> Option<PathBuf> {
        let below = resolution.path.strip_prefix(&self.root).ok()?;
        let Some(Component::Normal(name)) = below.components().next() else {
            // The path is the projects root itself.
            return Some(self.root.clone());
        };
        let child = self.root.join(name);
        if child.exists() && !child.is_dir() {
            // A file directly in the root is in the root.
            return Some(self.root.clone());
        }
        (self.is_open(&child) && !manifest::exists(&child)).then_some(child)
    }

    /// The greenfield directory that a project started by hand at `resolution`
    /// would be in, where command policy applies (ADR 0015). `None` where the
    /// directory's own repository has a commit or an index, or may have one:
    /// that is existing work. `git init` alone makes neither.
    pub fn started_in(&self, resolution: &Resolution) -> Option<Greenfield> {
        let folder = self.greenfield_of(resolution)?;
        if !self.polices(resolution) {
            return None;
        }
        // One further up holds the projects root and is not the directory's.
        let own = self.repository_of(resolution);
        let own = own.filter(|repository| repository.root.starts_with(&folder));
        let is_new = |repository: &Worktree| {
            !checkout::has_index(repository) && checkout::has_no_commit(repository)
        };
        if own.is_some_and(|repository| !is_new(&repository)) {
            return None;
        }
        let folder = (folder != self.root).then_some(folder);
        Some(Greenfield { folder })
    }

    /// Where a write to `resolution` starts a project by hand: it is a
    /// manifest at the root of a greenfield directory directly under the
    /// projects root, in which `babylon init` can start it instead. Gives that
    /// directory and the manifest's name.
    pub fn starts_project(&self, resolution: &Resolution) -> Option<(Greenfield, &'static str)> {
        let (folder, file) = (resolution.path.parent()?, resolution.path.file_name()?);
        let manifest = manifest::NAMES.into_iter().find(|name| file == *name)?;
        let is_child = folder.parent() == Some(self.root.as_path());
        let folder = is_child.then(|| self.started_in(resolution))??;
        (!folder.is_closed()).then_some((folder, manifest))
    }

    /// The unversioned folder `path` is in: the direct child of the projects
    /// root that it is in, when that has a manifest and neither is in any
    /// repository. Never one that is ignored or listed.
    fn unversioned_of(&self, resolution: &Resolution) -> Option<PathBuf> {
        let below = resolution.path.strip_prefix(&self.root).ok()?;
        let Some(Component::Normal(name)) = below.components().next() else {
            return None;
        };
        if self.repository_of(resolution).is_some() {
            return None;
        }
        let child = self.root.join(name);
        (self.is_open(&child) && manifest::exists(&child)).then_some(child)
    }

    /// Whether the registry leaves `child`, directly under the projects
    /// root, to be judged by what it holds: neither ignored nor listed.
    fn is_open(&self, child: &Path) -> bool {
        let name = child.file_name();
        let is_ignored = |ignored: &String| name == Some(ignored.as_ref());
        !self.registry.ignore.iter().any(is_ignored)
            && !self.listed.iter().any(|listed| listed.place == child)
    }

    /// Whether `resolution` is in one of the places Babylon governs: a
    /// project, a greenfield directory or an unversioned folder.
    pub fn governs(&self, resolution: &Resolution) -> bool {
        resolution.project.is_some()
            || self.greenfield_of(resolution).is_some()
            || self.unversioned_of(resolution).is_some()
    }

    /// Whether command policy applies where `resolution` is: in a place
    /// Babylon governs, but not in another repository nested below one, such
    /// as a submodule or a clone, which is no project itself.
    pub fn polices(&self, resolution: &Resolution) -> bool {
        let Some(nearest) = self.repository_of(resolution) else {
            return self.governs(resolution);
        };
        let greenfield = self.greenfield_of(resolution);
        let project = resolution.project.as_ref();
        project.is_some_and(|project| project.worktree == nearest.root)
            || greenfield.is_some_and(|greenfield| !nearest.root.starts_with(greenfield))
    }

    /// Whether `resolution` is the top of its project's worktree, or directly
    /// under the projects root: a `git init` there makes no other repository
    /// than the one that commands there are judged by.
    pub fn is_top(&self, resolution: &Resolution) -> bool {
        let path = &resolution.path;
        let project = resolution.project.as_ref();
        path.parent() == Some(self.root.as_path())
            || project.is_some_and(|project| project.worktree == *path)
    }

    /// The nearest repository `resolution` is in, even one that is no
    /// project.
    fn repository_of(&self, resolution: &Resolution) -> Option<Worktree> {
        let mut folders = resolution.there.ancestors();
        folders.find_map(|folder| self.worktree(folder))
    }

    /// The package manager declared for `ecosystem` where `path` is, or
    /// `None` when there is none to go by. Answers for a repository that is
    /// no project too, so a caller that acts on it decides scope first.
    /// Reads nothing for the other ecosystems.
    ///
    /// The registry's override comes first, then the nearest evidence from
    /// the path up to the top of its repository, or to its greenfield
    /// directory when that is nearer. Where there is neither evidence nor a
    /// sign of other tooling, Babylon's default stands in: in a greenfield
    /// directory, and in a project or an unversioned folder for an ecosystem
    /// whose manifest is found on the way up, but not in another repository
    /// nested below one of these.
    pub fn declared(&self, resolution: &Resolution, ecosystem: Ecosystem) -> Option<Declared> {
        // The nearest repository, even one that is no project: neither the
        // override nor the evidence around a submodule says what the
        // submodule uses.
        let nearest = self.repository_of(resolution);
        let overriding = nearest
            .as_ref()
            .and_then(|worktree| self.listed_as(&worktree.common_dir))
            .and_then(|listed| listed.package_manager)
            .filter(|manager| manager.ecosystem() == ecosystem);
        if let Some(manager) = overriding {
            return Some(Declared {
                manager,
                evidence: Evidence::Registry,
            });
        }
        let greenfield = self.greenfield_of(resolution);
        let unversioned = match greenfield {
            Some(_) => None,
            None => self.unversioned_of(resolution),
        };
        let top = nearest.as_ref().map(|worktree| &worktree.root);
        // Both hold the path, so the one inside the other is the nearer.
        let limit = match (top, &greenfield) {
            (Some(top), Some(greenfield)) if greenfield.starts_with(top) => greenfield,
            (Some(top), _) => top,
            (None, greenfield) => greenfield.as_ref().or(unversioned.as_ref())?,
        };
        let folders = || {
            resolution
                .there
                .ancestors()
                .take_while(|folder| folder.starts_with(limit))
        };
        match folders().find_map(|folder| evidence::in_folder(folder, ecosystem)) {
            Some(Found::Declared(declared)) => return Some(declared),
            Some(Found::Undeclared) => return None,
            None => {}
        }
        // A linked worktree below the greenfield directory is still the
        // directory's own repository.
        let own = |greenfield: &&PathBuf| {
            limit == *greenfield
                || self.worktree(greenfield).map(|main| main.common_dir)
                    == nearest.as_ref().map(|worktree| worktree.common_dir.clone())
        };
        let manifest = ecosystem.manifest();
        let has_manifest =
            manifest.is_some_and(|name| folders().any(|folder| folder.join(name).exists()));
        let evidence = match greenfield.as_ref().filter(own) {
            Some(folder) => Evidence::GreenfieldDefault {
                folder: folder.clone(),
                has_manifest,
            },
            None if !has_manifest => return None,
            None => match &unversioned {
                Some(folder) => Evidence::UnversionedDefault(folder.clone()),
                None => {
                    let project = resolution.project.as_ref();
                    let project = project.filter(|project| Some(&project.worktree) == top)?;
                    Evidence::ProjectDefault(project.id.clone())
                }
            },
        };
        // Lists each folder, so it is asked last.
        let has_other_tooling = folders().any(|folder| evidence::other_tooling(folder, ecosystem));
        (!has_other_tooling).then(|| Declared {
            manager: ecosystem.default_manager(),
            evidence,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Temp;

    /// Each folder is a lookup, which can be slow: of a path that is mostly
    /// not there, only the folders that are, and those once.
    #[test]
    fn only_folders_that_exist_are_looked_at_for_a_worktree() {
        let temp = Temp::new();
        temp.write(
            "babylon/config/projects.toml",
            "projects_root = \"~/Projects\"\n",
        );
        temp.write("babylon/.git/HEAD", "ref: refs/heads/main\n");
        temp.write("Elsewhere/a.txt", "");
        let checkout = temp.join("babylon");
        let roots = Roots {
            checkout: &checkout,
            home: temp.path(),
        };
        let resolver = Resolver::load(roots, Use::LiveOnly).expect("registry loads");
        let elsewhere = real_path(&temp.join("Elsewhere"));
        for name in ["new/a/b.txt", "new/c/d/e.txt"] {
            let missing = resolver.resolve(&elsewhere.join(name));
            assert!(!resolver.in_checkout(&missing));
        }
        let mut looked_at: Vec<PathBuf> = resolver.worktrees.into_inner().into_keys().collect();
        looked_at.sort_by_key(|folder| std::cmp::Reverse(folder.as_os_str().len()));
        assert_eq!(looked_at, elsewhere.ancestors().collect::<Vec<_>>());
    }

    /// ADR 0009: the canonical checkout is in scope however the registry
    /// treats it. Here it lies outside the projects root and is unlisted, so
    /// it is no project, and a linked worktree of it is elsewhere again.
    /// The git layout is written by hand: a `.git` folder for the checkout,
    /// and for the worktree a `.git` file pointing at a git directory whose
    /// `commondir` leads back to the checkout's `.git`.
    #[test]
    fn the_checkout_and_its_linked_worktrees_are_in_the_checkout_and_nothing_else_is() {
        let temp = Temp::new();
        let base = temp.path();
        let checkout = base.join("Dev/babylon");
        temp.write(
            "Dev/babylon/config/projects.toml",
            "projects_root = \"~/Projects\"\n",
        );
        temp.write("Dev/babylon/.git/worktrees/wt/commondir", "../..\n");
        let worktree = base.join("Trees/wt");
        temp.write(
            "Trees/wt/.git",
            &format!("gitdir: {}\n", checkout.join(".git/worktrees/wt").display()),
        );
        fs::create_dir_all(base.join("Elsewhere/other/.git")).expect("other repository");
        fs::create_dir_all(base.join("Projects")).expect("projects root");

        let resolver = Resolver::load(
            Roots {
                checkout: &checkout,
                home: base,
            },
            Use::LiveOnly,
        )
        .expect("registry loads");
        let inside = |path: &Path| resolver.in_checkout(&resolver.resolve(path));

        assert!(inside(&checkout));
        assert!(inside(&checkout.join("crates/new.rs")));
        assert!(inside(&worktree.join("src")));
        assert!(!inside(&base.join("Elsewhere/other")));
        assert!(!inside(&base.join("Dev")));
        assert!(
            resolver.resolve(&checkout).project.is_none(),
            "not a project"
        );
    }
}

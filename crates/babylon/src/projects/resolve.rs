//! Which project and worktree a path belongs to, and whether it is in a
//! greenfield directory (ADR 0018).
//!
//! Hooks ask this for every target of every tool call, so it stays cheap:
//! it reads the registry once, then answers each path with a handful of
//! filesystem lookups, plus one listing of the projects root for a
//! repository that is neither directly under the root nor listed (to find
//! symlinks leading to it). It never runs git. Worktree membership comes
//! from the git common directory, read from the `.git` folder or file on
//! disk by `babylon-shared` (ADR 0010).
//!
//! Only [`Resolver::projects`], which a session start asks once for the
//! project index, lists every project and reads manifests for descriptions.

use std::cell::OnceCell;
use std::fs;
use std::path::{Component, Path, PathBuf};

use babylon_shared::{Worktree, real_path, worktree_at, worktrees_above};
pub use babylon_shared::{WorktreeKind, main_checkout_of};

use super::registry::Registry;
use super::snapshot::{self, Source, Use};
use super::{Manifests, Project, Projects, Roots, manifest};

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
    /// The Babylon checkout the registry was read from, with symlinks
    /// resolved, and its repository's common directory when it is a git
    /// repository.
    checkout: PathBuf,
    checkout_common_dir: Option<PathBuf>,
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
}

/// The answer for one path. A path can be in a project, in a greenfield
/// directory, in both (a repository directly under the projects root with
/// no manifest yet) or in neither.
pub struct Resolution {
    /// The path asked about, absolute and with symlinks resolved.
    pub path: PathBuf,
    pub project: Option<Membership>,
    /// The greenfield directory the path is in.
    pub greenfield: Option<PathBuf>,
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
                }
            })
            .collect();
        Ok(Resolver {
            root: real_path(&registry.projects_root),
            registry,
            listed,
            symlinked_children: OnceCell::new(),
            checkout: real_path(roots.checkout),
            checkout_common_dir: worktree_at(&real_path(roots.checkout))
                .map(|worktree| worktree.common_dir),
            source,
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
        path.starts_with(&self.checkout)
            || self.checkout_common_dir.as_ref().is_some_and(|common_dir| {
                worktrees_above(path).any(|worktree| &worktree.common_dir == common_dir)
            })
    }

    /// Resolves `path`, which should be absolute: a relative path is taken
    /// from this process's working directory. The path need not exist.
    pub fn resolve(&self, path: &Path) -> Resolution {
        let path = real_path(path);
        // The nearest worktree that belongs to a project answers. A nearer
        // repository that is no project (a submodule, a nested `git init`,
        // a broken `.git`) is passed over, so a path inside a project is
        // never left out of it (ADR 0010: over-approximate).
        let project = worktrees_above(&path).find_map(|worktree| self.project_of(worktree));
        let greenfield = self.greenfield_of(&path);
        Resolution {
            path,
            project,
            greenfield,
        }
    }

    /// The project whose repository `worktree` belongs to, if any.
    fn project_of(&self, worktree: Worktree) -> Option<Membership> {
        let id = self
            .listed_id(&worktree)
            .or_else(|| self.discovered_id(&worktree))?;
        Some(Membership {
            id,
            worktree: worktree.root,
            kind: worktree.kind,
            repository: worktree.common_dir,
        })
    }

    /// The ID of the listed project with the same repository.
    fn listed_id(&self, worktree: &Worktree) -> Option<String> {
        self.listed
            .iter()
            .find(|listed| listed.common_dir.as_ref() == Some(&worktree.common_dir))
            .map(|listed| listed.id.clone())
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
        // Any symlink directly under the root that leads to the folder.
        let place = super::location(repository);
        let linked = self
            .symlinked_children()
            .iter()
            .filter(|child| Some(child.place) == place)
            .map(|child| child.name.as_str());
        direct
            .into_iter()
            .chain(linked)
            .find(|name| {
                let ignored = self.registry.ignore.iter().any(|ignored| ignored == name);
                let taken = self
                    .listed
                    .iter()
                    .any(|listed| listed.common_dir.is_some() && listed.id == *name);
                !ignored && !taken
            })
            .map(str::to_string)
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
    /// exist yet.
    fn greenfield_of(&self, path: &Path) -> Option<PathBuf> {
        let below = path.strip_prefix(&self.root).ok()?;
        let Some(Component::Normal(name)) = below.components().next() else {
            // The path is the projects root itself.
            return Some(self.root.clone());
        };
        let child = self.root.join(name);
        if child.exists() && !child.is_dir() {
            // A file directly in the root is in the root.
            return Some(self.root.clone());
        }
        let ignored = name
            .to_str()
            .is_some_and(|name| self.registry.ignore.iter().any(|ignored| ignored == name));
        let listed = self.listed.iter().any(|listed| listed.place == child);
        if ignored || listed || manifest::exists(&child) {
            return None;
        }
        Some(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Temp;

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

//! Which project and worktree a path belongs to, and whether it is in a
//! greenfield directory (ADR 0018).
//!
//! Hooks ask this for every target of every tool call, so it stays cheap:
//! it reads the registry once, then answers each path with a handful of
//! filesystem lookups. It reads no manifest for a description and never
//! runs git. Worktree membership comes from the git common directory, read
//! from the `.git` folder or file on disk (ADR 0010).

use std::fs;
use std::path::{Component, Path, PathBuf};

use super::{manifest, registry};

/// Answers "where does this path belong?" for any number of paths, from one
/// reading of the registry.
pub struct Resolver {
    /// The projects root, with symlinks resolved.
    root: PathBuf,
    ignore: Vec<String>,
    listed: Vec<Listed>,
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
}

#[derive(Clone, Copy)]
pub enum WorktreeKind {
    /// The repository's own folder, holding the `.git` folder.
    Main,
    /// A worktree made with `git worktree add`, holding a `.git` file that
    /// points back at the repository.
    Linked,
}

/// A git worktree found on disk.
struct Worktree {
    root: PathBuf,
    /// The repository's common directory, with symlinks resolved. Every
    /// worktree of one repository has the same one, so it identifies the
    /// repository.
    common_dir: PathBuf,
    kind: WorktreeKind,
}

impl Resolver {
    /// Reads the registry from the Babylon checkout. Fails only when the
    /// registry cannot be read or is invalid; the error is one line.
    pub fn load(checkout: &Path, home: &Path) -> Result<Resolver, String> {
        let registry = registry::read(checkout, home)?;
        let listed = registry
            .entries
            .into_iter()
            .map(|entry| {
                let place = real_path(&entry.path);
                let common_dir = worktree_at(&place).map(|worktree| worktree.common_dir);
                Listed {
                    id: entry.id,
                    place,
                    common_dir,
                }
            })
            .collect();
        Ok(Resolver {
            root: real_path(&registry.projects_root),
            ignore: registry.ignore,
            listed,
        })
    }

    /// Resolves `path`, which should be absolute: a relative path is taken
    /// from this process's working directory. The path need not exist.
    pub fn resolve(&self, path: &Path) -> Resolution {
        let path = real_path(path);
        let project = enclosing_worktree(&path).and_then(|worktree| self.project_of(worktree));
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
        })
    }

    /// The ID of the listed project with the same repository.
    fn listed_id(&self, worktree: &Worktree) -> Option<String> {
        self.listed
            .iter()
            .find(|listed| listed.common_dir.as_ref() == Some(&worktree.common_dir))
            .map(|listed| listed.id.clone())
    }

    /// The ID of the project found by location: a repository whose own
    /// folder, holding its `.git` folder, sits directly under the projects
    /// root, is not ignored, and whose name no listed project already uses.
    fn discovered_id(&self, worktree: &Worktree) -> Option<String> {
        if worktree.common_dir.file_name()? != ".git" {
            return None;
        }
        let repository = worktree.common_dir.parent()?;
        if repository.parent()? != self.root {
            return None;
        }
        let name = repository.file_name()?.to_str()?;
        let taken = self
            .listed
            .iter()
            .any(|listed| listed.common_dir.is_some() && listed.id == name);
        if self.ignore.iter().any(|ignored| ignored == name) || taken {
            return None;
        }
        Some(name.to_string())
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
            .is_some_and(|name| self.ignore.iter().any(|ignored| ignored == name));
        let listed = self.listed.iter().any(|listed| listed.place == child);
        if ignored || listed || manifest::exists(&child) {
            return None;
        }
        Some(child)
    }
}

/// The worktree `path` is in: the nearest folder at or above it that holds
/// a `.git` folder or file.
fn enclosing_worktree(path: &Path) -> Option<Worktree> {
    // `ancestors` yields the path itself, then its parent, and so on up to
    // `/`. The first folder holding `.git` decides: a repository nested in
    // another is its own repository, as it is to git.
    path.ancestors()
        .find(|folder| fs::symlink_metadata(folder.join(".git")).is_ok())
        .and_then(worktree_at)
}

/// The worktree whose top folder is `folder`, if `folder` holds a usable
/// `.git` folder or file.
fn worktree_at(folder: &Path) -> Option<Worktree> {
    let dot_git = folder.join(".git");
    let metadata = fs::metadata(&dot_git).ok()?;
    if metadata.is_dir() {
        return Some(Worktree {
            root: folder.to_path_buf(),
            common_dir: fs::canonicalize(&dot_git).ok()?,
            kind: WorktreeKind::Main,
        });
    }
    // A `.git` file reads `gitdir: <path>`, the path relative to the folder
    // holding the file when it is not absolute.
    let text = fs::read_to_string(&dot_git).ok()?;
    let git_dir = folder.join(text.strip_prefix("gitdir:")?.trim());
    // A linked worktree's git directory has a `commondir` file naming the
    // repository's shared one, relative to the git directory. Without it
    // (a submodule, or `git init --separate-git-dir`) the git directory is
    // the repository's own and this folder is its main checkout.
    match fs::read_to_string(git_dir.join("commondir")) {
        Ok(common) => Some(Worktree {
            root: folder.to_path_buf(),
            common_dir: fs::canonicalize(git_dir.join(common.trim())).ok()?,
            kind: WorktreeKind::Linked,
        }),
        Err(_) => Some(Worktree {
            root: folder.to_path_buf(),
            common_dir: fs::canonicalize(&git_dir).ok()?,
            kind: WorktreeKind::Main,
        }),
    }
}

/// `path` with symlinks resolved, even when its last parts do not exist
/// yet: the longest part that exists is resolved, and the rest is added
/// back with `.` dropped and `..` taking off the part before it. Two
/// spellings of one place (through a symlink, relative, or in another case
/// on a volume that ignores case) come out the same.
fn real_path(path: &Path) -> PathBuf {
    let parts: Vec<Component> = path.components().collect();
    for split in (1..=parts.len()).rev() {
        let head: PathBuf = parts[..split].iter().collect();
        if let Ok(mut real) = fs::canonicalize(&head) {
            for part in &parts[split..] {
                match part {
                    Component::ParentDir => {
                        real.pop();
                    }
                    Component::Normal(name) => real.push(name),
                    Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
                }
            }
            return real;
        }
    }
    path.to_path_buf()
}

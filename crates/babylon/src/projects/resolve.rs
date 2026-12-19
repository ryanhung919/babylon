//! Which project and worktree a path belongs to, and whether it is in a
//! greenfield directory (ADR 0018).
//!
//! Hooks ask this for every target of every tool call, so it stays cheap:
//! it reads the registry once, then answers each path with a handful of
//! filesystem lookups, plus one listing of the projects root for a
//! repository that is neither directly under the root nor listed (to find
//! symlinks leading to it). It reads no manifest for a description and never
//! runs git. Worktree membership comes from the git common directory, read
//! from the `.git` folder or file on disk (ADR 0010).

use std::cell::OnceCell;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use super::manifest;
use super::snapshot::{self, Source, Use};

/// Answers "where does this path belong?" for any number of paths, from one
/// reading of the registry.
pub struct Resolver {
    /// The projects root, with symlinks resolved.
    root: PathBuf,
    ignore: Vec<String>,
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
    /// Reads the registry from the Babylon checkout. `snapshot` says
    /// whether a compatible snapshot may stand in for a live registry that
    /// cannot be used (ADR 0009). Fails only when neither can be used; the
    /// error is one line.
    pub fn load(checkout: &Path, home: &Path, snapshot: Use) -> Result<Resolver, String> {
        let (registry, source) = snapshot::load(checkout, home, snapshot)?;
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
            symlinked_children: OnceCell::new(),
            checkout: real_path(checkout),
            checkout_common_dir: worktree_at(&real_path(checkout))
                .map(|worktree| worktree.common_dir),
            source,
        })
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
                path.ancestors()
                    .filter(|folder| fs::symlink_metadata(folder.join(".git")).is_ok())
                    .filter_map(worktree_at)
                    .any(|worktree| &worktree.common_dir == common_dir)
            })
    }

    /// Resolves `path`, which should be absolute: a relative path is taken
    /// from this process's working directory. The path need not exist.
    pub fn resolve(&self, path: &Path) -> Resolution {
        let path = real_path(path);
        // `ancestors` yields the path itself, then its parent, and so on up
        // to `/`. The nearest worktree that belongs to a project answers. A
        // nearer repository that is no project (a submodule, a nested
        // `git init`, a broken `.git`) is passed over, so a path inside a
        // project is never left out of it (ADR 0010: over-approximate).
        let project = path
            .ancestors()
            .filter(|folder| fs::symlink_metadata(folder.join(".git")).is_ok())
            .filter_map(worktree_at)
            .find_map(|worktree| self.project_of(worktree));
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
                let ignored = self.ignore.iter().any(|ignored| ignored == name);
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
            .is_some_and(|name| self.ignore.iter().any(|ignored| ignored == name));
        let listed = self.listed.iter().any(|listed| listed.place == child);
        if ignored || listed || manifest::exists(&child) {
            return None;
        }
        Some(child)
    }
}

/// The main checkout of the git repository `path` is in: the folder that
/// holds the repository's own `.git` folder, even when `path` is inside a
/// linked worktree somewhere else. `None` when `path` is in no repository,
/// or in one with no main checkout to name (a bare repository).
pub fn main_checkout_of(path: &Path) -> Option<PathBuf> {
    let worktree = real_path(path)
        .ancestors()
        .filter(|folder| fs::symlink_metadata(folder.join(".git")).is_ok())
        .find_map(worktree_at)?;
    match worktree.kind {
        WorktreeKind::Main => Some(worktree.root),
        // A linked worktree's common directory is the main checkout's
        // `.git` folder.
        WorktreeKind::Linked => (worktree.common_dir.file_name()? == ".git")
            .then(|| worktree.common_dir.parent().map(Path::to_path_buf))
            .flatten(),
    }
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
    let text = read_short_file(&dot_git)?;
    let git_dir = folder.join(text.strip_prefix("gitdir:")?.trim());
    // A linked worktree's git directory has a `commondir` file naming the
    // repository's shared one, relative to the git directory. Without it
    // (a submodule, or `git init --separate-git-dir`) the git directory is
    // the repository's own and this folder is its main checkout.
    let commondir = git_dir.join("commondir");
    if fs::symlink_metadata(&commondir).is_err() {
        return Some(Worktree {
            root: folder.to_path_buf(),
            common_dir: fs::canonicalize(&git_dir).ok()?,
            kind: WorktreeKind::Main,
        });
    }
    let common = read_short_file(&commondir)?;
    Some(Worktree {
        root: folder.to_path_buf(),
        common_dir: fs::canonicalize(git_dir.join(common.trim())).ok()?,
        kind: WorktreeKind::Linked,
    })
}

/// The longest `.git` or `commondir` file read: each holds one path on one
/// line, and paths are far shorter than this.
const SHORT_FILE_LIMIT: u64 = 16 * 1024;

/// Reads a file holding one short line of text. `None` when it is not a
/// regular file (a named pipe would wait for a writer for ever, and a
/// device such as `/dev/zero` never ends), is longer than
/// [`SHORT_FILE_LIMIT`], or is not UTF-8.
fn read_short_file(path: &Path) -> Option<String> {
    // `fs::metadata` follows symlinks, so this checks what the file really
    // is, not the link to it.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    // `take` stops reading after the limit; one byte more than the limit
    // tells a file that is too long from one that fits exactly.
    fs::File::open(path)
        .ok()?
        .take(SHORT_FILE_LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= SHORT_FILE_LIMIT).then_some(text)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary folder, deleted when the test ends.
    struct Temp(PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, contents: &str) {
        fs::create_dir_all(path.parent().expect("has a parent")).expect("create folder");
        fs::write(path, contents).expect("write file");
    }

    /// ADR 0009: the canonical checkout is in scope however the registry
    /// treats it. Here it lies outside the projects root and is unlisted, so
    /// it is no project, and a linked worktree of it is elsewhere again.
    /// The git layout is written by hand: a `.git` folder for the checkout,
    /// and for the worktree a `.git` file pointing at a git directory whose
    /// `commondir` leads back to the checkout's `.git`.
    #[test]
    fn the_checkout_and_its_linked_worktrees_are_in_the_checkout_and_nothing_else_is() {
        let temp =
            Temp(std::env::temp_dir().join(format!("babylon-resolve-{}", std::process::id())));
        let base = fs::create_dir_all(&temp.0)
            .and_then(|()| fs::canonicalize(&temp.0))
            .expect("temp");
        let checkout = base.join("Dev/babylon");
        write(
            &checkout.join("config/projects.toml"),
            "projects_root = \"~/Projects\"\n",
        );
        fs::create_dir_all(checkout.join(".git/worktrees/wt")).expect("git dir");
        write(&checkout.join(".git/worktrees/wt/commondir"), "../..\n");
        let worktree = base.join("Trees/wt");
        write(
            &worktree.join(".git"),
            &format!("gitdir: {}\n", checkout.join(".git/worktrees/wt").display()),
        );
        fs::create_dir_all(base.join("Elsewhere/other/.git")).expect("other repository");
        fs::create_dir_all(base.join("Projects")).expect("projects root");

        let resolver = Resolver::load(&checkout, &base, Use::LiveOnly).expect("registry loads");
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

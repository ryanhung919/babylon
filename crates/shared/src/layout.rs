//! A worktree's git layout, read from the `.git` folder or file at its top
//! and the `commondir` file of its git directory. No git program runs.

use std::fs;
use std::path::{Path, PathBuf};

use crate::paths::{Longer, read_small_file, real_path};

/// The longest `.git` or `commondir` file read: each holds one path on one
/// line, and paths are far shorter than this.
const SHORT_FILE_LIMIT: u64 = 16 * 1024;

/// The text of a `.git` or `commondir` file. `None` when it is longer than
/// [`SHORT_FILE_LIMIT`], is not UTF-8, or is not a regular file.
fn read_short_text(path: &Path) -> Option<String> {
    String::from_utf8(read_small_file(path, SHORT_FILE_LIMIT, Longer::Refused)?).ok()
}

/// A git worktree found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    /// The worktree's top folder: the one holding the `.git` folder or file.
    pub root: PathBuf,
    /// The worktree's own git directory, where its `HEAD` is: the `.git`
    /// folder of a main checkout, or the folder a `.git` file names. As the
    /// `.git` file spells it, so symlinks in it may not be resolved.
    pub git_dir: PathBuf,
    /// The repository's common directory, with symlinks resolved. Every
    /// worktree of one repository has the same one, so it identifies the
    /// repository.
    pub common_dir: PathBuf,
    pub kind: WorktreeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorktreeKind {
    /// The repository's own folder, holding the `.git` folder.
    Main,
    /// A worktree made with `git worktree add`, holding a `.git` file that
    /// points back at the repository.
    Linked,
}

/// The worktree whose top folder is `folder`, a path with symlinks
/// resolved, if it holds a usable `.git` folder or file. One lookup when it
/// holds none, or a `.git` folder.
pub fn worktree_at(folder: &Path) -> Option<Worktree> {
    let dot_git = folder.join(".git");
    let kind = fs::symlink_metadata(&dot_git).ok()?.file_type();
    if kind.is_dir() || (kind.is_symlink() && dot_git.is_dir()) {
        let git_dir = if kind.is_symlink() {
            fs::canonicalize(&dot_git).ok()?
        } else {
            dot_git
        };
        return Some(Worktree {
            root: folder.to_path_buf(),
            common_dir: git_dir.clone(),
            git_dir,
            kind: WorktreeKind::Main,
        });
    }
    // A `.git` file reads `gitdir: <path>`, the path relative to the folder
    // holding the file when it is not absolute.
    let text = read_short_text(&dot_git)?;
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
            git_dir,
            kind: WorktreeKind::Main,
        });
    }
    let common = read_short_text(&commondir)?;
    Some(Worktree {
        root: folder.to_path_buf(),
        common_dir: fs::canonicalize(git_dir.join(common.trim())).ok()?,
        git_dir,
        kind: WorktreeKind::Linked,
    })
}

/// The usable worktrees whose top folder is `path` or one of its ancestors,
/// nearest first. A folder whose `.git` cannot be used (broken, or not a
/// repository's) is passed over. Nothing outside the path's ancestors is
/// looked at, besides the files a `.git` file and `commondir` name.
pub fn worktrees_above(path: &Path) -> impl Iterator<Item = Worktree> + '_ {
    // `ancestors` yields the path itself, then its parent, and so on up to
    // `/`.
    path.ancestors().filter_map(worktree_at)
}

/// The main checkout of the git repository `path` is in: the folder that
/// holds the repository's own `.git` folder, even when `path` is inside a
/// linked worktree somewhere else. `None` when `path` is in no repository,
/// or in one with no main checkout to name (a bare repository).
pub fn main_checkout_of(path: &Path) -> Option<PathBuf> {
    let worktree = worktrees_above(&real_path(path)).next()?;
    main_checkout_of_worktree(&worktree)
}

/// The main checkout of the repository `worktree` belongs to.
pub fn main_checkout_of_worktree(worktree: &Worktree) -> Option<PathBuf> {
    match worktree.kind {
        WorktreeKind::Main => Some(worktree.root.clone()),
        // A linked worktree's common directory is the main checkout's
        // `.git` folder.
        WorktreeKind::Linked => (worktree.common_dir.file_name()? == ".git")
            .then(|| worktree.common_dir.parent().map(Path::to_path_buf))
            .flatten(),
    }
}

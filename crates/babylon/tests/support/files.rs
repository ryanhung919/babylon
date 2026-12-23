//! What a home directory holds, and what differs between two looks at it.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// One thing found in a home directory by [`Home::files`](super::Home::files).
#[derive(Clone, PartialEq, Eq)]
pub enum Entry {
    /// A regular file. `mode` is its permission bits, such as `0o644`.
    File {
        contents: Vec<u8>,
        mode: u32,
        stamp: Stamp,
    },
    /// A symlink, with the target exactly as the link stores it.
    Symlink { target: PathBuf, stamp: Stamp },
    /// A folder. Its stamp changes when anything is created, deleted or
    /// renamed directly inside it, even a temporary file that is gone again.
    Directory { mode: u32, stamp: Stamp },
}

/// Tells one writing of a file from the next. Replacing a file by renaming
/// a new one over it gives it a new file number; writing into it in place
/// moves its modification time. So an equal stamp means "not rewritten".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// The file number (inode) the operating system gave it.
    file_number: u64,
    /// When it was last modified: seconds and nanoseconds.
    modified: (i64, i64),
}

impl Entry {
    /// Whether the entry is a folder.
    pub fn is_directory(&self) -> bool {
        matches!(self, Entry::Directory { .. })
    }

    /// What the entry holds, leaving out the stamp: equal for a file that
    /// was rewritten with the same bytes and mode.
    fn substance(&self) -> (u8, &[u8], u32) {
        match self {
            Entry::File { contents, mode, .. } => (0, contents, *mode),
            Entry::Symlink { target, .. } => (1, target.as_os_str().as_encoded_bytes(), 0),
            Entry::Directory { mode, .. } => (2, &[], *mode),
        }
    }

    fn stamp(&self) -> Stamp {
        match self {
            Entry::File { stamp, .. }
            | Entry::Symlink { stamp, .. }
            | Entry::Directory { stamp, .. } => *stamp,
        }
    }
}

/// Printed when an assertion on a snapshot fails. A long or binary file is
/// shown by its length only, so that an installed binary does not fill the
/// screen.
impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Entry::File {
                contents,
                mode,
                stamp,
            } => {
                let mut shown = f.debug_struct("File");
                match std::str::from_utf8(contents) {
                    Ok(text) if text.len() <= 2000 => shown.field("contents", &text),
                    _ => shown.field("length", &contents.len()),
                };
                shown
                    .field("mode", &format_args!("{mode:#o}"))
                    .field("stamp", stamp)
                    .finish()
            }
            Entry::Symlink { target, stamp } => f
                .debug_struct("Symlink")
                .field("target", target)
                .field("stamp", stamp)
                .finish(),
            Entry::Directory { mode, stamp } => f
                .debug_struct("Directory")
                .field("mode", &format_args!("{mode:#o}"))
                .field("stamp", stamp)
                .finish(),
        }
    }
}

/// Lists what differs between two snapshots from `Home::files`, one line
/// each, sorted by path: `created <path>`, `removed <path>`, `changed
/// <path>` (other contents, mode, target or kind) and `rewritten <path>`
/// (a file or symlink written again with what it already held). A folder
/// whose stamp alone moved is not listed: the entries inside it are.
pub fn changes(before: &BTreeMap<PathBuf, Entry>, after: &BTreeMap<PathBuf, Entry>) -> Vec<String> {
    let mut paths: Vec<&PathBuf> = before.keys().chain(after.keys()).collect();
    paths.sort();
    paths.dedup();
    let mut lines = Vec::new();
    for path in paths {
        let what = match (before.get(path), after.get(path)) {
            (None, Some(_)) => "created",
            (Some(_), None) => "removed",
            (Some(old), Some(new)) if old.substance() != new.substance() => "changed",
            (Some(old), Some(new))
                if old.stamp() != new.stamp() && !matches!(new, Entry::Directory { .. }) =>
            {
                "rewritten"
            }
            _ => continue,
        };
        lines.push(format!("{what} {}", path.display()));
    }
    lines
}

pub(super) fn collect_files(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Entry>) {
    for entry in fs::read_dir(dir).expect("read folder") {
        let path = entry.expect("folder entry").path();
        // `symlink_metadata` describes a symlink itself, not what it leads
        // to.
        let metadata = fs::symlink_metadata(&path).expect("file metadata");
        let relative = path.strip_prefix(root).expect("inside home").to_path_buf();
        let stamp = Stamp {
            file_number: metadata.ino(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        };
        let mode = metadata.permissions().mode() & 0o7777;
        let found = if metadata.is_dir() {
            collect_files(root, &path, files);
            Entry::Directory { mode, stamp }
        } else if metadata.is_symlink() {
            Entry::Symlink {
                target: fs::read_link(&path).expect("read symlink"),
                stamp,
            }
        } else {
            Entry::File {
                contents: fs::read(&path).expect("read file"),
                mode,
                stamp,
            }
        };
        files.insert(relative, found);
    }
}

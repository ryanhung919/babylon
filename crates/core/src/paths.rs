//! Spelling a path one way, and reading the small files of a git layout.

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// `path` with symlinks resolved, even when its last parts do not exist
/// yet: the longest part that exists is resolved, and the rest is added
/// back with `.` dropped and `..` taking off the part before it. Two
/// spellings of one place (through a symlink, relative, or in another case
/// on a volume that ignores case) come out the same.
pub fn real_path(path: &Path) -> PathBuf {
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

/// Reads a small text file, such as a `.git` file or a git directory's
/// `commondir`. `None` when it is not a regular file (a named pipe would
/// wait for a writer for ever, and a device such as `/dev/zero` never
/// ends), is longer than `limit` bytes, or is not UTF-8. No more than one
/// byte past `limit` is ever read.
pub(crate) fn read_small_file(path: &Path, limit: u64) -> Option<String> {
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
        .take(limit + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= limit).then_some(text)
}

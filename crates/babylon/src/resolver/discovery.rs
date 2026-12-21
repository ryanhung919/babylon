//! The discovery engine (ADR 0022, 0007): the instruction chain for a
//! target, read from a provider's dialect description. It is the only
//! discovery there is: an adapter describes, and this walks.
//!
//! The chain is evaluated as if the agent had been started in the target's
//! worktree, so nothing above the worktree's top folder takes part: not a
//! user-level file, and not another repository's file that would suppress
//! this one's.
//!
//! It covers the files at the top of the walk, the repository-root chain.
//! The directories from there down to the target's are #26.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use xxhash_rust::xxh3::Xxh3;

use super::dialect::{Dialect, Group, Imports, Root, Take, When};

mod imports;
#[cfg(test)]
mod tests;

/// Where a chain is computed.
pub struct Place<'a> {
    /// The worktree's top folder, with symlinks resolved.
    pub worktree: &'a Path,
    /// The target, absolute and with symlinks resolved. It need not exist.
    pub target: &'a Path,
    /// The home directory, which an import starting with `~/` names.
    pub home: &'a Path,
}

/// One instruction version of a chain: the repository's identity is the
/// chain's, so the version names its path and content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// The file's path from the worktree's top folder, with `/` between
    /// folders: the path as it is spelt there, a symlink by its own name.
    pub path: String,
    pub hash: ContentHash,
}

/// The content hash of an instruction version: XXH3, 128 bits, over the
/// file's bytes and then each import it resolves, in the order they are
/// reached (depth first), each as a zero byte, its path from the worktree's
/// top folder, a zero byte, its length in eight little-endian bytes and its
/// bytes. A file that imports nothing hashes as its bytes alone.
///
/// The hash tells versions apart; it is no defence against a file made to
/// collide, which nothing here needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContentHash(u128);

impl fmt::Display for ContentHash {
    /// 32 lowercase hexadecimal digits.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

impl Serialize for ContentHash {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// The chain `dialect` gives at `place`, in order.
pub fn chain(dialect: &Dialect, place: &Place) -> Vec<Version> {
    let top = top(&dialect.root, place);
    // #26 walks on, down to the target's directory.
    let walked = [top];
    let mut loaded = HashSet::new();
    let mut versions = Vec::new();
    for (depth, directory) in walked.iter().enumerate() {
        for (index, group) in dialect.candidates.iter().enumerate() {
            if group.when == When::NoEarlierGroupInChain {
                let earlier = &dialect.candidates[..index];
                let suppressed = walked[..=depth].iter().any(|above| {
                    earlier
                        .iter()
                        .any(|group| !present(above, group).is_empty())
                });
                if suppressed {
                    continue;
                }
            }
            for name in present(directory, group) {
                let file = directory.join(name);
                if group.when == When::NotAlreadyLoaded && loaded.contains(&real(&file)) {
                    continue;
                }
                if let Some(version) = read(&file, dialect.imports.as_ref(), place, &mut loaded) {
                    versions.push(version);
                }
            }
        }
    }
    versions
}

/// The top of the walk.
fn top(root: &Root, place: &Place) -> PathBuf {
    match root {
        Root::Repository => place.worktree.to_path_buf(),
        Root::NearestMarker(markers) => {
            let start = if place.target.is_dir() {
                place.target
            } else {
                place.target.parent().unwrap_or(place.target)
            };
            // A marker counts when it is there at all, a file or a folder,
            // and a symlink by what it leads to. The search stops at the
            // worktree's top folder, as a chain is the worktree's: a marker
            // above it is never the top.
            start
                .ancestors()
                .take_while(|folder| folder.starts_with(place.worktree))
                .find(|folder| {
                    markers
                        .iter()
                        .any(|marker| fs::metadata(folder.join(marker)).is_ok())
                })
                .unwrap_or(start)
                .to_path_buf()
        }
    }
}

/// The names of `group` that apply in `directory`, in the group's order: a
/// file or a symlink to one.
fn present(directory: &Path, group: &Group) -> Vec<&'static str> {
    let mut found = group
        .names
        .iter()
        .copied()
        .filter(|name| fs::metadata(directory.join(name)).is_ok_and(|meta| meta.is_file()));
    match group.take {
        Take::Every => found.collect(),
        Take::FirstPresent => found.next().into_iter().collect(),
    }
}

/// The version `file` is, with every import it resolves under `imports`,
/// each recorded in `loaded` by its real path. `None` when it cannot be
/// read.
fn read(
    file: &Path,
    imports: Option<&Imports>,
    place: &Place,
    loaded: &mut HashSet<PathBuf>,
) -> Option<Version> {
    let bytes = fs::read(file).ok()?;
    let mut hasher = Xxh3::new();
    hasher.update(&bytes);
    let real_file = real(file);
    loaded.insert(real_file.clone());
    if let Some(Imports::At { hops }) = imports {
        let mut seen = HashSet::from([real_file]);
        let mut reached = Reached {
            place,
            hasher: &mut hasher,
            loaded,
            seen: &mut seen,
        };
        reached.follow(&bytes, file, *hops);
    }
    Some(Version {
        path: relative(file, place.worktree),
        hash: ContentHash(hasher.digest128()),
    })
}

/// The imports reached so far from one version.
struct Reached<'a, 'p> {
    place: &'a Place<'p>,
    hasher: &'a mut Xxh3,
    loaded: &'a mut HashSet<PathBuf>,
    /// Every file reached from the version, itself included, so a cycle
    /// or a repeat is followed once.
    seen: &'a mut HashSet<PathBuf>,
}

impl Reached<'_, '_> {
    /// Follows the imports in `text`, the content of `from`, `hops` deep.
    fn follow(&mut self, text: &[u8], from: &Path, hops: usize) {
        if hops == 0 {
            return;
        }
        let text = String::from_utf8_lossy(text);
        for spelled in imports::spelled(&text) {
            let Some(path) = self.resolve(spelled, from) else {
                continue;
            };
            if !self.seen.insert(path.clone()) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            self.hasher.update(&[0]);
            self.hasher
                .update(relative(&path, self.place.worktree).as_bytes());
            self.hasher.update(&[0]);
            self.hasher.update(&(bytes.len() as u64).to_le_bytes());
            self.hasher.update(&bytes);
            self.loaded.insert(path.clone());
            self.follow(&bytes, &path, hops - 1);
        }
    }

    /// The file an import spelt `spelled` in `from` names, by its real
    /// path, when it is a file inside the worktree. One outside is an
    /// external import, which the provider may not load without the
    /// owner's approval; #26 names it as not delivered.
    fn resolve(&self, spelled: &str, from: &Path) -> Option<PathBuf> {
        let named = match spelled.strip_prefix("~/") {
            Some(rest) => self.place.home.join(rest),
            None => from.parent()?.join(spelled),
        };
        let path = fs::canonicalize(named).ok()?;
        (path.is_file() && path.starts_with(self.place.worktree)).then_some(path)
    }
}

/// `path` with symlinks resolved, or as it is when that fails.
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// `path` from `worktree`, with `/` between folders. A path outside it is
/// given whole.
fn relative(path: &Path, worktree: &Path) -> String {
    let below = path.strip_prefix(worktree).unwrap_or(path);
    below
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

//! The discovery engine (ADR 0022, 0007): the instruction chain for a
//! target, read from a provider's dialect description. It is the only
//! discovery there is: an adapter describes, and this walks.
//!
//! The chain is evaluated as if the agent had been started in the target's
//! worktree, so nothing above the worktree's top folder takes part: not a
//! user-level file, and not another repository's file that would suppress
//! this one's.
//!
//! The walk goes from the top the dialect finds down to the target's
//! directory. In each directory it takes the candidates, then the rules
//! that apply to the target. Exclusions and a budget are decided here, from
//! the description.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use babylon_shared::real_path;
use serde::Serialize;
use xxhash_rust::xxh3::Xxh3;

use super::dialect::{
    Budget, Dialect, Exclusion, Group, Imports, OverBudget, Root, Rules, Take, When,
};

mod glob;
mod imports;
mod rules;
#[cfg(test)]
mod tests;

/// Where a chain is computed.
pub struct Place<'a> {
    /// The worktree's top folder, with symlinks resolved.
    pub worktree: &'a Path,
    /// The path it is for, absolute and with symlinks resolved. It need not exist.
    pub path: &'a Path,
    /// The home directory, which an import starting with `~/` names.
    pub home: &'a Path,
}

impl<'a> Place<'a> {
    /// The path itself when it is a folder, else the folder it is in.
    pub fn folder(&self) -> &'a Path {
        match self.path.parent() {
            Some(parent) if !self.path.is_dir() => parent,
            _ => self.path,
        }
    }
}

/// One instruction version of a chain: the repository's identity is the
/// chain's, so the version names its path and content. A chain lists its
/// versions in the order the provider reads them, so a later one takes
/// precedence over an earlier one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// The file's path from the worktree's top folder, with `/` between
    /// folders: the path as it is spelt there, a symlink by its own name.
    pub path: String,
    pub hash: ContentHash,
    /// How much of the version the provider reads by itself, under its budget.
    pub native: NativeLoad,
    /// Whether it is a rule that names the paths it applies to. The
    /// provider loads one when a path is touched, never at the start.
    pub path_scoped: bool,
    /// The imports the version names that are not delivered with it, in
    /// the order they are reached.
    pub not_delivered: Vec<NotDelivered>,
    /// What a delivery holds: the file, then each import it resolves, in the
    /// order they are reached. The very bytes `hash` covers, so a file
    /// edited after this never has another content delivered under its hash.
    pub parts: Vec<Part>,
}

/// One file of an instruction version, as it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The file's path from the worktree's top folder.
    pub path: String,
    pub text: Vec<u8>,
}

/// How much of a version the provider reads by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeLoad {
    /// Whole.
    Whole,
    /// Only in part: it is over the budget, or an import of it is.
    Cut,
    /// Not at all: the budget is spent, or the file is over it.
    Skipped,
}

/// An import a version names that is not delivered with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotDelivered {
    /// The import as it is spelt.
    pub import: String,
    pub reason: Unresolved,
}

/// Why an import is not delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unresolved {
    /// It names a file outside the worktree, which the provider may not
    /// load without the owner's approval.
    OutsideWorktree,
    /// It names no file.
    NotFound,
}

impl fmt::Display for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unresolved::OutsideWorktree => "outside the worktree",
            Unresolved::NotFound => "not found",
        })
    }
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

impl ContentHash {
    fn of(file: &[u8], imported: &[Part]) -> ContentHash {
        let mut hasher = Xxh3::new();
        hasher.update(file);
        for import in imported {
            hasher.update(&[0]);
            hasher.update(import.path.as_bytes());
            hasher.update(&[0]);
            hasher.update(&(import.text.len() as u64).to_le_bytes());
            hasher.update(&import.text);
        }
        ContentHash(hasher.digest128())
    }
}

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
    find(dialect, place).chain
}

/// The chain at a place, and what it depends on.
#[derive(Default)]
pub struct FoundChain {
    /// The chain, in order.
    pub chain: Vec<Version>,
    /// Whether a rule on the way names the paths it applies to. Without
    /// one, every target in the same folder has this chain.
    pub by_path: bool,
}

/// As [`chain`], with what the chain depends on.
pub fn find(dialect: &Dialect, place: &Place) -> FoundChain {
    if turned_off(dialect) {
        return FoundChain::default();
    }
    let mut by_path = false;
    let walked = walk(&dialect.root, place);
    let excluded = |file: &Path| excluded(&dialect.exclusions, file);
    let imports = dialect.imports.as_ref();
    let mut loaded = HashSet::new();
    let mut read_so_far = Vec::new();
    // Decided before the walk: it depends on every folder walked, so its
    // answer is the same in each.
    let groups: Vec<&Group> = dialect
        .candidates
        .iter()
        .enumerate()
        .filter(|(index, group)| {
            group.when != When::NoEarlierGroupInChain
                || !any_present(&dialect.candidates[..*index], &walked)
        })
        .map(|(_, group)| group)
        .collect();
    for (depth, directory) in walked.iter().enumerate() {
        for group in &groups {
            if group.when == When::BelowTop && depth == 0 {
                continue;
            }
            for name in present(directory, group) {
                let file = directory.join(name);
                if excluded(&file)
                    || (group.when == When::NotAlreadyLoaded && loaded.contains(&real_path(&file)))
                {
                    continue;
                }
                let Ok(bytes) = fs::read(&file) else {
                    continue;
                };
                read_so_far.push(version_of(&file, bytes, imports, place, &mut loaded));
            }
        }
        if let Some(rules) = &dialect.rules {
            let found = applying_rules(rules, directory, place.path, depth == 0);
            by_path |= found.by_path;
            for rule in found.applying {
                if excluded(&rule.file) {
                    continue;
                }
                let mut read = version_of(&rule.file, rule.bytes, imports, place, &mut loaded);
                read.version.path_scoped = rule.path_scoped;
                read_so_far.push(read);
            }
        }
    }
    if let Some(budget) = &dialect.budget {
        mark_budget(budget, &mut read_so_far);
    }
    FoundChain {
        chain: read_so_far.into_iter().map(|read| read.version).collect(),
        by_path,
    }
}

/// Whether the description turns the whole chain off: an untrusted
/// project, or a budget of zero where that turns discovery off.
fn turned_off(dialect: &Dialect) -> bool {
    dialect.exclusions.iter().any(|exclusion| match exclusion {
        Exclusion::UntrustedProject => true,
        Exclusion::ZeroBudget => dialect
            .budget
            .as_ref()
            .is_some_and(|budget| budget.bytes == 0),
        Exclusion::Patterns { .. } => false,
    })
}

/// Whether a pattern in `exclusions` matches `file`'s absolute path, as it
/// is spelt or with symlinks resolved: a pattern that matches either path
/// excludes the file.
fn excluded(exclusions: &[Exclusion], file: &Path) -> bool {
    let pattern_lists = exclusions.iter().any(
        |exclusion| matches!(exclusion, Exclusion::Patterns { patterns } if !patterns.is_empty()),
    );
    if !pattern_lists {
        return false;
    }
    let resolved = real_path(file);
    let paths: Vec<&str> = [file, resolved.as_path()]
        .into_iter()
        .filter_map(Path::to_str)
        .collect();
    exclusions.iter().any(|exclusion| match exclusion {
        Exclusion::Patterns { patterns } => patterns
            .iter()
            .any(|pattern| paths.iter().any(|path| glob::matches(pattern, path))),
        _ => false,
    })
}

/// The directories a walk under `root` takes at `place`, from the top down
/// to the target's. An adapter reads the provider's configuration layers
/// that sit in these directories from here, so they follow the walk.
pub fn walk(root: &Root, place: &Place) -> Vec<PathBuf> {
    let bottom = place.folder();
    let top = top(root, place, bottom);
    let mut walked: Vec<PathBuf> = bottom
        .ancestors()
        .take_while(|folder| folder.starts_with(&top))
        .map(Path::to_path_buf)
        .collect();
    if walked.is_empty() {
        walked.push(top);
    }
    walked.reverse();
    walked
}

/// The rules in one directory of the walk.
struct DirectoryRules {
    /// Those that apply to the target, in the order of their paths.
    applying: Vec<Rule>,
    /// Whether any rule there names the paths it applies to, whether or not
    /// it applies.
    by_path: bool,
}

/// A rule, as it was read.
struct Rule {
    file: PathBuf,
    bytes: Vec<u8>,
    /// Whether it names the paths it applies to.
    path_scoped: bool,
}

/// The rules in `directory` under `rules`, for `target`. `at_top` says
/// whether `directory` is the top of the walk. A rule that cannot be read
/// is left out.
fn applying_rules(rules: &Rules, directory: &Path, target: &Path, at_top: bool) -> DirectoryRules {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    gather_rules(&directory.join(rules.directory), &mut seen, &mut files);
    files.sort();
    let from_directory = relative(target, directory);
    let unscoped = !at_top || rules.unscoped_at_top;
    let mut applying = Vec::new();
    let mut by_path = false;
    for file in files {
        let Ok(bytes) = fs::read(&file) else {
            continue;
        };
        let named = if rules.path_scoped {
            self::rules::named_paths(&String::from_utf8_lossy(&bytes))
        } else {
            None
        };
        let path_scoped = named.is_some();
        by_path |= path_scoped;
        let applies = match named {
            None => unscoped,
            Some(patterns) => patterns
                .iter()
                .any(|pattern| glob::matches(pattern, &from_directory)),
        };
        if applies {
            applying.push(Rule {
                file,
                bytes,
                path_scoped,
            });
        }
    }
    DirectoryRules { applying, by_path }
}

/// Adds every `.md` file below `folder`, in its folders too, to `found`.
/// Symlinks are followed; a folder reached twice is read once.
fn gather_rules(folder: &Path, seen: &mut HashSet<PathBuf>, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    if !seen.insert(real_path(folder)) {
        return;
    }
    for entry in entries.flatten() {
        let path = entry.path();
        match fs::metadata(&path) {
            Ok(meta) if meta.is_dir() => gather_rules(&path, seen, found),
            Ok(meta) if meta.is_file() && path.extension().is_some_and(|ext| ext == "md") => {
                found.push(path);
            }
            _ => {}
        }
    }
}

/// Marks each version the provider would cut or skip under `budget`.
fn mark_budget(budget: &Budget, read: &mut [SizedVersion]) {
    match budget.over {
        OverBudget::CutDeepestFirst => {
            let mut left = budget.bytes;
            for one in read {
                if one.blank {
                    continue;
                }
                one.version.native = if left == 0 {
                    NativeLoad::Skipped
                } else if one.total > left {
                    left = 0;
                    NativeLoad::Cut
                } else {
                    left -= one.total;
                    NativeLoad::Whole
                };
            }
        }
        OverBudget::SkipEachFileOver => {
            for one in read {
                one.version.native = if one.own > budget.bytes {
                    NativeLoad::Skipped
                } else if one.largest_import > budget.bytes {
                    NativeLoad::Cut
                } else {
                    NativeLoad::Whole
                };
            }
        }
    }
}

/// The top of the walk, from `start`, the target's directory.
fn top(root: &Root, place: &Place, start: &Path) -> PathBuf {
    match root {
        Root::Repository => place.worktree.to_path_buf(),
        Root::NearestMarker(markers) => {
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
fn present<'g>(directory: &Path, group: &'g Group) -> Vec<&'g str> {
    let mut found = group
        .names
        .iter()
        .map(String::as_str)
        .filter(|name| is_file(&directory.join(name)));
    match group.take {
        Take::Every => found.collect(),
        Take::FirstPresent => found.next().into_iter().collect(),
    }
}

/// Whether a file of one of `groups` is present in any of `folders`.
fn any_present(groups: &[Group], folders: &[PathBuf]) -> bool {
    folders.iter().any(|folder| {
        let mut names = groups.iter().flat_map(|group| &group.names);
        names.any(|name| is_file(&folder.join(name)))
    })
}

/// Whether `path` is a file or a symlink to one.
fn is_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file())
}

/// A version read, with the sizes a budget is decided on.
struct SizedVersion {
    version: Version,
    /// The bytes of the file itself.
    own: usize,
    /// The bytes of the file and every import it resolves.
    total: usize,
    /// The bytes of its largest import, 0 with none.
    largest_import: usize,
    /// Whether the file holds nothing but whitespace.
    blank: bool,
}

/// The version `file`, which holds `bytes`, is, with every import it
/// resolves under `imports`, each recorded in `loaded` by its real path.
fn version_of(
    file: &Path,
    bytes: Vec<u8>,
    imports: Option<&Imports>,
    place: &Place,
    loaded: &mut HashSet<PathBuf>,
) -> SizedVersion {
    let real_file = real_path(file);
    loaded.insert(real_file.clone());
    let mut reached = Reached {
        place,
        loaded,
        seen: HashSet::from([real_file]),
        not_delivered: Vec::new(),
        parts: Vec::new(),
    };
    if let Some(Imports::At { hops }) = imports {
        reached.follow(&bytes, file, *hops);
    }
    let imported = reached.parts;
    let sizes: Vec<usize> = imported.iter().map(|import| import.text.len()).collect();
    let own = bytes.len();
    let total = own + sizes.iter().sum::<usize>();
    let largest_import = sizes.into_iter().max().unwrap_or(0);
    let blank = bytes.iter().all(u8::is_ascii_whitespace);
    let hash = ContentHash::of(&bytes, &imported);
    let path = relative(file, place.worktree);
    let mut parts = vec![Part {
        path: path.clone(),
        text: bytes,
    }];
    parts.extend(imported);
    SizedVersion {
        version: Version {
            path,
            hash,
            native: NativeLoad::Whole,
            path_scoped: false,
            not_delivered: reached.not_delivered,
            parts,
        },
        own,
        total,
        largest_import,
        blank,
    }
}

/// The imports reached so far from one version.
struct Reached<'a> {
    place: &'a Place<'a>,
    /// Every file loaded for the chain so far, which outlives the version.
    loaded: &'a mut HashSet<PathBuf>,
    /// Every file reached from the version, itself included, so a cycle
    /// or a repeat is followed once.
    seen: HashSet<PathBuf>,
    not_delivered: Vec<NotDelivered>,
    /// Each import resolved, as it was read.
    parts: Vec<Part>,
}

impl Reached<'_> {
    /// Follows the imports in `text`, the content of `from`, `hops` deep.
    fn follow(&mut self, text: &[u8], from: &Path, hops: usize) {
        if hops == 0 {
            return;
        }
        let text = String::from_utf8_lossy(text);
        for spelled in imports::spelled(&text) {
            let path = match self.resolve(&spelled, from) {
                Ok(path) => path,
                Err(reason) => {
                    self.not_delivered.push(NotDelivered {
                        import: spelled.into_owned(),
                        reason,
                    });
                    continue;
                }
            };
            if !self.seen.insert(path.clone()) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                self.not_delivered.push(NotDelivered {
                    import: spelled.into_owned(),
                    reason: Unresolved::NotFound,
                });
                continue;
            };
            self.loaded.insert(path.clone());
            // Its place comes before its own imports'.
            let at = self.parts.len();
            self.parts.push(Part {
                path: relative(&path, self.place.worktree),
                text: Vec::new(),
            });
            self.follow(&bytes, &path, hops - 1);
            self.parts[at].text = bytes;
        }
    }

    /// The file an import spelt `spelled` in `from` names, by its real
    /// path, when it is a file inside the worktree. One outside is an
    /// external import, which the provider may not load without the
    /// owner's approval.
    fn resolve(&self, spelled: &str, from: &Path) -> Result<PathBuf, Unresolved> {
        let named = match spelled.strip_prefix("~/") {
            Some(rest) => self.place.home.join(rest),
            None => from.parent().ok_or(Unresolved::NotFound)?.join(spelled),
        };
        let path = fs::canonicalize(named).map_err(|_| Unresolved::NotFound)?;
        if !path.starts_with(self.place.worktree) {
            return Err(Unresolved::OutsideWorktree);
        }
        if !path.is_file() {
            return Err(Unresolved::NotFound);
        }
        Ok(path)
    }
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

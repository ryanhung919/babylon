//! The paths a tool call touches, which its targets are taken from
//! (ADR 0010).
//!
//! A file tool names its paths. For a shell command they are its words, and
//! for an MCP tool or any other tool the strings of its input, each taken
//! from the working directory when it is relative. Nothing here knows a
//! command's grammar, so a word that only mentions a path counts too: that
//! costs one delivery, where a missed one would let a call pass.
//!
//! This is best effort. A path that is not written out is not seen: one
//! built from a variable, a substitution or a pattern in braces, one a
//! script names, or one relative to a folder that an earlier `cd` of the
//! same command moved to.
//!
//! Every word costs a look at the disk, so there are bounds: [`WORDS`],
//! [`PATHS`], [`NAMES`] and [`NEW`]. Words are taken in order, so a call that names a
//! project early is gated however long it is. What comes after a bound is
//! not looked at, and that too is best effort. Refusing such a call would
//! stop an agent for ever that only writes a long file through the shell.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use super::event::{Event, EventKind, Tool};
use super::words::{parts, words};

/// How many different words are looked up on disk, at one lookup each. A
/// here-document of 200 kilobytes of text has about this many.
const WORDS: usize = 10_000;

/// How many different words that name something are taken as paths. Each is
/// resolved through its symlinks and looked for in every project.
const PATHS: usize = 1_000;

/// How many folder and file names those paths may hold in all. A path that
/// is not there is resolved one name at a time.
const NAMES: usize = 5_000;

/// How many different words that name nothing are kept.
const NEW: usize = 100;

/// The longest word taken as a path, in bytes: the longest path macOS takes.
const LONGEST: usize = 1024;

/// What a tool call touches besides its working directory.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Paths {
    /// The paths it names, in order. Absolute, if the working directory is;
    /// symlinks are not resolved.
    pub named: Vec<PathBuf>,
    /// Words that name nothing in the working directory: a file the call is
    /// about to make there, or no path at all. They are in the working
    /// directory's own project, so they matter only to instructions that
    /// apply to some paths of it and not to others.
    pub new: Vec<PathBuf>,
}

impl Event {
    /// Whether the working directory is a target of the event's tool call:
    /// not for a file tool, which works on the paths it names, unless it is
    /// a search that names none.
    pub fn works_in_cwd(&self) -> bool {
        match &self.kind {
            EventKind::ToolUse { tool } => match tool {
                Tool::Read { .. } | Tool::Write { .. } => false,
                Tool::Search { root } => root.is_none(),
                Tool::Shell { .. } | Tool::Mcp { .. } | Tool::Other { .. } => true,
            },
            _ => false,
        }
    }

    /// The paths the event's tool call touches besides the working
    /// directory. `home` is the home directory, for a path that starts with
    /// `~/`. None for any other event.
    pub fn paths(&self, home: &Path) -> Paths {
        let mut found = Found {
            cwd: &self.cwd,
            home,
            seen: HashSet::new(),
            names_left: NAMES,
            paths: Paths::default(),
        };
        let EventKind::ToolUse { tool } = &self.kind else {
            return found.paths;
        };
        // `all` stops at the first word past a bound.
        match tool {
            Tool::Read { path } => found.paths.named.push(self.cwd.join(path)),
            Tool::Search { root } => {
                let root = root.iter().map(|root| self.cwd.join(root));
                found.paths.named.extend(root);
            }
            Tool::Write { paths } => {
                let paths = paths.iter().map(|path| self.cwd.join(path));
                found.paths.named.extend(paths);
            }
            Tool::Shell { command } => {
                words(command).all(|word| found.argument(&word));
            }
            Tool::Mcp { strings, .. } | Tool::Other { strings, .. } => {
                strings.iter().all(|string| found.argument(string));
            }
        }
        found.paths
    }
}

/// The paths found so far.
struct Found<'a> {
    cwd: &'a Path,
    home: &'a Path,
    seen: HashSet<String>,
    /// What is left of [`NAMES`].
    names_left: usize,
    paths: Paths,
}

impl Found<'_> {
    /// Takes an argument: as a path, and, when it has blanks or operators
    /// in it, each of its parts too, because it may hold a command
    /// (`sh -c 'cd ../a && ls'`) or text that names a path. False once a
    /// bound is reached.
    fn argument(&mut self, argument: &str) -> bool {
        self.word(argument)
            && (parts(argument).next().is_none_or(|part| part == argument)
                || parts(argument).all(|part| self.word(part)))
    }

    /// Takes a word: as a path, and what follows its first `=` too, as in
    /// `--git-dir=../a/.git`.
    fn word(&mut self, word: &str) -> bool {
        let value = word.split_once('=').map_or("", |(_, value)| value);
        self.path(word) && self.path(value)
    }

    fn path(&mut self, word: &str) -> bool {
        let can_be_one = (1..=LONGEST).contains(&word.len()) && !word.contains('\0');
        if !can_be_one || self.seen.contains(word) {
            return true;
        }
        if self.seen.len() == WORDS || self.paths.named.len() == PATHS {
            return false;
        }
        self.seen.insert(word.to_string());
        let in_home = word
            .strip_prefix('~')
            .filter(|below| below.is_empty() || below.starts_with('/'));
        let path = match in_home {
            Some(below) => self.home.join(below.trim_start_matches('/')),
            None => self.cwd.join(word),
        };
        if in_home.is_some() || self.leads_somewhere(Path::new(word)) {
            let names = Path::new(word).components().count();
            let Some(left) = self.names_left.checked_sub(names) else {
                return false;
            };
            self.names_left = left;
            self.paths.named.push(path);
        } else if self.paths.new.len() < NEW {
            self.paths.new.push(path);
        }
        true
    }

    /// Whether `path` can be anywhere but at a new place in the working
    /// directory: it is absolute, goes up, or starts with a name that is
    /// there.
    fn leads_somewhere(&self, path: &Path) -> bool {
        let first = path
            .components()
            .find(|part| !matches!(part, Component::CurDir));
        match first {
            Some(Component::Normal(name)) => {
                path.components().any(|part| part == Component::ParentDir)
                    || fs::symlink_metadata(self.cwd.join(name)).is_ok()
            }
            Some(_) => true,
            None => false,
        }
    }
}

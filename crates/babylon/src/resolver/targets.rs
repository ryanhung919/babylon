//! The paths a tool call touches, which its targets are taken from
//! (ADR 0010).
//!
//! A file tool names its paths. For a shell command they are its words, and
//! for an MCP tool or any other tool the strings of its input, each taken
//! from the working directory when it is relative. Nothing here knows a
//! command's grammar, so a word that only mentions a path counts too: that
//! costs one delivery, where a missed one would let a call pass.
//!
//! This is best effort. A path that is not written out as one is not seen:
//!
//! - built from a variable, a substitution, `$'…'` or a pattern in braces;
//! - named by a script, or relative to a folder that an earlier `cd` of the
//!   same command moved to;
//! - after a mark other than `=`, `:` or a flag's letter: `file://…`,
//!   `-d @…`;
//! - with a space in it, inside quotes that are inside quotes;
//! - relative to a working directory reached through a symlink, where `..`
//!   is taken from the folder the symlink leads to, as the disk does and the
//!   shell's `cd` does not.
//!
//! Every word costs a look at the disk, which can be slow, so the caller
//! says when to stop. Words are taken in order: a call that names a project
//! early is gated however long it is, and what comes after the stop is not
//! looked at. Refusing such a call would stop an agent for ever that only
//! writes a long file through the shell. One look that never comes back (a
//! network volume that is gone) still holds the hook until its timeout.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use super::event::{Event, EventKind, Tool};
use super::words::{parts, words};

/// How many different words that name nothing are kept.
const NEW: usize = 100;

/// The longest word taken as a path, in bytes: the longest path macOS takes.
const LONGEST: usize = 1024;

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

    /// Gives `name` each path the event's tool call names besides the
    /// working directory, in order: absolute, if the working directory is,
    /// with symlinks unresolved. `home` is the home directory, for a path
    /// that starts with `~/`. The paths of a file tool are all given; words
    /// are looked at while `more` says to.
    ///
    /// What it returns are words that name nothing in the working directory:
    /// a file the call is about to make there, or no path at all. They are
    /// in the working directory's own project, so they matter only to
    /// instructions that apply to some paths of it and not to others.
    pub fn paths(
        &self,
        home: &Path,
        mut name: impl FnMut(PathBuf),
        more: impl Fn() -> bool,
    ) -> Vec<PathBuf> {
        let EventKind::ToolUse { tool } = &self.kind else {
            return Vec::new();
        };
        match tool {
            Tool::Read { path } => name(self.cwd.join(path)),
            Tool::Search { root } => root.iter().for_each(|root| name(self.cwd.join(root))),
            Tool::Write { paths } => paths.iter().for_each(|path| name(self.cwd.join(path))),
            Tool::Shell { .. } | Tool::Mcp { .. } | Tool::Other { .. } => {
                let mut scan = WordScan {
                    cwd: &self.cwd,
                    home,
                    seen: HashSet::new(),
                    new: Vec::new(),
                    name,
                    more,
                };
                // `all` stops at the first word there is no time for.
                match tool {
                    Tool::Shell { command } => words(command).all(|word| scan.argument(&word)),
                    Tool::Mcp { strings, .. } | Tool::Other { strings, .. } => {
                        strings.iter().all(|string| scan.argument(string))
                    }
                    _ => true,
                };
                return scan.new;
            }
        }
        Vec::new()
    }
}

/// The words looked at so far.
struct WordScan<'a, N, M> {
    cwd: &'a Path,
    home: &'a Path,
    seen: HashSet<String>,
    new: Vec<PathBuf>,
    name: N,
    more: M,
}

impl<N: FnMut(PathBuf), M: Fn() -> bool> WordScan<'_, N, M> {
    /// Takes an argument: as a path, and, when it has blanks or operators
    /// in it, each of its parts too, because it may hold a command
    /// (`sh -c 'cd ../a && ls'`) or text that names a path. False once there
    /// is no more time.
    fn argument(&mut self, argument: &str) -> bool {
        self.word(argument)
            && (parts(argument).next().is_none_or(|part| part == argument)
                || parts(argument).all(|part| self.word(part)))
    }

    /// Takes a word: as a path, and the paths attached to a flag's letter
    /// (`-C../a`), to `=` (`--git-dir=../a/.git`) and to `:`
    /// (`-v ../a:/app`). What starts with `-` is no path itself.
    fn word(&mut self, word: &str) -> bool {
        let text = match word.strip_prefix('-') {
            Some(flag) if !flag.starts_with('-') => {
                let mut flag = flag.chars();
                flag.next();
                flag.as_str()
            }
            _ => word,
        };
        let value = text.split_once('=').map_or(text, |(_, value)| value);
        [text, value]
            .into_iter()
            .chain(value.split(':'))
            .all(|path| self.path(path))
    }

    fn path(&mut self, word: &str) -> bool {
        let can_be_one =
            (1..=LONGEST).contains(&word.len()) && !word.starts_with('-') && !word.contains('\0');
        if !can_be_one || self.seen.contains(word) {
            return true;
        }
        if !(self.more)() {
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
            (self.name)(path);
        } else if self.new.len() < NEW {
            self.new.push(path);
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

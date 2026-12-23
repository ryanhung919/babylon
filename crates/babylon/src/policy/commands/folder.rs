//! Which folder each command of a line runs in: the folder the line starts
//! in, moved by the literal `cd`s before the command.
//!
//! It is sure or it is `None`. Not sure is a folder that is not there (the
//! line may be about to make it, as `git clone` does) unless [`Folders::mkdir`]
//! followed what makes it, a word the shell expands, and every `cd` whose effect depends on control flow or on which
//! shell runs the line: in braces, an `if` or a loop, in a pipeline, or in a
//! list that `&` ends. A subshell gives back the folder it started in.

use std::borrow::Cow;
use std::fs;
use std::io::ErrorKind;
use std::mem;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use crate::resolver::{Operator, Word};

/// How many folders one line has looked up on disk. The `cd`s after them
/// lead nowhere that is known.
pub const LOOKS: usize = 50;

/// What the shell that runs a line starts with.
#[derive(Clone, Copy)]
pub struct Start<'a> {
    pub cwd: &'a Path,
    pub home: &'a Path,
    /// Whether `CDPATH` is set: `cd a` may lead to an `a` elsewhere then.
    pub has_cdpath: bool,
    /// Whether a `git init` in a folder makes no other repository than the
    /// one that commands there are judged by.
    pub is_top: &'a dyn Fn(&Path) -> bool,
}

/// A folder as a line writes it.
pub enum Named<'a> {
    /// In the home directory.
    Home(Cow<'a, str>),
    /// Absolute, or from the folder the command runs in.
    Path(Cow<'a, str>),
}

impl<'a> Named<'a> {
    /// The folder `word` names. `None` when the shell makes something else
    /// of it, or could.
    pub fn of(word: &Word<'a>) -> Option<Named<'a>> {
        let text = literal(word)?;
        if !word.raw.starts_with('~') {
            return Some(Named::Path(text));
        }
        let is_home = word.raw == "~" || word.raw.starts_with("~/");
        let below = text.trim_start_matches(['~', '/']).to_string();
        is_home.then(|| Named::Home(below.into()))
    }

    /// The folder `value` names, the part of the flag `word` that is its
    /// value. No shell expands a `~` there.
    pub fn joined(word: &Word, value: &str) -> Option<Named<'a>> {
        let is_literal = !value.starts_with('~') && literal(word).is_some();
        is_literal.then(|| Named::Path(value.to_string().into()))
    }
}

/// The text of `word`, unless the shell replaces part of it.
fn literal<'a>(word: &Word<'a>) -> Option<Cow<'a, str>> {
    let raw = word.raw;
    let inside = |quote| raw.strip_prefix(quote)?.strip_suffix(quote);
    let is_quoted_whole = ['\'', '"']
        .iter()
        .any(|quote| inside(*quote).is_some_and(|text| !text.contains(*quote)));
    let is_pattern = raw.starts_with('=') || raw.contains(['*', '?', '[', '{']);
    let is_literal = !word.expands && (is_quoted_whole || !is_pattern);
    is_literal.then(|| word.text())
}

/// The folder commands run in, as the line is read.
pub struct Folders<'a> {
    /// `None` when no folder is asked for: then none is ever known, and the
    /// disk is not looked at.
    start: Option<Start<'a>>,
    looks: usize,
    /// Whether the line sets a variable that `cd` goes by.
    is_misled: bool,
    /// Whether a `mkdir` was followed.
    has_new: bool,
    frame: Frame,
    /// The frames around it, the outermost first.
    outer: Vec<Frame>,
}

/// The line itself, a subshell in it, or a form such as braces or a loop.
struct Frame {
    kind: Kind,
    /// Where the list being read starts, up to the next `;` or `&`.
    list: Place,
    /// Where the pipeline being read runs.
    pipeline: Place,
    /// What the pipelines before it in the list came to, and what joins it
    /// to them.
    before: Option<(Operator, Outcome)>,
    /// What the last command came to, if it moved the shell.
    moved: Option<Outcome>,
    /// Whether the pipeline has more than one part.
    is_piped: bool,
    is_negated: bool,
    /// Whether the list moved the shell, and whether anything here did.
    list_moved: bool,
    ever_moved: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Line,
    Subshell,
    Braces,
    If,
    /// Before the `do` of a `while` or `until`.
    Condition,
    /// Between the words of a `for` or `select` and its body. The `;` or
    /// line break there does not end the list the loop is in.
    Header,
    Loop,
}

/// Where a command runs, if that is known.
#[derive(Clone)]
struct Place {
    folder: Option<Rc<Path>>,
    /// The folders the line has made on the way here, if any.
    new: Option<Rc<[PathBuf]>>,
    /// Whether the line is expected to come here: not after a `cd` failed
    /// whose folder is there.
    is_likely: bool,
}

/// Where the shell is after a command that succeeded, and after one that
/// failed.
#[derive(Clone)]
struct Outcome {
    success: Place,
    failure: Place,
}

impl Place {
    fn unknown() -> Place {
        Place {
            folder: None,
            new: None,
            is_likely: true,
        }
    }

    /// Where the shell is when it came by one of two ways.
    fn either(self, other: Place) -> Place {
        match (self.is_likely, other.is_likely) {
            (true, false) => self,
            (false, true) => other,
            (is_likely, _) => Place {
                folder: self.folder.filter(|at| other.folder.as_ref() == Some(at)),
                new: self.new.filter(|new| other.new.as_ref() == Some(new)),
                is_likely,
            },
        }
    }
}

impl Outcome {
    /// Of a command that leaves the shell at `place`.
    fn stays(place: Place) -> Outcome {
        Outcome {
            success: place.clone(),
            failure: place,
        }
    }
}

impl Frame {
    fn new(kind: Kind, folder: Option<Rc<Path>>, new: Option<Rc<[PathBuf]>>) -> Frame {
        let place = Place {
            folder,
            new,
            is_likely: true,
        };
        Frame {
            kind,
            list: place.clone(),
            pipeline: place,
            before: None,
            moved: None,
            is_piped: false,
            is_negated: false,
            list_moved: false,
            ever_moved: false,
        }
    }

    fn moves(&mut self, outcome: Outcome) {
        // Whether the rest is reached, and how often, is not known in a
        // form, and one shell runs a part of a pipeline where another does
        // not.
        let is_sure = matches!(self.kind, Kind::Line | Kind::Subshell) && !self.is_piped;
        self.moved = Some(match is_sure {
            true => outcome,
            false => Outcome::stays(Place::unknown()),
        });
        self.list_moved = true;
        self.ever_moved = true;
    }

    /// What the list came to at the end of a pipeline.
    fn end_pipeline(&mut self) -> Outcome {
        let stays = || Outcome::stays(self.pipeline.clone());
        let mut last = self.moved.take().unwrap_or_else(stays);
        if mem::take(&mut self.is_negated) {
            mem::swap(&mut last.success, &mut last.failure);
        }
        self.is_piped = false;
        match self.before.take() {
            Some((Operator::Or, before)) => Outcome {
                success: before.success.either(last.success),
                failure: last.failure,
            },
            Some((_, before)) => Outcome {
                success: last.success,
                failure: before.failure.either(last.failure),
            },
            None => last,
        }
    }
}

impl<'a> Folders<'a> {
    pub fn new(start: Option<Start<'a>>) -> Folders<'a> {
        Folders {
            start,
            looks: LOOKS,
            is_misled: false,
            has_new: false,
            frame: Frame::new(Kind::Line, start.map(|start| start.cwd.into()), None),
            outer: Vec::new(),
        }
    }

    /// The folder the next command runs in.
    pub fn current(&self) -> Option<Rc<Path>> {
        self.frame.pipeline.folder.clone()
    }

    /// Notes that the line sets the variable `name`; one that is no plain
    /// name can be any.
    pub fn sets(&mut self, name: &str) {
        self.is_misled |= !super::is_name(name) || matches!(name, "HOME" | "CDPATH" | "cdpath");
    }

    /// Follows a `cd` with `arguments`.
    pub fn cd(&mut self, arguments: &[Word]) {
        let from = self.frame.pipeline.clone();
        let folder = self.cd_folder(from.folder.as_deref(), arguments);
        let is_there = folder.is_some();
        self.frame.moves(Outcome {
            success: Place {
                folder,
                new: from.new.clone(),
                is_likely: from.is_likely,
            },
            failure: Place {
                is_likely: from.is_likely && !is_there,
                ..from
            },
        });
    }

    /// Follows a `mkdir` with `arguments`, so that a `cd` into what it makes
    /// is followed too. One that perhaps fails or makes something else
    /// changes nothing, and so does one with `-p` after something that could
    /// write (`is_after_write`): it succeeds too where that made the folder.
    pub fn mkdir(&mut self, arguments: &[Word], is_after_write: bool) {
        let from = self.frame.pipeline.clone();
        let Some(new) = self.made(&from, arguments, is_after_write) else {
            return;
        };
        self.has_new = true;
        self.frame.moves(Outcome {
            success: Place {
                new: Some(new.into()),
                ..from.clone()
            },
            // It fails where something has made the folder, and the line may
            // go on.
            failure: Place {
                is_likely: from.is_likely && is_after_write,
                ..from
            },
        });
    }

    /// Whether the line has made a folder so far.
    pub fn has_new(&self) -> bool {
        self.has_new
    }

    /// The folders the line has made after a `mkdir` with `arguments` at
    /// `from`. `None` when it is not sure that it makes one and succeeds.
    fn made(
        &mut self,
        from: &Place,
        arguments: &[Word],
        is_after_write: bool,
    ) -> Option<Vec<PathBuf>> {
        let (has_parents, arguments) = match arguments {
            [first, ..] if first.raw == "-p" && is_after_write => return None,
            [first, rest @ ..] if first.raw == "-p" => (true, rest),
            all => (false, all),
        };
        let targets = match arguments {
            [first, rest @ ..] if first.raw == "--" => rest,
            all if all.iter().any(|word| word.text().starts_with('-')) => return None,
            all => all,
        };
        let mut new = from.new.as_deref().unwrap_or_default().to_vec();
        let count = new.len();
        for word in targets {
            let path = self.path(from.folder.as_deref(), &Named::of(word)?)?;
            self.looks = self.looks.checked_sub(1)?;
            let folder = plain(&path)?;
            let parent = folder.parent()?;
            match fs::symlink_metadata(&folder) {
                Ok(there) if has_parents && there.is_dir() => continue,
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                _ => return None,
            }
            if holds(&new, &folder) {
                if !has_parents {
                    return None;
                }
            } else if has_parents || holds(&new, parent) || entry(parent).is_some() {
                new.push(folder);
            } else {
                return None;
            }
        }
        (new.len() > count).then_some(new)
    }

    /// Notes a command that may move the shell anywhere.
    pub fn lose(&mut self) {
        self.frame.moves(Outcome::stays(Place::unknown()));
    }

    fn cd_folder(&mut self, from: Option<&Path>, arguments: &[Word]) -> Option<Rc<Path>> {
        let arguments = match arguments {
            [first, rest @ ..] if first.raw == "--" => rest,
            all => all,
        };
        let target = match arguments {
            [] => Named::Home("".into()),
            [word] => Named::of(word)?,
            _ => return None,
        };
        if let Named::Path(text) = &target {
            // `cd -` and the folders a shell remembers (`cd +1`).
            let is_special = text.is_empty() || text.starts_with(['-', '+']);
            let first = text.split('/').next().unwrap_or_default();
            let is_searched = !matches!(first, "" | "." | "..");
            let has_cdpath = self.is_misled || self.start?.has_cdpath;
            if is_special || is_searched && has_cdpath {
                return None;
            }
        }
        self.entered(from, &target)
    }

    /// The path `target` names from the folder `from`, whether or not
    /// anything is there.
    pub fn path(&self, from: Option<&Path>, target: &Named) -> Option<PathBuf> {
        let start = self.start?;
        Some(match target {
            Named::Home(_) if self.is_misled => return None,
            Named::Home(below) => start.home.join(&**below),
            Named::Path(text) if text.starts_with('/') => PathBuf::from(&**text),
            Named::Path(text) => from?.join(&**text),
        })
    }

    /// The folder `target` names from the folder `from`, if it is there.
    pub fn entered(&mut self, from: Option<&Path>, target: &Named) -> Option<Rc<Path>> {
        let path = self.path(from, target)?;
        self.looks = self.looks.checked_sub(1)?;
        let Some(there) = entry(&path) else {
            let new = self.frame.pipeline.new.as_ref()?;
            return plain(&path)
                .filter(|folder| holds(new, folder))
                .map(Rc::from);
        };
        // A shell goes up by the name of the folder it is in and the disk
        // by where that is. Through a symlink these differ.
        let folder = without_parents(&path)?;
        (folder == path || entry(&folder) == Some(there)).then(|| folder.into())
    }

    /// Reads on after `operator`.
    pub fn operator(&mut self, operator: Operator) {
        let frame = &mut self.frame;
        match operator {
            Operator::Pipe => {
                frame.is_piped = true;
                if frame.moved.is_some() {
                    // Which parts it moves depends on the shell.
                    frame.pipeline = Place::unknown();
                    frame.moved = Some(Outcome::stays(Place::unknown()));
                }
            }
            Operator::And | Operator::Or => {
                let outcome = frame.end_pipeline();
                frame.pipeline = match operator {
                    Operator::And => outcome.success.clone(),
                    _ => outcome.failure.clone(),
                };
                frame.before = Some((operator, outcome));
            }
            Operator::Then | Operator::Background => {
                let Outcome { success, failure } = frame.end_pipeline();
                frame.list = match (operator, mem::take(&mut frame.list_moved)) {
                    (Operator::Then, _) => success.either(failure),
                    (_, true) => Place::unknown(),
                    (_, false) => frame.list.clone(),
                };
                frame.pipeline = frame.list.clone();
            }
            Operator::Open => self.open(Kind::Subshell),
            Operator::Close => {
                // Whatever is still open in the subshell ends with it.
                while let Some(outer) = self.outer.pop() {
                    if mem::replace(&mut self.frame, outer).kind == Kind::Subshell {
                        break;
                    }
                }
            }
        }
    }

    /// Notes a `for` or `select` with `words` after it.
    pub fn loops(&mut self, words: &[Word]) {
        // `for a do …` has no `;` before its `do`.
        let has_body = words.get(1).is_some_and(|word| word.raw == "do");
        self.open(if has_body { Kind::Loop } else { Kind::Header });
    }

    /// Reads on after `word`, one of the shell's own.
    pub fn reserved(&mut self, word: &str) {
        match word {
            "!" => self.frame.is_negated ^= true,
            // Both shells take braces for the body of a `for` too.
            "{" if self.frame.kind == Kind::Header => self.frame.kind = Kind::Braces,
            "{" => self.open(Kind::Braces),
            "if" => self.open(Kind::If),
            "while" | "until" => self.open(Kind::Condition),
            "do" if matches!(self.frame.kind, Kind::Condition | Kind::Header) => {
                self.frame.kind = Kind::Loop;
            }
            "do" => self.open(Kind::Loop),
            "}" => self.close(Kind::Braces),
            "fi" => self.close(Kind::If),
            "done" => self.close(Kind::Loop),
            _ => {}
        }
    }

    fn open(&mut self, kind: Kind) {
        let inner = Frame::new(kind, self.current(), self.frame.pipeline.new.clone());
        self.outer.push(mem::replace(&mut self.frame, inner));
    }

    /// Ends a form. A word that ends no open one is no good shell: the form
    /// around it stays open, so no `cd` in it is followed.
    fn close(&mut self, kind: Kind) {
        if self.frame.kind == kind
            && let Some(outer) = self.outer.pop()
            && mem::replace(&mut self.frame, outer).ever_moved
        {
            self.lose();
        }
    }
}

/// Which folder is at `path`, by device and file number, if a shell can
/// enter it.
fn entry(path: &Path) -> Option<(u64, u64)> {
    let found = fs::metadata(path.join(".")).ok()?;
    Some((found.dev(), found.ino()))
}

/// Whether `folder` is there once the folders `new` are made: it is one of
/// them, or above one and made with it or there already.
fn holds(new: &[PathBuf], folder: &Path) -> bool {
    new.iter().any(|one| one.starts_with(folder))
}

/// `path`, where nothing is yet, as [`without_parents`] has it. `None` where
/// the folder it is to be in is another one by that name than on disk.
fn plain(path: &Path) -> Option<PathBuf> {
    let folder = without_parents(path)?;
    let above = |path: &Path| path.parent().and_then(entry);
    let is_same = folder == path || above(path).is_some_and(|at| above(&folder) == Some(at));
    is_same.then_some(folder)
}

/// `path` with each `..` taking away the name before it.
fn without_parents(path: &Path) -> Option<PathBuf> {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain.is_absolute().then_some(plain)
}

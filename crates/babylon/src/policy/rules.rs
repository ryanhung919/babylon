//! The rule table of command policy: the rivals of each declared manager,
//! and what to run instead of each of their commands.
//!
//! This file says how the table reads; the entries are in
//! `rules/javascript.rs`, `rules/python.rs` and `rules/tasks.rs`. A command
//! that is not in the table passes. Commands and flags are as the managers'
//! own help and documentation give them.

use std::borrow::Cow;

use super::commands::without_version;
use crate::projects::PackageManager;
use crate::resolver::Word;

mod initializers;
mod javascript;
mod python;
mod tasks;

pub use initializers::{Folder, project_started_by};

/// Every pair of a declared manager and a program that rivals it.
pub fn rivals() -> impl Iterator<Item = &'static Rival> {
    [javascript::RIVALS, python::RIVALS, tasks::RIVALS]
        .into_iter()
        .flatten()
}

/// A program, and how a project that declares another manager does what it
/// does.
pub struct Rival {
    /// The manager of the projects that refuse it.
    pub declared: PackageManager,
    pub program: &'static Program,
    commands: &'static [Command],
    /// What any other word after the program is: the name of a script, as
    /// in `yarn build`. `None` where that is an error.
    script: Option<Action>,
}

/// A command-line program and how it reads its arguments, whatever stands
/// in for it.
pub struct Program {
    /// The words that start it, in each way there is: `pip`, and
    /// `python -m pip`. The first is also matched with a version (`pip3.12`).
    names: &'static [&'static [&'static str]],
    /// The flags with which a command does not change the project: it works
    /// on the machine or another folder, or only prints. It passes.
    exempt: &'static [&'static str],
    /// The flags whose value is something to install.
    adding: &'static [&'static str],
    /// Other flags that take a value.
    with_value: &'static [&'static str],
    /// Flags that take none and that no equivalent knows. After a flag in
    /// none of these lists the next word may be its value.
    switches: &'static [&'static str],
    /// The flags that name the project's own groups and extras.
    groups: &'static [&'static str],
    /// Whether a flag that can stand alone takes this word as its value.
    optional: fn(flag: &str, word: &str) -> bool,
    /// The packages that belong to the environment, not to the project.
    pub tools: &'static [&'static str],
    /// Every command of its own, where any other word is the name of a
    /// script. One that a rival has no entry for passes.
    own: &'static [&'static str],
    /// How it reads the words after the name of a script.
    pub after: After,
    pub name: fn(&str) -> Name,
    /// Whether only the names in its arguments are carried over: the flags
    /// and assignments of `make` say nothing to `just`.
    pub names_only: bool,
}

/// A program with nothing to say; each entry names what differs.
const PROGRAM: Program = Program {
    names: &[],
    exempt: &[],
    adding: &[],
    with_value: &[],
    switches: &[],
    groups: &[],
    optional: |_, _| false,
    tools: &[],
    own: &[],
    after: After::Verbatim,
    name: |_| Name::Plain,
    names_only: false,
};

/// What the words after the name of a script or tool are.
#[derive(Clone, Copy, PartialEq)]
pub enum After {
    /// The program's own flags, up to a `--`. The rest is the script's.
    Flags,
    /// The script's, but for a `--` that comes first.
    Dashes,
    /// The script's.
    Verbatim,
}

/// What a word that names a package, tool or folder is to an equivalent.
#[derive(Clone, Copy, PartialEq)]
pub enum Name {
    /// The same.
    Plain,
    /// Written as only this program reads it.
    Foreign,
    /// A Python file, which another program runs with `python`.
    PythonFile,
    /// The address of a Python file, which no other program runs.
    RemoteFile,
    /// A folder that is not the project's.
    Elsewhere,
}

/// A subcommand and what to run instead of it.
struct Command {
    /// Its name and aliases: empty for the program without a subcommand,
    /// none at all where it never has one.
    names: &'static [&'static str],
    /// The flags of which one must be there, if any are listed.
    with: &'static [&'static str],
    action: Action,
}

/// What a subcommand does, by what follows it.
pub enum Action {
    /// Works on packages.
    Packages {
        /// Instead of it with none named. `None`: it passes then.
        bare: Option<Equivalent>,
        /// Instead of it with some named, if it takes that.
        named: Option<Equivalent>,
    },
    /// Runs a script or a tool, with any of these.
    Runs {
        script: Script,
        instead: &'static [Equivalent],
    },
}

/// Where the name of what is run stands.
#[derive(Clone, Copy, PartialEq)]
pub enum Script {
    /// In the next word: `npm run build`.
    Next,
    /// It is the subcommand: `npm test`.
    Itself,
    /// Where a subcommand would be, and is none: `yarn build`.
    Named,
    /// In the equivalent already.
    Fixed,
}

/// Which tools an equivalent finds under the name the rival has for them.
#[derive(Clone, Copy, PartialEq)]
enum Finds {
    Any,
    /// Those the project has installed, by the name of the program: no
    /// version, scope or address, and no package named beside it.
    Installed,
    /// Those of the registry, and no repository.
    Published,
}

pub struct Equivalent {
    pub command: &'static str,
    /// Each flag of the rival that is known here, with the equivalent's own;
    /// empty where the equivalent needs none. One that is known with a certain
    /// value only stands with it, `--omit=dev`, however the rival writes it.
    flags: Flags,
    /// The one of its own flags that stands before each folder it is about,
    /// where the rival gives one for all of them.
    pub before_each: Option<&'static str>,
    /// Whether it is told the requirements file that declares pip, which the
    /// rival does not name.
    pub reads_requirements: bool,
    /// Whether a `--` must come before the arguments of a script.
    pub dashes: bool,
    /// Whether it takes one name only, as the value of the flag that ends
    /// `command`.
    pub takes_one: bool,
    finds: Finds,
}

/// Stands in [`Equivalent::flags`] for the extras of the project's own
/// folder, `.[dev]`.
pub const OWN_EXTRAS: &str = ".[]";

/// Stands there for the version in the rival's own name: `python3.12`.
pub const OWN_VERSION: &str = "python3.12";

type Flags = &'static [(&'static str, &'static str)];

impl Equivalent {
    /// The equivalent's own flag for the rival's `flag`.
    pub fn flag(&self, flag: &str) -> Option<&'static str> {
        let known = self.flags.iter().find(|(name, _)| *name == flag);
        known.map(|(_, own)| *own)
    }

    /// Whether it runs `tool` as the rival does, which was given a package to
    /// find it in if `has_package`.
    pub fn runs(&self, tool: &str, has_package: bool) -> bool {
        match self.finds {
            Finds::Any => true,
            Finds::Installed => !has_package && !tool.contains(['@', '/', ':']),
            Finds::Published => tool.starts_with('@') || !tool.contains(['/', ':']),
        }
    }
}

const fn to(command: &'static str, flags: Flags) -> Equivalent {
    Equivalent {
        command,
        flags,
        before_each: None,
        reads_requirements: false,
        dashes: false,
        takes_one: false,
        finds: Finds::Any,
    }
}

const fn with_dashes(command: &'static str, flags: Flags) -> Equivalent {
    Equivalent {
        dashes: true,
        ..to(command, flags)
    }
}

const fn with_requirements(command: &'static str, flags: Flags) -> Equivalent {
    Equivalent {
        reads_requirements: true,
        ..to(command, flags)
    }
}

const fn packages(
    names: &'static [&'static str],
    bare: Option<Equivalent>,
    named: Option<Equivalent>,
) -> Command {
    Command {
        names,
        with: &[],
        action: Action::Packages { bare, named },
    }
}

const fn runs(
    names: &'static [&'static str],
    script: Script,
    instead: &'static [Equivalent],
) -> Command {
    Command {
        names,
        with: &[],
        action: Action::Runs { script, instead },
    }
}

/// What a word that starts with `-` says to a rival's command.
#[derive(Clone, Copy)]
pub struct Flag {
    /// Whether the table knows it, or each of several in one word.
    pub is_known: bool,
    /// Its name, where it is known to take a value.
    pub name: Option<&'static str>,
    /// Whether its value is something to install.
    pub adds: bool,
    /// Its name, where it names groups or extras of the project.
    pub group: Option<&'static str>,
    pub value: Value,
}

/// Where the value of a flag is.
#[derive(Clone, Copy)]
pub enum Value {
    /// In the same word, from this byte on: `--editable=.` or `-e.`. A flag that takes none, or
    /// that is not known, is not read as one with a value.
    Joined(usize),
    /// In the next word.
    Next,
    /// It takes none.
    None,
    /// The table does not know the flag, so perhaps in the next word.
    Unsure,
}

impl Flag {
    /// Whether `next`, the word after the flag, is its value.
    fn takes(&self, next: &Word) -> bool {
        matches!(self.value, Value::Next) && !next.text().starts_with('-')
    }
}

/// An argument of a rival's command.
pub enum Argument<'w, 'a> {
    Word(&'w Word<'a>),
    Flag {
        word: &'w Word<'a>,
        flag: Flag,
        /// The next word, where that is its value.
        value: Option<&'w Word<'a>>,
        /// Whether the flag can stand without that value. An equivalent may
        /// not read one there, so the pair is not carried over.
        is_optional: bool,
    },
}

/// The arguments of a rival's command: those before its subcommand, whose
/// last flag has no value after it, then those after it. `None` for a flag
/// that exempts the command, or could.
pub struct Arguments<'r, 'w, 'a> {
    rival: &'r Rival,
    pub before: &'w [Word<'a>],
    pub rest: &'w [Word<'a>],
}

impl<'w, 'a> Iterator for Arguments<'_, 'w, 'a> {
    type Item = Option<Argument<'w, 'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        let words = match self.before {
            [] => &mut self.rest,
            _ => &mut self.before,
        };
        let (word, after) = words.split_first()?;
        *words = after;
        let text = word.text();
        if !text.starts_with('-') {
            return Some(Some(Argument::Word(word)));
        }
        let Some(flag) = self.rival.flag(&text) else {
            return Some(None);
        };
        let is_optional = |next: &Word| {
            let optional = self.rival.program.optional;
            // What follows `--` is a word of its own.
            text != "--" && !matches!(flag.value, Value::Next) && optional(&text, &next.text())
        };
        let is_optional = after.first().is_some_and(is_optional);
        let value = after.first().filter(|next| is_optional || flag.takes(next));
        *words = &after[usize::from(value.is_some())..];
        Some(Some(Argument::Flag {
            word,
            flag,
            value,
            is_optional,
        }))
    }
}

/// What the arguments of a program ask for.
pub struct Asked<'w, 'a> {
    pub action: &'static Action,
    /// The subcommand, or the script that stands in its place.
    pub name: Cow<'a, str>,
    /// The flags before it, with their values.
    pub before: &'w [Word<'a>],
    /// The words after it.
    pub rest: &'w [Word<'a>],
}

impl Program {
    /// The version in `program`, a name that starts this one, where that says
    /// more than which major version: `3.12` for `python3.12`.
    pub fn version<'a>(&self, program: &'a str) -> Option<&'a str> {
        let mut starts = self.names.iter().filter_map(|name| name.first());
        let version = starts.find_map(|first| program.strip_prefix(first))?;
        let is_number = |part: &str| part.parse::<u16>().is_ok();
        (version.contains('.') && version.split('.').all(is_number)).then_some(version)
    }

    /// The words after the program's own, where `program` and `arguments`
    /// run it.
    pub fn arguments<'w, 'a>(
        &self,
        program: &str,
        arguments: &'w [Word<'a>],
    ) -> Option<&'w [Word<'a>]> {
        let plain = without_version(program);
        self.names.iter().find_map(|name| {
            let (first, rest) = name.split_first()?;
            let is_first = *first == program || *first == plain;
            let (own, after) = arguments.split_at_checked(rest.len())?;
            let is_own = own.iter().map(|word| word.raw).eq(rest.iter().copied());
            (is_first && is_own).then_some(after)
        })
    }
}

impl Rival {
    /// What the program does with `arguments`. `None` when the table has no
    /// entry for it.
    pub fn asked<'w, 'a>(&'static self, arguments: &'w [Word<'a>]) -> Option<Asked<'w, 'a>> {
        let mut commands = self.commands.iter();
        if let Some(Command { action, .. }) = commands.find(|command| command.names.is_empty()) {
            return Some(Asked {
                action,
                name: Cow::Borrowed(""),
                before: &[],
                rest: arguments,
            });
        }
        let (before, rest) = arguments.split_at(self.subcommand(arguments)?);
        let (name, rest) = match rest.split_first() {
            Some((name, rest)) => (name.text(), rest),
            None => (Cow::Borrowed(""), rest),
        };
        let has = |with: &[&str]| {
            let mut words = arguments.iter();
            with.is_empty() || words.any(|word| with.contains(&&*word.text()))
        };
        let is_plain =
            |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.' | '/' | '@');
        let is_script = || {
            name.starts_with(|c: char| c.is_ascii_alphanumeric())
                && name.len() <= 100
                && name.chars().all(is_plain)
                && !self.program.own.contains(&&*name)
        };
        let mut commands = self.commands.iter();
        let command = commands.find(|one| one.names.contains(&&*name) && has(one.with));
        let action = match command {
            Some(command) => &command.action,
            None => self.script.as_ref().filter(|_| is_script())?,
        };
        Some(Asked {
            action,
            name,
            before,
            rest,
        })
    }

    /// Where the subcommand is in `arguments`: at their end when they are all
    /// flags and values. `None` when a flag before it makes the command one
    /// that passes, or is not known: the word after it could be its value.
    fn subcommand(&self, arguments: &[Word]) -> Option<usize> {
        if arguments.iter().all(|word| word.text().starts_with('-')) {
            return Some(arguments.len());
        }
        let mut each = self.arguments(&[], arguments);
        loop {
            let at = arguments.len() - each.rest.len();
            match each.next() {
                Some(Some(Argument::Flag { flag, .. })) if flag.is_known => {}
                Some(Some(Argument::Word(_))) | None => return Some(at),
                _ => return None,
            }
        }
    }

    /// Goes over the arguments `before` the subcommand and the `rest`.
    pub fn arguments<'w, 'a>(
        &self,
        before: &'w [Word<'a>],
        rest: &'w [Word<'a>],
    ) -> Arguments<'_, 'w, 'a> {
        Arguments {
            rival: self,
            before,
            rest,
        }
    }

    /// Reads `word`, a flag as the command gets it: one that an equivalent
    /// has a flag for is known too. `None` as in [`Program::flag`].
    fn flag(&self, word: &str) -> Option<Flag> {
        let actions = || self.commands.iter().map(|command| &command.action);
        let has_equivalent = |name: &str| {
            let mut flags = actions()
                .chain(&self.script)
                .flat_map(|action| match action {
                    Action::Packages { bare, named } => [bare.as_slice(), named.as_slice()],
                    Action::Runs { instead, .. } => [*instead, &[]],
                })
                .flatten()
                .flat_map(|instead| instead.flags);
            flags.any(|(flag, _)| flag[1..] == *name)
        };
        self.program.flag(word, &has_equivalent)
    }
}

impl Program {
    /// Reads `word`, a flag as the command gets it. `is_known` says whether
    /// one is known besides those the program lists, by its name without its
    /// first `-`. `None` when it exempts the command or could: a variable in
    /// its name can make it any flag.
    fn flag(&self, word: &str, is_known: &dyn Fn(&str) -> bool) -> Option<Flag> {
        if word.starts_with("--") {
            let (name, joined) = match word.split_once('=') {
                Some((name, _)) => (name, Some(name.len() + 1)),
                None => (word, None),
            };
            return self.named(&name[1..], joined, is_known);
        }
        // Several short flags can stand in one word (`-Dg`). The first that
        // takes a value ends them: what follows in the word is the value.
        let mut last = Flag {
            is_known: word.len() > 1,
            name: None,
            adds: false,
            group: None,
            value: Value::None,
        };
        for (at, letter) in word.char_indices().skip(1) {
            if letter == '=' {
                break;
            }
            let end = at + letter.len_utf8();
            let was_known = last.is_known;
            last = self.named(&word[at..end], None, is_known)?;
            last.is_known &= was_known;
            let is_optional = || (self.optional)(&format!("-{letter}"), &word[end..]);
            if end < word.len() && (matches!(last.value, Value::Next) || is_optional()) {
                last.value = Value::Joined(end);
                break;
            }
        }
        Some(last)
    }

    /// The flag `name`, given without its first `-`, and where the value
    /// `joined` to it with a `=` starts. The rest is as in [`Program::flag`].
    fn named(
        &self,
        name: &str,
        joined: Option<usize>,
        is_known: &dyn Fn(&str) -> bool,
    ) -> Option<Flag> {
        let find = |flags: &'static [&'static str]| flags.iter().find(|flag| flag[1..] == *name);
        let is_in = |flags| find(flags).is_some();
        if name.contains(['$', '`']) || is_in(self.exempt) {
            return None;
        }
        let adds = is_in(self.adding);
        let takes_value = find(self.adding).or_else(|| find(self.with_value));
        let is_known = takes_value.is_some() || is_in(self.switches) || is_known(name);
        let value = if takes_value.is_some() {
            joined.map_or(Value::Next, Value::Joined)
        } else if joined.is_some() || name == "-" || is_known {
            // A value that a switch is given is none to carry over, and `--`
            // alone ends the flags.
            Value::None
        } else {
            Value::Unsure
        };
        let group = find(self.groups).copied();
        Some(Flag {
            is_known,
            name: takes_value.copied(),
            adds,
            group,
            value,
        })
    }
}

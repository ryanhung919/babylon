//! The rule table of command policy: the rivals of each declared manager,
//! and what to run instead of each of their commands.
//!
//! This file says how the table reads; the entries are in
//! `rules/javascript.rs`, `rules/python.rs` and `rules/tasks.rs`. A command
//! that is not in the table passes. Commands and flags are as the managers'
//! own help and documentation give them.

use std::borrow::Cow;

use crate::projects::PackageManager;
use crate::resolver::Word;

mod javascript;
mod python;
mod tasks;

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
    pub optional: fn(flag: &str, word: &str) -> bool,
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
    /// In the equivalent already.
    Fixed,
}

pub struct Equivalent {
    pub command: &'static str,
    /// Each flag of the rival that is known here, with the equivalent's own;
    /// empty where the equivalent needs none.
    flags: Flags,
    /// The one of its own flags that stands before each folder it is about,
    /// where the rival gives one for all of them.
    pub before_each: Option<&'static str>,
    /// Whether it is told the requirements file that declares pip, which the
    /// rival does not name.
    pub reads_requirements: bool,
    /// Whether a `--` must come before the arguments of a script.
    pub dashes: bool,
    /// Whether it takes one name only.
    pub takes_one: bool,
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
}

const fn to(command: &'static str, flags: Flags) -> Equivalent {
    Equivalent {
        command,
        flags,
        before_each: None,
        reads_requirements: false,
        dashes: false,
        takes_one: false,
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
pub struct Flag<'a> {
    /// Its name, where it is known to take a value.
    pub name: Option<&'static str>,
    /// Whether its value is something to install.
    pub adds: bool,
    /// Its name, where it names groups or extras of the project.
    pub group: Option<&'static str>,
    pub value: Value<'a>,
}

/// Where the value of a flag is.
#[derive(Clone, Copy)]
pub enum Value<'a> {
    /// In the same word: `--editable=.` or `-e.`. A flag that takes none, or
    /// that is not known, is not read as one with a value.
    Joined(&'a str),
    /// In the next word.
    Next,
    /// It takes none.
    None,
    /// The table does not know the flag, so perhaps in the next word.
    Unsure,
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
        let unversioned = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        self.names.iter().find_map(|name| {
            let (first, rest) = name.split_first()?;
            let is_first = *first == program || *first == unversioned;
            let (own, after) = arguments.split_at_checked(rest.len())?;
            let is_own = own.iter().map(|word| word.raw).eq(rest.iter().copied());
            (is_first && is_own).then_some(after)
        })
    }
}

impl Rival {
    /// What the program does with `arguments`: the action, the name of the
    /// subcommand and the words after it.
    pub fn action<'w, 'a>(
        &'static self,
        arguments: &'w [Word<'a>],
    ) -> Option<(&'static Action, Cow<'a, str>, &'w [Word<'a>])> {
        let is_flag = |word: &Word| word.text().starts_with('-');
        let (name, rest) = match arguments.split_first() {
            Some((first, rest)) if !is_flag(first) => (first.text(), rest),
            // A word after a flag could be its value or the subcommand.
            _ if arguments.iter().all(is_flag) => (Cow::Borrowed(""), arguments),
            _ => (Cow::Borrowed("-"), arguments),
        };
        let has = |with: &[&str]| {
            with.is_empty() || rest.iter().any(|word| with.contains(&&*word.text()))
        };
        for command in self.commands {
            if command.names.is_empty() {
                return Some((&command.action, Cow::Borrowed(""), arguments));
            }
            if command.names.contains(&&*name) && has(command.with) {
                return Some((&command.action, name, rest));
            }
        }
        let is_plain =
            |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.' | '/' | '@');
        let is_script = name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name.len() <= 100
            && name.chars().all(is_plain)
            && !self.program.own.contains(&&*name);
        let script = self.script.as_ref().filter(|_| is_script)?;
        Some((script, name, rest))
    }

    /// Reads `word`, a flag as the command gets it. `None` when it exempts
    /// the command or could: a variable in its name can make it any flag.
    pub fn flag<'a>(&self, word: &'a str) -> Option<Flag<'a>> {
        if word.starts_with("--") {
            let (name, joined) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (word, None),
            };
            return self.named(&name[1..], joined);
        }
        // Several short flags can stand in one word (`-Dg`). The first that
        // takes a value ends them: what follows in the word is the value.
        let mut last = Flag {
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
            let joined = Some(&word[end..]).filter(|rest| !rest.is_empty());
            last = self.named(&word[at..end], None)?;
            if let Some(joined) = joined {
                let is_optional = || (self.program.optional)(&format!("-{letter}"), joined);
                if matches!(last.value, Value::Next) || is_optional() {
                    last.value = Value::Joined(joined);
                    break;
                }
            }
        }
        Some(last)
    }

    /// The flag `name`, given without its first `-`, and the value `joined`
    /// to it with a `=`. `None` as in [`Rival::flag`].
    fn named<'a>(&self, name: &str, joined: Option<&'a str>) -> Option<Flag<'a>> {
        let program = self.program;
        let find = |flags: &'static [&'static str]| flags.iter().find(|flag| flag[1..] == *name);
        let is_in = |flags| find(flags).is_some();
        if name.contains(['$', '`']) || is_in(program.exempt) {
            return None;
        }
        let actions = self.commands.iter().map(|command| &command.action);
        let mut equivalents = actions
            .chain(&self.script)
            .flat_map(|action| match action {
                Action::Packages { bare, named } => [bare.as_slice(), named.as_slice()],
                Action::Runs { instead, .. } => [*instead, &[]],
            })
            .flatten()
            .flat_map(|instead| instead.flags);
        let adds = is_in(program.adding);
        let takes_value = find(program.adding).or_else(|| find(program.with_value));
        let value = if takes_value.is_some() {
            joined.map_or(Value::Next, Value::Joined)
        } else if joined.is_some()
            || name == "-"
            || is_in(program.switches)
            || equivalents.any(|(flag, _)| flag[1..] == *name)
        {
            // A value that a switch is given is none to carry over, and `--`
            // alone ends the flags.
            Value::None
        } else {
            Value::Unsure
        };
        let group = find(program.groups).copied();
        Some(Flag {
            name: takes_value.copied(),
            adds,
            group,
            value,
        })
    }
}

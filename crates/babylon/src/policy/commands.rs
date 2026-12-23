//! Which programs a shell command line runs, with what, and in which folder,
//! as far as command policy is sure of them.
//!
//! The program is found through the assignments in front of a command, `env`,
//! `command` and `time`. Where one of these is used in a way that is not
//! known here, the command is left out: it may run something else, or
//! nothing, as `command -v` does.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::resolver::{Command, Operator, Step, Steps, Word, steps, words};

mod folder;

use folder::Folders;
pub use folder::{Named, Start};

/// The commands that move the shell to another folder. `chdir` is zsh's
/// other name for `cd`.
const MOVES: [&str; 4] = ["cd", "pushd", "popd", "chdir"];

/// The commands that set the variables they name for the rest of the line.
const SETTERS: [&str; 4] = ["export", "declare", "typeset", "readonly"];

/// The variables that programs read their settings from, in any case: all
/// that start with a name that ends in `_`, or the one of that name. One can
/// send an install elsewhere or make it machine-wide.
const SETTINGS: [(&str, &[&str]); 17] = [
    ("npm_config_", &["npm", "pnpm", "pnpx", "pnx", "yarn"]),
    ("pnpm_config_", &["pnpm", "pnpx", "pnx"]),
    ("YARN_", &["yarn"]),
    ("PIP_", &["pip", "python"]),
    ("VIRTUALENV_", &["virtualenv", "python"]),
    ("UV_", &["uv", "uvx"]),
    ("POETRY_", &["poetry"]),
    // The environment that `uv pip` installs into.
    ("VIRTUAL_ENV", &["uv"]),
    ("CONDA_PREFIX", &["uv"]),
    ("MAKEFLAGS", &["make"]),
    ("MAKEFILES", &["make"]),
    // The environment whose programs come first in it is installed into.
    (
        "PATH",
        &["pip", "python", "virtualenv", "poetry", "uv", "uvx"],
    ),
    // Another repository.
    ("GIT_DIR", &["git"]),
    // Another file than the scope's own, by what `git_conduct` calls each
    // scope of `git config`.
    ("GIT_CONFIG", &["git config"]),
    ("GIT_CONFIG_SYSTEM", &["git config --system"]),
    ("GIT_CONFIG_GLOBAL", &["git config --global"]),
    ("HOME", &["git config --global"]),
];

/// One simple command.
pub struct Call<'a> {
    /// The command word as it is written. One that is quoted or expands is
    /// no program's name.
    pub program: &'a str,
    /// The folder it runs in, if that is known.
    pub folder: Option<Rc<Path>>,
    /// The names of the variables it sets: assignments in front of it or
    /// given to `env`, and what one of [`SETTERS`] names. One that holds a
    /// `$` or a backtick is not known until it runs.
    pub variables: Vec<Cow<'a, str>>,
    /// How many of them, the first ones, are in front of the program.
    in_front: usize,
    /// Which of [`SETTINGS`] the line set before it.
    exported: [bool; SETTINGS.len()],
    /// Whether something before it in the line could write.
    is_after_write: bool,
    words: Vec<Word<'a>>,
    /// Where its arguments start in `words`.
    arguments: usize,
}

impl<'a> Call<'a> {
    pub fn arguments(&self) -> &[Word<'a>] {
        &self.words[self.arguments..]
    }

    /// All of its words, with what stands in front of the program.
    pub fn words(&self) -> &[Word<'a>] {
        &self.words
    }

    /// The names of the variables it sets for its program alone.
    pub fn in_front(&self) -> &[Cow<'a, str>] {
        &self.variables[..self.in_front]
    }

    /// Whether the line sets a variable that the program reads a setting
    /// from: for this command, or for all that follow.
    pub fn is_configured(&self) -> bool {
        self.is_configured_for(without_version(self.program))
    }

    /// The same for another `program` than its own, as [`SETTINGS`] names it.
    pub fn is_configured_for(&self, program: &str) -> bool {
        let mut settings = SETTINGS.iter().zip(self.exported);
        settings.any(|((setting, programs), exported)| {
            programs.contains(&program) && (exported || is_set(setting, &self.variables))
        })
    }
}

/// `program` without the version in its name: `pip` for `pip3.12`.
pub fn without_version(program: &str) -> &str {
    program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
}

/// The commands of `line`, in order, up to the first thing that cannot be
/// read confidently or that clones or makes a repository: what is in that
/// can decide for the rest of the line. Without a `start` no folder is known,
/// and the disk is not looked at.
pub fn calls<'a>(line: &'a str, start: Option<Start<'a>>) -> Calls<'a> {
    Calls {
        start,
        steps: steps(line),
        folders: Folders::new(start),
        exported: [false; SETTINGS.len()],
        has_written: false,
        is_over: false,
        makes_folders: false,
    }
}

/// The same, with every folder known that `line` itself makes and enters: by
/// a literal `mkdir`, with or without `-p`, of a folder that is not there. It
/// ends with the first command after one that could put something in it. After
/// something that could write, a `mkdir -p` is not followed: it succeeds too
/// where that made the folder and filled it.
pub fn calls_in_new_folders<'a>(line: &'a str, start: Start<'a>) -> Calls<'a> {
    Calls {
        makes_folders: true,
        ..calls(line, Some(start))
    }
}

pub struct Calls<'a> {
    start: Option<Start<'a>>,
    steps: Steps<'a>,
    folders: Folders<'a>,
    /// Which of [`SETTINGS`] the line set so far, for all that follow.
    exported: [bool; SETTINGS.len()],
    /// Whether anything read so far could write.
    has_written: bool,
    /// Whether nothing after what was read is certain.
    is_over: bool,
    /// Whether a folder that the line makes is followed.
    makes_folders: bool,
}

impl<'a> Iterator for Calls<'a> {
    type Item = Call<'a>;

    fn next(&mut self) -> Option<Call<'a>> {
        while !self.is_over {
            let step = self.steps.next()?;
            let could_write = self.steps.may_have_written() || could_write(&step);
            if self.makes_folders {
                self.follow_new_folders(&step, could_write);
            }
            let is_after_write = self.has_written;
            self.has_written |= could_write;
            match step {
                Step::Operator(operator) => self.folders.operator(operator),
                Step::Reserved(word) => self.folders.reserved(word),
                Step::Unknown(_) => return None,
                Step::Command(command) => {
                    self.is_over |= clones(&command.words);
                    if let Some(call) = self.call(command.words, is_after_write) {
                        self.is_over |= self.makes_repository(&call);
                        return Some(call);
                    }
                }
            }
        }
        None
    }
}

impl<'a> Calls<'a> {
    /// The folder that `targets`, one after the other, lead to from `from`.
    pub fn moved(
        &mut self,
        from: Option<Rc<Path>>,
        targets: &[Option<Named<'a>>],
    ) -> Option<Rc<Path>> {
        targets.iter().fold(from, |from, target| {
            self.folders.entered(from.as_deref(), target.as_ref()?)
        })
    }

    /// The path that `word`, an argument of `call`, names from the folder
    /// `from`, whether or not anything is there. `None` when that is not
    /// sure, or when nothing is there yet and something before `call` may
    /// have made and filled it.
    pub fn path(&mut self, call: &Call<'a>, from: &Path, word: &Word<'a>) -> Option<PathBuf> {
        let named = Named::of(word)?;
        if call.is_after_write {
            self.folders.entered(Some(from), &named)?;
        }
        self.folders.path(Some(from), &named)
    }

    /// Notes the folders that `step` makes, and that nothing after it is
    /// certain when it could fill one. What runs beside the rest of the line
    /// may do so at any time.
    fn follow_new_folders(&mut self, step: &Step<'a>, could_write: bool) {
        match step {
            Step::Operator(Operator::Background) => self.is_over = true,
            Step::Command(Command { words }) => {
                if let [first, arguments @ ..] = &words[..]
                    && first.raw == "mkdir"
                {
                    self.folders.mkdir(arguments, self.has_written);
                }
            }
            _ => {}
        }
        self.is_over |= could_write && self.folders.has_new();
    }

    /// Whether `call` is a `git init` that may make another repository than
    /// the one that commands there are judged by.
    fn makes_repository(&mut self, call: &Call<'a>) -> bool {
        let ([subcommand, rest @ ..], Some(start)) = (call.arguments(), self.start) else {
            return false;
        };
        if call.program != "git" || subcommand.raw != "init" {
            return false;
        }
        let mut folder = call.folder.clone();
        let mut words = rest.iter();
        while let Some(word) = words.next() {
            match &*word.text() {
                "-b" | "--initial-branch" => drop(words.next()),
                flag if flag.starts_with('-') => {}
                _ => folder = self.moved(folder, &[Named::of(word)]),
            }
        }
        !folder.is_some_and(|folder| (start.is_top)(&folder))
    }

    /// The command of `words`, and what it does to the shell. `None` when it
    /// surely runs no program, or it is not sure which.
    fn call(&mut self, words: Vec<Word<'a>>, is_after_write: bool) -> Option<Call<'a>> {
        let mut front = Front::default();
        let program = front.read(&words);
        for name in &front.variables {
            self.folders.sets(name);
        }
        let from = self.folders.current();
        self.follow(&words);
        let at = program?;
        // Assignments with no command are kept, and `set -a` exports them.
        let is_kept = match words.get(at) {
            Some(program) => SETTERS.contains(&program.raw),
            None => front.variables.len() == words.len(),
        };
        if is_kept {
            for (exported, (setting, _)) in self.exported.iter_mut().zip(SETTINGS) {
                *exported |= is_set(setting, &front.variables);
            }
        }
        let program = words.get(at)?.raw;
        Some(Call {
            program,
            folder: self.moved(from, &front.folders),
            in_front: front.in_front.unwrap_or(front.variables.len()),
            variables: front.variables,
            exported: self.exported,
            is_after_write,
            words,
            arguments: at + 1,
        })
    }

    /// Follows the command of `words` into a loop it starts, and where it
    /// moves the shell. Any word
    /// that could says so: `builtin cd a` moves it too, and `command cd a`
    /// in bash alone.
    fn follow(&mut self, words: &[Word]) {
        let is_move = |word: &str| MOVES.contains(&word);
        if let [first, rest @ ..] = words
            && matches!(first.raw, "for" | "select")
        {
            self.folders.loops(rest);
        }
        match words {
            [first, arguments @ ..] if first.text() == "cd" => self.folders.cd(arguments),
            [first, code @ ..] if first.raw == "eval" => {
                let mut parts = code.iter().map(Word::text);
                if parts.any(|part| self::words(&part).any(|word| is_move(&word))) {
                    self.folders.lose();
                }
            }
            all if all.iter().any(|word| is_move(&word.text())) => self.folders.lose(),
            _ => {}
        }
    }
}

/// Whether `step` could put a file in a folder, apart from its redirections:
/// only `cd`, `mkdir` and `git init` surely put none, where no word of theirs
/// holds a substitution.
fn could_write(step: &Step) -> bool {
    let Step::Command(Command { words }) = step else {
        return false;
    };
    let writes_none = match &words[..] {
        [first, second, ..] if first.raw == "git" => second.raw == "init",
        [first, ..] => matches!(first.raw, "cd" | "mkdir"),
        [] => true,
    };
    !writes_none || words.iter().any(|word| word.expands)
}

/// What stands in front of a program in its command.
#[derive(Default)]
struct Front<'a> {
    variables: Vec<Cow<'a, str>>,
    /// How many of them come before those that one of [`SETTERS`] names.
    in_front: Option<usize>,
    /// Where `env -C` goes, in order; `None` for a folder that is not known.
    folders: Vec<Option<Named<'a>>>,
}

impl<'a> Front<'a> {
    /// Reads `words` up to the program and gives its position: their number
    /// when there is none. `None` when it is not sure what runs.
    fn read(&mut self, words: &[Word<'a>]) -> Option<usize> {
        let assigned = words.iter().map_while(|word| assigned(word.raw));
        self.variables.extend(assigned.map(Cow::Borrowed));
        let mut at = self.variables.len();
        while let Some(word) = words.get(at) {
            let rest = &words[at + 1..];
            at += 1 + match word.raw {
                "command" => switches(rest, &["-p", "--"])?,
                // Not the shell's own word here, but the program.
                "time" => switches(rest, &["-p", "-l", "-h"])?,
                "env" => self.env(rest)?,
                setter if SETTERS.contains(&setter) => {
                    self.in_front = Some(self.variables.len());
                    let names = rest.iter().map(name);
                    self.variables
                        .extend(names.filter(|name| !name.starts_with(['-', '+'])));
                    return Some(at);
                }
                _ => return Some(at),
            };
        }
        Some(at)
    }

    /// Reads the arguments of `env` up to the program, and says how many
    /// they are.
    fn env(&mut self, arguments: &[Word<'a>]) -> Option<usize> {
        let mut at = 0;
        let mut target = None;
        while let Some(word) = arguments.get(at) {
            let text = word.text();
            if !text.starts_with('-') {
                break;
            }
            at += 1;
            let (flag, joined) = match (&*text, text.split_once('=')) {
                ("--", _) => break,
                ("-" | "--ignore-environment", _) => continue,
                (long, Some((name, value))) if long.starts_with("--") => (name, Some(value)),
                (long, None) if long.starts_with("--") => (long, None),
                (bundle, _) => {
                    let rest = bundle[1..].trim_start_matches(['i', 'v']);
                    let Some(letter) = rest.chars().next() else {
                        continue;
                    };
                    let value = &rest[letter.len_utf8()..];
                    let flag = match letter {
                        'u' => "--unset",
                        'C' => "--chdir",
                        _ => return None,
                    };
                    (flag, (!value.is_empty()).then_some(value))
                }
            };
            let next = arguments.get(at);
            at += usize::from(joined.is_none());
            match (flag, joined) {
                ("--unset", _) => {}
                ("--chdir", Some(value)) => target = Some(Named::joined(word, value)),
                ("--chdir", None) => target = Some(Named::of(next?)),
                _ => return None,
            }
        }
        // Of several folders the last counts.
        self.folders.extend(target);
        let set = arguments.get(at..)?.iter();
        let set = set.take_while(|word| word.text().contains('=')).map(name);
        let count = self.variables.len();
        self.variables.extend(set);
        Some(at + self.variables.len() - count)
    }
}

/// Whether `words` clone a repository. Any words that could say so: those
/// of `sudo git -C a clone b` do too.
fn clones(words: &[Word]) -> bool {
    let mut texts = words.iter().map(Word::text);
    texts.any(|text| matches!(text.rsplit('/').next(), Some("git" | "gh")))
        && texts.any(|text| text == "clone")
}

/// Whether one of `variables` is `setting`, one of [`SETTINGS`], or could
/// be.
fn is_set(setting: &str, variables: &[Cow<str>]) -> bool {
    variables.iter().any(|name| {
        let compared = match setting.ends_with('_') {
            true => name.get(..setting.len()),
            false => Some(&**name),
        };
        !is_name(name) || compared.is_some_and(|name| name.eq_ignore_ascii_case(setting))
    })
}

/// How many of `arguments` are flags in front of a program. `None` when one
/// is not in `known`.
fn switches(arguments: &[Word], known: &[&str]) -> Option<usize> {
    let count = arguments
        .iter()
        .take_while(|word| word.text().starts_with('-'))
        .count();
    let mut flags = arguments[..count].iter();
    flags.all(|word| known.contains(&word.raw)).then_some(count)
}

/// The variable `raw` assigns in front of a command: `A=1`, `A+=1` or
/// `A[0]=1`.
fn assigned(raw: &str) -> Option<&str> {
    let (name, rest) = raw.split_at(raw.find(['=', '+', '['])?);
    let is_assignment = match rest.as_bytes() {
        [b'=', ..] | [b'+', b'=', ..] => true,
        [b'[', ..] => rest.contains("]=") || rest.contains("]+="),
        _ => false,
    };
    (is_assignment && is_name(name)).then_some(name)
}

/// The name in an argument `name=value` or `name`.
pub fn name<'a>(word: &Word<'a>) -> Cow<'a, str> {
    let end = |text: &str| text.find('=').unwrap_or(text.len());
    match word.text() {
        Cow::Borrowed(text) => Cow::Borrowed(&text[..end(text)]),
        Cow::Owned(text) => Cow::Owned(text[..end(&text)].to_string()),
    }
}

/// Whether `text` is a variable's name, with nothing in it to expand.
fn is_name(text: &str) -> bool {
    let is_in_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.chars().all(is_in_name) && text.starts_with(|c: char| !c.is_ascii_digit())
}

#[cfg(test)]
mod tests;

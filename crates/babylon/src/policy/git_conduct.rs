//! The Git conduct rules: the owner's rules on the Git identity, which hold
//! in every project and greenfield directory, whatever the repository
//! declares.
//!
//! A command that sets the identity some other way than these rules name
//! passes, as does all that is not certain.

use std::borrow::Cow;
use std::path::Path;
use std::rc::Rc;

use super::commands::{Call, Calls, Named, name};
use super::{JUDGED, fits, line_of};
use crate::resolver::Word;

/// The configuration keys that hold the identity.
const KEYS: [&str; 2] = ["user.name", "user.email"];

/// The variables that hold it instead of the configuration.
const VARIABLES: [&str; 4] = [
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
];

/// Git's own flags, in front of the subcommand, that take a value: the next
/// word, or joined by a `=`. `-c`, `-C` and `--git-dir` are read apart.
const VALUED: [&str; 4] = [
    "--work-tree",
    "--namespace",
    "--config-env",
    "--attr-source",
];

/// Those that take none.
const SWITCHES: [&str; 13] = [
    "-p",
    "--paginate",
    "-P",
    "--no-pager",
    "--bare",
    "--no-replace-objects",
    "--no-lazy-fetch",
    "--no-optional-locks",
    "--no-advice",
    "--literal-pathspecs",
    "--glob-pathspecs",
    "--noglob-pathspecs",
    "--icase-pathspecs",
];

/// The flags of `git config` that take a value and leave a write a write.
const CONFIG_VALUED: [&str; 4] = ["--type", "-t", "--value", "--comment"];

/// Those that take none. `--global` and `--system` are read apart.
const CONFIG_SWITCHES: [&str; 15] = [
    "--local",
    "--worktree",
    "--bool",
    "--int",
    "--bool-or-int",
    "--bool-or-str",
    "--path",
    "--expiry-date",
    "--no-type",
    "-z",
    "--null",
    "--includes",
    "--no-includes",
    "--all",
    "--fixed-value",
];

/// The long flags of `git commit` that take the next word as their value.
/// Git reads one that is cut short too.
const COMMIT_VALUED: [&str; 14] = [
    "--author",
    "--message",
    "--file",
    "--date",
    "--template",
    "--trailer",
    "--cleanup",
    "--fixup",
    "--squash",
    "--reuse-message",
    "--reedit-message",
    "--unified",
    "--inter-hunk-context",
    "--pathspec-from-file",
];

/// What one line has to have removed.
#[derive(Default)]
pub struct Removals {
    /// The folders asked about so far, and whether the rules hold there.
    known: Vec<(Rc<Path>, bool)>,
    clauses: Vec<String>,
}

/// Whether `call` breaks one of the rules, if it is where they hold.
pub fn is_broken_by(call: &Call) -> bool {
    breach(call).is_some()
}

impl Removals {
    /// Judges `call`, which `calls` gave.
    pub fn judge<'a>(
        &mut self,
        call: &Call<'a>,
        calls: &mut Calls<'a>,
        is_policed: impl FnOnce(&Path) -> bool,
    ) {
        let Some(breach) = breach(call) else {
            return;
        };
        let Some(folder) = calls.moved(call.folder.clone(), &breach.folders) else {
            return;
        };
        let is_here = |(at, _): &&_| *at == folder;
        let holds = match self.known.iter().find(is_here) {
            Some((_, holds)) => *holds,
            None if self.known.len() == JUDGED => false,
            None => {
                let holds = is_policed(&folder);
                self.known.push((folder, holds));
                holds
            }
        };
        if holds {
            let clause = breach.clause(call);
            if !self.clauses.contains(&clause) {
                self.clauses.push(clause);
            }
        }
    }

    /// How many commands it names.
    pub fn len(&self) -> usize {
        self.clauses.len()
    }

    /// All of it with the rule, for a refusal. `None` when there is nothing.
    pub fn clause(self) -> Option<String> {
        (!self.clauses.is_empty()).then(|| {
            format!(
                "{} (commits are made under the identity the owner configured)",
                self.clauses.join("; ")
            )
        })
    }
}

/// How one command breaks the rules.
struct Breach<'a> {
    /// The folders that lead from where the command runs to where Git works.
    folders: Vec<Option<Named<'a>>>,
    /// The parts of the command that break one.
    parts: Vec<String>,
    /// The key that the command writes: then all of it breaks the rule.
    writes: Option<&'static str>,
    /// What the command is called without its arguments.
    short: &'static str,
}

impl Breach<'_> {
    /// What to remove of `call`.
    fn clause(&self, call: &Call) -> String {
        let [first, rest @ ..] = call.words() else {
            return String::new();
        };
        let written = line_of(first.raw, rest.iter().map(|word| word.raw));
        let written = fits(&written).then(|| format!("`{written}`"));
        if let Some(key) = self.writes {
            let short = || format!("the `git config` that writes `{key}`");
            return format!("remove {}", written.unwrap_or_else(short));
        }
        let parts = match self.parts.split_last() {
            Some((last, others)) if !others.is_empty() => {
                format!("{} and {last}", others.join(", "))
            }
            _ => self.parts.concat(),
        };
        let written = written.as_deref().unwrap_or(self.short);
        format!("remove {parts} from {written}")
    }
}

/// How `call` breaks the rules, if it is in a folder where they hold. `None`
/// when it does not, or that is not certain. The disk is not looked at.
fn breach<'a>(call: &Call<'a>) -> Option<Breach<'a>> {
    let is_git = call.program == "git";
    if !is_git && call.variables.is_empty() {
        return None;
    }
    let exported = exported(call);
    let is_set = |name: &&str| {
        let is_it = |set: &Cow<str>| set == name;
        call.in_front().iter().any(is_it) || exported.iter().any(is_it)
    };
    let set = VARIABLES.into_iter().filter(is_set);
    let mut breach = Breach {
        folders: Vec::new(),
        parts: set.map(|name| format!("`{name}`")).collect(),
        writes: None,
        short: "the command",
    };
    if is_git {
        let git = Git::read(call.arguments())?;
        let settings = git.settings.iter().map(|key| format!("`-c {key}`"));
        breach.parts.extend(settings);
        breach.short = "`git`";
        match &*git.subcommand {
            "config" => breach.writes = written_key(git.arguments, call),
            "commit" => {
                breach.short = "`git commit`";
                if names_author(git.arguments) {
                    breach.parts.push("`--author`".to_string());
                }
            }
            _ => {}
        }
        breach.folders = git.folders;
    }
    let is_broken = breach.writes.is_some() || !breach.parts.is_empty();
    // Git may work in another repository then.
    let is_elsewhere = || call.is_configured_for("git");
    (is_broken && !is_elsewhere()).then_some(breach)
}

/// The variables that `call` exports with a value, when it is an `export`
/// with no flag: `-n` ends an export.
fn exported<'a>(call: &Call<'a>) -> Vec<Cow<'a, str>> {
    let arguments = match call.arguments() {
        [first, rest @ ..] if first.raw == "--" => rest,
        all => all,
    };
    let has_flag = arguments.iter().any(|word| word.text().starts_with('-'));
    if call.program != "export" || has_flag {
        return Vec::new();
    }
    let given = arguments.iter().filter(|word| word.text().contains('='));
    given.map(name).collect()
}

/// `git` with its own flags read.
struct Git<'w, 'a> {
    /// Where they send it, in order.
    folders: Vec<Option<Named<'a>>>,
    /// The keys of the identity that `-c` sets.
    settings: Vec<&'static str>,
    subcommand: Cow<'a, str>,
    arguments: &'w [Word<'a>],
}

impl<'w, 'a> Git<'w, 'a> {
    /// `None` when a flag is not known here, or there is no subcommand.
    fn read(arguments: &'w [Word<'a>]) -> Option<Git<'w, 'a>> {
        let mut folders = Vec::new();
        let mut settings = Vec::new();
        // Read from the folder that every `-C` together leads to.
        let mut repository = None;
        let mut words = arguments.iter();
        loop {
            let word = words.next()?;
            let text = word.text();
            if !text.starts_with('-') {
                folders.extend(repository);
                return Some(Git {
                    folders,
                    settings,
                    subcommand: text,
                    arguments: words.as_slice(),
                });
            }
            let (flag, joined) = split(&text);
            match (flag, joined) {
                ("-c", None) => {
                    let setting = words.next()?.text();
                    let key = setting.split_once('=').and_then(|(key, _)| identity(key));
                    let key = key.filter(|key| !settings.contains(key));
                    settings.extend(key);
                }
                ("-C", None) => folders.push(Named::of(words.next()?)),
                ("--git-dir", None) => repository = Some(Named::of(words.next()?)),
                ("--git-dir", Some(value)) => repository = Some(Named::joined(word, value)),
                (flag, None) if SWITCHES.contains(&flag) => {}
                (flag, None) if VALUED.contains(&flag) => drop(words.next()?),
                (flag, Some(_)) if VALUED.contains(&flag) || flag == "--exec-path" => {}
                _ => return None,
            }
        }
    }
}

/// `text`, a flag, with the value that a `=` joins to it.
fn split(text: &str) -> (&str, Option<&str>) {
    match text.split_once('=') {
        Some((flag, value)) => (flag, Some(value)),
        None => (text, None),
    }
}

/// The key of the identity that `text` names. Git reads a section and a key
/// in any case.
fn identity(text: &str) -> Option<&'static str> {
    KEYS.into_iter().find(|key| key.eq_ignore_ascii_case(text))
}

/// The key of the identity that `git config` with `arguments` writes, in the
/// configuration of the repository, the owner or the machine. `None` when it
/// reads one, writes to another file, or that is not certain.
fn written_key(arguments: &[Word], call: &Call) -> Option<&'static str> {
    // How many words, the key with it, make it a write.
    let mut needed = 2;
    // The older form says what to do with a flag, or not at all.
    let (is_older, mut words) = match arguments {
        [first, rest @ ..] if first.raw == "set" => (false, rest.iter()),
        [first, rest @ ..] if first.raw == "unset" => {
            needed = 1;
            (false, rest.iter())
        }
        all => (true, all.iter()),
    };
    let mut scope = "git config";
    let key = loop {
        let word = words.next()?;
        let text = word.text();
        if !text.starts_with('-') {
            break text;
        }
        match split(&text) {
            ("--", None) => break words.next()?.text(),
            ("--global", None) => scope = "git config --global",
            ("--system", None) => scope = "git config --system",
            ("--append", None) if !is_older => {}
            ("--add" | "--replace-all", None) if is_older => needed = 2,
            ("--unset" | "--unset-all", None) if is_older => needed = 1,
            (flag, None) if CONFIG_SWITCHES.contains(&flag) => {}
            (flag, None) if CONFIG_VALUED.contains(&flag) => drop(words.next()?),
            (flag, Some(_)) if CONFIG_VALUED.contains(&flag) => {}
            _ => return None,
        }
    };
    // Git reads no flag after the key.
    let is_write = 1 + words.len() >= needed;
    let key = identity(&key).filter(|_| is_write)?;
    (!call.is_configured_for(scope)).then_some(key)
}

/// Whether `git commit` with `arguments` names an author.
fn names_author(arguments: &[Word]) -> bool {
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let text = word.text();
        if text == "--" {
            return false;
        }
        if text.starts_with("--") {
            match split(&text) {
                ("--author", Some(_)) => return true,
                ("--author", None) => return words.next().is_some(),
                (flag, None) if COMMIT_VALUED.iter().any(|known| known.starts_with(flag)) => {
                    words.next();
                }
                _ => {}
            }
        } else if let Some(bundle) = text.strip_prefix('-') {
            // The rest of the word is the value of the first that takes one,
            // and only `-S` and `-u` do without.
            let takes = |c| matches!(c, 'm' | 'F' | 'C' | 'c' | 't' | 'U' | 'S' | 'u');
            let value = bundle.split_once(takes).map(|(_, value)| value);
            if value == Some("") && !bundle.ends_with(['S', 'u']) {
                words.next();
            }
        }
    }
    false
}

#[cfg(test)]
mod tests;

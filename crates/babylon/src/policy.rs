//! Command policy (ADR 0012): refuses a package-manager command that
//! contradicts the manager declared where it runs, and names the command to
//! run instead.
//!
//! Which commands a line runs is read in `policy/commands.rs`, and which of
//! them are rivals is the table in `policy/rules.rs`. A false refusal stops
//! legitimate work, so whatever is not certain passes.

use std::borrow::Cow;
use std::path::Path;
use std::rc::Rc;
use std::{iter, mem};

use crate::projects::{Declared, Ecosystem};
use crate::resolver::Word;

mod commands;
mod rules;

pub use commands::Start;
use commands::{Call, calls};
use rules::{Command, Equivalent, Flag, RIVALS, Rival, Value};

/// The most commands one refusal names. A line that holds more is refused
/// for the others once these are put right.
const NAMED: usize = 10;

/// The longest command written out, in bytes. A longer one is named without
/// its arguments.
const LONGEST: usize = 500;

/// The most folders and ecosystems one line is judged by. A command in one
/// more passes.
const JUDGED: usize = 40;

/// Why the shell command `line` is refused, in one line, or `None` when it
/// is not. `declared` says which manager is declared in a folder. It is asked
/// once for each folder and ecosystem. The disk is looked at only when the
/// line holds a command that some manager would refuse.
pub fn refusal(
    line: &str,
    start: Start,
    mut declared: impl FnMut(&Path, Ecosystem) -> Option<Declared>,
) -> Option<String> {
    let is_rival = |call: Call| {
        let mut rivals = RIVALS.iter().filter(|rival| rival.program == call.program);
        rivals.any(|rival| equivalent(rival, call.arguments()).is_some())
    };
    if !calls(line, None).any(is_rival) {
        return None;
    }
    let mut known: Vec<(Rc<Path>, Ecosystem, Option<Declared>)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for call in calls(line, Some(start)) {
        let Some(folder) = call.folder.as_ref().filter(|_| !call.is_configured()) else {
            continue;
        };
        let rivals = RIVALS.iter().filter(|rival| rival.program == call.program);
        for rival in rivals {
            let Some((written, instead)) = equivalent(rival, call.arguments()) else {
                continue;
            };
            let ecosystem = rival.declared.ecosystem();
            let is_here = |(at, one, _): &_| at == folder && *one == ecosystem;
            let at = known.iter().position(is_here).unwrap_or(known.len());
            if at == JUDGED {
                continue;
            }
            if at == known.len() {
                known.push((folder.clone(), ecosystem, declared(folder, ecosystem)));
            }
            let Some(there) = &known[at].2 else {
                continue;
            };
            if there.manager != rival.declared {
                continue;
            }
            let clause = format!(
                "run {instead}, not `{written}` ({} is declared here by {})",
                there.manager.name(),
                there.evidence
            );
            if !refused.contains(&clause) {
                refused.push(clause);
            }
        }
        if refused.len() >= NAMED {
            break;
        }
    }
    (!refused.is_empty()).then(|| {
        format!(
            "Babylon refused this command and nothing in it ran: {}.",
            refused.join("; ")
        )
    })
}

/// The command `rival` runs with `arguments`, as it is written, and the
/// command to run instead, in backticks. `None` when it is no command the
/// table has an equivalent for, or not one to refuse.
fn equivalent(rival: &Rival, arguments: &[Word]) -> Option<(String, String)> {
    let (name, arguments) = arguments.split_first()?;
    let name = name.text();
    let command = rival.command(&name)?;
    let instead = translated(rival, command, arguments)?;
    let written = written(
        &format!("{} {name}", rival.program),
        arguments.iter().map(|word| word.raw),
    );
    Some((written, instead))
}

/// What to run instead of `command` with `arguments`, each command in
/// backticks. Two are named where one cannot say all of it, or where the
/// table cannot tell which is meant. `None` when it is not to be refused.
fn translated(rival: &Rival, command: &Command, arguments: &[Word]) -> Option<String> {
    let request = read(rival, arguments)?;
    let bare = said(&command.bare, &request.parts, false);
    let may_add = request.adds || request.may_add;
    let Some(adding) = command.adding.as_ref().filter(|_| may_add) else {
        return Some(format!("`{bare}`"));
    };
    if request.names_manager && !request.names_other {
        // How a missing manager is installed.
        return None;
    }
    let adding = said(adding, &request.parts, true);
    let mut parts = request.parts.iter();
    let has_extras = parts.any(|part| matches!(part, Part::Extras(_)));
    Some(match (request.adds, has_extras) {
        (true, false) => format!("`{adding}`"),
        (true, true) => format!("`{bare}` and `{adding}`"),
        (false, _) => format!("`{bare}` or `{adding}`"),
    })
}

/// What the arguments of a rival's command ask for.
#[derive(Default)]
struct Request<'a> {
    parts: Vec<Part<'a>>,
    /// Whether something is to be added to the project.
    adds: bool,
    /// Whether that is so if a word is not the value of the flag before it.
    may_add: bool,
    /// Whether the declared manager itself is to be installed.
    names_manager: bool,
    /// Whether anything else is.
    names_other: bool,
}

/// An argument, as the equivalents need it.
enum Part<'a> {
    Flag {
        text: Cow<'a, str>,
        /// The next word, where that is its value.
        value: Option<&'a str>,
        /// Whether the value is something to install.
        adds: bool,
    },
    Package(&'a str),
    /// The flags that name the extras of the project's own folder.
    Extras(String),
    /// What no equivalent is known for.
    Unknown,
}

/// Reads `arguments`. `None` when a flag says that the command does not
/// install into the project.
fn read<'a>(rival: &Rival, arguments: &[Word<'a>]) -> Option<Request<'a>> {
    let mut request = Request::default();
    let mut is_unsure = false;
    let mut words = arguments.iter().peekable();
    while let Some(word) = words.next() {
        let text = word.text();
        let may_be_value = mem::take(&mut is_unsure);
        if !text.starts_with('-') {
            if let Some(extras) = own_folder(&text, rival.extra) {
                request.install_folder(extras);
                continue;
            }
            let is_manager = is_package(&text, rival.declared.name());
            request.names_manager |= is_manager;
            request.names_other |= !is_manager;
            request.adds |= !may_be_value;
            request.may_add |= may_be_value;
            request.parts.push(Part::Package(word.raw));
            continue;
        }
        let Flag { adds, value } = rival.flag(&text)?;
        let is_switch = matches!(value, Value::None | Value::Unsure);
        let is_boolean = |next: &&Word| matches!(&*next.text(), "true" | "false");
        if is_switch && text.starts_with("--") && words.next_if(is_boolean).is_some() {
            // npm reads the value of a switch from the next word and pnpm
            // does not, so the pair is not carried over.
            request.parts.push(Part::Unknown);
            continue;
        }
        is_unsure = matches!(value, Value::Unsure);
        let is_next = matches!(value, Value::Next);
        let next = words.next_if(|next| is_next && !next.text().starts_with('-'));
        if adds {
            let target = match value {
                Value::Joined(target) => Some(Cow::Borrowed(target)),
                _ => next.map(Word::text),
            };
            if let Some(extras) = target.and_then(|target| own_folder(&target, rival.extra)) {
                request.install_folder(extras);
                continue;
            }
            request.adds = true;
            request.names_other = true;
        }
        let value = next.map(|next| next.raw);
        request.parts.push(Part::Flag { text, value, adds });
    }
    Some(request)
}

impl Request<'_> {
    /// Notes that the project's own folder is to be installed, with the
    /// flags that name its `extras`.
    fn install_folder(&mut self, extras: String) {
        self.names_other = true;
        if !extras.is_empty() {
            self.parts.push(Part::Extras(extras));
        }
    }
}

/// `instead` with what `parts` give it: the packages when it is `adding`
/// some, else the extras. When a flag has no known equivalent only the
/// extras are left, since the project's environment loses one that is not
/// named.
fn said(instead: &Equivalent, parts: &[Part], adding: bool) -> String {
    let mut extras = Vec::new();
    let mut words = Vec::new();
    let mut is_known = true;
    for part in parts {
        match part {
            Part::Extras(flags) if !adding => {
                extras.push(flags.as_str());
                words.push(flags.as_str());
            }
            Part::Package(package) if adding => words.push(package),
            Part::Flag { text, value, adds } if adding || !adds => {
                let known = instead.flags.iter().find(|(name, _)| name == text);
                is_known &= known.is_some();
                let flag = known.map_or("", |(_, flag)| flag);
                words.extend((!flag.is_empty()).then_some(flag));
                words.extend(value);
            }
            Part::Unknown => is_known = false,
            Part::Extras(_) | Part::Package(_) | Part::Flag { .. } => {}
        }
    }
    let words = if is_known { words } else { extras };
    written(instead.command, words.into_iter())
}

/// When `target` is the folder the command runs in, `.` or with extras
/// `.[dev,test]`: a flag for each extra, named with `extra`. The project's
/// own dependencies are installed then, and none is added.
fn own_folder(target: &str, extra: Option<&str>) -> Option<String> {
    let rest = target.strip_prefix('.')?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    if rest.is_empty() {
        return Some(String::new());
    }
    let extra = extra?;
    let names = rest.strip_prefix('[')?;
    let mut flags = Vec::new();
    for name in names.strip_suffix(']').unwrap_or("?").split(',') {
        let name = name.trim();
        let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '$');
        if !name.chars().all(is_plain) {
            // Not readable: the flag without a name says that one is needed.
            return Some(extra.to_string());
        }
        if !name.is_empty() {
            flags.push(format!("{extra} {name}"));
        }
    }
    Some(flags.join(" "))
}

/// Whether `target` is the package `name`, with or without a version or
/// extras: `uv`, `uv==0.5` or `uv[extra]`, and not `uv-tool`.
fn is_package(target: &str, name: &str) -> bool {
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
    target
        .strip_prefix(name)
        .is_some_and(|rest| !rest.starts_with(in_name))
}

/// `command` with `arguments`, or alone when that is too long or does not
/// fit in one line.
fn written<'a>(command: &'a str, arguments: impl Iterator<Item = &'a str>) -> String {
    let words: Vec<_> = iter::once(command).chain(arguments).collect();
    let line = words.join(" ");
    if line.len() > LONGEST || line.contains(char::is_control) {
        return command.to_string();
    }
    line
}

#[cfg(test)]
mod tests;

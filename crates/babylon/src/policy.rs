//! Command policy (ADR 0012): refuses a package-manager command that
//! contradicts the manager declared where it runs, and names the command to
//! run instead.
//!
//! Which commands a line runs is read in `policy/commands.rs`, and which of
//! them are rivals is the table in `policy/rules.rs`; how the arguments of
//! one become those of its equivalent is here. A false refusal stops
//! legitimate work, so whatever is not certain passes.

use std::borrow::Cow;
use std::mem;

use crate::projects::{Declared, Ecosystem};
use crate::resolver::Word;

mod commands;
mod rules;

use commands::calls;
use rules::{Action, After, Equivalent, Flag, Name, OWN_EXTRAS, Rival, Script, Value, rivals};

/// The most commands one refusal names. A line that holds more is refused
/// for the others once these are put right.
const NAMED: usize = 10;

/// The longest command written out, in bytes. A longer one is named without
/// its arguments.
const LONGEST: usize = 500;

/// Why the shell command `line` is refused, in one line, or `None` when it
/// is not. `declared` says which manager is declared where the line runs. It
/// is asked once for each ecosystem, and only when the line holds a command
/// that some manager there would refuse.
pub fn refusal(
    line: &str,
    mut declared: impl FnMut(Ecosystem) -> Option<Declared>,
) -> Option<String> {
    let mut known: Vec<(Ecosystem, Option<Declared>)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for call in calls(line) {
        for rival in rivals() {
            let arguments = rival.program.arguments(call.program, call.arguments());
            let Some(arguments) = arguments else {
                continue;
            };
            let Some((name, rest, instead)) = equivalent(rival, arguments) else {
                continue;
            };
            let ecosystem = rival.declared.ecosystem();
            let at = known.iter().position(|(one, _)| *one == ecosystem);
            let at = at.unwrap_or_else(|| {
                known.push((ecosystem, declared(ecosystem)));
                known.len() - 1
            });
            let Some(there) = &known[at].1 else {
                continue;
            };
            if there.manager != rival.declared {
                continue;
            }
            // The program's own words, such as `python -m pip`.
            let own = call.arguments().len() - arguments.len();
            let own = call.arguments()[..own].iter().map(|word| word.raw);
            let mut command = call.program.to_string();
            for word in own.chain(Some(&*name).filter(|name| !name.is_empty())) {
                command.push(' ');
                command.push_str(word);
            }
            let written = written(&command, rest.iter().map(|word| word.raw));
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

/// Reads what `rival` does with `arguments`: the name of the subcommand, the
/// words after it, and what to run instead, each command in backticks.
/// `None` when it is no command the table has an equivalent for, or not one
/// to refuse.
fn equivalent<'w, 'a>(
    rival: &'static Rival,
    arguments: &'w [Word<'a>],
) -> Option<(Cow<'a, str>, &'w [Word<'a>], String)> {
    let (action, name, rest) = rival.action(arguments)?;
    let instead = match action {
        Action::Packages { bare, named } => packages(rival, bare.as_ref(), named.as_ref(), rest)?,
        Action::Runs { script, instead } => run(rival, *script, instead, &name, rest)?,
    };
    Some((name, rest, instead))
}

/// What to run instead of a command that works on packages: `bare` with
/// none named, `named` with some. Both are given where one cannot say all of
/// it, or where the table cannot tell which is meant.
fn packages(
    rival: &Rival,
    bare: Option<&Equivalent>,
    named: Option<&Equivalent>,
    arguments: &[Word],
) -> Option<String> {
    let request = read(rival, arguments)?;
    let Some(named) = named.filter(|_| request.adds || request.may_add) else {
        return Some(format!("`{}`", said(bare?, &request.parts, false)));
    };
    if request.names_manager && !request.names_other {
        // How a missing manager is installed.
        return None;
    }
    let adding = said(named, &request.parts, true);
    let Some(bare) = bare else {
        return Some(format!("`{adding}`"));
    };
    // Groups and extras that only the bare equivalent takes.
    let mut parts = request.parts.iter();
    let loses_groups = parts.any(|part| match part {
        Part::Groups { flag, .. } => named.flag(flag).is_none() && bare.flag(flag).is_some(),
        _ => false,
    });
    let bare = said(bare, &request.parts, false);
    Some(match (request.adds, loses_groups) {
        (true, false) => format!("`{adding}`"),
        (true, true) => format!("`{bare}` and `{adding}`"),
        (false, _) if bare == adding => format!("`{bare}`"),
        (false, _) => format!("`{bare}` or `{adding}`"),
    })
}

/// What to run instead of a command that runs a script or a tool: any of
/// `instead`. `name` is the subcommand and `words` what follows it. `None`
/// when nothing certain is run, or the declared manager is.
fn run(
    rival: &Rival,
    script: Script,
    instead: &[Equivalent],
    name: &str,
    words: &[Word],
) -> Option<String> {
    let mut words = words.iter().peekable();
    let mut flags: Vec<(Cow<str>, Option<&str>)> = Vec::new();
    let mut tool: Option<&Word> = None;
    let mut arguments: Vec<&str> = Vec::new();
    let mut is_known = true;
    let mut is_unsure = false;
    loop {
        let has_tool = tool.is_some() || script != Script::Next;
        if has_tool && rival.program.after != After::Flags {
            let drops_dashes = rival.program.after == After::Dashes;
            words.next_if(|word| drops_dashes && word.raw == "--");
            arguments.extend(words.map(|word| word.raw));
            break;
        }
        let Some(word) = words.next() else {
            break;
        };
        let text = word.text();
        if text == "--" {
            if !has_tool {
                tool = words.next();
            }
            arguments.extend(words.map(|word| word.raw));
            break;
        }
        if text.starts_with('-') {
            let Flag { value, .. } = rival.flag(&text)?;
            is_unsure = matches!(value, Value::Unsure);
            let is_next = matches!(value, Value::Next);
            let is_optional = |next: &&Word| (rival.program.optional)(&text, &next.text());
            is_known &= is_next || words.next_if(is_optional).is_none();
            let next = words.next_if(|next| is_next && !next.text().starts_with('-'));
            let value = next.map(|next| next.raw);
            flags.push((text, value));
        } else if mem::take(&mut is_unsure) {
            // Perhaps the value of the flag before it.
            is_known = false;
        } else if has_tool {
            arguments.push(word.raw);
        } else {
            tool = Some(word);
        }
    }
    let mut prefix = None;
    if script == Script::Next {
        let text = tool?.text();
        if is_package(&text, rival.declared.name()) {
            return None;
        }
        match (rival.program.name)(&text) {
            Name::Plain => {}
            Name::PythonFile => prefix = Some("python"),
            Name::Foreign | Name::Elsewhere => is_known = false,
        }
    }
    let either = instead.iter().map(|one| {
        let command = match script {
            Script::Itself => format!("{} {name}", one.command),
            Script::Next | Script::Fixed => one.command.to_string(),
        };
        let own: Option<Vec<_>> = flags
            .iter()
            .map(|(flag, value)| Some((one.flag(flag)?, *value)))
            .collect();
        let Some(own) = own.filter(|_| is_known) else {
            return format!("`{command}`");
        };
        let own = own.into_iter().filter(|(flag, _)| !flag.is_empty());
        let mut words: Vec<_> = own.flat_map(|(flag, value)| [Some(flag), value]).collect();
        let dashes = one.dashes && !arguments.is_empty();
        words.extend([prefix, tool.map(|tool| tool.raw), dashes.then_some("--")]);
        let words = words.into_iter().flatten();
        format!(
            "`{}`",
            written(&command, words.chain(arguments.iter().copied()))
        )
    });
    let either = either.collect::<Vec<_>>().join(" or ");
    (!either.is_empty()).then_some(either)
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
    /// Groups or extras of the project, and the rival's flag for them.
    Groups {
        flag: &'static str,
        /// `None` when they cannot be read.
        names: Option<Vec<String>>,
    },
    /// What no equivalent is known for.
    Unknown,
}

/// Reads `arguments`. `None` when one says that the command does not change
/// the project.
fn read<'a>(rival: &Rival, arguments: &[Word<'a>]) -> Option<Request<'a>> {
    let program = rival.program;
    let mut request = Request::default();
    let mut is_unsure = false;
    let mut words = arguments.iter().peekable();
    while let Some(word) = words.next() {
        let text = word.text();
        let may_be_value = mem::take(&mut is_unsure);
        if !text.starts_with('-') {
            if program.names_only && text.contains('=') {
                continue;
            }
            if let Some(extras) = own_folder(&text) {
                request.install_folder(extras);
                continue;
            }
            match (program.name)(&text) {
                Name::Plain | Name::PythonFile => {}
                Name::Foreign => request.parts.push(Part::Unknown),
                Name::Elsewhere => return None,
            }
            let is_manager = is_package(&text, rival.declared.name())
                || program.tools.iter().any(|name| is_package(&text, name));
            request.names_manager |= is_manager;
            request.names_other |= !is_manager;
            request.adds |= !may_be_value;
            request.may_add |= may_be_value;
            request.parts.push(Part::Package(word.raw));
            continue;
        }
        let Flag { adds, group, value } = rival.flag(&text)?;
        let is_next = matches!(value, Value::Next);
        let is_optional = |next: &&Word| (program.optional)(&text, &next.text());
        if !is_next && words.next_if(is_optional).is_some() {
            // The equivalent may not read a value there, so the pair is not
            // carried over.
            request.unknown_unless(program.names_only);
            continue;
        }
        is_unsure = matches!(value, Value::Unsure);
        let next = words.next_if(|next| is_next && !next.text().starts_with('-'));
        if program.names_only {
            continue;
        }
        let target = match value {
            Value::Joined(target) => Some(Cow::Borrowed(target)),
            _ => next.map(Word::text),
        };
        if let Some(flag) = group {
            request.names_other = true;
            let names = target.map_or(Some(Vec::new()), |target| group_names(&target));
            request.parts.push(Part::Groups { flag, names });
            continue;
        }
        if adds {
            if let Some(extras) = target.and_then(|target| own_folder(&target)) {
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
    /// `extras` it names, if it names any.
    fn install_folder(&mut self, extras: Extras) {
        self.names_other = true;
        let names = match extras {
            Extras::None => return,
            Extras::Named(names) => Some(names),
            Extras::Unreadable => None,
        };
        let flag = OWN_EXTRAS;
        self.parts.push(Part::Groups { flag, names });
    }

    fn unknown_unless(&mut self, is_ignored: bool) {
        if !is_ignored {
            self.parts.push(Part::Unknown);
        }
    }
}

/// `instead` with what `parts` give it: the packages when it is `adding`
/// some, and the groups and extras it has a flag for. When another flag has
/// no known equivalent only the groups and extras are left, since the
/// project's environment loses one that is not named.
fn said(instead: &Equivalent, parts: &[Part], adding: bool) -> String {
    let mut kept: Vec<Cow<str>> = Vec::new();
    let mut words: Vec<Cow<str>> = Vec::new();
    let mut is_known = true;
    let mut count = 0;
    for part in parts {
        match part {
            Part::Groups { flag, names } => {
                let Some(own) = instead.flag(flag) else {
                    continue;
                };
                let named: Vec<_> = match names {
                    Some(names) if !names.is_empty() => names
                        .iter()
                        .map(|name| format!("{own} {name}").into())
                        .collect(),
                    // A switch, or names that cannot be read: the flag alone
                    // says that one is needed.
                    _ => vec![Cow::Borrowed(own)],
                };
                kept.extend(named.iter().cloned());
                words.extend(named);
            }
            Part::Package(package) if adding => {
                count += 1;
                words.push(Cow::Borrowed(package));
            }
            Part::Flag { text, value, adds } if adding || !adds => match instead.flag(text) {
                Some("") => {}
                Some(own) => {
                    words.push(Cow::Borrowed(own));
                    words.extend(value.map(Cow::Borrowed));
                }
                None => is_known = false,
            },
            Part::Unknown => is_known = false,
            Part::Package(_) | Part::Flag { .. } => {}
        }
    }
    is_known &= !instead.takes_one || count == 1;
    let words = if is_known { words } else { kept };
    written(instead.command, words.iter().map(|word| &**word))
}

/// The extras that the project's own folder is installed with.
enum Extras {
    None,
    Named(Vec<String>),
    Unreadable,
}

/// When `target` is the folder the command runs in, `.` or with extras
/// `.[dev,test]`: those extras. The project's own dependencies are installed
/// then, and none is added.
fn own_folder(target: &str) -> Option<Extras> {
    let rest = target.strip_prefix('.')?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    if rest.is_empty() {
        return Some(Extras::None);
    }
    let names = rest.strip_prefix('[')?.strip_suffix(']');
    Some(match names.map(group_names) {
        Some(Some(names)) if names.is_empty() => Extras::None,
        Some(Some(names)) => Extras::Named(names),
        _ => Extras::Unreadable,
    })
}

/// The names in `list`, which commas or spaces separate. `None` when they
/// cannot be read.
fn group_names(list: &str) -> Option<Vec<String>> {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '$');
    let names = list.split([',', ' ']).filter(|name| !name.is_empty());
    let names = names.map(|name| name.chars().all(is_plain).then(|| name.to_string()));
    names.collect()
}

/// Whether `target` is the package `name`, with or without a version or
/// extras: `uv`, `UV==0.5` or `uv[extra]`, and not `uv-tool`.
fn is_package(target: &str, name: &str) -> bool {
    let in_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
    target
        .split_at_checked(name.len())
        .is_some_and(|(start, rest)| start.eq_ignore_ascii_case(name) && !rest.starts_with(in_name))
}

/// `command` with `arguments`, or alone when that is too long or does not
/// fit in one line.
fn written<'a>(command: &str, arguments: impl Iterator<Item = &'a str>) -> String {
    let mut line = command.to_string();
    for word in arguments {
        line.push(' ');
        line.push_str(word);
    }
    if line.len() > LONGEST || line.contains(char::is_control) {
        return command.to_string();
    }
    line
}

#[cfg(test)]
mod tests;

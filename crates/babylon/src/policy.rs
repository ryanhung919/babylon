//! Command policy (ADR 0012): refuses a package-manager command that
//! contradicts the manager declared where it runs, and names the command to
//! run instead. A command that breaks one of the owner's rules on Git is
//! refused with it: `policy/git_conduct.rs`.
//!
//! Which commands a line runs is read in `policy/commands.rs`, and which of
//! them are rivals is the table in `policy/rules.rs`; how the arguments of
//! one become those of its equivalent is here. A false refusal stops
//! legitimate work, so whatever is not certain passes.

use std::borrow::Cow;
use std::mem;
use std::path::Path;
use std::rc::Rc;

use crate::projects::{Declared, Ecosystem, Evidence};
use crate::resolver::Word;

mod commands;
mod git_conduct;
mod rules;

pub use commands::Start;
use commands::{Call, calls};
use git_conduct::Removals;
use rules::{
    Action, After, Asked, Equivalent, Flag, Name, ONLY, ONLY_MAIN, OWN_EXTRAS, OWN_VERSION, Rival,
    Script, Value, rivals,
};

/// The most commands one refusal names. A line that holds more is refused
/// for the others once these are put right.
const NAMED: usize = 10;

/// The longest command written out, in bytes. A longer one is named without
/// its arguments.
const LONGEST: usize = 500;

/// The file that declares pip.
const REQUIREMENTS: &str = "requirements.txt";

/// The most folders and ecosystems one line is judged by. A command in one
/// more passes.
const JUDGED: usize = 40;

/// Why the shell command `line` is refused, in one line, or `None` when it
/// is not. `is_policed` says whether policy holds in a folder, and `declared`
/// which manager is declared in one where it does. Each is asked once for
/// each folder and ecosystem. The disk is looked at only when the line holds
/// a command that some manager or a rule on Git would refuse.
pub fn refusal(
    line: &str,
    start: Start,
    mut is_policed: impl FnMut(&Path) -> bool,
    mut declared: impl FnMut(&Path, Ecosystem) -> Option<Declared>,
) -> Option<String> {
    let is_rival = |call: &Call| {
        rivals().any(|rival| {
            let arguments = rival.program.arguments(call.program, call.arguments());
            arguments.is_some_and(|words| equivalent(rival, words, Given::default()).is_some())
        })
    };
    if !calls(line, None).any(|call| git_conduct::is_broken_by(&call) || is_rival(&call)) {
        return None;
    }
    let mut known: Vec<(Rc<Path>, Ecosystem, Option<Declared>)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let mut removals = Removals::default();
    let mut calls = calls(line, Some(start));
    while let Some(call) = calls.next() {
        if refused.len() + removals.len() >= NAMED {
            break;
        }
        removals.judge(&call, &mut calls, &mut is_policed);
        let Some(folder) = call.folder.as_ref().filter(|_| !call.is_configured()) else {
            continue;
        };
        for rival in rivals() {
            let arguments = rival.program.arguments(call.program, call.arguments());
            let Some(arguments) = arguments else {
                continue;
            };
            let version = rival.program.version(call.program);
            let equivalent = |file: &str| equivalent(rival, arguments, Given { version, file });
            let Some((name, mut instead)) = equivalent(REQUIREMENTS) else {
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
            if let Some(file) = elsewhere(&there.evidence, folder)
                && let Some((_, there)) = equivalent(&file)
            {
                instead = there;
            }
            // The program's own words, such as `python -m pip`.
            let own = call.arguments().len() - arguments.len();
            let own = call.arguments()[..own].iter().map(|word| word.raw);
            let mut command = call.program.to_string();
            for word in own.chain(Some(&*name).filter(|name| !name.is_empty())) {
                command.push(' ');
                command.push_str(word);
            }
            let all = line_of(call.program, call.arguments().iter().map(|word| word.raw));
            let written = if fits(&all) { all } else { command };
            let clause = format!(
                "run {instead}, not `{written}` ({} is declared here by {})",
                there.manager.name(),
                there.evidence
            );
            if !refused.contains(&clause) {
                refused.push(clause);
            }
        }
    }
    refused.extend(removals.clauses());
    (!refused.is_empty()).then(|| {
        format!(
            "Babylon refused this command and nothing in it ran: {}.",
            refused.join("; ")
        )
    })
}

/// The requirements file that is the `evidence`, as a shell reads its path,
/// where it is not in `folder`: pip looks for `requirements.txt` in the
/// folder it runs in. `None` also for a path that a refusal cannot hold.
fn elsewhere(evidence: &Evidence, folder: &Path) -> Option<String> {
    let Evidence::File(path) = evidence else {
        return None;
    };
    // The nearest file is the evidence, so one in the folder is this one,
    // whatever symlinks either path goes through.
    if !path.ends_with(REQUIREMENTS) || folder.join(REQUIREMENTS).is_file() {
        return None;
    }
    let path = path.to_str()?;
    if path.len() > LONGEST / 2 || path.contains(char::is_control) {
        return None;
    }
    let is_plain = |c: char| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+');
    Some(if path.chars().all(is_plain) {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    })
}

/// What an equivalent may need that is not in the arguments of the rival.
#[derive(Clone, Copy, Default)]
struct Given<'a> {
    /// The version in the rival's name: `python3.12 -m venv`.
    version: Option<&'a str>,
    /// The requirements file of a project that declares pip.
    file: &'a str,
}

/// Reads what `rival` does with `arguments`: the name of the subcommand, and
/// what to run instead, each command in backticks. `None` when it is no
/// command the table has an equivalent for, or not one to refuse.
fn equivalent<'a>(
    rival: &'static Rival,
    arguments: &[Word<'a>],
    given: Given,
) -> Option<(Cow<'a, str>, String)> {
    let asked = rival.asked(arguments)?;
    let instead = match asked.action {
        Action::Packages { bare, named } => {
            packages(rival, bare.as_ref(), named.as_ref(), &asked, given)?
        }
        Action::Runs { script, instead } => run(rival, *script, instead, &asked)?,
    };
    Some((asked.name, instead))
}

/// What to run instead of a command that works on packages: `bare` with
/// none named, `named` with some. Both are given where one cannot say all of
/// it, or where the table cannot tell which is meant.
fn packages(
    rival: &Rival,
    bare: Option<&Equivalent>,
    named: Option<&Equivalent>,
    asked: &Asked,
    given: Given,
) -> Option<String> {
    let request = read(rival, asked, given)?;
    let Some(named) = named.filter(|_| request.adds || request.may_add) else {
        return Some(format!("`{}`", said(bare?, &request, false)));
    };
    if request.names_manager && !request.names_other {
        // How a missing manager is installed.
        return None;
    }
    let adding = said(named, &request, true);
    let Some(bare) = bare else {
        return Some(format!("`{adding}`"));
    };
    // Groups and extras that only the bare equivalent takes.
    let mut parts = request.parts.iter();
    let loses_groups = parts.any(|part| match part {
        Part::Groups { flag, .. } => named.flag(flag).is_none() && bare.flag(flag).is_some(),
        _ => false,
    });
    let bare = said(bare, &request, false);
    Some(match (request.adds, loses_groups) {
        (true, false) => format!("`{adding}`"),
        (true, true) => format!("`{bare}` and `{adding}`"),
        (false, _) if bare == adding => format!("`{bare}`"),
        (false, _) => format!("`{bare}` or `{adding}`"),
    })
}

/// What to run instead of a command that runs a script or a tool: any of
/// `instead` that finds it. `None` when none does, nothing certain is run, or
/// the declared manager is.
fn run(rival: &Rival, script: Script, instead: &[Equivalent], asked: &Asked) -> Option<String> {
    let mut before = asked.before.iter().peekable();
    let mut words = asked.rest.iter().peekable();
    let mut has_package = false;
    let mut flags: Vec<Written> = Vec::new();
    let mut tool: Option<&Word> = None;
    let mut arguments: Vec<&str> = Vec::new();
    let mut is_known = true;
    let mut is_unsure = false;
    loop {
        // Only flags stand before the subcommand, and none is the script's.
        let is_before = before.peek().is_some();
        let words = if is_before { &mut before } else { &mut words };
        let has_tool = tool.is_some() || script != Script::Next;
        if !is_before && has_tool && rival.program.after != After::Flags {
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
            let flag = rival.flag(&text)?;
            let value = flag.value;
            is_unsure = matches!(value, Value::Unsure);
            has_package |= flag.adds;
            let is_next = matches!(value, Value::Next);
            let is_optional = |next: &&Word| (rival.program.optional)(&text, &next.text());
            is_known &= is_next || words.next_if(is_optional).is_none();
            let next = words.next_if(|next| flag.takes(next));
            flags.push(Written::new(word, &flag, next));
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
            Name::RemoteFile => return None,
            Name::Foreign | Name::Elsewhere => is_known = false,
        }
    }
    let found = instead.iter().filter(|one| {
        let mut tools = tool.iter();
        tools.all(|tool| one.runs(&tool.text(), has_package))
    });
    let either = found.map(|one| {
        let command = match script {
            Script::Itself => format!("{} {}", one.command, asked.name),
            Script::Next | Script::Named | Script::Fixed => one.command.to_string(),
        };
        let named = (script == Script::Named).then_some(&*asked.name);
        let own: Option<Vec<_>> = flags.iter().map(|flag| flag.said_by(one)).collect();
        let Some(own) = own.filter(|_| is_known) else {
            return format!("`{command}`");
        };
        let own = own.into_iter().filter(|(flag, _)| !flag.is_empty());
        let mut words: Vec<_> = own.flat_map(|(flag, value)| [Some(flag), value]).collect();
        let dashes = one.dashes && !arguments.is_empty();
        let tool = tool.map(|tool| tool.raw).or(named);
        words.extend([prefix, tool, dashes.then_some("--")]);
        let words = words.into_iter().flatten().chain(arguments.iter().copied());
        format!("`{}`", line_or(line_of(&command, words), &command))
    });
    let either = either.collect::<Vec<_>>().join(" or ");
    (!either.is_empty()).then_some(either)
}

/// What the arguments of a rival's command ask for.
#[derive(Default)]
struct Request<'a> {
    given: Given<'a>,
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
        flag: Written<'a>,
        /// Whether the value is something to install.
        adds: bool,
    },
    Package(Word<'a>),
    /// Groups or extras of the project, and the rival's flag for them.
    Groups {
        flag: &'static str,
        /// `None` when they cannot be read.
        names: Option<Vec<String>>,
    },
    /// What no equivalent is known for.
    Unknown,
}

/// A flag as it is written, with its value.
struct Written<'a> {
    text: Cow<'a, str>,
    /// The next word, where that is its value.
    value: Option<&'a str>,
    /// Both in one word: `--omit=dev` for `--omit dev`.
    whole: Option<String>,
    /// Its name and value, where they are one word: `--python=3.12`.
    joined: Option<(&'a str, &'a str)>,
    /// Its name, where the rival's table says that it takes a value.
    name: Option<&'static str>,
}

impl<'a> Written<'a> {
    /// `word`, which was read as `flag`, and `next` if that is its value.
    fn new(word: &Word<'a>, flag: &Flag, next: Option<&Word<'a>>) -> Written<'a> {
        let joined = match flag.value {
            // On its own, the value must still be one word, and no flag.
            Value::Joined(value) => {
                let value = value.trim_start_matches('=');
                let is_word = !value.is_empty() && !value.starts_with('-') && !value.contains('{');
                word.raw.split_once('=').filter(|_| is_word)
            }
            _ => None,
        };
        Written {
            text: word.text(),
            value: next.map(|next| next.raw),
            whole: next.map(|next| format!("{}={}", word.text(), next.text())),
            joined,
            name: flag.name,
        }
    }

    /// The flag of `instead` that says the same, and its value. `None` when
    /// none is known.
    fn said_by(&self, instead: &Equivalent) -> Option<(&'static str, Option<&'a str>)> {
        if let Some(own) = self.whole.as_ref().and_then(|whole| instead.flag(whole)) {
            return Some((own, None));
        }
        if let Some(own) = instead.flag(&self.text) {
            return Some((own, self.value));
        }
        let (name, value) = self.joined?;
        Some((instead.flag(name)?, Some(value)))
    }
}

/// Reads the arguments that are `asked`. `None` when one says that the command
/// does not change the project.
fn read<'a>(rival: &Rival, asked: &Asked<'_, 'a>, given: Given<'a>) -> Option<Request<'a>> {
    let program = rival.program;
    let mut request = Request {
        given,
        ..Request::default()
    };
    let mut is_unsure = false;
    let mut before = asked.before.iter().peekable();
    let mut after = asked.rest.iter().peekable();
    loop {
        // A flag before the subcommand has no value after it.
        let is_before = before.peek().is_some();
        let words = if is_before { &mut before } else { &mut after };
        let Some(word) = words.next() else {
            break;
        };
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
                Name::Plain | Name::PythonFile | Name::RemoteFile => {}
                Name::Foreign => request.parts.push(Part::Unknown),
                Name::Elsewhere => return None,
            }
            let is_manager = is_package(&text, rival.declared.name())
                || program.tools.iter().any(|name| is_package(&text, name));
            request.names_manager |= is_manager;
            request.names_other |= !is_manager;
            request.adds |= !may_be_value;
            request.may_add |= may_be_value;
            request.parts.push(Part::Package(*word));
            continue;
        }
        let flag = rival.flag(&text)?;
        let Flag {
            adds, group, value, ..
        } = flag;
        let is_next = matches!(value, Value::Next);
        let is_optional = |next: &&Word| (program.optional)(&text, &next.text());
        if !is_next && words.next_if(is_optional).is_some() {
            // The equivalent may not read a value there, so the pair is not
            // carried over.
            request.unknown_unless(program.names_only);
            continue;
        }
        is_unsure = matches!(value, Value::Unsure);
        let next = words.next_if(|next| flag.takes(next));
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
        request.parts.push(Part::Flag {
            adds,
            flag: Written::new(word, &flag, next),
        });
    }
    request.settle_groups();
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

    /// Says the groups of a Poetry command as other managers know them: `main`
    /// is a group to Poetry alone. Beside `--only` it ignores every other flag
    /// for groups, and extras are those of `main`.
    fn settle_groups(&mut self) {
        let mut has_only = false;
        let mut has_main = false;
        self.parts.retain_mut(|part| match part {
            Part::Groups {
                flag: flag @ (ONLY | "--with" | "--without"),
                names,
            } => {
                has_only |= *flag == ONLY;
                let Some(names) = names else {
                    return true;
                };
                let count = names.len();
                names.retain(|name| name != "main");
                let had_main = names.len() < count;
                has_main |= had_main && *flag == ONLY;
                !(had_main && names.is_empty())
            }
            _ => true,
        });
        if !has_only {
            return;
        }
        self.parts.retain(|part| match part {
            Part::Groups { flag, .. } => match *flag {
                ONLY => true,
                "--with" | "--without" => false,
                _ => has_main,
            },
            _ => true,
        });
        if has_main {
            let mut has_dev = false;
            for part in &mut self.parts {
                if let Part::Groups { flag, names } = part
                    && *flag == ONLY
                {
                    *flag = "--with";
                    has_dev |= names.iter().flatten().any(|name| name == "dev");
                }
            }
            // uv installs `dev` unless told not to, and `--no-dev` beats
            // `--group dev`.
            if !has_dev {
                let names = Some(Vec::new());
                let flag = ONLY_MAIN;
                self.parts.push(Part::Groups { flag, names });
            }
        }
    }

    fn unknown_unless(&mut self, is_ignored: bool) {
        if !is_ignored {
            self.parts.push(Part::Unknown);
        }
    }
}

/// `instead` with what `request` gives it: the packages when it is `adding`
/// some, and the groups and extras it has a flag for. When another flag has
/// no known equivalent only the groups and extras are left, since the
/// project's environment loses one that is not named, and what the rival
/// does not say in its arguments.
fn said(instead: &Equivalent, request: &Request, adding: bool) -> String {
    let flags = || {
        request.parts.iter().filter_map(|part| match part {
            Part::Flag { flag, .. } => Some(flag),
            _ => None,
        })
    };
    // Flags stand before the one that ends the command, whose value the one
    // name is.
    let (start, last) = match instead.command.rsplit_once(' ') {
        Some((start, last)) if instead.takes_one => (start, Some(last)),
        _ => (instead.command, None),
    };
    let mut kept: Vec<Cow<str>> = Vec::new();
    if instead.reads_requirements {
        kept.extend(["-r".into(), request.given.file.into()]);
    }
    if let (Some(own), Some(version)) = (instead.flag(OWN_VERSION), request.given.version) {
        // A flag that names a version is the one that counts.
        let mut names = flags().filter_map(|flag| flag.name);
        if !names.any(|name| instead.flag(name) == Some(own)) {
            kept.extend([own.into(), version.into()]);
        }
    }
    let mut words = kept.clone();
    let mut is_known = true;
    let mut count = 0;
    let before_each = instead.before_each.filter(|before| {
        let mut said = flags().filter_map(|flag| flag.said_by(instead));
        said.any(|(own, _)| own == *before)
    });
    for part in &request.parts {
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
                if let Some(own) = before_each {
                    is_known &= is_folder(&package.text());
                    words.push(Cow::Borrowed(own));
                }
                words.extend(last.map(Cow::Borrowed));
                words.push(Cow::Borrowed(package.raw));
            }
            Part::Flag { flag, adds } if adding || !adds => match flag.said_by(instead) {
                Some(("", _)) => {}
                Some((own, _)) if before_each == Some(own) => {}
                Some((own, value)) => {
                    // What it installs would not get the flag.
                    is_known &= !adds || before_each.is_none();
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
    if !is_known {
        words = kept;
        words.extend(last.map(Cow::Borrowed));
    }
    let line = line_of(start, words.iter().map(|word| &**word));
    line_or(line, instead.command)
}

/// Whether `target` is certainly a folder, as pip's `-e` takes it, and no
/// name, address or `name @ folder`.
fn is_folder(target: &str) -> bool {
    (target.starts_with(['.', '~']) || target.contains('/')) && !target.contains([':', '@'])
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

/// `line`, or its `command` alone when that is too long or does not fit in
/// one line.
fn line_or(line: String, command: &str) -> String {
    if fits(&line) {
        line
    } else {
        command.to_string()
    }
}

fn line_of<'a>(command: &str, arguments: impl Iterator<Item = &'a str>) -> String {
    let mut line = command.to_string();
    for word in arguments {
        line.push(' ');
        line.push_str(word);
    }
    line
}

/// Whether a refusal can hold `line`: it is not too long, and one line.
fn fits(line: &str) -> bool {
    line.len() <= LONGEST && !line.contains(char::is_control)
}

#[cfg(test)]
mod tests;

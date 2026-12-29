//! What is wrong with Babylon's hook entries in a file that holds a
//! `hooks` object, for `babylon doctor` and the session-start notice, and
//! `babylon hook` run under a spelling other than the managed command.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::text::{as_value, wanted_group};
use super::{Entries, Owned, handlers};
use crate::files;
use crate::provider::registration::OtherForm;
use crate::resolver::{Step, announces_script, is_shell, steps, words};

/// The names of the programs that run `babylon hook`: the stable symlink
/// and the previous release's, and a release's own binary.
const HOOK_PROGRAMS: [&str; 2] = ["babylon", "babylon-previous"];

/// How many `<shell> -c` wrappers deep a command is looked into.
const SHELL_DEPTH: usize = 3;

/// Something wrong with the managed hook entries in a file, for `babylon
/// doctor` and the session-start notice.
pub enum Finding {
    /// The hook table's event has no managed hook entry.
    Missing { event: &'static str },
    /// The hook table's event has `count` managed hook entries, not one.
    Repeated { event: &'static str, count: usize },
    /// The event's managed hook entry is not written as the hook table
    /// says: another matcher, timeout or failure rule.
    Misshapen { event: &'static str },
    /// The event's one entry of Babylon's runs `command`, a former managed
    /// command, which an older release wrote and install replaces.
    Former {
        event: &'static str,
        command: String,
    },
    /// A managed hook entry under an event the hook table does not have.
    Stale { event: String },
    /// A handler that runs `babylon hook` under another spelling of the
    /// command, which no install, update or uninstall recognises as
    /// Babylon's.
    OtherForm { event: String, command: String },
    /// A managed hook entry in a project's settings: a second registration
    /// beside the user-level one.
    Elsewhere { event: String, command: String },
}

impl Finding {
    /// The hook table's event whose managed hook entry this finding says
    /// is not there as install writes it: missing, repeated or written
    /// another way. `None` for a finding about some other handler.
    pub fn unsound_event(&self) -> Option<&'static str> {
        match self {
            Finding::Missing { event }
            | Finding::Repeated { event, .. }
            | Finding::Misshapen { event }
            | Finding::Former { event, .. } => Some(event),
            Finding::Stale { .. } | Finding::OtherForm { .. } | Finding::Elsewhere { .. } => None,
        }
    }
}

/// Whether `command` runs `babylon hook` under a spelling that is neither
/// the managed command string nor a former one: `babylon hook` found on
/// `PATH`, an absolute path, extra spaces, a redirection after it,
/// `babylon-previous hook`, a release's own binary, another provider's
/// command, or any of these inside `bash -c "..."`.
pub fn is_other_form(command: &str, home: &Path, owned: &Owned) -> bool {
    !owned.owns(command) && runs_hook(command, home, 0)
}

/// Whether one of the simple commands in `command` has a program word that
/// is Babylon's and `hook` as its next word. Where the line cannot be read
/// as commands, any two such words next to each other count, and so does a
/// script behind any shell's name: a finding too many is only read, and one
/// too few leaves a second hook unnoticed.
fn runs_hook(command: &str, home: &Path, depth: usize) -> bool {
    let script_runs_hook = |script: &str| depth < SHELL_DEPTH && runs_hook(script, home, depth + 1);
    steps(command).any(|step| match step {
        Step::Command(command) => match command.script() {
            Some(script) => script_runs_hook(&script.text()),
            None => {
                let mut words = command.words.iter().map(|word| word.text());
                words
                    .next()
                    .is_some_and(|program| is_babylon(&program, home))
                    && words.next().is_some_and(|word| word == "hook")
            }
        },
        Step::Unknown(rest) => {
            let (mut after_babylon, mut after_shell, mut is_script) = (false, false, false);
            words(rest).any(|word| {
                let found = after_babylon && word == "hook" || is_script && script_runs_hook(&word);
                after_babylon = is_babylon(&word, home);
                is_script = after_shell && announces_script(&word);
                after_shell = is_shell(&word) || after_shell && !is_script;
                found
            })
        }
        Step::Operator(_) | Step::Reserved(_) => false,
    })
}

/// Whether the program word `program` is Babylon's, by its name or by the
/// release folder it is in. A leading `~` or `$HOME` is expanded.
fn is_babylon(program: &str, home: &Path) -> bool {
    let program = expand_home(program, home);
    let name = program.rsplit('/').next().unwrap_or_default();
    HOOK_PROGRAMS.contains(&name)
        || Path::new(&program).starts_with(home.join(".local/share/babylon/releases"))
}

/// `word` with a leading `~/`, `$HOME` or `${HOME}` replaced by the home
/// directory.
fn expand_home(word: &str, home: &Path) -> String {
    let home = home.display().to_string();
    for prefix in ["~", "$HOME", "${HOME}"] {
        if let Some(rest) = word.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("{home}{rest}");
        }
    }
    word.to_string()
}

/// Reads a file as JSON: `None` when it does not exist.
pub fn read_json(path: &Path) -> Result<Option<Value>, String> {
    let Some(bytes) = files::read(path)? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))
}

/// What is wrong with the managed hook entries in the file at `path`:
/// every row of the hook table must have exactly one managed hook entry,
/// written as the table says, and nothing else may run `babylon hook`. The
/// error says why the file cannot be read. A missing file holds no entry.
///
/// An entry that runs a former command is Babylon's. Alone under its
/// event it is the event's one entry, written another way; beside the
/// managed one the provider runs both, which is a duplicate like any
/// other.
pub fn inspect(path: &Path, entries: &Entries, home: &Path) -> Result<Vec<Finding>, String> {
    let file = read_json(path)?.unwrap_or(Value::Null);
    Ok(findings_in(&file, entries, home))
}

/// What is wrong with the managed hook entries in `file`, a parsed file
/// that [`inspect`] or its caller read. `Value::Null` is a missing file.
pub fn findings_in(file: &Value, entries: &Entries, home: &Path) -> Vec<Finding> {
    let owned = &entries.owned;
    let all = handlers(file);
    let mut findings = Vec::new();
    for hook in entries.hooks {
        let mine: Vec<_> = all
            .iter()
            .filter(|found| found.event == hook.event && owned.owns(found.command))
            .collect();
        let wanted = as_value(&wanted_group(hook, owned.command));
        match mine.as_slice() {
            [] => findings.push(Finding::Missing { event: hook.event }),
            [found] if found.command != owned.command => findings.push(Finding::Former {
                event: hook.event,
                command: found.command.to_string(),
            }),
            [found] => {
                if !found.is_written_as(&wanted) {
                    findings.push(Finding::Misshapen { event: hook.event });
                }
            }
            more => findings.push(Finding::Repeated {
                event: hook.event,
                count: more.len(),
            }),
        }
    }
    for found in &all {
        if owned.owns(found.command) && entries.hooks.iter().all(|hook| hook.event != found.event) {
            findings.push(Finding::Stale {
                event: found.event.to_string(),
            });
        } else if is_other_form(found.command, home, owned) {
            findings.push(Finding::OtherForm {
                event: found.event.to_string(),
                command: found.command.to_string(),
            });
        }
    }
    findings
}

/// The handlers in the files at `paths` that run `babylon hook` under
/// another spelling of the managed command or a former one. Such a handler
/// is not Babylon's (ADR 0008), so uninstall leaves it, and it names a
/// program that is gone once Babylon is. A file that cannot be read as
/// JSON is left out.
pub fn other_forms_in(
    paths: impl IntoIterator<Item = PathBuf>,
    owned: &Owned,
    home: &Path,
) -> Vec<OtherForm> {
    let mut found = Vec::new();
    for path in paths {
        let Ok(Some(file)) = read_json(&path) else {
            continue;
        };
        for handler in handlers(&file) {
            if is_other_form(handler.command, home, owned) {
                found.push(OtherForm {
                    path: path.clone(),
                    event: handler.event.to_string(),
                    command: handler.command.to_string(),
                    blocks_tool_calls: handler.event == "PreToolUse"
                        && handler.handler["onFailure"] == "block",
                });
            }
        }
    }
    found
}

//! What is wrong with Babylon's hook entries in settings, for `babylon
//! doctor` and the session-start notice, and `babylon hook` run under a
//! spelling other than the managed command.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::text::{as_value, wanted_group};
use super::{MANAGED_COMMAND, OWNED, handlers, project_files, user_settings};
use crate::files;
use crate::provider::claude::HOOKS;
use crate::provider::registration::OtherForm;

/// The names of the programs that run `babylon hook`: the stable symlink
/// and the previous release's, and a release's own binary.
const HOOK_PROGRAMS: [&str; 2] = ["babylon", "babylon-previous"];

/// The shells whose `-c` argument is itself a command to look into.
const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];

/// How many `<shell> -c` wrappers deep a command is looked into.
const SHELL_DEPTH: usize = 3;

/// Something wrong with the managed hook entries in a settings file, for
/// `babylon doctor` and the session-start notice.
pub enum Finding {
    /// The hook table's event has no managed hook entry.
    Missing { event: &'static str },
    /// The hook table's event has `count` managed hook entries, not one.
    Repeated { event: &'static str, count: usize },
    /// The event's managed hook entry is not written as the hook table
    /// says: another matcher, timeout or failure rule.
    Misshapen { event: &'static str },
    /// The event's one entry of Babylon's runs `command`: an owned string
    /// that another release writes, and install replaces with this one's.
    OtherRelease {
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

/// Whether `command` runs `babylon hook` under a spelling that is neither
/// the managed command string nor the named one: `babylon hook` found on
/// `PATH`, an absolute path, extra spaces, a redirection after it,
/// `babylon-previous hook`, a release's own binary, another provider's
/// command, or any of these inside `bash -c "..."`.
fn is_other_form(command: &str, home: &Path) -> bool {
    !OWNED.owns(command) && runs_hook(command, home, 0)
}

/// Whether one of the simple commands in `command` has a program word that
/// is Babylon's and `hook` as its next word. Words are split as a shell
/// splits them, quotes removed, and a leading `~` or `$HOME` is expanded.
fn runs_hook(command: &str, home: &Path, depth: usize) -> bool {
    let releases = home.join(".local/share/babylon/releases");
    shell_commands(command).iter().any(|words| {
        let Some(program) = words.first() else {
            return false;
        };
        let program = expand_home(program, home);
        let name = program.rsplit('/').next().unwrap_or_default();
        if SHELLS.contains(&name) {
            // `-c`, or options that include it such as `-lc`.
            let script = words.iter().position(|word| {
                word.starts_with('-') && !word.starts_with("--") && word.contains('c')
            });
            return depth < SHELL_DEPTH
                && script
                    .and_then(|at| words.get(at + 1))
                    .is_some_and(|script| runs_hook(script, home, depth + 1));
        }
        let babylon = HOOK_PROGRAMS.contains(&name) || Path::new(&program).starts_with(&releases);
        babylon && words.get(1).is_some_and(|word| word == "hook")
    })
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

/// The simple commands in a shell command line, each as its words: quotes
/// removed, and split at an unquoted `;`, `&` or `|`. A redirection such as
/// `2>/dev/null` is a word of its own. Enough of the shell's rules to find
/// the program and its first argument, not to run anything.
fn shell_commands(line: &str) -> Vec<Vec<String>> {
    let mut commands = vec![Vec::new()];
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    let end_word = |commands: &mut Vec<Vec<String>>, word: &mut String, in_word: &mut bool| {
        if *in_word {
            if let Some(words) = commands.last_mut() {
                words.push(std::mem::take(word));
            }
            *in_word = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                word.extend(chars.by_ref().take_while(|&c| c != '\''));
            }
            '"' => {
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => word.extend(chars.next()),
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                word.extend(chars.next());
            }
            ';' | '&' | '|' | '\n' => {
                end_word(&mut commands, &mut word, &mut in_word);
                if commands.last().is_some_and(|words| !words.is_empty()) {
                    commands.push(Vec::new());
                }
            }
            c if c.is_whitespace() => end_word(&mut commands, &mut word, &mut in_word),
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    end_word(&mut commands, &mut word, &mut in_word);
    commands
}

/// Reads a settings file as JSON: `None` when it does not exist.
fn read_settings(path: &Path) -> Result<Option<Value>, String> {
    let Some(bytes) = files::read(path)? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))
}

/// What is wrong with the managed hook entries in the user-level settings:
/// every row of the hook table must have exactly one managed hook entry,
/// written as the table says, and nothing else may run `babylon hook`. The
/// error says why the file cannot be read.
///
/// An entry that runs the named command is Babylon's. Alone under its
/// event it is the event's one entry, written another way; beside the
/// managed one Claude Code runs both, which is a duplicate like any other.
pub fn inspect_user(home: &Path) -> Result<Vec<Finding>, String> {
    let settings = read_settings(&user_settings(home))?.unwrap_or(Value::Null);
    let all = handlers(&settings);
    let mut findings = Vec::new();
    for hook in HOOKS {
        let mine: Vec<_> = all
            .iter()
            .filter(|found| found.event == hook.event && OWNED.owns(found.command))
            .collect();
        let wanted = as_value(&wanted_group(hook, MANAGED_COMMAND));
        match mine.as_slice() {
            [] => findings.push(Finding::Missing { event: hook.event }),
            [found] if found.command != MANAGED_COMMAND => findings.push(Finding::OtherRelease {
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
        if OWNED.owns(found.command) && HOOKS.iter().all(|hook| hook.event != found.event) {
            findings.push(Finding::Stale {
                event: found.event.to_string(),
            });
        } else if is_other_form(found.command, home) {
            findings.push(Finding::OtherForm {
                event: found.event.to_string(),
                command: found.command.to_string(),
            });
        }
    }
    Ok(findings)
}

/// The handlers in the user-level settings, then in the project settings
/// files in `folders`, that run `babylon hook` under another spelling of
/// the managed command or the named one. Such a handler is not Babylon's
/// (ADR 0008), so uninstall leaves it, and it names a program that is gone once
/// Babylon is. A file that cannot be read as JSON is left out.
pub fn other_forms(home: &Path, folders: &[PathBuf]) -> Vec<OtherForm> {
    let user = user_settings(home);
    let paths = std::iter::once(user).chain(project_files(home, folders));
    let mut found = Vec::new();
    for path in paths {
        let Ok(Some(settings)) = read_settings(&path) else {
            continue;
        };
        for handler in handlers(&settings) {
            if is_other_form(handler.command, home) {
                found.push(OtherForm {
                    path: path.clone(),
                    event: handler.event.to_string(),
                    command: handler.command.to_string(),
                });
            }
        }
    }
    found
}

/// The project settings files in `folders` that run `babylon hook` in any
/// spelling, with what each holds. A file that cannot be read as JSON is
/// left out: what Claude Code makes of it is not Babylon's to report.
pub fn inspect_elsewhere(home: &Path, folders: &[PathBuf]) -> Vec<(PathBuf, Vec<Finding>)> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let Ok(Some(settings)) = read_settings(&path) else {
            continue;
        };
        let findings: Vec<Finding> = handlers(&settings)
            .into_iter()
            .filter_map(|found| {
                let (event, command) = (found.event.to_string(), found.command.to_string());
                if OWNED.owns(&command) {
                    Some(Finding::Elsewhere { event, command })
                } else if is_other_form(&command, home) {
                    Some(Finding::OtherForm { event, command })
                } else {
                    None
                }
            })
            .collect();
        if !findings.is_empty() {
            found.push((path, findings));
        }
    }
    found
}

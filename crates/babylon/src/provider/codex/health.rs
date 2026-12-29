//! Codex's health checks: what `babylon doctor` finds wrong with what
//! Babylon registered in Codex's configuration, and what fixes it.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::super::Provider;
use super::super::hook_entries::{self, Finding};
use super::hooks_file::{ENTRIES, hooks_file};
use super::trust::{self, Standing, Trust};
use super::{PROGRAM, config_file, config_in, found, is_present};
use crate::health::{Context, Problem, find_program, install_fix, problem};
use crate::statusline_slot::OnInstall;
use crate::upkeep::record::{self, FileStamp, HooksAnswer, HooksAsked};

mod asked;

/// What only the owner can do about an entry of `~/.codex/hooks.json` that
/// Codex does not trust.
const APPROVE: &str =
    "only the owner can act: run `CODEX_HOME=~/.codex codex` and choose \"Trust all and continue\"";

/// Where Codex is installed, its hooks file holds one managed hook entry
/// for each row of the hook table, as the table says, nothing else in it
/// runs `babylon hook`, and Codex's configuration lets each entry run: a
/// trust record stands at its position, and hooks are not turned off.
/// Not installed, nothing is missing.
///
/// At session start it reads the two files and starts nothing. It computes
/// no hash, so a record left at the position of an entry that has changed
/// since passes there (`docs/hooks.md`, "Trust"). Files that give nothing
/// to report leave what Codex last answered upkeep, which asks it, read
/// from the upkeep record: reported only while neither file has changed
/// since.
///
/// For `doctor`, which may start a program, files that give nothing to
/// report are not the end of it: Codex itself is asked which of the
/// entries it runs (see `asked`), in `~/.codex` and then in the folder
/// `CODEX_HOME` names (the context's `codex_home`), if that is another.
pub fn hooks(context: &Context) -> Vec<Problem> {
    if context.not_installed || !is_present(&context.home) {
        return Vec::new();
    }
    let path = hooks_file(&context.home);
    let (mut problems, sound) = match hook_entries::read_json(&path) {
        Ok(file) => {
            let file = file.unwrap_or(Value::Null);
            let findings = hook_entries::findings_in(&file, &ENTRIES, &context.home);
            let sound = sound_entries(&file, &findings);
            let mut problems = hook_entries::problems(&ENTRIES, &path, findings, context);
            problems.extend(dropped_by_codex(&file, &path));
            (problems, sound)
        }
        Err(text) => (
            vec![problem(
                format!("cannot read the Codex hooks file: {text}"),
                format!("repair {} so that it is valid JSON", path.display()),
            )],
            Vec::new(),
        ),
    };
    problems.extend(trust_problems(context, &path, &sound));
    if !problems.is_empty() {
        return problems;
    }
    if context.starts_programs {
        asked::problems(context)
    } else {
        recorded(&context.home)
    }
}

/// What Codex answered upkeep, when it was asked about `~/.codex/hooks.json`
/// and `~/.codex/config.toml` as they are now and did not answer
/// "trusted": each problem as it was recorded, said to be upkeep's. An
/// answer older than either file, or none, says nothing.
fn recorded(home: &Path) -> Vec<Problem> {
    let record = record::read(home);
    let Some(asked) = record.hooks_asked(Provider::Codex) else {
        return Vec::new();
    };
    if asked.answer != HooksAnswer::NotTrusted
        || !asked.is_about(&[&hooks_file(home), &config_file(home)])
    {
        return Vec::new();
    }
    asked
        .problems
        .iter()
        .map(|found| {
            problem(
                format!("when upkeep last asked, {}", found.problem),
                found.fix.clone(),
            )
        })
        .collect()
}

/// Asks the Codex found in `folders` whether it runs the managed hook
/// entries in `~/.codex`, for upkeep to record, with the two files the
/// answer is about as they were just before it asked. Whatever Codex does,
/// it ends within the exchange's deadline.
pub fn asked_for_upkeep(home: &Path, folders: &[PathBuf]) -> HooksAsked {
    let files = vec![
        FileStamp::of(&hooks_file(home)),
        FileStamp::of(&config_file(home)),
    ];
    let asked_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let answered = match find_program(folders, PROGRAM) {
        Some(codex) => asked::own_problems(home, &codex),
        None => Err(format!("`{PROGRAM}` was not found")),
    };
    let (answer, reason, problems) = match answered {
        Ok(problems) if problems.is_empty() => (HooksAnswer::Trusted, None, problems),
        Ok(problems) => (HooksAnswer::NotTrusted, None, problems),
        Err(why) => (HooksAnswer::NotAnswered, Some(why), Vec::new()),
    };
    HooksAsked {
        asked_at,
        answer,
        reason,
        problems,
        files,
    }
}

/// The top-level keys Codex knows in a hooks file.
const KNOWN_KEYS: [&str; 2] = ["description", "hooks"];

/// The problem with a hooks file that has a top-level key Codex does not
/// know: Codex then drops the whole file, and runs no entry in it
/// (`docs/hooks.md`, "Where hooks are read"). A key is the owner's text,
/// so it is shown on one line.
fn dropped_by_codex(file: &Value, path: &Path) -> Option<Problem> {
    let unknown: Vec<String> = file
        .as_object()?
        .keys()
        .filter(|key| !KNOWN_KEYS.contains(&key.as_str()))
        .map(|key| key.replace(char::is_control, " "))
        .collect();
    if unknown.is_empty() {
        return None;
    }
    let keys: Vec<&str> = unknown.iter().map(String::as_str).collect();
    let (key, it) = if keys.len() == 1 {
        ("key", "it")
    } else {
        ("keys", "them")
    };
    Some(problem(
        format!(
            "{} has the top-level {key} {}, and Codex drops a hooks file with any top-level \
             key but `description` and `hooks`, so it runs no hook entry in it",
            path.display(),
            listed(&keys)
        ),
        format!(
            "only the owner can act: take {it} out of {}",
            path.display()
        ),
    ))
}

/// A managed hook entry that is as install writes it, and where it stands
/// in the hooks file.
struct Placed {
    event: &'static str,
    group: usize,
    handler: usize,
}

/// The managed hook entries in `file` that `findings` say nothing against:
/// the only ones whose trust is worth asking about. Install rewrites the
/// others, and the owner's approval is owed for what it writes.
fn sound_entries(file: &Value, findings: &[Finding]) -> Vec<Placed> {
    let handlers = hook_entries::handlers(file);
    ENTRIES
        .hooks
        .iter()
        .filter(|hook| {
            findings
                .iter()
                .all(|finding| finding.unsound_event() != Some(hook.event))
        })
        .filter_map(|hook| {
            let found = handlers.iter().find(|found| {
                found.event == hook.event && found.command == ENTRIES.owned.command
            })?;
            Some(Placed {
                event: hook.event,
                group: found.group_index,
                handler: found.handler_index,
            })
        })
        .collect()
}

/// What in Codex's configuration keeps the `sound` entries of the hooks
/// file at `hooks` from running. A record counts under the hooks file's
/// path as Babylon names it and under the path it resolves to.
fn trust_problems(context: &Context, hooks: &Path, sound: &[Placed]) -> Vec<Problem> {
    let config = config_file(&context.home);
    let config = config.display();
    let trust = match Trust::read(&config_file(&context.home)) {
        Ok(trust) => trust,
        Err(text) => {
            return vec![problem(
                format!("cannot read {config}, where Codex keeps its trust records: {text}"),
                format!("repair {config} so that it is valid TOML"),
            )];
        }
    };
    let mut problems = Vec::new();
    if let Some(key) = trust.hooks_off() {
        problems.push(problem(
            format!(
                "{config} has `{key} = false` under `[features]`, which turns every hook off, \
                 so Codex skips the managed hook entries in {}",
                hooks.display()
            ),
            format!("only the owner can act: remove `{key} = false` from `[features]` in {config}"),
        ));
    }
    let resolved = fs::canonicalize(hooks).ok();
    let files = [Some(hooks), resolved.as_deref()];
    let mut untrusted = Vec::new();
    let mut off = Vec::new();
    let mut off_records = Vec::new();
    for entry in sound {
        let found = files.into_iter().flatten().find_map(|file| {
            let key = trust::key(file, entry.event, entry.group, entry.handler);
            match trust.standing(&key) {
                Standing::Untrusted => None,
                standing => Some((standing, key)),
            }
        });
        match found {
            None => untrusted.push(entry.event),
            Some((Standing::Off, key)) => {
                off.push(entry.event);
                off_records.push(format!("[hooks.state.\"{key}\"]"));
            }
            Some(_) => {}
        }
    }
    let skipped = |events: &[&str]| {
        format!(
            "Codex skips the managed hook {} for {} in {}",
            if events.len() == 1 {
                "entry"
            } else {
                "entries"
            },
            listed(events),
            hooks.display()
        )
    };
    if !untrusted.is_empty() {
        problems.push(problem(
            format!(
                "{}: {config} holds no trust record for {}",
                skipped(&untrusted),
                if untrusted.len() == 1 { "it" } else { "them" }
            ),
            APPROVE.to_string(),
        ));
    }
    if !off.is_empty() {
        let records: Vec<&str> = off_records.iter().map(String::as_str).collect();
        problems.push(problem(
            format!(
                "{}: {} in {config} {} `enabled = false`",
                skipped(&off),
                if off.len() == 1 {
                    "its trust record"
                } else {
                    "their trust records"
                },
                if off.len() == 1 { "has" } else { "have" }
            ),
            format!(
                "only the owner can act: remove `enabled = false` from {} in {config}",
                listed(&records)
            ),
        ));
    }
    problems
}

/// `names`, each as code, as a sentence lists them: `a`, `b` and `c`.
fn listed(names: &[&str]) -> String {
    let names: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// Where Codex is installed, its configuration holds Babylon's server
/// entry and selection, as install writes them. A selection that is not
/// Babylon's, which install keeps unless the owner passes
/// `--replace-statusline`, is the owner's decision and passes, unless
/// Babylon's server entry was left beside it. Not installed, nothing is
/// missing.
///
/// When they are there, and `CODEX_HOME` names a folder (the context's
/// `codex_home`), the configuration Codex reads from that folder must hold
/// them too. Orca copies them in when it opens a Codex session; Babylon
/// never writes there.
pub fn statusline(context: &Context) -> Vec<Problem> {
    if context.not_installed || !is_present(&context.home) {
        return Vec::new();
    }
    let config = config_file(&context.home);
    let shown = config.display();
    let found = match found(&config, &context.home) {
        Ok(Some(found)) => found,
        Ok(None) => {
            return vec![problem(
                format!("there is no {shown}, so Codex does not show Babylon's statusline"),
                install_fix(context),
            )];
        }
        Err(text) => {
            return vec![problem(
                format!("Babylon's statusline cannot be registered in {shown}: {text}"),
                format!(
                    "repair {shown} as the problem says, then {}",
                    install_fix(context)
                ),
            )];
        }
    };
    // Install takes this entry out: Codex starts every server entry in
    // every session, and this one would run for a statusline not shown.
    if found.selection == OnInstall::Keep && found.entry {
        return vec![problem(
            format!(
                "{shown} holds Babylon's server entry `[mcp_servers.babylon-statusline]`, which \
                 Codex starts in every session though the selection is the owner's"
            ),
            format!("{}, which takes the entry out", install_fix(context)),
        )];
    }
    let selection = match found.selection {
        OnInstall::Leave | OnInstall::Keep => None,
        OnInstall::Take { .. } => Some("Babylon's selection `tui.status_line_provider`"),
        OnInstall::Rewrite => {
            Some("Babylon's selection `tui.status_line_provider` as install writes it")
        }
    };
    let entry = (!found.entry && found.selection != OnInstall::Keep)
        .then_some("Babylon's server entry `[mcp_servers.babylon-statusline]`");
    let lacks: Vec<&str> = entry.into_iter().chain(selection).collect();
    if lacks.is_empty() && found.turned_off {
        return vec![turned_off(&config)];
    }
    if lacks.is_empty() {
        let registered = found.entry && found.selection == OnInstall::Leave;
        return match context.codex_home.as_deref() {
            // `CODEX_HOME` naming `~/.codex` itself finds the same file.
            Some(folder) if registered => codex_home_copy(context, folder),
            _ => Vec::new(),
        };
    }
    vec![problem(
        format!(
            "{shown} lacks {}, so Codex does not show Babylon's statusline",
            lacks.join(" and ")
        ),
        install_fix(context),
    )]
}

/// The owner turned Babylon's server entry off in the configuration
/// `config`, an option install keeps.
fn turned_off(config: &Path) -> Problem {
    let shown = config.display();
    problem(
        format!(
            "{shown} sets `enabled = false` on Babylon's server entry \
             `[mcp_servers.babylon-statusline]`, so Codex does not show Babylon's statusline"
        ),
        format!("only the owner can act: delete `enabled = false` from that entry in {shown}"),
    )
}

/// Where Orca keeps a Codex home folder for each account, inside the home
/// directory. Orca copies `~/.codex/config.toml` into it each time it
/// opens a Codex session (`docs/statusline.md`).
const ORCA_CODEX_ACCOUNTS: &str = "Library/Application Support/orca/codex-accounts";

/// The configuration in `folder`, which `CODEX_HOME` names, holds the
/// Babylon entries `~/.codex/config.toml` holds.
fn codex_home_copy(context: &Context, folder: &Path) -> Vec<Problem> {
    let copy = found(&config_in(folder), &context.home).ok().flatten();
    if let Some(copy) = copy
        && copy.entry
        && copy.selection == OnInstall::Leave
    {
        return match copy.turned_off {
            true => vec![turned_off(&config_in(folder))],
            false => Vec::new(),
        };
    }
    let config = config_file(&context.home);
    let fix = if folder.starts_with(context.home.join(ORCA_CODEX_ACCOUNTS)) {
        format!(
            "only the owner can act: open a new Codex session in Orca, which copies them in \
             from {}; Babylon does not edit {}",
            config.display(),
            folder.display()
        )
    } else {
        format!(
            "only the owner can act: Babylon registers only in {}, so copy its entries into {} \
             or start Codex without `CODEX_HOME`",
            config.display(),
            config_in(folder).display()
        )
    };
    vec![problem(
        format!(
            "`CODEX_HOME` is {}, and {} does not hold the Babylon entries {} holds, so Codex \
             started with it does not show Babylon's statusline",
            folder.display(),
            config_in(folder).display(),
            config.display()
        ),
        fix,
    )]
}

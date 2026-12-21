//! The half of the `codex-hooks` check that asks Codex itself (ADR 0021):
//! which of Babylon's managed hook entries it lists, and whether it would
//! run each. `babylon doctor` runs it once the files give nothing to
//! report, and upkeep runs it for the upkeep record; session start never
//! does, since it starts a program, and reads upkeep's answer instead.
//!
//! The files can show that a trust record stands where an entry is. Only
//! Codex can say whether the record still matches the entry: it reports
//! one that does not as `modified`, and skips the entry.
//!
//! `~/.codex` is asked about first. When `CODEX_HOME` names another
//! folder, Codex started there reads that folder's copy of the hooks and
//! of the trust records, so it is asked about that folder too.

use std::fs;
use std::path::{Path, PathBuf};

use super::super::app_server;
use super::super::hooks_file::{ENTRIES, MANAGED_COMMAND, hooks_file, hooks_file_in};
use super::super::{PROGRAM, config_in, folder};
use super::ORCA_CODEX_ACCOUNTS;
use crate::health::{Context, DOCTOR, Problem, find_program, problem, search_path};

/// What Codex says against the managed hook entries: one it does not
/// list, one it does not trust, one turned off. A Codex that cannot be
/// asked is one problem, on one line.
pub(super) fn problems(context: &Context) -> Vec<Problem> {
    let Some(codex) = find_program(&search_path(&context.home), PROGRAM) else {
        return vec![problem(
            format!("could not ask Codex which hook entries it runs: `{PROGRAM}` is not on PATH"),
            format!("run `{DOCTOR}` where `{PROGRAM}` is on PATH"),
        )];
    };
    let own = folder(&context.home);
    let found = reported(&context.home, &codex, &Asked::Own(own.clone()));
    if !found.is_empty() {
        return found;
    }
    match context.codex_home.as_deref().map(absolute) {
        Some(copy) if !same_folder(&copy, &own) => {
            reported(&context.home, &codex, &Asked::Copy(copy))
        }
        _ => Vec::new(),
    }
}

/// What the Codex at `codex` says against the managed hook entries in
/// `~/.codex`, for upkeep, which records it: the error is why Codex could
/// not be asked.
pub(super) fn own_problems(home: &Path, codex: &Path) -> Result<Vec<Problem>, String> {
    problems_in(home, codex, &Asked::Own(folder(home)))
}

/// [`problems_in`], with a Codex that could not be asked as one problem.
fn reported(home: &Path, codex: &Path, asked: &Asked) -> Vec<Problem> {
    problems_in(home, codex, asked).unwrap_or_else(|why| {
        vec![problem(
            format!(
                "could not ask Codex which hook entries it runs with `CODEX_HOME` set to {}: \
                 {why}",
                asked.folder().display()
            ),
            format!(
                "run `{DOCTOR}` again; if it says the same, start Codex and open `/hooks`, \
                 which lists each hook entry and whether Codex trusts it"
            ),
        )]
    })
}

/// A Codex home folder Codex is asked about.
enum Asked {
    /// `~/.codex`, where Babylon registers.
    Own(PathBuf),
    /// The folder `CODEX_HOME` names, which Babylon never writes.
    Copy(PathBuf),
}

impl Asked {
    fn folder(&self) -> &Path {
        match self {
            Asked::Own(folder) | Asked::Copy(folder) => folder,
        }
    }

    /// Codex as the problem names it.
    fn codex(&self) -> String {
        match self {
            Asked::Own(_) => "Codex".to_string(),
            Asked::Copy(folder) => {
                format!(
                    "Codex started with `CODEX_HOME` set to {}",
                    folder.display()
                )
            }
        }
    }

    /// What the owner does about an entry Codex does not trust.
    fn approve(&self) -> String {
        match self {
            Asked::Own(_) => super::APPROVE.to_string(),
            Asked::Copy(folder) => format!(
                "only the owner can act: start Codex with `CODEX_HOME` set to {} and choose \
                 \"Trust all and continue\"",
                folder.display()
            ),
        }
    }

    /// What the owner does about an entry Codex does not list.
    fn list(&self, home: &Path) -> String {
        let registered = hooks_file(home);
        match self {
            Asked::Own(_) => format!(
                "only the owner can act: {} holds the entry and Codex does not read it from \
                 there; start Codex and open `/hooks` to see the hooks it reads",
                registered.display()
            ),
            Asked::Copy(folder) if folder.starts_with(home.join(ORCA_CODEX_ACCOUNTS)) => {
                format!(
                    "only the owner can act: open a new Codex session in Orca, which copies \
                     the entries in from {}; Babylon does not edit {}",
                    registered.display(),
                    folder.display()
                )
            }
            Asked::Copy(folder) => format!(
                "only the owner can act: Babylon registers only in {}, so copy its entries \
                 into {} and approve them in Codex started with that `CODEX_HOME`, or start \
                 Codex without `CODEX_HOME`",
                registered.display(),
                hooks_file_in(folder).display()
            ),
        }
    }
}

/// What the Codex at `codex` says against the managed hook entries when
/// its home folder is the `asked` one. The error is one line saying why
/// Codex could not be asked.
fn problems_in(home: &Path, codex: &Path, asked: &Asked) -> Result<Vec<Problem>, String> {
    let folder = asked.folder();
    let listed = app_server::hooks_listed(codex, folder, MANAGED_COMMAND)?;
    let who = asked.codex();
    let mut problems = Vec::new();
    for hook in ENTRIES.hooks {
        if !listed
            .iter()
            .any(|entry| entry.event == listed_name(hook.event))
        {
            problems.push(problem(
                format!(
                    "{who} does not list a managed hook entry for `{}`, so it runs none",
                    hook.event
                ),
                asked.list(home),
            ));
        }
    }
    for entry in &listed {
        let entry_named = format!(
            "{who} reports the managed hook entry for `{}`{}",
            table_name(&entry.event),
            entry
                .source
                .as_ref()
                .map_or(String::new(), |source| format!(" in {source}"))
        );
        if entry.trust != "trusted" {
            // Codex runs an entry of a managed file, `managed`, without the
            // owner's approval. It is still not the entry Babylon wrote.
            let skipped = match entry.trust.as_str() {
                "untrusted" | "modified" => ", and skips it",
                _ => "",
            };
            problems.push(problem(
                format!("{entry_named} as `{}`, not `trusted`{skipped}", entry.trust),
                asked.approve(),
            ));
        } else if !entry.enabled {
            problems.push(problem(
                format!("{entry_named} as turned off, and skips it"),
                format!(
                    "only the owner can act: remove `enabled = false` from the entry's trust \
                     record in {}",
                    config_in(folder).display()
                ),
            ));
        }
    }
    Ok(problems)
}

/// The event `listed`, which is as Codex lists it (`preToolUse`), as the
/// hook table names it (`PreToolUse`). An event the table does not have
/// stays as Codex wrote it.
fn table_name(listed: &str) -> &str {
    ENTRIES
        .hooks
        .iter()
        .map(|hook| hook.event)
        .find(|event| listed_name(event) == listed)
        .unwrap_or(listed)
}

/// The hook table's `event` as Codex lists it: `PreToolUse` as
/// `preToolUse`.
fn listed_name(event: &str) -> String {
    let mut letters = event.chars();
    match letters.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + letters.as_str(),
        None => String::new(),
    }
}

/// `folder` as a path from the root. Codex is started inside the folder it
/// is asked about, where a relative `CODEX_HOME` would name another one.
fn absolute(folder: &Path) -> PathBuf {
    std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf())
}

/// Whether the two paths name one folder.
fn same_folder(one: &Path, other: &Path) -> bool {
    one == other
        || matches!(
            (fs::canonicalize(one), fs::canonicalize(other)),
            (Ok(one), Ok(other)) if one == other
        )
}

//! What is wrong with a provider's managed hook entries, said as health
//! problems, each with its fix: the same words whichever provider's file
//! it is.

use std::path::Path;

use super::{Entries, Finding};
use crate::health::{Context, Problem, install_fix, problem};

/// `findings` about the managed hook entries in the file at `path`, as
/// problems with their fixes.
pub fn problems(
    entries: &Entries,
    path: &Path,
    findings: Vec<Finding>,
    context: &Context,
) -> Vec<Problem> {
    let shown = path.display();
    findings
        .into_iter()
        // Not installed, no hook entry is missing: install adds them all.
        .filter(|finding| !(context.not_installed && matches!(finding, Finding::Missing { .. })))
        .map(|finding| match finding {
            Finding::Missing { event } => problem(
                format!("{shown} has no managed hook entry for `{event}`"),
                install_fix(context),
            ),
            Finding::Repeated { event, count } => problem(
                format!("{shown} holds {count} managed hook entries for `{event}`"),
                format!("{}, which keeps one", install_fix(context)),
            ),
            Finding::Misshapen { event } => problem(
                format!(
                    "the managed hook entry for `{event}` in {shown} has another matcher, timeout \
                     or failure rule than Babylon's hook table"
                ),
                install_fix(context),
            ),
            Finding::Former { event, command } => problem(
                format!(
                    "the managed hook entry for `{event}` in {shown} runs `{command}`, the \
                     command an older release wrote; it should run `{}`",
                    entries.owned.command
                ),
                install_fix(context),
            ),
            Finding::Stale { event } => problem(
                format!(
                    "{shown} holds a managed hook entry for `{event}`, which Babylon no longer handles"
                ),
                install_fix(context),
            ),
            Finding::OtherForm { event, command } | Finding::Elsewhere { event, command } => {
                other_form(entries, &shown.to_string(), &event, &command)
            }
        })
        .collect()
}

/// A handler that runs `babylon hook` under another spelling: no managed
/// hook entry.
pub fn other_form(entries: &Entries, path: &str, event: &str, command: &str) -> Problem {
    let mut exact = format!("`{}`", entries.owned.command);
    for former in entries.owned.former {
        exact.push_str(&format!(", or `{former}` as an older release wrote it"));
    }
    problem(
        format!(
            "{path} runs `babylon hook` for `{event}` as `{command}`, a spelling no `babylon \
             install` or `uninstall` recognises as a managed hook entry, so it outlives both"
        ),
        format!(
            "delete that handler from {path}; Babylon only ever changes a handler whose \
             command is exactly {exact}"
        ),
    )
}

//! Claude Code's health checks: what `babylon doctor` and the
//! `SessionStart` hook find wrong with what Babylon registered in Claude
//! Code's settings, and what fixes it.

use super::settings::{self, Finding};
use crate::health::{Context, Problem, install_fix, problem};
use crate::install;
use crate::projects::Roots;
use crate::statusline_slot::OnInstall;

/// The user-level settings hold one managed hook entry for each row of the
/// hook table, as the table says, and nothing else runs `babylon hook`.
pub fn hooks(context: &Context) -> Vec<Problem> {
    let user = settings::user_settings(&context.home);
    let user = user.display();
    let findings = match settings::inspect_user(&context.home) {
        Ok(findings) => findings,
        Err(text) => {
            return vec![problem(
                format!("cannot read the Claude Code settings: {text}"),
                format!(
                    "repair {user} so that it is valid JSON; Claude Code cannot read it either"
                ),
            )];
        }
    };
    findings
        .into_iter()
        // Not installed, no hook entry is missing: install adds them all.
        .filter(|finding| !(context.not_installed && matches!(finding, Finding::Missing { .. })))
        .map(|finding| match finding {
            Finding::Missing { event } => problem(
                format!("{user} has no managed hook entry for `{event}`"),
                install_fix(context),
            ),
            Finding::Repeated { event, count } => problem(
                format!("{user} holds {count} managed hook entries for `{event}`"),
                format!("{}, which keeps one", install_fix(context)),
            ),
            Finding::Misshapen { event } => problem(
                format!(
                    "the managed hook entry for `{event}` in {user} has another matcher, timeout \
                     or failure rule than Babylon's hook table"
                ),
                install_fix(context),
            ),
            Finding::Former { event, command } => problem(
                format!(
                    "the managed hook entry for `{event}` in {user} runs `{command}`, the \
                     command an older release wrote; it should run `{}`",
                    settings::MANAGED_COMMAND
                ),
                install_fix(context),
            ),
            Finding::Stale { event } => problem(
                format!(
                    "{user} holds a managed hook entry for `{event}`, which Babylon no longer handles"
                ),
                install_fix(context),
            ),
            Finding::OtherForm { event, command } | Finding::Elsewhere { event, command } => {
                other_form(&user.to_string(), &event, &command)
            }
        })
        .collect()
}

/// The user-level settings hold Babylon's statusline as install writes it.
/// A statusline that is not Babylon's, which install keeps unless the
/// owner passes `--replace-statusline`, is the owner's decision and
/// passes. Settings that cannot be read as JSON are the hooks check's to
/// report. Not installed, nothing is missing.
pub fn statusline(context: &Context) -> Vec<Problem> {
    if context.not_installed {
        return Vec::new();
    }
    let user = settings::user_settings(&context.home);
    let user = user.display();
    let text = match settings::statusline_on_install(&context.home) {
        Ok(None | Some(OnInstall::Leave | OnInstall::Keep)) => return Vec::new(),
        Ok(Some(OnInstall::Take { .. })) => {
            format!("{user} has no `statusLine`, so Claude Code does not show Babylon's statusline")
        }
        Ok(Some(OnInstall::Rewrite)) => format!(
            "the `statusLine` in {user} runs Babylon's statusline but is not what install writes"
        ),
        Err(text) => {
            return vec![problem(
                format!("Babylon's statusline cannot be registered in {user}: {text}"),
                format!(
                    "repair {user} as the problem says, then {}",
                    install_fix(context)
                ),
            )];
        }
    };
    vec![problem(text, install_fix(context))]
}

/// A handler that runs `babylon hook` under another spelling: no managed
/// hook entry.
fn other_form(path: &str, event: &str, command: &str) -> Problem {
    problem(
        format!(
            "{path} runs `babylon hook` for `{event}` as `{command}`, a spelling no `babylon \
             install` or `uninstall` recognises as a managed hook entry, so it outlives both"
        ),
        format!(
            "delete that handler from {path}; Babylon only ever changes a handler whose \
             command is exactly `{}`, or `{}` as an older release wrote it",
            settings::MANAGED_COMMAND,
            settings::FORMER_COMMAND
        ),
    )
}

/// No project's own settings hold a managed hook entry as well. Reads
/// the settings of the checkout and of every project.
pub fn project_settings(context: &Context) -> Vec<Problem> {
    let Some(checkout) = &context.checkout else {
        return Vec::new();
    };
    let user = settings::user_settings(&context.home);
    let folders = install::project_folders(Roots {
        checkout,
        home: &context.home,
    });
    let mut problems = Vec::new();
    for (path, findings) in settings::inspect_elsewhere(&context.home, &folders) {
        let shown = path.display().to_string();
        let mut events = Vec::new();
        for finding in findings {
            match finding {
                Finding::Elsewhere { event, .. } => events.push(event),
                Finding::OtherForm { event, command } => {
                    problems.push(other_form(&shown, &event, &command));
                }
                _ => {}
            }
        }
        if !events.is_empty() {
            problems.push(problem(
                format!(
                    "{shown} also holds a managed hook entry ({}), which {} already does, so \
                     Claude Code runs the hook twice",
                    events.join(", "),
                    user.display()
                ),
                format!(
                    "delete the managed hook entries from {shown}; `babylon install` only ever \
                     registers them in {}",
                    user.display()
                ),
            ));
        }
    }
    problems
}

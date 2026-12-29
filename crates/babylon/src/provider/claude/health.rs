//! Claude Code's health checks: what `babylon doctor` and the
//! `SessionStart` hook find wrong with what Babylon registered in Claude
//! Code's settings, and what fixes it.

use std::path::Path;

use super::super::hook_entries::{self, Finding};
use super::settings;
use crate::health::{Context, Problem, install_fix, problem};
use crate::install;
use crate::projects::Roots;
use crate::statusline_slot::OnInstall;

/// The user-level settings hold one managed hook entry for each row of the
/// hook table, as the table says, nothing else runs `babylon hook`, and
/// Claude Code is not told to run no hooks at all.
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
    let mut problems = hook_entries::problems(
        &settings::ENTRIES,
        &settings::user_settings(&context.home),
        findings,
        context,
    );
    // Not installed, there is nothing of Babylon's to turn off.
    if !context.not_installed
        && let Some(file) = settings::hooks_turned_off(&context.home)
    {
        problems.push(turned_off(&file, ""));
    }
    problems
}

/// Every hook is turned off by the settings file `file`. `reach` ends the
/// sentence with where that counts.
fn turned_off(file: &Path, reach: &str) -> Problem {
    let file = file.display();
    problem(
        format!(
            "{file} sets `disableAllHooks` to true, so Claude Code runs none of Babylon's hooks \
             and does not show its statusline{reach}"
        ),
        format!("only the owner can act: delete `disableAllHooks` from {file}, or set it to false"),
    )
}

/// The user-level settings hold Babylon's statusline with all it needs.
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
            "the `statusLine` in {user} runs Babylon's statusline without the `type` or \
             `refreshInterval` it needs"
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

/// The user-level settings have Claude Code add no attribution to commits or
/// pull requests. The setting is the owner's: Babylon never writes it.
/// Settings that cannot be read as JSON are the hooks check's to report.
pub fn attribution(context: &Context) -> Vec<Problem> {
    if context.not_installed {
        return Vec::new();
    }
    let added = settings::attribution_added(&context.home);
    if added.is_empty() {
        return Vec::new();
    }
    let user = settings::user_settings(&context.home);
    let user = user.display();
    let places: Vec<&str> = added.iter().map(|added| added.to).collect();
    let keys = added
        .iter()
        .map(|added| format!("`attribution.{}`", added.key));
    let keys = keys.collect::<Vec<_>>().join(" and ");
    vec![problem(
        format!(
            "Claude Code adds its attribution to {}: {user} does not set {keys} to \"\"",
            places.join(" and ")
        ),
        format!("only the owner can act: set {keys} to \"\" in {user}"),
    )]
}

/// No project's own settings hold a managed hook entry as well, or turn
/// every hook off. Reads the settings of the checkout and of every project.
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
                    problems.push(hook_entries::other_form(
                        &settings::ENTRIES,
                        &shown,
                        &event,
                        &command,
                    ));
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
    let turned_off_in = settings::hooks_turned_off_in(&context.home, &folders);
    problems.extend(
        turned_off_in
            .iter()
            .map(|file| turned_off(file, " in that project")),
    );
    problems
}

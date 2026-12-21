//! Codex's health checks: what `babylon doctor` finds wrong with what
//! Babylon registered in Codex's configuration, and what fixes it.

use std::path::Path;

use super::{config_file, config_in, found, is_present};
use crate::health::{Context, Problem, install_fix, problem};
use crate::statusline_slot::OnInstall;

/// Where Codex is installed, its configuration holds Babylon's server
/// entry and selection, as install writes them. A selection that is not
/// Babylon's, which install keeps unless the owner passes
/// `--replace-statusline`, is the owner's decision and passes, unless
/// Babylon's server entry was left beside it. Not installed, nothing is
/// missing.
///
/// When they are there, and `CODEX_HOME` names a folder (`codex_home`),
/// the configuration Codex reads from that folder must hold them too. Orca
/// copies them in when it opens a Codex session; Babylon never writes
/// there.
pub fn statusline(context: &Context, codex_home: Option<&Path>) -> Vec<Problem> {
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
    if lacks.is_empty() {
        let registered = found.entry && found.selection == OnInstall::Leave;
        return match codex_home {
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

/// Where Orca keeps a Codex home folder for each account, inside the home
/// directory. Orca copies `~/.codex/config.toml` into it each time it
/// opens a Codex session (`docs/statusline.md`).
const ORCA_CODEX_ACCOUNTS: &str = "Library/Application Support/orca/codex-accounts";

/// The configuration in `folder`, which `CODEX_HOME` names, holds the
/// Babylon entries `~/.codex/config.toml` holds.
fn codex_home_copy(context: &Context, folder: &Path) -> Vec<Problem> {
    let copied = found(&config_in(folder), &context.home).is_ok_and(|found| {
        found.is_some_and(|found| found.entry && found.selection == OnInstall::Leave)
    });
    if copied {
        return Vec::new();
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

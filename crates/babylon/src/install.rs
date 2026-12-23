//! `babylon install`, `babylon uninstall` and `babylon rollback` (ADR 0008).
//!
//! Install puts a build of Babylon where Claude Code's hooks can rely on
//! it, outside any checkout, and registers the hooks:
//!
//! ```text
//! ~/.local/share/babylon/releases/<release>/babylon      the binaries of one build
//! ~/.local/share/babylon/releases/<release>/statusline
//! ~/.local/share/babylon/releases/<release>/install.toml where its checkout is
//! ~/.local/share/babylon/skills/project-bootstrap/       the skill for creating a project
//! ~/.agents/skills/project-bootstrap                     -> that folder
//! ~/.claude/skills/project-bootstrap                     -> that folder
//! ~/.local/bin/babylon          -> the release's babylon      the stable symlinks
//! ~/.local/bin/statusline       -> the release's statusline
//! ~/.local/bin/babylon-previous -> the babylon of the release active before
//! ~/.local/state/babylon/install.toml                     the install record
//! ~/.local/state/babylon/registry-snapshot.toml           the last-known-good registry
//! ~/.local/state/babylon/claude-settings.backup.json      the settings before the last change
//! ~/.local/state/babylon/claude-statusline.original.json  the statusline Babylon replaced
//! ~/.local/state/babylon/codex-config.backup.toml         Codex's configuration before the last change
//! ~/.local/state/babylon/codex-statusline.original.toml   the Codex statusline selection Babylon replaced
//! ~/.local/state/babylon/codex-hooks.backup.json          Codex's hooks file before the last change
//! ~/.local/state/babylon/codex-hooks.created              stands while the hooks file is one install created
//! ~/.local/state/babylon/agents/                          what each agent holds, written by hooks
//! ~/.local/state/babylon/self-test/                       scratch, only while install runs
//! ~/.claude/settings.json                                 gains the managed hook entries
//!                                                         and Babylon's statusline
//! ~/.codex/hooks.json                                     gains the managed hook entries, where
//!                                                         Codex is installed
//! ~/.codex/config.toml                                    gains Babylon's MCP server entry and
//!                                                         statusline selection, where Codex is installed
//! ~/Library/LaunchAgents/dev.babylon.upkeep<home>.plist   the upkeep job file (ADR 0019)
//! ```
//!
//! These places are fixed under the home directory; no environment variable
//! moves them. When `CLAUDE_CONFIG_DIR` says Claude Code keeps its settings
//! somewhere else, both commands refuse instead of following it. A
//! release's name is the version plus a fingerprint of its binaries, so
//! installing the same build twice finds everything in place and writes
//! nothing, while a new build gets a new folder and never overwrites the
//! one in use.
//!
//! The order matters. Install registers the hooks last, when the binary and
//! the install record they need are in place. Uninstall removes the hook
//! entries first, and stops if it cannot: a hook entry naming a binary that
//! is gone would block every tool call (ADR 0005). For the same reason it
//! takes the managed hook entries out of the projects' own settings files
//! too, and removes nothing when one of those files cannot be edited.
//!
//! The statusline is registered with the hooks, in the same rewrite of the
//! settings, and taken out with them. A statusline that is not Babylon's
//! is replaced only when install is given `--replace-statusline`; what was
//! there is saved first, and uninstall puts it back unless the owner has
//! set another one since (see `statusline_slot`).
//!
//! A broken `babylon` blocks every tool call too, so a new build becomes
//! the active release only in a way that can be undone by one command:
//!
//! 1. The candidate is put in its release folder and self-tested there
//!    (see `self_test`). A candidate that fails is removed again and
//!    nothing else changes.
//! 2. `babylon-previous` is pointed at the release that is active now, if
//!    that release still starts, so the way back exists before the way
//!    forward is taken. A release that does not start is nothing to go
//!    back to: `babylon-previous` then stays on the one before it.
//! 3. The stable symlinks move to the candidate, each in one atomic step.
//! 4. The activation is written down ([`record_activation`]): the registry
//!    snapshot and the install record, under a new installation identity.
//! 5. Releases that no stable symlink names, and that none named when the
//!    install began, are removed. A release this install moved a stable
//!    symlink off stays until the next one ([`Layout::prune`]).
//!
//! `babylon rollback` repeats steps 3 and 4 for the release
//! `babylon-previous` names. It leaves `babylon-previous` where it is, so
//! running it twice ends on the same release as running it once.
//!
//! An install or rollback can be killed between steps 3 and 4. The new
//! release then runs while the install record still carries the identity
//! of the old one. A hook notices, because that identity names a release
//! other than the one the hook runs from, and trusts no state tagged with
//! it (see `checkout::Located`).
//!
//! [`record_activation`]: activation::record_activation
//! [`Layout::prune`]: layout::Layout::prune

use std::path::Path;

use crate::provider::Provider;
use crate::statusline_slot::{SavedOriginal, StatuslineSlot};

mod activation;
mod layout;
mod rollback;
mod skill;
mod status;
mod uninstall;
mod upkeep_job;

pub use activation::install;
pub use layout::statusline_symlink;
pub use rollback::rollback;
pub use status::{
    SymlinkFix, active_complete_release, active_release, project_folders, recovery_command,
    symlink_problems,
};
pub use uninstall::uninstall;

/// The choices `babylon install` is given on its command line. Every one
/// is off unless its flag is there (ADR 0016: no command asks a question).
#[derive(Clone, Copy, Default)]
pub struct Options {
    /// `--launchd`: also make launchd run the upkeep job. Only then is
    /// `launchctl` started (ADR 0019).
    pub launchd: bool,
    /// `--replace-statusline`: the owner's authorization to replace a
    /// provider's statusline that is not Babylon's. It is one choice for
    /// every provider install registers the statusline with.
    pub replace_statusline: bool,
}

impl Options {
    /// How an install given these options treats a provider's statusline
    /// slot: the owner's one answer to "may it be replaced", and `saved`,
    /// where that provider's original is kept.
    fn slot(self, saved: &SavedOriginal) -> StatuslineSlot<'_> {
        StatuslineSlot {
            replace: self.replace_statusline,
            saved,
        }
    }
}

/// The two binaries of a release, by name.
const BABYLON: &str = "babylon";
const STATUSLINE: &str = "statusline";

/// The binaries of a release, which are also the stable symlinks' names.
const BINARIES: [&str; 2] = [BABYLON, STATUSLINE];

/// The stable symlink that keeps the previous release reachable: it names
/// the `babylon` of the release that was active before the last install.
const PREVIOUS: &str = "babylon-previous";

/// Every stable symlink Babylon owns in `~/.local/bin`.
const STABLE_SYMLINKS: [&str; 3] = [BABYLON, STATUSLINE, PREVIOUS];

/// A file in the install record's format kept inside each release folder,
/// naming the checkout the release was installed from. Rollback reads the
/// checkout from it when the install record itself is missing or damaged.
/// Its `installation_id` is the release's bare name, which is not an
/// installation identity: no state is ever trusted under it.
const RELEASE_RECORD: &str = "install.toml";

/// The version of the build that is running, which install records.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The command that recovers from a broken current binary when a previous
/// release is kept. It is written with the `~`, like the managed hook
/// command, so it can be pasted into a shell on any machine.
pub const RECOVER_BY_ROLLBACK: &str = "~/.local/bin/babylon-previous rollback";

/// The command that takes the managed hook entries out when there is no previous
/// release to go back to.
pub const RECOVER_BY_UNINSTALL: &str = "~/.local/bin/babylon uninstall";

/// The environment variable that makes Claude Code keep its settings in a
/// folder other than `~/.claude`.
const CLAUDE_CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// Refuses to run while Claude Code is told to read its settings from
/// another folder. Babylon manages `~/.claude/settings.json` only (ADR
/// 0008). It does not follow the variable, and editing the usual file
/// would register hooks Claude Code never sees. The variable is read for
/// this refusal and nothing else.
fn check_settings_location(home: &Path) -> Result<(), String> {
    if std::env::var_os(CLAUDE_CONFIG_DIR).is_none() {
        return Ok(());
    }
    Err(format!(
        "{CLAUDE_CONFIG_DIR} is set, so Claude Code reads its settings from that folder and not \
         from {}, which is the only settings file Babylon manages; nothing was changed. Run \
         this command without {CLAUDE_CONFIG_DIR}",
        Provider::Claude.configuration_file(home).display()
    ))
}

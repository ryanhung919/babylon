//! The provider boundary (ADR 0021): the coding agents Babylon works with,
//! and the one place the rest of `babylon` reaches them through.
//!
//! Everything that knows a provider's formats, files or programs is in that
//! provider's module. [`Provider`] is an enum, not a trait: the providers
//! are a closed set, and each method is one `match`, so adding a variant
//! makes the compiler name every place the new provider must fill.
//!
//! The provider modules are private to this one, so the compiler keeps the
//! rest of `babylon` out of them, and `just lint` says so by file and line
//! (`scripts/check-provider-boundary.sh`). Where only one provider has a
//! thing so far, the other's arm answers that it has none.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use crate::eval::{Assignment, Transcript};
use crate::health::{Context, Problem};
use crate::resolver::{Capabilities, Decision, Dialect, EventClass, Place};
use crate::spend::SessionLogs;
use crate::statusline_slot::{SavedOriginal, StatuslineSlot};
use crate::upkeep::record::HooksAsked;

mod claude;
mod codex;
#[cfg(test)]
mod contract;
#[cfg(test)]
mod declarations;
mod hook_entries;
mod protocol;
mod registration;
#[cfg(test)]
mod tests;
mod version;

pub use protocol::{Ending, Hook, Parsed, Reading};
pub use registration::{Elsewhere, OtherForm, Registered, Unregistered};

/// A coding agent Babylon works with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// Claude Code.
    Claude,
    /// Codex.
    Codex,
}

impl Provider {
    /// Every provider, in the order install, uninstall and health take
    /// them.
    pub const ALL: [Provider; 2] = [Provider::Claude, Provider::Codex];

    /// The provider's name on the command line, as in `babylon hook codex`,
    /// and the namespace of its agents in Babylon's own events.
    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => claude::NAMESPACE,
            Provider::Codex => codex::NAMESPACE,
        }
    }

    /// The provider whose command-line name is `name`, exactly.
    pub fn named(name: &str) -> Option<Provider> {
        Provider::ALL
            .into_iter()
            .find(|provider| provider.name() == name)
    }

    /// The command strings that make a handler in the provider's file
    /// Babylon's: the managed command and every former one (ADR 0008,
    /// 0021). The tests read the table here to drive each string through
    /// install and uninstall, so a rename added to it is covered with no
    /// new test.
    #[cfg(test)]
    fn owned_commands(self) -> &'static hook_entries::Owned {
        match self {
            Provider::Claude => &claude::settings::ENTRIES.owned,
            Provider::Codex => &codex::hooks_file::ENTRIES.owned,
        }
    }

    /// The provider's hook table: every hook Babylon registers with it.
    pub fn hooks(self) -> &'static [Hook] {
        match self {
            Provider::Claude => claude::HOOKS,
            Provider::Codex => codex::HOOKS,
        }
    }

    /// The arguments after `babylon` that the provider's managed hook
    /// entries run, which `babylon hook` answers as this provider's.
    pub fn hook_arguments(self) -> &'static [&'static str] {
        match self {
            Provider::Claude => claude::HOOK_ARGUMENTS,
            Provider::Codex => codex::HOOK_ARGUMENTS,
        }
    }

    /// Reads a hook payload, the complete standard input the provider gave
    /// the hook. Never panics, whatever the input.
    pub fn parse(self, input: &[u8]) -> Parsed {
        match self {
            Provider::Claude => claude::parse(input),
            Provider::Codex => codex::parse(input),
        }
    }

    /// Ends the hook with `decision` on an event of class `event`, read by
    /// `reading`, in the provider's response format. An error, with nothing
    /// written, when the provider's capabilities say the event cannot carry
    /// that decision.
    pub fn answer(
        self,
        decision: &Decision,
        event: EventClass,
        reading: &Reading,
    ) -> Result<Ending, String> {
        match self {
            Provider::Claude => claude::answer(decision, event, reading),
            Provider::Codex => codex::answer(decision, event, reading),
        }
    }

    /// What the provider's hooks can do, for the resolver core (ADR 0022).
    pub fn capabilities(self) -> &'static Capabilities {
        match self {
            Provider::Claude => &claude::CAPABILITIES,
            Provider::Codex => &codex::CAPABILITIES,
        }
    }

    /// Which instruction files the provider loads by itself, for the
    /// resolver core (ADR 0022), as its configuration sets them for an
    /// agent at `place`, with `home` the home directory.
    pub fn dialect(self, home: &Path, place: &Place) -> Dialect {
        match self {
            Provider::Claude => {
                let layers = claude::settings::Layers::read(home, place.worktree);
                claude::dialect(
                    claude::settings::project_instructions(&layers),
                    claude::settings::md_excludes(&layers),
                )
            }
            Provider::Codex => codex::dialect(codex::discovery_config::read(home, place)),
        }
    }

    /// How the provider's adapter says each step of the contract suite: its
    /// own payloads, and the response it writes for text the model sees.
    #[cfg(test)]
    fn contract(self) -> &'static contract::Adapter {
        match self {
            Provider::Claude => &claude::contract::ADAPTER,
            Provider::Codex => &codex::contract::ADAPTER,
        }
    }

    /// Ends the hook by blocking the operation, with `reason` for the agent.
    pub fn block(self, reason: &str) -> Ending {
        match self {
            Provider::Claude | Provider::Codex => protocol::block(reason),
        }
    }

    /// Ends the hook with no objection and nothing to say. Used for an
    /// operation outside Babylon's scope, an unregistered event, and a
    /// lifecycle hook failing open.
    pub fn silent(self) -> Ending {
        match self {
            Provider::Claude | Provider::Codex => protocol::silent(),
        }
    }

    // What the provider is, and where.

    /// The provider's name in a message to the owner.
    pub fn title(self) -> &'static str {
        match self {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex",
        }
    }

    /// The name of the provider's program, as it is found on `PATH`.
    pub fn program(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => codex::PROGRAM,
        }
    }

    /// The version the provider's program at `program` reports. It starts
    /// that program, with a deadline. The error says what went wrong.
    pub fn version(self, program: &Path) -> Result<String, String> {
        match self {
            Provider::Claude => claude::version::of(program),
            Provider::Codex => codex::version::of(program),
        }
    }

    /// The installed version as the provider's installer names it in a
    /// symlink, and when that symlink last changed, which an update does.
    /// `None` when the installer left no such symlink; then only
    /// [`Provider::version`] can tell. It starts no program, so a hook may
    /// call it.
    pub fn linked_version(self, home: &Path) -> Option<(String, SystemTime)> {
        match self {
            Provider::Claude => claude::version::linked(home),
            Provider::Codex => codex::version::linked(home),
        }
    }

    /// The folder whose entries change when the provider updates: its
    /// installer replaces, in this folder, the symlink
    /// [`Provider::linked_version`] reads. The upkeep job watches it, so
    /// that an update starts upkeep. A folder, not the symlink: a watch on
    /// a symlink would follow it to the release it named before the update.
    pub fn updated_in(self, home: &Path) -> PathBuf {
        match self {
            Provider::Claude => claude::version::updated_in(home),
            Provider::Codex => codex::version::updated_in(home),
        }
    }

    /// Who answers the provider's sessions, in a message that says they
    /// got no answer.
    pub fn service(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Codex => "OpenAI",
        }
    }

    /// Whether install registers Babylon with the provider on this machine.
    pub fn is_installed(self, home: &Path) -> bool {
        match self {
            // Always: install writes Claude Code's settings even where
            // Claude Code has never run.
            Provider::Claude => true,
            Provider::Codex => codex::is_present(home),
        }
    }

    /// The provider's user-level configuration file, the one Babylon
    /// registers in.
    pub fn configuration_file(self, home: &Path) -> PathBuf {
        match self {
            Provider::Claude => claude::settings::user_settings(home),
            Provider::Codex => codex::config_file(home),
        }
    }

    /// The folder this process's environment makes the provider read its
    /// user-level configuration in, instead of its own in the home
    /// directory. Babylon never writes there.
    pub fn home_in_environment(self) -> Option<PathBuf> {
        match self {
            // Babylon supports none: install refuses to run with one set.
            Provider::Claude => None,
            Provider::Codex => codex::home_in_environment(),
        }
    }

    /// The user-level file that holds the provider's managed hook entries.
    pub fn hook_entries_file(self, home: &Path) -> PathBuf {
        match self {
            Provider::Claude => claude::settings::user_settings(home),
            Provider::Codex => codex::hooks_file::hooks_file(home),
        }
    }

    /// The provider's own folder of user-level skills. `None` for one that
    /// reads the folder agents share, `~/.agents/skills`.
    pub fn skill_folder(self, home: &Path) -> Option<PathBuf> {
        match self {
            Provider::Claude => Some(claude::skill_folder(home)),
            Provider::Codex => None,
        }
    }

    /// Whether a provider downloads skills to `path` and replaces them there,
    /// so that the owner cannot edit them.
    pub fn downloads_skills_to(home: &Path, path: &Path) -> bool {
        claude::DOWNLOADED_SKILLS
            .iter()
            .any(|folder| path == home.join(folder))
    }

    /// The files and folders whose Markdown the provider gives its agents:
    /// the owner's own, and those of the repository at `worktree`.
    pub fn prompt_places(self, home: &Path, worktree: Option<&Path>) -> Vec<PathBuf> {
        let (own, repository) = match self {
            Provider::Claude => (claude::OWN_PROMPTS, claude::REPOSITORY_PROMPTS),
            Provider::Codex => (codex::OWN_PROMPTS, codex::REPOSITORY_PROMPTS),
        };
        let below = |folder: &Path, names: &[&str]| -> Vec<PathBuf> {
            names.iter().map(|name| folder.join(name)).collect()
        };
        let mut places = below(home, own);
        places.extend(
            worktree
                .into_iter()
                .flat_map(|folder| below(folder, repository)),
        );
        places
    }

    /// What a message to the owner calls the user-level files Babylon
    /// registers in, after the provider's title: "Claude Code's settings".
    pub fn configuration_title(self) -> String {
        let files = match self {
            Provider::Claude => "settings",
            Provider::Codex => "files",
        };
        format!("{}'s {files}", self.title())
    }

    /// The command that has the provider's program, at `program`, do a
    /// replayed ticket. `None` when it cannot be held to the sandbox.
    pub fn assign(self, program: &Path, assignment: &Assignment) -> Option<Command> {
        match self {
            Provider::Claude => Some(claude::replay::command(program, assignment)),
            Provider::Codex => None,
        }
    }

    /// What `printed`, all that a command of [`Provider::assign`] printed,
    /// says of the run.
    pub fn transcript(self, printed: &[u8]) -> Transcript {
        match self {
            Provider::Claude => claude::replay::transcript(printed),
            Provider::Codex => Transcript::none(),
        }
    }

    /// What the provider's session logs hold of the sessions that went on
    /// after `since`, with what came before in the same ones. `None` for a
    /// provider whose logs Babylon does not read.
    pub fn session_logs(
        self,
        home: &Path,
        since: SystemTime,
    ) -> Result<Option<SessionLogs>, String> {
        match self {
            Provider::Claude => claude::session_logs::read(home, since).map(Some),
            Provider::Codex => Ok(None),
        }
    }

    /// The line install prints where the provider is not installed, so
    /// that nothing was registered with it. `None` for a provider install
    /// registers with on every machine.
    pub fn not_installed_line(self) -> Option<&'static str> {
        match self {
            Provider::Claude => None,
            Provider::Codex => Some(codex::NOT_INSTALLED),
        }
    }

    // What Babylon keeps for the provider in its state folder,
    // `~/.local/state/babylon/`. An installed machine has these files, so
    // a name here never changes.

    /// The name of the copy of the provider's configuration kept before
    /// each change to it.
    pub fn configuration_backup_name(self) -> &'static str {
        match self {
            Provider::Claude => "claude-settings.backup.json",
            Provider::Codex => "codex-config.backup.toml",
        }
    }

    /// The name of the file that keeps the statusline Babylon replaced in
    /// the provider's configuration, for uninstall to put back.
    pub fn saved_statusline_name(self) -> &'static str {
        match self {
            Provider::Claude => "claude-statusline.original.json",
            Provider::Codex => "codex-statusline.original.toml",
        }
    }

    /// The payloads recorded from the provider, one per event and kind of
    /// tool: each one's name and text. They are its contract fixtures.
    pub fn fixtures(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Provider::Claude => claude::RECORDED,
            Provider::Codex => codex::RECORDED,
        }
    }

    // Registering, for install.

    /// Checks, without changing anything, that [`Provider::register`] would
    /// be able to edit the provider's configuration and to save the
    /// statusline it replaces.
    pub fn check_registrable(self, home: &Path, slot: &StatuslineSlot) -> Result<(), String> {
        match self {
            Provider::Claude => claude::settings::check_registrable(home, slot),
            Provider::Codex => codex::check_registrable(home, slot),
        }
    }

    /// Registers Babylon in the provider's configuration, in one rewrite
    /// of each file it keeps there: its managed hook entries and its
    /// statusline. `backup` receives the configuration as it was, if it is
    /// rewritten. The caller holds Babylon's lock.
    pub fn register(
        self,
        home: &Path,
        backup: &Path,
        slot: &StatuslineSlot,
    ) -> Result<Registered, String> {
        match self {
            Provider::Claude => claude::settings::register(home, backup, slot),
            Provider::Codex => codex::register(home, backup, slot),
        }
    }

    /// The project-level configuration files in `folders` that hold a
    /// managed hook entry: a second registration of the same hook, which
    /// install warns about.
    pub fn registered_elsewhere(self, home: &Path, folders: &[PathBuf]) -> Vec<Elsewhere> {
        match self {
            Provider::Claude => claude::settings::registered_elsewhere(home, folders),
            // Babylon looks for no Codex entry in a project.
            Provider::Codex => Vec::new(),
        }
    }

    // What is registered now.

    /// Whether the provider's configuration holds anything Babylon
    /// registered: a managed hook entry or its statusline. A file that is
    /// missing or cannot be read holds nothing.
    pub fn is_registered(self, home: &Path) -> bool {
        match self {
            Provider::Claude => {
                self.hooks_registered(home) || claude::settings::statusline_registered(home)
            }
            Provider::Codex => self.hooks_registered(home) || codex::is_registered(home),
        }
    }

    /// Whether the provider's user-level configuration holds a managed hook
    /// entry at all.
    pub fn hooks_registered(self, home: &Path) -> bool {
        match self {
            Provider::Claude => claude::settings::hooks_registered(home),
            Provider::Codex => codex::hooks_file::is_registered(home),
        }
    }

    // Unregistering, for uninstall.

    /// Checks, without changing anything, that [`Provider::unregister`]
    /// would be able to edit the provider's configuration, if it would edit
    /// it at all.
    pub fn check_unregistrable(self, home: &Path, saved: &SavedOriginal) -> Result<(), String> {
        match self {
            Provider::Claude => claude::settings::check_unregistrable(home, saved),
            Provider::Codex => codex::check_unregistrable(home, saved),
        }
    }

    /// Takes everything Babylon registered out of the provider's
    /// configuration, and puts the statusline saved in `saved` back in its
    /// place. `backup` receives the configuration as it was, if it is
    /// rewritten. The caller holds Babylon's lock.
    pub fn unregister(
        self,
        home: &Path,
        backup: &Path,
        saved: &SavedOriginal,
    ) -> Result<Unregistered, String> {
        match self {
            Provider::Claude => claude::settings::unregister(home, backup, saved),
            Provider::Codex => codex::unregister(home, backup, saved),
        }
    }

    /// The project-level configuration files in `folders` that hold a
    /// managed hook entry, for uninstall, which takes the entries out. It
    /// never guesses: a file that cannot be read, or could not be edited
    /// safely, is an error naming it.
    pub fn removable_elsewhere(
        self,
        home: &Path,
        folders: &[PathBuf],
    ) -> Result<Vec<Elsewhere>, String> {
        match self {
            Provider::Claude => claude::settings::removable_elsewhere(home, folders),
            // Babylon looks for no Codex entry in a project.
            Provider::Codex => Ok(Vec::new()),
        }
    }

    /// Removes every managed hook entry from the project-level file at
    /// `path`, one that [`Provider::removable_elsewhere`] found, and says
    /// whether the file was rewritten. `backup` receives the file as it
    /// was. The caller holds Babylon's lock.
    pub fn unregister_at(self, path: &Path, backup: &Path) -> Result<bool, String> {
        match self {
            Provider::Claude => claude::settings::unregister_at(path, backup),
            // `removable_elsewhere` finds no such file for Codex.
            Provider::Codex => Ok(false),
        }
    }

    /// What the owner does about a managed hook entry in a project-level
    /// file that uninstall could not search for. `None` for a provider
    /// Babylon registers nothing with in a project: it has nothing to say.
    pub fn by_hand_in_projects(self) -> Option<String> {
        match self {
            Provider::Claude => Some(format!(
                "if a project's .claude/settings.json or .claude/settings.local.json runs `{}` \
                 or `{}`, remove that entry by hand",
                claude::settings::MANAGED_COMMAND,
                claude::settings::FORMER_COMMAND
            )),
            Provider::Codex => None,
        }
    }

    /// The handlers in the provider's user-level configuration, then in
    /// the project-level files in `folders`, that run `babylon hook` under
    /// another spelling of the managed command. Such a handler is not a
    /// managed hook entry (ADR 0008), so uninstall leaves it.
    pub fn other_forms(self, home: &Path, folders: &[PathBuf]) -> Vec<OtherForm> {
        match self {
            Provider::Claude => claude::settings::other_forms(home, folders),
            // Babylon looks for no Codex entry in a project.
            Provider::Codex => codex::hooks_file::other_forms(home),
        }
    }

    // Health: what is wrong with what is registered, and what fixes it.

    /// The provider's managed hook entries are as its hook table says,
    /// nothing else in its user-level configuration runs `babylon hook`,
    /// and, where the provider runs an entry only once the owner has
    /// approved it, each is approved. At session start it reads files
    /// only; for `doctor` it may also ask the provider's own program.
    pub fn hook_problems(self, context: &Context) -> Vec<Problem> {
        match self {
            Provider::Claude => claude::health::hooks(context),
            Provider::Codex => codex::health::hooks(context),
        }
    }

    /// Asks the provider's own program, found in `folders`, whether it runs
    /// Babylon's managed hook entries, for upkeep to record; the
    /// session-start check of the provider's hooks reads the answer, since
    /// it starts no program. `None` for a provider with nothing to ask: one
    /// that runs every entry in its configuration. It starts that program,
    /// with a deadline, and a program that cannot be asked is an answer of
    /// its own, never an error.
    pub fn ask_hooks(self, home: &Path, folders: &[PathBuf]) -> Option<HooksAsked> {
        match self {
            Provider::Claude => None,
            Provider::Codex => Some(codex::health::asked_for_upkeep(home, folders)),
        }
    }

    /// The provider's configuration holds Babylon's statusline as install
    /// writes it, where the provider is installed.
    pub fn statusline_problems(self, context: &Context) -> Vec<Problem> {
        match self {
            Provider::Claude => claude::health::statusline(context),
            Provider::Codex => codex::health::statusline(context),
        }
    }

    /// The provider's user-level configuration has it add no attribution to
    /// commits or pull requests. Reads one file.
    pub fn attribution_problems(self, context: &Context) -> Vec<Problem> {
        match self {
            Provider::Claude => claude::health::attribution(context),
            // Codex has no such setting: its attribution is decided by the
            // owner's account, not in a file.
            Provider::Codex => Vec::new(),
        }
    }

    /// No project's own configuration holds a managed hook entry as well.
    /// Reads the configuration of the checkout and of every project.
    pub fn project_settings_problems(self, context: &Context) -> Vec<Problem> {
        match self {
            Provider::Claude => claude::health::project_settings(context),
            // Babylon looks for no Codex entry in a project.
            Provider::Codex => Vec::new(),
        }
    }
}

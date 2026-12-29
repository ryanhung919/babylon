//! `babylon install` and `babylon uninstall`, run against a temporary home
//! directory that holds a Claude settings file shaped like the owner's.
//!
//! `babylon install` installs the build it is run from, so each test puts a
//! build (a copy of the binary under test and a stand-in `statusline`) into
//! a Babylon checkout inside the temporary home and runs that copy.
//!
//! This file holds the shared constants and helpers; the modules below
//! hold the tests, grouped by concern.

// The shared harness lives beside this folder, in tests/support/.
#[path = "../support/mod.rs"]
mod support;

mod basics;
mod boundary_hooks;
mod codex;
mod codex_concurrency;
mod codex_failures;
mod codex_hooks;
mod concurrency;
mod damage;
mod identity;
mod job;
mod job_failures;
mod locked;
mod named_command;
mod project_settings;
mod refusals;
mod rollback;
mod self_test;
mod settings;
mod skill;
mod statusline;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use support::{Entry, Home, Outcome};

/// The owner-shaped settings file, and the same file after install. Both
/// are written by hand.
const OWNER: &str = include_str!("../fixtures/settings/owner.json");
const OWNER_INSTALLED: &str = include_str!("../fixtures/settings/owner.installed.json");
/// The owner-shaped settings file as a release before ADR 0021 left it:
/// the managed hook entries run the former command. Written by hand.
const OWNER_FORMER: &str = include_str!("../fixtures/settings/owner.former.json");

/// The managed command string, the same on every machine. Claude Code hands
/// it to a shell, which reads the leading `~` as the home directory.
const COMMAND: &str = "~/.local/bin/babylon hook claude";
/// The former managed command string, which named no provider: what
/// Claude Code's managed hook entries held before ADR 0021.
const FORMER_COMMAND: &str = "~/.local/bin/babylon hook";

const SETTINGS: &str = ".claude/settings.json";
const RECORD: &str = ".local/state/babylon/install.toml";
const BACKUP: &str = ".local/state/babylon/claude-settings.backup.json";
const PREVIOUS: &str = ".local/bin/babylon-previous";
const SNAPSHOT: &str = ".local/state/babylon/registry-snapshot.toml";
/// What tells the first build's stand-in `statusline` apart from later
/// ones (see `support::statusline_stand_in`).
const FIRST_STATUSLINE: &str = "statusline one";
const DEADLINE: Duration = Duration::from_secs(60);

/// What install prints after its result, written by hand: the one command
/// that recovers from a broken current binary. With a previous release
/// kept, it goes back to it; on a first install it removes the hooks.
const ROLL_BACK: &str = "if this release breaks your agent's tools, go back to the previous one \
with:\n  ~/.local/bin/babylon-previous rollback\n";
const NO_PREVIOUS: &str = "there is no previous release to go back to; if this release breaks your \
agent's tools, remove Babylon's managed hook entries with:\n  ~/.local/bin/babylon uninstall\nthat works only \
while ~/.local/bin/babylon can start; if it cannot, see \"Recovering from a broken Babylon\" in \
docs/installing.md\n";

/// What install prints on a machine without Codex, written by hand.
const NO_CODEX: &str = "Codex is not installed (there is no ~/.codex), so Babylon's hooks and \
statusline were not registered with it\n";

/// What rollback prints after its result, written by hand.
const STILL_BLOCKED: &str = "if Babylon still blocks your agent's tools, remove its managed hook entries with:\n  \
~/.local/bin/babylon uninstall\n";

/// A temporary home with a Babylon checkout at `Projects/babylon` and a
/// build in it.
struct Machine {
    home: Home,
    checkout: PathBuf,
    /// The built `babylon`, at `Projects/babylon/target/release/babylon`.
    babylon: PathBuf,
}

impl Machine {
    fn new() -> Machine {
        let home = Home::new();
        let checkout = home.git_repo("Projects/babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        let babylon = home.release_build(&checkout, FIRST_STATUSLINE);
        Machine {
            home,
            checkout,
            babylon,
        }
    }

    /// A machine whose Claude settings are the owner-shaped fixture.
    fn with_owner_settings() -> Machine {
        let machine = Machine::new();
        machine.home.claude_settings(OWNER);
        machine
    }

    fn install(&self) -> Outcome {
        self.home
            .run(&self.babylon, ["install"])
            .run_within(DEADLINE)
    }

    fn uninstall(&self) -> Outcome {
        self.home
            .run(&self.babylon, ["uninstall"])
            .run_within(DEADLINE)
    }

    /// The line install prints, after its result, when it found a
    /// statusline that is not Babylon's and was not told to replace it, as
    /// on a machine with the owner-shaped settings. Written by hand.
    fn left_statusline(&self) -> String {
        format!(
            "left the statusline in {} as it is, because it is not Babylon's; `babylon install \
             --replace-statusline` replaces it and keeps a copy for `babylon uninstall` to put \
             back\n",
            self.home.join(SETTINGS).display()
        )
    }

    /// The line install prints when it wrote the upkeep job file, written
    /// by hand.
    fn wrote_job(&self) -> String {
        format!(
            "wrote the upkeep job file {}\n",
            self.home.join(&job::job_file(&self.home)).display()
        )
    }

    /// What uninstall prints after an install on this machine, written by
    /// hand: the upkeep job file it removed, how to unload the job launchd
    /// may have loaded from it at login, then the result.
    fn uninstalled(&self) -> String {
        format!(
            "removed the upkeep job file {}\nlaunchd may still have the upkeep job loaded; \
             unload it with: launchctl bootout {}/{}\nuninstalled babylon\n",
            self.home.join(&job::job_file(&self.home)).display(),
            job::domain(&self.home),
            job::label(self.home.path())
        )
    }

    /// The names of the releases installed.
    fn releases(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.home.join(".local/share/babylon/releases"))
            .map(|entries| {
                entries
                    .map(|entry| {
                        entry
                            .expect("entry")
                            .file_name()
                            .into_string()
                            .expect("UTF-8")
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// Puts another build in the checkout (another `statusline` makes it
    /// another release), installs it and returns install's output.
    fn install_build(&self, statusline: &str) -> String {
        self.home.release_build(&self.checkout, statusline);
        ok(self.install())
    }

    /// The release the stable symlink at `link` leads into.
    fn release_at(&self, link: &str) -> String {
        let target = fs::read_link(self.home.join(link)).expect("a symlink");
        let folder = target.parent().expect("inside a release folder");
        assert_eq!(
            folder.parent(),
            Some(self.home.join(".local/share/babylon/releases").as_path())
        );
        folder
            .file_name()
            .and_then(|name| name.to_str())
            .expect("UTF-8")
            .to_string()
    }

    /// Runs a command line the way the owner pastes it into a terminal:
    /// through a shell, which reads `~` as the home directory.
    fn shell(&self, line: &str) -> Outcome {
        self.home
            .run(Path::new("/bin/sh"), ["-c", line])
            .run_within(DEADLINE)
    }

    /// What Claude Code does before a tool call in the checkout: runs the
    /// managed command through a shell with a `PreToolUse` payload.
    fn hook(&self) -> Outcome {
        let payload = format!(
            r#"{{"session_id":"s","hook_event_name":"PreToolUse","cwd":"{cwd}","tool_name":"Read","tool_input":{{"file_path":"{cwd}/README.md"}}}}"#,
            cwd = self.checkout.display()
        );
        self.home
            .run(Path::new("/bin/sh"), ["-c", COMMAND])
            .stdin(payload)
            .run_within(DEADLINE)
    }

    /// The install record's text for `release`, written out by hand, with
    /// `<nonce>` where the activation's nonce is: compare it with
    /// [`without_nonce`] of the record.
    fn record(&self, release: &str) -> String {
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{release}.<nonce>\"\nversion = \"0.1.0\"\n",
            self.checkout.display()
        )
    }

    /// The install record's text after a rollback to `release` from the
    /// release `from`, as [`Machine::record`] gives it.
    fn rolled_back(&self, release: &str, from: &str) -> String {
        format!("{}rolled_back_from = \"{from}\"\n", self.record(release))
    }

    /// The one release installed.
    fn release(&self) -> String {
        let releases = self.releases();
        assert_eq!(releases.len(), 1, "{releases:?}");
        releases[0].clone()
    }
}

/// Asserts a run succeeded and returns its standard output.
#[track_caller]
fn ok(outcome: Outcome) -> String {
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stderr, "", "{outcome:?}");
    outcome.stdout
}

/// Asserts a run failed as a command does (exit status 1, a message, no
/// output and no crash) and returns the message.
#[track_caller]
fn failed(outcome: Outcome) -> String {
    assert_eq!(outcome.code, Some(1), "{outcome:?}");
    assert_eq!(outcome.stdout, "", "{outcome:?}");
    assert!(outcome.stderr.starts_with("babylon: "), "{outcome:?}");
    assert!(!outcome.stderr.contains("panicked"), "{outcome:?}");
    outcome.stderr
}

/// Asserts that nothing under `home` was created, removed, changed or
/// rewritten since `before`. A folder's modification time may have moved:
/// install and uninstall try each folder they would write in, by making a
/// file there and removing it again.
#[track_caller]
fn assert_unchanged(before: &BTreeMap<PathBuf, Entry>, home: &Home) {
    assert_eq!(
        support::changes(before, &home.files()),
        Vec::<String>::new()
    );
}

fn contents(snapshot: &BTreeMap<PathBuf, Entry>, path: &str) -> (String, u32) {
    match snapshot.get(Path::new(path)) {
        Some(Entry::File { contents, mode, .. }) => {
            (String::from_utf8(contents.clone()).expect("UTF-8"), *mode)
        }
        other => panic!("{path} is not a file: {other:?}"),
    }
}

fn target(snapshot: &BTreeMap<PathBuf, Entry>, path: &str) -> PathBuf {
    match snapshot.get(Path::new(path)) {
        Some(Entry::Symlink { target, .. }) => target.clone(),
        other => panic!("{path} is not a symlink: {other:?}"),
    }
}

/// The command install or rollback printed: the one line set in by two
/// spaces.
#[track_caller]
fn printed_command(stdout: &str) -> &str {
    let commands: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("  "))
        .collect();
    assert_eq!(commands.len(), 1, "{stdout}");
    commands[0]
}

/// The hook has no objection and says nothing.
#[track_caller]
fn assert_no_objection(outcome: &Outcome) {
    assert_eq!(
        (
            outcome.code,
            outcome.stdout.as_str(),
            outcome.stderr.as_str()
        ),
        (Some(0), "", ""),
    );
}

/// No temporary file of Babylon's is left anywhere, nor the self-test's
/// scratch folder.
#[track_caller]
fn assert_no_scratch(home: &Home) {
    assert!(!home.join(".local/state/babylon/self-test").exists());
}

/// No temporary file of Babylon's is left anywhere.
#[track_caller]
fn assert_no_leftovers(snapshot: &BTreeMap<PathBuf, Entry>) {
    let leftovers: Vec<&PathBuf> = snapshot
        .keys()
        .filter(|path| path.to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// Breaks the registry, as an interrupted edit would.
fn break_registry(machine: &Machine) {
    machine
        .home
        .registry(&machine.checkout, "projects_root = [not toml\n");
}

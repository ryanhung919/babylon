//! The statusline's registration with Codex (ADR 0008 as amended by ADR
//! 0020): with `~/.codex` present, install adds the MCP server entry
//! `babylon-statusline` to `~/.codex/config.toml` and selects it as the
//! statusline provider, under the rules Claude Code's statusline follows.
//!
//! Every expected file here is written by hand.

use std::fs;
use std::path::Path;

use super::{DEADLINE, Machine, NO_CODEX, failed, ok};
use crate::support::Outcome;

pub(super) const CONFIG: &str = ".codex/config.toml";
/// Where the provider selection Babylon replaced is kept.
pub(super) const ORIGINAL: &str = ".local/state/babylon/codex-statusline.original.toml";
/// Where the configuration as it was before the last change is kept.
pub(super) const CONFIG_BACKUP: &str = ".local/state/babylon/codex-config.backup.toml";

/// A configuration shaped like one Codex keeps: comments, a `[tui]` table,
/// another MCP server and a table Codex rewrites itself.
pub(super) const PLAIN: &str = r#"# Codex
model = "gpt-5.5"   # the default model
approval_policy = "on-request"

[tui]
theme = "nord"

[mcp_servers.context7]
command = "npx"
args = ["-y", "@upstash/context7-mcp"]

[hooks.state."/Users/me/Projects/x"]
trusted = true
"#;

/// [`PLAIN`] with a provider selection in its `[tui]` table.
pub(super) fn plain_selecting(selection: &str) -> String {
    PLAIN.replace(
        "[tui]\n",
        &format!("[tui]\nstatus_line_provider = {selection}\n"),
    )
}

/// The selection install writes, and one of the owner's own.
pub(super) const BABYLONS: &str = r#"{ server = "babylon-statusline", tool = "statusline" }"#;
pub(super) const OWNERS: &str = r#"{ server = "work", tool = "usage" }"#;

impl Machine {
    /// A machine with Codex on it, whose configuration is `config`.
    pub(super) fn with_codex(config: &str) -> Machine {
        let machine = Machine::new();
        machine.home.write(CONFIG, config);
        machine
    }

    /// The server entry install appends, after one blank line.
    pub(super) fn server_entry(&self) -> String {
        format!(
            "\n[mcp_servers.babylon-statusline]\ncommand = \"{}/.local/bin/statusline\"\nargs = [\"codex\"]\n",
            self.home.path().display()
        )
    }

    /// The line install prints when it replaced the owner's selection.
    fn replaced_codex_statusline(&self) -> String {
        format!(
            "replaced the statusline in {} with Babylon's; the one that was there is kept at {} \
             and `babylon uninstall` puts it back\n",
            self.home.join(CONFIG).display(),
            self.home.join(ORIGINAL).display()
        )
    }

    /// The line install prints when it left the owner's selection.
    fn left_codex_statusline(&self) -> String {
        format!(
            "left the statusline in {} as it is, because it is not Babylon's; `babylon install \
             --replace-statusline` replaces it and keeps a copy for `babylon uninstall` to put \
             back\n",
            self.home.join(CONFIG).display()
        )
    }

    pub(super) fn install_replacing(&self) -> Outcome {
        self.home
            .run(&self.babylon, ["install", "--replace-statusline"])
            .run_within(DEADLINE)
    }
}

#[test]
fn without_codex_install_changes_nothing_for_it_and_says_so_in_one_line() {
    let machine = Machine::new();

    let stdout = ok(machine.install());

    assert_eq!(stdout.matches(NO_CODEX).count(), 1, "{stdout}");
    assert!(!machine.home.join(".codex").exists());
    assert!(!machine.home.join(ORIGINAL).exists());
}

#[test]
fn install_adds_the_server_entry_and_selects_it_in_the_tui_table() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    home.set_mode(CONFIG, 0o640);

    let stdout = ok(machine.install());

    // One line goes in under `[tui]` and one table at the end. Every other
    // byte, and the file's mode, is as it was.
    let installed = plain_selecting(BABYLONS) + &machine.server_entry();
    assert_eq!(home.read(CONFIG), installed);
    assert_eq!(home.mode(CONFIG), 0o640);
    // The file as it was is kept, and nothing was replaced.
    assert_eq!(home.read(CONFIG_BACKUP), PLAIN);
    assert!(!home.join(ORIGINAL).exists());
    assert!(!stdout.contains(NO_CODEX), "{stdout}");
    assert!(!stdout.contains("statusline in"), "{stdout}");

    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), PLAIN);
    assert_eq!(home.mode(CONFIG), 0o640);
}

/// The table install appends where the file has no `[tui]` table.
const SELECTION_TABLE: &str =
    "\n[tui.status_line_provider]\nserver = \"babylon-statusline\"\ntool = \"statusline\"\n";

#[test]
fn without_a_tui_table_both_entries_go_at_the_end_and_uninstall_takes_them_out_again() {
    let original = "model = \"gpt-5.5\"\n\n[mcp_servers.context7]\ncommand = \"npx\"\n";
    let machine = Machine::with_codex(original);
    let home = &machine.home;

    ok(machine.install());
    let installed = format!("{original}{}{SELECTION_TABLE}", machine.server_entry());
    assert_eq!(home.read(CONFIG), installed);

    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), original);
}

#[test]
fn a_codex_without_a_configuration_file_gets_one() {
    let machine = Machine::new();
    let home = &machine.home;
    home.folder(".codex");

    ok(machine.install());

    let installed = format!("{}{SELECTION_TABLE}", machine.server_entry());
    assert_eq!(home.read(CONFIG), installed.trim_start_matches('\n'));
    assert_eq!(home.mode(CONFIG), 0o600);
    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), "");
}

#[test]
fn a_selection_of_the_owners_is_left_without_the_flag_and_nothing_is_added() {
    let owners = plain_selecting(OWNERS);
    let machine = Machine::with_codex(&owners);
    let home = &machine.home;
    let codex = |home: &crate::support::Home| {
        let mut files = home.files();
        files.retain(|path, _| path.starts_with(".codex"));
        files
    };
    let before = codex(home);

    let stdout = ok(machine.install());

    // No server entry either: Codex would start it in every session, for
    // a statusline it does not show. The file is not written at all.
    assert_eq!(home.read(CONFIG), owners);
    // The hooks file is the one thing Codex's folder gains (see
    // `codex_hooks`); the configuration's own entry is as it was.
    let mut after = codex(home);
    assert!(after.remove(Path::new(".codex/hooks.json")).is_some());
    after.remove(Path::new(".codex"));
    let mut before = before;
    before.remove(Path::new(".codex"));
    assert_eq!(after, before);
    assert!(!home.join(CONFIG_BACKUP).exists());
    assert!(!home.join(ORIGINAL).exists());
    assert_eq!(
        stdout.matches(&machine.left_codex_statusline()).count(),
        1,
        "{stdout}"
    );

    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), owners);
    // The hooks file install created is gone again, which touched the
    // folder; what the folder holds is what it held.
    let mut after = codex(home);
    after.remove(Path::new(".codex"));
    assert_eq!(after, before);
}

#[test]
fn with_the_flag_it_is_replaced_saved_once_and_put_back_by_uninstall() {
    let owners = plain_selecting(OWNERS);
    let machine = Machine::with_codex(&owners);
    let home = &machine.home;

    let stdout = ok(machine.install_replacing());
    let installed = plain_selecting(BABYLONS) + &machine.server_entry();
    assert_eq!(home.read(CONFIG), installed);
    assert_eq!(home.read(ORIGINAL), OWNERS);
    assert_eq!(home.mode(ORIGINAL), 0o600);
    assert!(
        stdout.contains(&machine.replaced_codex_statusline()),
        "{stdout}"
    );

    // Installing again, with or without the flag, writes nothing at all.
    let before = home.files();
    for outcome in [machine.install_replacing(), machine.install()] {
        let stdout = ok(outcome);
        assert!(stdout.contains("nothing changed"), "{stdout}");
        assert_eq!(
            crate::support::changes(&before, &home.files()),
            Vec::<String>::new()
        );
    }
    // An upgrade keeps the saved original too.
    machine.install_build("#!/bin/sh\necho statusline two\n");
    assert_eq!(home.read(CONFIG), installed);
    assert_eq!(home.read(ORIGINAL), OWNERS);

    let stdout = ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), owners);
    assert!(!home.join(ORIGINAL).exists());
    let put_back = format!(
        "put back the statusline that was in {} before Babylon's\n",
        home.join(CONFIG).display()
    );
    assert!(stdout.contains(&put_back), "{stdout}");
}

#[test]
fn a_selection_the_owner_made_later_survives_uninstall_and_the_saved_one_is_forgotten() {
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install_replacing());

    let later = plain_selecting("\"default\"") + &machine.server_entry();
    home.write(CONFIG, &later);
    ok(machine.uninstall());

    assert_eq!(home.read(CONFIG), plain_selecting("\"default\""));
    assert!(!home.join(ORIGINAL).exists());
}

/// Codex starts every server entry in every session. Once the owner has
/// selected a statusline of their own, Babylon's entry from an earlier
/// install would run for a statusline that is not shown, so the next
/// install takes it out, and leaves the owner's selection.
#[test]
fn an_install_that_keeps_the_owners_selection_takes_out_the_entry_an_earlier_one_added() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    let later = plain_selecting(OWNERS);
    home.write(CONFIG, &(later.clone() + &machine.server_entry()));

    let stdout = ok(machine.install());

    assert_eq!(home.read(CONFIG), later);
    assert_eq!(
        stdout.matches(&machine.left_codex_statusline()).count(),
        1,
        "{stdout}"
    );
    assert!(!stdout.contains("nothing changed"), "{stdout}");
    // The file as it was is kept, as for every change to it.
    assert_eq!(
        home.read(CONFIG_BACKUP),
        later.clone() + &machine.server_entry()
    );

    // Then there is nothing more to do, and uninstall leaves the file.
    let stdout = ok(machine.install());
    assert!(stdout.contains("nothing changed"), "{stdout}");
    assert_eq!(home.read(CONFIG), later);
    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), later);

    // With the flag the entry stays, and the selection becomes Babylon's.
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    home.write(CONFIG, &(later.clone() + &machine.server_entry()));
    ok(machine.install_replacing());
    assert_eq!(
        home.read(CONFIG),
        plain_selecting(BABYLONS) + &machine.server_entry()
    );
    assert_eq!(home.read(ORIGINAL), OWNERS);

    // An original saved before the owner chose again is uninstall's to
    // forget: the install that keeps their selection leaves it.
    let chosen = plain_selecting("\"default\"");
    home.write(CONFIG, &(chosen.clone() + &machine.server_entry()));
    ok(machine.install());
    assert_eq!(home.read(CONFIG), chosen);
    assert_eq!(home.read(ORIGINAL), OWNERS);
    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), chosen);
    assert!(!home.join(ORIGINAL).exists());
}

#[test]
fn a_selection_written_as_a_table_of_its_own_is_replaced_in_place_and_put_back_on_one_line() {
    let table = "[tui.status_line_provider]\nserver = \"work\" # mine\ntool = \"usage\"\n";
    let owners = format!("{PLAIN}\n{table}");
    let machine = Machine::with_codex(&owners);
    let home = &machine.home;

    ok(machine.install_replacing());
    let ours = format!("{PLAIN}{SELECTION_TABLE}{}", machine.server_entry());
    assert_eq!(home.read(CONFIG), ours);
    assert_eq!(
        home.read(ORIGINAL),
        "{ server = \"work\", tool = \"usage\" }"
    );

    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), plain_selecting(OWNERS));
}

#[test]
fn a_symlinked_configuration_stays_a_symlink() {
    let machine = Machine::new();
    let home = &machine.home;
    let real = home.write("dotfiles/codex.toml", PLAIN);
    home.folder(".codex");
    home.symlink(&real, CONFIG);

    ok(machine.install());

    assert_eq!(
        fs::read_link(home.join(CONFIG)).expect("still a symlink"),
        real
    );
    let installed = plain_selecting(BABYLONS) + &machine.server_entry();
    assert_eq!(home.read("dotfiles/codex.toml"), installed);
    ok(machine.uninstall());
    assert_eq!(home.read("dotfiles/codex.toml"), PLAIN);
    assert!(home.join(CONFIG).is_symlink());
}

/// A file whose last line has no newline ends that way after install too,
/// so that uninstall can tell what was there: install then uninstall
/// leaves every byte as it was.
#[test]
fn a_configuration_without_a_final_newline_comes_back_byte_for_byte() {
    let selecting = format!("[tui]\nstatus_line_provider = {OWNERS}");
    for (original, replace) in [
        ("model = \"x\"", false),
        ("# hi", false),
        ("[tui]", false),
        ("[tui]\ntheme = \"nord\"", false),
        ("model = \"x\"\r\n", false),
        ("model = \"x\"\n\n\n", false),
        ("model = \"x\"\n  ", false),
        (selecting.as_str(), true),
    ] {
        let machine = Machine::with_codex(original);
        let home = &machine.home;

        ok(match replace {
            true => machine.install_replacing(),
            false => machine.install(),
        });
        let installed = home.read(CONFIG);
        assert!(
            installed.contains("[mcp_servers.babylon-statusline]"),
            "{original:?}: {installed:?}"
        );
        assert_eq!(
            installed.ends_with('\n'),
            original.ends_with('\n'),
            "{original:?}: {installed:?}"
        );
        // A second install writes nothing.
        let stdout = ok(machine.install());
        assert!(stdout.contains("nothing changed"), "{original:?}: {stdout}");

        ok(machine.uninstall());
        assert_eq!(home.read(CONFIG), original, "after {installed:?}");
    }
}

#[test]
fn without_a_final_newline_the_entries_are_written_without_one() {
    let machine = Machine::with_codex("model = \"x\"");
    ok(machine.install());
    let entry = machine.server_entry();
    assert_eq!(
        machine.home.read(CONFIG),
        format!(
            "model = \"x\"\n{entry}{}",
            SELECTION_TABLE.trim_end_matches('\n')
        )
    );

    let machine = Machine::with_codex("[tui]");
    ok(machine.install());
    assert_eq!(
        machine.home.read(CONFIG),
        format!(
            "[tui]\nstatus_line_provider = {BABYLONS}\n{}",
            machine.server_entry().trim_end_matches('\n')
        )
    );
}

/// A selection is Babylon's only when the server entry it names is
/// Babylon's too (ADR 0020). The owner may keep a server of their own
/// under Babylon's name and select it: that is theirs, both parts.
#[test]
fn a_selection_naming_a_server_entry_of_the_owners_is_the_owners() {
    let theirs = format!(
        "{}\n[mcp_servers.babylon-statusline]\ncommand = \"other\"\n",
        plain_selecting(BABYLONS)
    );
    const REFUSAL: &str = "it already has an MCP server named `babylon-statusline` that is not \
        the one Babylon registers, so nothing was changed";
    let machine = Machine::with_codex(&theirs);
    assert_refused(&machine, || machine.install(), REFUSAL);
    assert_refused(&machine, || machine.install_replacing(), REFUSAL);

    // Uninstall, on a machine where Babylon replaced a selection before
    // the owner made the server entry their own, leaves both alone.
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install_replacing());
    home.write(CONFIG, &theirs);

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(home.read(CONFIG), theirs);
    assert!(!home.join(ORIGINAL).exists());
    assert!(
        outcome.stdout.ends_with("uninstalled babylon\n"),
        "{outcome:?}"
    );
    assert!(!outcome.stdout.contains("put back"), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: {} has an MCP server named `babylon-statusline` that is not the \
             entry Babylon registers, so it was left in place; if it runs Babylon's statusline \
             it will fail now that Babylon is gone, so delete it by hand\n",
            home.join(CONFIG).display()
        )
    );
}

/// Options the owner added to Babylon's server entry, such as approving its
/// tool, leave the entry Babylon's: install goes through and keeps them,
/// and uninstall takes the entry out with every table under it, wherever
/// in the file those stand.
#[test]
fn options_the_owner_added_to_babylons_server_entry_stay_until_uninstall_takes_the_entry_out() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    let theirs = format!(
        "{}{}startup_timeout_sec = 5\ntools.other.approval_mode = \"prompt\"\n\n\
         [mcp_servers.babylon-statusline.tools.statusline]\napproval_mode = \"approve\"\n\n\
         [mcp_servers.last]\ncommand = \"x\"\n",
        plain_selecting(BABYLONS).replace(
            "[mcp_servers.context7]\n",
            "[mcp_servers.babylon-statusline.env]\nTZ = \"UTC\"\n\n[mcp_servers.context7]\n"
        ),
        machine.server_entry()
    );
    home.write(CONFIG, &theirs);

    ok(machine.install());
    assert_eq!(home.read(CONFIG), theirs);
    ok(machine.install_replacing());
    assert_eq!(home.read(CONFIG), theirs);
    assert!(!home.join(ORIGINAL).exists());

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stderr, "");
    assert_eq!(
        home.read(CONFIG),
        format!("{PLAIN}\n[mcp_servers.last]\ncommand = \"x\"\n")
    );
}

/// `codex mcp remove babylon-statusline` takes Babylon's server entry out
/// and leaves the selection that names it, which then selects nothing.
/// Install takes that selection for Babylon's, and so does uninstall.
#[test]
fn a_selection_left_naming_babylons_server_without_its_entry_is_babylons_to_uninstall() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    ok(machine.install());
    home.write(CONFIG, &plain_selecting(BABYLONS));

    ok(machine.uninstall());

    assert_eq!(home.read(CONFIG), PLAIN);

    // With an original saved, that goes back in its place.
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install_replacing());
    home.write(CONFIG, &plain_selecting(BABYLONS));

    let stdout = ok(machine.uninstall());

    assert_eq!(home.read(CONFIG), plain_selecting(OWNERS));
    assert!(!home.join(ORIGINAL).exists());
    let put_back = format!(
        "put back the statusline that was in {} before Babylon's\n",
        home.join(CONFIG).display()
    );
    assert!(stdout.contains(&put_back), "{stdout}");
}

/// That selection is something of Babylon's on the machine, also when it
/// is the last thing: an uninstall run again takes it out.
#[test]
fn a_selection_naming_babylons_server_is_enough_for_uninstall_to_have_work() {
    let machine = Machine::new();
    let home = &machine.home;
    home.write(CONFIG, &plain_selecting(BABYLONS));

    // It warns that no install record says where the projects are.
    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, "uninstalled babylon\n", "{outcome:?}");
    assert_eq!(home.read(CONFIG), PLAIN);
    assert_eq!(
        ok(machine.uninstall()),
        "babylon is not installed: nothing to remove\n"
    );
}

/// Asserts that install refuses with `reason` and changes nothing at all.
#[track_caller]
pub(super) fn assert_refused(machine: &Machine, outcome: impl FnOnce() -> Outcome, reason: &str) {
    let before = machine.home.files();
    let stderr = failed(outcome());
    assert!(stderr.contains(reason), "{stderr}");
    assert_eq!(
        crate::support::changes(&before, &machine.home.files()),
        Vec::<String>::new()
    );
}

#[test]
fn a_server_entry_of_that_name_that_is_not_babylons_makes_install_refuse() {
    let theirs = format!("{PLAIN}\n[mcp_servers.babylon-statusline]\ncommand = \"other\"\n");
    let machine = Machine::with_codex(&theirs);

    assert_refused(
        &machine,
        || machine.install(),
        "it already has an MCP server named `babylon-statusline` that is not the one Babylon \
         registers, so nothing was changed; remove that `[mcp_servers.babylon-statusline]` entry \
         or give it another name, and run the command again",
    );
}

#[test]
fn a_configuration_that_is_damaged_or_spelled_another_way_is_refused_and_never_crashes() {
    for (config, reason) in [
        ("[tui\ntheme = 1\n", "it is not valid TOML (line 1: "),
        ("\u{0}\u{1}", "it is not valid TOML"),
        ("tui = \"x\"\n", "did not pass its own check"),
        ("mcp_servers = 3\n", "did not pass its own check"),
        ("tui = { theme = \"nord\" }\n", "did not pass its own check"),
        ("[[mcp_servers]]\nx = 1\n", "did not pass its own check"),
    ] {
        let machine = Machine::with_codex(config);
        assert_refused(&machine, || machine.install(), reason);
    }
    // Not text at all.
    let machine = Machine::new();
    fs::create_dir_all(machine.home.join(".codex")).expect("folder");
    fs::write(machine.home.join(CONFIG), [0xff, 0xfe]).expect("write");
    assert_refused(&machine, || machine.install(), "it is not UTF-8 text");
    // Dotted keys cannot be carried to the saved original.
    let machine = Machine::with_codex("[tui]\nstatus_line_provider.server = \"work\"\n");
    assert_refused(
        &machine,
        || machine.install_replacing(),
        "is written in a way Babylon does not rewrite",
    );
}

#[test]
fn a_saved_original_that_cannot_be_written_stops_install_before_its_first_change() {
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    machine.home.folder(ORIGINAL);

    assert_refused(
        &machine,
        || machine.install_replacing(),
        "is not a regular file, so the statusline Babylon replaces could not be kept at ",
    );
}

#[test]
fn a_damaged_saved_original_does_not_stop_uninstall_and_is_left_for_the_owner() {
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install_replacing());
    home.write(ORIGINAL, "{ server = ");

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert!(
        outcome.stderr.contains("could not be put back") && outcome.stderr.contains(ORIGINAL),
        "{outcome:?}"
    );
    assert_eq!(home.read(CONFIG), PLAIN);
    assert_eq!(home.read(ORIGINAL), "{ server = ");
}

/// Codex was taken off the machine after an install replaced its
/// statusline. Uninstall still settles what Babylon keeps for it: the
/// saved original has nowhere to go back to, so it is forgotten, and
/// nothing is created for a Codex that is gone.
#[test]
fn uninstall_settles_the_saved_original_of_a_codex_that_is_gone() {
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install_replacing());
    assert_eq!(home.read(ORIGINAL), OWNERS);
    fs::remove_dir_all(home.join(".codex")).expect("remove Codex's folder");

    let outcome = machine.uninstall();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(outcome.stdout, machine.uninstalled(), "{outcome:?}");
    assert_eq!(outcome.stderr, "", "{outcome:?}");
    assert!(!home.join(ORIGINAL).exists());
    assert!(!home.join(".codex").exists());
}

#[test]
fn a_run_killed_after_saving_the_original_loses_nothing() {
    // What such a run leaves: the owner's selection in both places, and
    // the temporary file it was writing.
    let owners = plain_selecting(OWNERS);
    let machine = Machine::with_codex(&owners);
    let home = &machine.home;
    home.write(ORIGINAL, OWNERS);
    home.write(".codex/.config.toml.babylon-1.tmp", "half a fi");

    // Without the flag the selection is the owner's, and nothing is added.
    ok(machine.install());
    assert_eq!(home.read(CONFIG), owners);
    ok(machine.install_replacing());
    let installed = plain_selecting(BABYLONS) + &machine.server_entry();
    assert_eq!(home.read(CONFIG), installed);
    assert_eq!(home.read(ORIGINAL), OWNERS);
    assert!(!home.join(".codex/.config.toml.babylon-1.tmp").exists());

    ok(machine.uninstall());
    assert_eq!(home.read(CONFIG), owners);
    assert!(!home.join(ORIGINAL).exists());
}

#[test]
fn several_installs_at_once_leave_one_registration_in_codex() {
    let machine = Machine::with_codex(PLAIN);

    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..4).map(|_| scope.spawn(|| machine.install())).collect();
        for run in runs {
            ok(run.join().expect("install ran"));
        }
    });

    let installed = plain_selecting(BABYLONS) + &machine.server_entry();
    assert_eq!(machine.home.read(CONFIG), installed);
}

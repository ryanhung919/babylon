//! Codex configurations Babylon cannot read, parse or write. Install finds
//! out before its first change and changes nothing. Uninstall is how a
//! broken Babylon is taken off the machine, so a Codex file it cannot read
//! or parse never keeps the rest of Babylon installed. (One it can read,
//! that holds Babylon's entries and cannot be written, stops uninstall
//! before its first change: see `locked`.)
//!
//! Every expected message here is written by hand.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::codex::{BABYLONS, CONFIG, ORIGINAL, OWNERS, PLAIN, assert_refused, plain_selecting};
use super::concurrency::Finish;
use super::locked::CODEX_BY_HAND;
use super::{Machine, NO_CODEX, ok};
use crate::support::Outcome;

/// Sets permission bits for as long as this value lives, then puts back
/// the ones given, so that the temporary home can be cleared away.
struct Mode<'a>(&'a Path, u32);

impl<'a> Mode<'a> {
    fn set(path: &'a Path, mode: u32, after: u32) -> Mode<'a> {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set permissions");
        Mode(path, after)
    }
}

impl Drop for Mode<'_> {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(self.1));
    }
}

/// Asserts that an uninstall ran to its end: exit status 0, its result
/// printed, and the executables gone. Returns what it printed as warnings.
#[track_caller]
fn uninstalled(machine: &Machine, outcome: Outcome) -> String {
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert!(
        outcome.stdout.ends_with(&machine.uninstalled()),
        "{outcome:?}"
    );
    for gone in [".local/bin/babylon", ".local/bin/statusline"] {
        assert!(
            fs::symlink_metadata(machine.home.join(gone)).is_err(),
            "{gone} is still there"
        );
    }
    assert!(!machine.home.join(".local/share/babylon").exists());
    assert!(!outcome.stderr.contains("panicked"), "{outcome:?}");
    outcome.stderr
}

/// What uninstall warns of when it leaves a file that may hold Babylon's
/// entries, after the reason.
const MAY_STILL_HOLD: &str = "; Babylon's entries may still be in that file, where they name a \
    `statusline` that is now gone: delete its `[mcp_servers.babylon-statusline]` table and a \
    `status_line_provider` that names `babylon-statusline` by hand\n";

/// Babylon never registered in these files: Codex came to the machine
/// after the install. Nothing of Babylon's is in them to take out,
/// whatever state they are in.
#[test]
fn uninstall_passes_over_a_damaged_configuration_that_holds_nothing_of_babylons() {
    for damaged in [
        b"[tui\nbroken\n".as_slice(),
        b"model = ".as_slice(),
        &[0xff, 0xfe, b'\n'],
        // Empty for good, which is also what Babylon's own uninstall
        // leaves of a configuration that held nothing else.
        b"",
    ] {
        let machine = Machine::new();
        let home = &machine.home;
        let stdout = ok(machine.install());
        assert!(stdout.contains(NO_CODEX), "{stdout}");
        home.folder(".codex");
        fs::write(home.join(CONFIG), damaged).expect("write");

        let stderr = uninstalled(&machine, machine.uninstall());

        assert_eq!(stderr, "", "{damaged:?}");
        assert_eq!(fs::read(home.join(CONFIG)).expect("read"), damaged);
    }
}

#[test]
fn uninstall_finishes_past_a_configuration_it_cannot_read_and_says_what_may_be_left() {
    let machine = Machine::new();
    let home = &machine.home;
    ok(machine.install());
    home.write(CONFIG, PLAIN);
    let config = home.join(CONFIG);
    let unreadable = Mode::set(&config, 0o000, 0o600);

    let stderr = uninstalled(&machine, machine.uninstall());

    assert_eq!(
        stderr,
        format!(
            "babylon: warning: cannot read {}: Permission denied (os error 13){MAY_STILL_HOLD}",
            config.display()
        )
    );
    drop(unreadable);
    assert_eq!(home.read(CONFIG), PLAIN);

    // A folder where the file should be is no file to read either.
    let machine = Machine::new();
    let home = &machine.home;
    ok(machine.install());
    home.folder(CONFIG);

    let stderr = uninstalled(&machine, machine.uninstall());

    assert_eq!(
        stderr,
        format!(
            "babylon: warning: {} is not a regular file{MAY_STILL_HOLD}",
            home.join(CONFIG).display()
        )
    );
    assert!(home.join(CONFIG).is_dir());
}

/// A file that names Babylon's server and cannot be parsed may hold
/// Babylon's entries. Babylon cannot take them out, and says so; the file
/// and the saved original stay for the owner, and the rest is uninstalled.
#[test]
fn uninstall_leaves_a_damaged_configuration_that_names_babylons_server_and_warns() {
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install_replacing());
    let damaged = format!("{}[tui\n", home.read(CONFIG));
    home.write(CONFIG, &damaged);

    let stderr = uninstalled(&machine, machine.uninstall());

    // The file has 18 lines once installed; the cut-off header is the 19th.
    let opening = format!(
        "babylon: warning: cannot change the Codex configuration {}: it is not valid TOML (line 19: ",
        home.join(CONFIG).display()
    );
    assert!(stderr.starts_with(&opening), "{stderr}");
    let ending = format!(
        "; it was still the same a second later, so it is not a write in progress but a damaged \
         file, and it was left as it is{MAY_STILL_HOLD}"
    );
    assert!(stderr.ends_with(&ending), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(home.read(CONFIG), damaged);
    assert_eq!(home.read(ORIGINAL), OWNERS);
}

/// A file that is whole, holds Babylon's entries and spells them in a way
/// Babylon does not edit cannot be searched either, and this one stops
/// uninstall: before its first change, with what to do.
#[test]
fn uninstall_refuses_before_its_first_change_a_configuration_it_does_not_edit() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.write(CONFIG, PLAIN);
    ok(machine.install());
    // Babylon's server entry, exactly, written with dotted keys.
    let dotted = format!(
        "{}\n[mcp_servers]\nbabylon-statusline.command = \"{}/.local/bin/statusline\"\n\
         babylon-statusline.args = [\"codex\"]\n",
        plain_selecting(BABYLONS),
        home.path().display()
    );
    home.write(CONFIG, &dotted);

    assert_refused(
        &machine,
        || machine.uninstall(),
        &format!(
            "babylon: cannot change the Codex configuration {}: Babylon's edit of its entries \
             did not pass its own check, so the file was not changed; it may spell `tui` or \
             `mcp_servers` as an inline table or with dotted keys, which Babylon does not \
             edit: write them as `[tui]` and `[mcp_servers.<name>]` tables and run the command \
             again{CODEX_BY_HAND}",
            home.join(CONFIG).display()
        ),
    );
}

/// Runs `babylon uninstall` on a machine whose Codex configuration another
/// program is part-way through writing, and has that program write the
/// rest, making the file `whole`, only once uninstall has read the part
/// that is there and gone back to read again. An uninstall that decided
/// from its first read fails the test here, however fast or slow either
/// of them runs: no pause is long enough to promise that order.
///
/// What tells the other program where uninstall is: an edit of Babylon's
/// clears away the temporary files a killed run left beside the file,
/// each time just before it reads the file under Babylon's lock, and
/// nothing else in an uninstall does. So the other program puts such a
/// file there and watches it go. The first time, uninstall is about to
/// read. The second time, it has read the part that is there and has come
/// back for another look: it is waiting.
#[track_caller]
fn uninstall_as_the_rest_lands(machine: &Machine, whole: &str) -> Outcome {
    let home = &machine.home;
    let ended = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let uninstall = scope.spawn(|| {
            let _finish = Finish(&ended);
            machine.uninstall()
        });
        for reads in 0..2 {
            let leftover = home.write(".codex/.config.toml.babylon-1.tmp", "");
            while leftover.exists() {
                assert!(
                    !ended.load(Ordering::Relaxed),
                    "uninstall ended before the rest of the configuration landed: it had read \
                     the part that was there {reads} time(s) under its lock, and did not wait \
                     for the rest"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        home.write(CONFIG, whole);
        uninstall.join().expect("uninstall ran")
    })
}

/// The same file, caught while another program writes it in place: the
/// text lands a moment later, and uninstall waits for it.
#[test]
fn uninstall_waits_for_a_configuration_caught_half_written() {
    let machine = Machine::with_codex(&plain_selecting(OWNERS));
    let home = &machine.home;
    ok(machine.install_replacing());
    let whole = home.read(CONFIG);
    // Cut off inside Babylon's server entry, in the middle of a string.
    let cut = whole.find("/.local/bin/statusline").expect("the entry");
    home.write(CONFIG, &whole[..cut]);

    let stderr = uninstalled(&machine, uninstall_as_the_rest_lands(&machine, &whole));

    assert_eq!(stderr, "");
    assert_eq!(home.read(CONFIG), plain_selecting(OWNERS));
    assert!(!home.join(ORIGINAL).exists());
}

/// Caught earlier in that write, the file does not name Babylon's server
/// yet, or is still empty, as a program that writes in place leaves it
/// first. It is not taken for a file with nothing of Babylon's in it:
/// that would forget the saved original a moment before Babylon's
/// selection lands.
#[test]
fn uninstall_waits_for_a_configuration_cut_off_before_babylons_name() {
    for cut in ["on-request", "", "\n \n"] {
        let machine = Machine::with_codex(&plain_selecting(OWNERS));
        let home = &machine.home;
        ok(machine.install_replacing());
        let whole = home.read(CONFIG);
        let half = match cut {
            // Cut off in the middle of a string, three lines in.
            "on-request" => &whole[..whole.find(cut).expect("the policy")],
            blank => blank,
        };
        assert!(!half.contains("babylon-statusline"), "{half}");
        home.write(CONFIG, half);

        let stderr = uninstalled(&machine, uninstall_as_the_rest_lands(&machine, &whole));

        assert_eq!(stderr, "", "{half:?}");
        assert_eq!(home.read(CONFIG), plain_selecting(OWNERS), "{half:?}");
        assert!(!home.join(ORIGINAL).exists(), "{half:?}");
    }
}

#[test]
fn install_waits_for_a_configuration_caught_half_written() {
    let machine = Machine::with_codex(PLAIN);
    let home = &machine.home;
    // Everything but Codex's configuration is in place after this, so the
    // install below reaches it within a few milliseconds.
    ok(machine.install());
    ok(machine.uninstall());
    ok(machine.install());
    let theirs = PLAIN.replace("theme = \"nord\"", "theme = \"dracula\"");
    assert_ne!(theirs, PLAIN);
    // Cut off inside a table header.
    let cut = theirs.find(".context7]").expect("the header");
    let path = home.write(CONFIG, &theirs[..cut]);

    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            fs::write(&path, &theirs).expect("the other program writes the rest");
        });
        ok(machine.install());
    });

    // Their text, whole, with Babylon's entries in it.
    let installed = theirs.replace(
        "[tui]\n",
        &format!("[tui]\nstatus_line_provider = {BABYLONS}\n"),
    ) + &machine.server_entry();
    assert_eq!(home.read(CONFIG), installed);
}

/// One that stays cut off is damaged, and install says so and changes
/// nothing.
#[test]
fn install_refuses_a_configuration_that_stays_half_written() {
    let cut = PLAIN.find(".context7]").expect("the header");
    let machine = Machine::with_codex(&PLAIN[..cut]);

    assert_refused(
        &machine,
        || machine.install(),
        "; it was still the same a second later, so it is not a write in progress but a damaged \
         file, and it was left as it is\n",
    );
}

/// Install writes a new file beside the configuration and renames it into
/// place, so it is the folder that must take the write. Found out before
/// Claude Code's settings, or anything else, are changed.
#[test]
fn a_codex_folder_that_cannot_be_written_to_stops_install_before_its_first_change() {
    // No configuration yet: install would create one.
    let machine = Machine::new();
    let folder = machine.home.folder(".codex");
    {
        let _read_only = Mode::set(&folder, 0o500, 0o700);
        assert_refused(
            &machine,
            || machine.install(),
            &format!(
                "babylon: cannot change the Codex configuration {}: nothing can be written in \
                 the folder {}: Permission denied (os error 13)\n",
                machine.home.join(CONFIG).display(),
                folder.display()
            ),
        );
    }

    // A configuration that is there is replaced through the same folder.
    let machine = Machine::with_codex(PLAIN);
    let folder = machine.home.join(".codex");
    let _read_only = Mode::set(&folder, 0o500, 0o700);
    assert_refused(
        &machine,
        || machine.install(),
        ": Permission denied (os error 13)\n",
    );
}

#[test]
fn a_symlinked_configuration_that_leads_nowhere_is_refused_or_created_where_it_leads() {
    // Into a folder that is not there: nothing can be written.
    let machine = Machine::new();
    let home = &machine.home;
    home.folder(".codex");
    home.symlink(&home.join("gone/codex.toml"), CONFIG);
    assert_refused(
        &machine,
        || machine.install(),
        &format!(
            "babylon: cannot change the Codex configuration {}: there is no folder {} to write \
             it in\n",
            home.join(CONFIG).display(),
            home.join("gone").display()
        ),
    );

    // Into a folder that is: the file is made there, and the link stays.
    let machine = Machine::new();
    let home = &machine.home;
    home.folder(".codex");
    home.folder("dotfiles");
    let real = home.join("dotfiles/codex.toml");
    home.symlink(&real, CONFIG);

    ok(machine.install());

    assert_eq!(fs::read_link(home.join(CONFIG)).expect("a symlink"), real);
    assert!(
        home.read("dotfiles/codex.toml")
            .contains("[mcp_servers.babylon-statusline]")
    );
    ok(machine.uninstall());
    assert_eq!(home.read("dotfiles/codex.toml"), "");
    assert!(home.join(CONFIG).is_symlink());
}

//! Another program replacing Codex's `config.toml` or `hooks.json` while
//! `babylon install` or `babylon uninstall` edits it. Codex rewrites its
//! files itself, by renaming a new one into place, and takes no lock of
//! Babylon's. See
//! [`Race`] for what the other program does and what one round can show.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::codex::{BABYLONS, CONFIG, PLAIN, plain_selecting};
use super::codex_hooks::{HOOKS, OWNER, OWNER_INSTALLED};
use super::concurrency::{Finish, RACE_LOSSES, Race, Round, replace};
use super::{Machine, assert_no_leftovers, ok};

/// One of Codex's files that `babylon` and another program both rewrite,
/// and how the other program counts its writes in it: in a line of its
/// own, right after the file's opening.
struct Counted {
    /// The file, inside the home directory.
    file: &'static str,
    /// What the file begins with, before the count's line.
    opening: &'static str,
    /// The count's line, up to the number and after it.
    before: &'static str,
    after: &'static str,
    /// Whether a text of the file is whole.
    whole: fn(&str) -> bool,
}

/// Codex's configuration: the count is its first line, before the first
/// table.
const CONFIGURATION: Counted = Counted {
    file: CONFIG,
    opening: "",
    before: "other_program_writes = ",
    after: "",
    whole: |text| text.parse::<toml::Table>().is_ok(),
};

/// Codex's hooks file: the count is the first member of its object.
/// Babylon's edit keeps every byte that is not its own, so the member
/// stays as the other program wrote it.
const HOOKS_FILE: Counted = Counted {
    file: HOOKS,
    opening: "{\n",
    before: "  \"otherProgramWrites\": ",
    after: ",",
    whole: |text| serde_json::from_str::<serde_json::Value>(text).is_ok(),
};

impl Counted {
    /// The other program's edit: the text it read, every byte, with the
    /// number of this write in the count's line.
    fn counted(&self, text: &str, writes: u64) -> String {
        let body = text.strip_prefix(self.opening).expect("the opening");
        let rest = match body.strip_prefix(self.before) {
            Some(after) => after.split_once('\n').expect("the count's line").1,
            None => body,
        };
        format!(
            "{}{}{writes}{}\n{rest}",
            self.opening, self.before, self.after
        )
    }

    /// `text` as the other program leaves it after `writes` writes.
    fn after(&self, writes: u64, text: &str) -> String {
        match writes {
            0 => text.to_string(),
            writes => self.counted(text, writes),
        }
    }

    /// Whether `text` carries the count of `writes` writes: for none, no
    /// count's line at all.
    fn holds(&self, text: &str, writes: u64) -> bool {
        let line = format!("{}{}", self.opening, self.before);
        match writes {
            0 => !text.starts_with(&line),
            writes => text.starts_with(&format!("{line}{writes}{}\n", self.after)),
        }
    }
}

/// Races `command` against the other program for `file`, once for each of several
/// pauses between that program's writes, so that they land at different
/// points of the command. `before` puts the machine in the state each
/// round starts from; `ended` is the text a round that succeeds
/// must leave, apart from the other program's count.
///
/// What is claimed is what holds however the two interleave:
///
/// - whenever anyone looks, the file is one whole text;
/// - a command that succeeds leaves `ended` under the other program's
///   last count, byte for byte: it saw each of that program's writes and
///   planned again from it. One that gives up has not touched the file;
/// - no temporary file is left.
///
/// As in the race for Claude Code's settings, a write that lands while
/// `babylon` is frozen between its last read and its rename is lost (the
/// window ADR 0008 accepts). Such a round is run again, and the test fails
/// when more than [`RACE_LOSSES`] rounds in all lose a write.
fn race(machine: &Machine, file: &Counted, command: &str, before: impl Fn(), ended: &str) {
    let home = &machine.home;
    let path = home.join(file.file);
    let done = AtomicBool::new(false);
    let mut losses = 0;

    std::thread::scope(|scope| {
        let _finish = Finish(&done);
        let observer = scope.spawn(|| {
            let mut looks = 0u64;
            while !done.load(Ordering::Relaxed) {
                let text = fs::read_to_string(&path).expect("the file is always there");
                assert!((file.whole)(&text), "look {looks} found {text:?}");
                looks += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
        });

        let race = Race {
            machine,
            args: &[command],
            path: &path,
            rewrite: &|text, writes| file.counted(text, writes),
        };
        for pause in [4, 9, 15, 22, 30, 12] {
            loop {
                before();
                let Round {
                    status,
                    stderr,
                    writes,
                    last,
                    unsure,
                } = race.run(pause);
                let text = fs::read_to_string(&path).expect("read the file");
                match status.code() {
                    Some(0) => {
                        assert_eq!(stderr, "", "pause {pause}");
                        if !file.holds(&text, writes) {
                            losses += 1;
                            assert!(
                                losses <= RACE_LOSSES,
                                "pause {pause}: the other program's write was lost in {losses} \
                                 rounds; this one wrote {writes} times and ends with {text:?}"
                            );
                            continue;
                        }
                        if !unsure {
                            assert_eq!(text, file.after(writes, ended), "pause {pause}");
                        }
                    }
                    Some(1) => {
                        assert!(stderr.starts_with("babylon: "), "pause {pause}: {stderr}");
                        assert!(!stderr.contains("panicked"), "pause {pause}: {stderr}");
                        // Babylon gave up: the file is the other program's.
                        assert_eq!(text, last, "pause {pause}");
                    }
                    other => panic!("pause {pause}: exit status {other:?}: {stderr}"),
                }
                break;
            }
        }

        done.store(true, Ordering::Relaxed);
        observer.join().expect("the file was whole every time");
    });
    assert_no_leftovers(&home.files());
}

#[test]
fn an_install_racing_a_program_that_replaces_the_configuration_never_loses_its_write() {
    let machine = Machine::with_codex(PLAIN);
    let path = machine.home.join(CONFIG);
    let installed = plain_selecting(BABYLONS) + &machine.server_entry();
    // Everything but the configuration is in place after this, so each
    // round's install reaches it within a few milliseconds.
    ok(machine.install());

    race(
        &machine,
        &CONFIGURATION,
        "install",
        || replace(&path, PLAIN),
        &installed,
    );
}

#[test]
fn an_uninstall_racing_a_program_that_replaces_the_configuration_never_loses_its_write() {
    let machine = Machine::with_codex(PLAIN);
    let path = machine.home.join(CONFIG);
    let installed = plain_selecting(BABYLONS) + &machine.server_entry();

    let before = || {
        replace(&path, PLAIN);
        ok(machine.install());
        assert_eq!(machine.home.read(CONFIG), installed);
    };
    race(&machine, &CONFIGURATION, "uninstall", before, PLAIN);
}

#[test]
fn an_install_racing_a_program_that_replaces_the_hooks_file_never_loses_its_write() {
    let machine = Machine::with_codex_hooks(OWNER);
    let path = machine.home.join(HOOKS);
    // Everything but the hooks file is in place after this, so each
    // round's install reaches it within a few milliseconds.
    ok(machine.install());

    race(
        &machine,
        &HOOKS_FILE,
        "install",
        || replace(&path, OWNER),
        OWNER_INSTALLED,
    );
}

#[test]
fn an_uninstall_racing_a_program_that_replaces_the_hooks_file_never_loses_its_write() {
    let machine = Machine::with_codex_hooks(OWNER);
    let path = machine.home.join(HOOKS);

    let before = || {
        replace(&path, OWNER);
        ok(machine.install());
        assert_eq!(machine.home.read(HOOKS), OWNER_INSTALLED);
    };
    race(&machine, &HOOKS_FILE, "uninstall", before, OWNER);
}

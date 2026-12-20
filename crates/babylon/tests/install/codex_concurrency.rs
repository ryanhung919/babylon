//! Another program replacing Codex's `config.toml` while `babylon install`
//! or `babylon uninstall` edits it. Codex rewrites the file itself, by
//! renaming a new one into place, and takes no lock of Babylon's. See
//! [`Race`] for what the other program does and what one round can show.

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::codex::{BABYLONS, CONFIG, PLAIN, plain_selecting};
use super::concurrency::{Finish, RACE_LOSSES, Race, Round, replace};
use super::{Machine, assert_no_leftovers, ok};

/// The other program counts its writes in the first line of the file,
/// before the first table.
const COUNT: &str = "other_program_writes = ";

/// The other program's edit: the text it read, every byte, under the
/// number of this write.
fn counted(text: &str, writes: u64) -> String {
    let rest = match text.strip_prefix(COUNT) {
        Some(after) => after.split_once('\n').expect("the count's line").1,
        None => text,
    };
    format!("{COUNT}{writes}\n{rest}")
}

/// `text` as the other program leaves it after `writes` writes.
fn after(writes: u64, text: &str) -> String {
    match writes {
        0 => text.to_string(),
        writes => counted(text, writes),
    }
}

/// Races `command` against the other program, once for each of several
/// pauses between that program's writes, so that they land at different
/// points of the command. `before` puts the machine in the state each
/// round starts from; `ended` is the configuration a round that succeeds
/// must leave, apart from the other program's count.
///
/// What is claimed is what holds however the two interleave:
///
/// - whenever anyone looks, the configuration is one whole TOML text;
/// - a command that succeeds leaves `ended` under the other program's
///   last count, byte for byte: it saw each of that program's writes and
///   planned again from it. One that gives up has not touched the file;
/// - no temporary file is left.
///
/// As in the race for Claude Code's settings, a write that lands while
/// `babylon` is frozen between its last read and its rename is lost (the
/// window ADR 0008 accepts). Such a round is run again, and the test fails
/// when more than [`RACE_LOSSES`] rounds in all lose a write.
fn race(machine: &Machine, command: &str, before: impl Fn(), ended: &str) {
    let home = &machine.home;
    let path = home.join(CONFIG);
    let done = AtomicBool::new(false);
    let mut losses = 0;

    std::thread::scope(|scope| {
        let _finish = Finish(&done);
        let observer = scope.spawn(|| {
            let mut looks = 0u64;
            while !done.load(Ordering::Relaxed) {
                let text = fs::read_to_string(&path).expect("the configuration is always there");
                assert!(
                    text.parse::<toml::Table>().is_ok(),
                    "look {looks} found {text:?}"
                );
                looks += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
        });

        let race = Race {
            machine,
            args: &[command],
            path: &path,
            rewrite: &counted,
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
                let text = fs::read_to_string(&path).expect("read the configuration");
                match status.code() {
                    Some(0) => {
                        assert_eq!(stderr, "", "pause {pause}");
                        let count = match writes {
                            0 => !text.starts_with(COUNT),
                            writes => text.starts_with(&format!("{COUNT}{writes}\n")),
                        };
                        if !count {
                            losses += 1;
                            assert!(
                                losses <= RACE_LOSSES,
                                "pause {pause}: the other program's write was lost in {losses} \
                                 rounds; this one wrote {writes} times and ends with {text:?}"
                            );
                            continue;
                        }
                        if !unsure {
                            assert_eq!(text, after(writes, ended), "pause {pause}");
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
        observer
            .join()
            .expect("the configuration was whole every time");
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

    race(&machine, "install", || replace(&path, PLAIN), &installed);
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
    race(&machine, "uninstall", before, PLAIN);
}

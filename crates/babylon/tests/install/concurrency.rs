//! Builds replacing each other, runs racing each other or another program,
//! and runs killed at any moment.

use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use super::NO_CODEX;
use super::job::{assert_job_file, job_file};
use super::{
    DEADLINE, Machine, OWNER, OWNER_INSTALLED, PREVIOUS, RECORD, ROLL_BACK, SETTINGS, SNAPSHOT,
    assert_no_leftovers, contents, ok, target,
};
use crate::support::{changes, without_nonce};

#[test]
fn a_new_build_gets_its_own_release_and_the_settings_are_not_rewritten() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    let before = home.files();

    let stdout = machine.install_build("#!/bin/sh\necho statusline two\n");

    let releases = machine.releases();
    assert_eq!(releases.len(), 2, "{releases:?}");
    let second = releases
        .iter()
        .find(|name| **name != first)
        .expect("a new release");
    let after = home.files();
    let folder = format!(".local/share/babylon/releases/{second}");
    // The settings and their backup are not in this list: not rewritten.
    assert_eq!(
        changes(&before, &after),
        [
            "changed .local/bin/babylon".to_string(),
            format!("created {PREVIOUS}"),
            "changed .local/bin/statusline".to_string(),
            format!("created {folder}"),
            format!("created {folder}/babylon"),
            format!("created {folder}/install.toml"),
            format!("created {folder}/statusline"),
            format!("changed {RECORD}"),
            // A snapshot belongs to one installation (ADR 0009).
            format!("changed {SNAPSHOT}"),
            // The new build itself, in the checkout: the test puts a new
            // copy of the same `babylon` there, and another `statusline`.
            "rewritten Projects/babylon/target/release/babylon".to_string(),
            "changed Projects/babylon/target/release/statusline".to_string(),
        ]
    );
    // The release it replaced is still there, reachable through its own
    // stable symlink, and install says how to go back to it.
    assert!(releases.contains(&first));
    assert_eq!(
        target(&after, PREVIOUS),
        home.join(&format!(".local/share/babylon/releases/{first}/babylon"))
    );
    assert_eq!(
        ok(home.run(&home.join(PREVIOUS), ["--version"]).run()),
        "babylon 0.1.0\n"
    );
    assert_eq!(
        stdout,
        format!(
            "installed babylon 0.1.0 as release {second}\n{}{NO_CODEX}{ROLL_BACK}",
            machine.left_statusline()
        )
    );
    assert_eq!(
        target(&after, ".local/bin/statusline"),
        home.join(&format!("{folder}/statusline"))
    );
    assert_eq!(
        without_nonce(&contents(&after, RECORD).0),
        format!(
            "checkout = \"{}\"\ninstallation_id = \"{second}.<nonce>\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        )
    );
}

/// A program that runs a stable symlink reaches the file in two steps: it
/// reads the name the symlink holds, then looks that name up. This test is
/// such a program, held up between the two steps while two more builds are
/// installed. The second install moves `babylon-previous` off the release
/// the program is on its way to, and must leave that release in place.
#[test]
fn a_program_held_up_while_following_a_stable_symlink_finds_its_file_two_installs_later() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    // The first step: the names the stable symlinks hold.
    let named = [".local/bin/babylon", ".local/bin/statusline"]
        .map(|link| fs::read_link(home.join(link)).expect("a symlink"));

    machine.install_build("statusline two\n");
    machine.install_build("statusline three\n");

    // The second step, two installs later.
    for file in &named {
        assert!(
            fs::metadata(file).is_ok_and(|file| file.is_file()),
            "{} is gone",
            file.display()
        );
    }
}

/// What a program sees that runs `~/.local/bin/statusline` while one build
/// after another is installed, as Claude Code does with the hook entries.
///
/// The stable symlink itself is never missing: each install renames a new
/// symlink over it in one step.
///
/// The file it leads to takes two steps to reach: read the name the
/// symlink holds, then look that name up. The operating system may pause a
/// program between the two for as long as it likes, and install cannot see
/// a program that is paused there. So what install promises has an end. A
/// release that a stable symlink named when an install began is still there
/// when that install ends, and the release that was active stays as the
/// previous one through the install after it. The file can therefore be
/// gone only for a look so slow that two installs ended while it was under
/// way. Such a look is let pass; any other look that finds no file fails
/// the test.
///
/// One more thing can go wrong that install cannot prevent. On some macOS
/// versions (seen on the CI runner, never on macOS 27), a look that crosses
/// the very instant a symlink is renamed over another fails with "Invalid
/// argument" although both the old and the new target exist. The next look
/// succeeds. The test lets such a look pass only if looking again at once
/// finds the file, and only as many times as there were swaps.
#[test]
fn the_stable_symlink_is_never_missing_while_builds_replace_each_other() {
    /// How many builds replace each other, so how often the symlink is swapped.
    const ROUNDS: u32 = 6;

    /// Whether a look failed the way the operating system fails a look that
    /// crosses the swap of a symlink.
    fn swap_blip(found: &std::io::Result<fs::Metadata>) -> bool {
        found
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::InvalidInput)
    }

    /// Whether the file is there on the look straight after.
    fn looked_again(link: &Path) -> bool {
        fs::metadata(link).is_ok_and(|file| file.is_file())
    }

    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let link = home.join(".local/bin/statusline");
    let done = AtomicBool::new(false);
    // How many of the installs below have ended.
    let ended = AtomicU32::new(0);

    std::thread::scope(|scope| {
        // The scope ends only when the watcher does, and the watcher only
        // when `done` is set. Without this guard an install that fails
        // below would leave the test waiting for ever.
        let finish = Finish(&done);
        let watcher = scope.spawn(|| {
            let mut looks = 0u64;
            let mut blips = 0u32;
            while !done.load(Ordering::Relaxed) {
                let ended_before = ended.load(Ordering::SeqCst);
                // `metadata` follows the symlink: it fails if the link, or
                // the file it names, is missing even for an instant.
                let found = fs::metadata(&link);
                let ended_after = ended.load(Ordering::SeqCst);
                // `symlink_metadata` looks at the link itself, in one step.
                let itself = fs::symlink_metadata(&link);
                assert!(
                    itself.as_ref().is_ok_and(|link| link.is_symlink()),
                    "after {looks} looks the stable symlink itself was missing: {itself:?}"
                );
                if swap_blip(&found) && looked_again(&link) {
                    // See `swap_blip`: the operating system's answer for the
                    // instant of the swap, gone on the next look.
                    blips += 1;
                    assert!(
                        blips <= ROUNDS,
                        "after {looks} looks, {blips} looks failed as a symlink was swapped, \
                         more than the {ROUNDS} swaps there were"
                    );
                } else if !found.as_ref().is_ok_and(|file| file.is_file()) {
                    assert!(
                        ended_after - ended_before >= 2,
                        "after {looks} looks, a look during which {} installs ended found no \
                         file: {found:?}; the symlink now names {:?} and the releases are {:?}",
                        ended_after - ended_before,
                        fs::read_link(&link),
                        machine.releases()
                    );
                }
                looks += 1;
            }
        });
        for round in 0..ROUNDS {
            home.release_build(&machine.checkout, &format!("statusline {round}\n"));
            ok(machine.install());
            ended.fetch_add(1, Ordering::SeqCst);
        }
        drop(finish);
        watcher
            .join()
            .expect("the watcher found the program every time");
    });
}

#[test]
fn several_installs_at_once_all_succeed_and_leave_one_registration() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;

    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..6).map(|_| scope.spawn(|| machine.install())).collect();
        for run in runs {
            let outcome = run.join().expect("install ran");
            assert_eq!(outcome.code, Some(0), "{outcome:?}");
            assert_eq!(outcome.stderr, "", "{outcome:?}");
        }
    });

    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    machine.release();
    assert_job_file(&machine);
    assert_no_leftovers(&home.files());
}

#[test]
fn installs_racing_uninstalls_end_either_installed_or_not() {
    let machine = Machine::with_owner_settings();

    for _ in 0..4 {
        std::thread::scope(|scope| {
            let runs = [
                scope.spawn(|| machine.install()),
                scope.spawn(|| machine.uninstall()),
                scope.spawn(|| machine.install()),
                scope.spawn(|| machine.uninstall()),
            ];
            for run in runs {
                let outcome = run.join().expect("ran");
                assert_eq!(outcome.code, Some(0), "{outcome:?}");
            }
        });
        assert_consistent(&machine);
    }
}

/// The machine is wholly installed or wholly not: hook entries exist only
/// together with the binary and the install record they need.
#[track_caller]
fn assert_consistent(machine: &Machine) {
    let home = &machine.home;
    let settings = home.read(SETTINGS);
    let runs = fs::metadata(home.join(".local/bin/babylon")).is_ok_and(|file| file.is_file());
    let recorded = home.join(RECORD).is_file();
    if settings == OWNER_INSTALLED {
        assert!(runs && recorded, "hooks registered without what they run");
    } else {
        assert_eq!(settings, OWNER, "the settings are neither state");
    }
    // The skill's text goes in before the links and comes out after them.
    for link in [".agents", ".claude"].map(|agent| format!("{agent}/skills/project-bootstrap")) {
        if fs::symlink_metadata(home.join(&link)).is_ok() {
            assert!(home.join(&link).join("SKILL.md").is_file(), "{link}");
        }
    }
    // The upkeep job file is written after the stable symlinks and removed
    // before them, each in one step: it is whole whenever it is there, and
    // never names a program that is gone.
    if home.join(&job_file(home)).exists() {
        assert!(runs, "an upkeep job file without the program it starts");
        assert_job_file(machine);
    }
}

#[test]
fn a_run_killed_at_any_moment_leaves_whole_settings_and_no_hook_without_its_binary() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let start = |name: &str| {
        Command::new(&machine.babylon)
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("babylon starts")
    };
    // How long a whole install takes here. It now runs the candidate a
    // dozen times, so the kills are spread over this, not a fixed time:
    // the last rounds must still reach the settings being written.
    let started = Instant::now();
    ok(machine.install());
    let whole = started.elapsed();
    ok(machine.uninstall());
    for round in 0..40u32 {
        // Install from nothing on even rounds, uninstall on odd ones, each
        // killed a little later than the round before.
        let name = if round % 2 == 0 {
            "install"
        } else {
            "uninstall"
        };
        let mut child = start(name);
        std::thread::sleep(whole * round / 32);
        let _ = child.kill();
        child.wait().expect("babylon ended");
        assert_consistent(&machine);
        if round % 2 == 1 {
            ok(machine.uninstall());
        }
    }
    // Whatever the killed runs left, the next ones finish the job and tidy
    // up after them.
    ok(machine.install());
    assert_eq!(home.read(SETTINGS), OWNER_INSTALLED);
    assert_no_leftovers(&home.files());
    ok(machine.uninstall());
    assert_eq!(home.read(SETTINGS), OWNER);
}

/// A started `babylon`. If the test fails before it has ended it is killed,
/// so a stopped process is never left behind.
pub(super) struct Started(pub(super) Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Sends a signal to a process this test started and has not yet waited
/// for. Until it is waited for, its process id names nothing else.
fn signal(name: &str, process: u32) -> bool {
    Command::new("/bin/kill")
        .args([name, &process.to_string()])
        .status()
        .is_ok_and(|status| status.success())
}

/// A process held still with `SIGSTOP`, and let go again (`SIGCONT`) when
/// this value is dropped, however the code in between ends.
pub(super) struct Frozen(u32);

impl Frozen {
    pub(super) fn new(process: u32) -> Frozen {
        assert!(signal("-STOP", process), "cannot stop process {process}");
        Frozen(process)
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        signal("-CONT", self.0);
    }
}

/// Sets a flag when dropped, so a thread that waits for the flag is
/// released even when the test fails.
pub(super) struct Finish<'a>(pub(super) &'a AtomicBool);

impl Drop for Finish<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// How many rounds of one test that races another program (see [`Race`])
/// may lose that program's write, in all, before the test fails.
pub(super) const RACE_LOSSES: u32 = 2;

/// Replaces the file at `path` in one step, the way a careful program
/// does: the text goes to a new file, which is renamed over the old one.
pub(super) fn replace(path: &Path, text: &str) {
    let temporary = path.with_extension("other-program");
    fs::write(&temporary, text).expect("write the new file");
    fs::rename(&temporary, path).expect("rename it over the old one");
}

/// Another program keeps replacing the settings while `babylon install`
/// runs. Nothing coordinates the two (Claude Code does not take Babylon's
/// lock), so this test claims only what holds however they interleave:
///
/// - whenever anyone looks, the settings are one whole JSON text;
/// - an install that succeeds leaves exactly Babylon's entries in the
///   other program's settings, and one that gives up has not touched them;
/// - an install that succeeds kept the other program's last change: it
///   counts its writes in the file, and the last count is still there.
///
/// The second claim needs the other program never to write a stale copy
/// over Babylon's. A real program can (ADR 0008 accepts that small
/// window), so here the other program freezes `babylon` while it reads,
/// changes and replaces the file. Its changes then land at arbitrary
/// points of Babylon's run, but never in the middle of one of its steps.
///
/// One change can still be lost: one that lands while `babylon` is frozen
/// between its last read and its rename, the window ADR 0008 accepts. That
/// is rare, so a round that loses the count is run again, and the test
/// fails only when more than [`RACE_LOSSES`] rounds in all lose it.
#[test]
fn an_install_racing_a_program_that_replaces_the_settings_never_loses_the_registration() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let path = home.join(SETTINGS);
    let installed: serde_json::Value =
        serde_json::from_str(OWNER_INSTALLED).expect("the fixture is JSON");
    let done = AtomicBool::new(false);
    let mut losses = 0;

    std::thread::scope(|scope| {
        let _finish = Finish(&done);
        let observer = scope.spawn(|| {
            let mut looks = 0u64;
            while !done.load(Ordering::Relaxed) {
                let text = fs::read(&path).expect("the settings file is always there");
                assert!(
                    serde_json::from_slice::<serde_json::Value>(&text).is_ok(),
                    "look {looks} found {:?}",
                    String::from_utf8_lossy(&text)
                );
                looks += 1;
                std::thread::sleep(Duration::from_millis(1));
            }
        });

        // The other program counts its writes in the settings.
        let race = Race {
            machine: &machine,
            args: &["install"],
            path: &path,
            rewrite: &|text, writes| {
                let mut settings: serde_json::Value =
                    serde_json::from_str(text).expect("the settings are whole JSON");
                settings["otherProgramWrites"] = writes.into();
                serde_json::to_string_pretty(&settings).expect("JSON") + "\n"
            },
        };
        // A different pause between the other program's writes each round,
        // so they land at different points of the install.
        for pause in [4, 9, 15, 22, 30, 40, 12, 26] {
            loop {
                replace(&path, OWNER);
                let Round {
                    status,
                    stderr,
                    writes,
                    last,
                    unsure,
                } = race.run(pause);
                let text = fs::read_to_string(&path).expect("read the settings");
                let mut settings: serde_json::Value =
                    serde_json::from_str(&text).expect("the settings are whole JSON");
                match status.code() {
                    Some(0) => {
                        assert_eq!(stderr, "", "pause {pause}");
                        // The other program's last write survived: Babylon
                        // saw each one and planned again from it.
                        let counted = settings.get("otherProgramWrites").and_then(|n| n.as_u64());
                        let expected = (writes > 0).then_some(writes);
                        if counted != expected {
                            losses += 1;
                            assert!(
                                losses <= RACE_LOSSES,
                                "pause {pause}: the other program's write was lost in {losses} rounds; \
                                 this one ends with {counted:?} where it wrote {expected:?}: {text}"
                            );
                            continue;
                        }
                        if !unsure {
                            // The other program's settings, with its own key
                            // set aside, are the owner's plus one entry per
                            // event of the hook table: the hand-written file.
                            settings
                                .as_object_mut()
                                .expect("an object")
                                .remove("otherProgramWrites");
                            assert_eq!(settings, installed, "pause {pause}: {text}");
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
        observer.join().expect("the settings were whole every time");
    });
    assert_no_leftovers(&home.files());
}

/// What one run of `babylon` raced by the other program left behind.
pub(super) struct Round {
    pub(super) status: std::process::ExitStatus,
    pub(super) stderr: String,
    /// How many times the other program wrote during the run.
    pub(super) writes: u64,
    /// The text the other program wrote last, or the text the file held
    /// at the start if it never wrote.
    pub(super) last: String,
    /// Whether Babylon's rename may have landed between the other program's
    /// read and its write.
    pub(super) unsure: bool,
}

/// One `babylon` command and another program, both rewriting one file.
pub(super) struct Race<'a> {
    pub(super) machine: &'a Machine,
    /// The `babylon` command to run.
    pub(super) args: &'a [&'a str],
    /// The file both rewrite. It is not a symlink.
    pub(super) path: &'a Path,
    /// The other program's edit: the text it read and the number of this
    /// write, into the text it writes.
    pub(super) rewrite: &'a dyn Fn(&str, u64) -> String,
}

impl Race<'_> {
    /// Runs the command while the other program, `babylon` frozen each
    /// time, reads the file, edits it and replaces it, every `pause`
    /// milliseconds until the command ends.
    pub(super) fn run(&self, pause: u64) -> Round {
        let home = &self.machine.home;
        let path = self.path;
        let mut last = fs::read_to_string(path).expect("read the file");
        let mut child = Started(
            Command::new(&self.machine.babylon)
                .env_clear()
                .env("HOME", home.path())
                .current_dir(home.path())
                .args(self.args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("babylon starts"),
        );
        let process = child.0.id();
        // The file Babylon writes its version to before renaming it over
        // the real one.
        let name = path.file_name().expect("a file name").to_string_lossy();
        let planned = path.with_file_name(format!(".{name}.babylon-{process}.tmp"));
        let mut writes = 0u64;
        // `kill` returns once the process is marked stopped, but a step the
        // process had already handed to the operating system may still
        // finish. Only its rename matters, and that makes `planned`
        // disappear: if it does so while the other program is at work, the
        // rename may have landed between that program's read and its
        // write, and this round cannot say which.
        let mut unsure = false;
        let started = Instant::now();
        let status = loop {
            // Once this returns the exit status, the process id is no
            // longer ours, and no more signals are sent.
            if let Some(status) = child.0.try_wait().expect("check on babylon") {
                break status;
            }
            assert!(started.elapsed() < DEADLINE, "babylon did not finish");
            {
                let _frozen = Frozen::new(process);
                let was_planned = planned.exists();
                let read = fs::read_to_string(path).expect("read the file");
                writes += 1;
                last = (self.rewrite)(&read, writes);
                replace(path, &last);
                unsure |= was_planned && !planned.exists();
            }
            std::thread::sleep(Duration::from_millis(pause));
        };
        let mut stderr = String::new();
        let mut pipe = child.0.stderr.take().expect("standard error is piped");
        pipe.read_to_string(&mut stderr).expect("read it");
        Round {
            status,
            stderr,
            writes,
            last,
            unsure,
        }
    }
}

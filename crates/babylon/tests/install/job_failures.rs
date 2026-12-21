//! What may go wrong around the upkeep job (ADR 0019), and that none of it
//! fails an install or an uninstall: the hooks are what matters, so every
//! problem with the job is a warning, and no state of the job's path or of
//! `launchctl` makes either command hang or crash.
//!
//! Runs killed part-way and runs racing each other are in `concurrency`,
//! whose check of the machine includes the job file.

use std::fs;
use std::path::Path;

use super::job::{AGENTS, Launchctl, NOTE, assert_job_file, job_file, label, run};
use super::{
    Machine, OWNER, OWNER_INSTALLED, SETTINGS, assert_no_objection, break_registry, failed,
};
use crate::support::Outcome;

/// Asserts a run finished as a command that succeeded with warnings does:
/// exit status 0, and nothing on standard error but warnings. A crash would
/// show there as a line that is no warning. Returns both outputs.
#[track_caller]
fn warned(outcome: Outcome) -> (String, String) {
    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert!(!outcome.stderr.is_empty(), "{outcome:?}");
    for line in outcome.stderr.lines() {
        assert!(line.starts_with("babylon: warning: "), "{outcome:?}");
    }
    (outcome.stdout, outcome.stderr)
}

/// The hooks are registered and the managed command answers.
#[track_caller]
fn assert_hooks_work(machine: &Machine) {
    assert_eq!(machine.home.read(SETTINGS), OWNER_INSTALLED);
    assert_no_objection(&machine.hook());
}

/// The names of what is in the home's `Library/LaunchAgents`, sorted.
fn agents(machine: &Machine) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(machine.home.join(AGENTS))
        .expect("the folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// The job file's own name.
fn job_name(machine: &Machine) -> String {
    format!("{}.plist", label(machine.home.path()))
}

#[test]
fn a_job_folder_that_cannot_be_written_to_is_a_warning_and_the_hooks_are_registered() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.folder(AGENTS);
    home.set_mode(AGENTS, 0o555);

    let (stdout, stderr) = warned(machine.install());

    assert!(
        stderr.starts_with("babylon: warning: the upkeep job file was not written: cannot write "),
        "{stderr}"
    );
    assert!(stderr.contains("Permission denied"), "{stderr}");
    assert!(!stdout.contains("upkeep job"), "{stdout}");
    assert!(stdout.starts_with("installed babylon 0.1.0 as release "));
    assert_eq!(agents(&machine), Vec::<String>::new());
    assert_hooks_work(&machine);

    // Once the folder can be written to, the next install writes the file.
    home.set_mode(AGENTS, 0o755);
    let outcome = machine.install();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert_job_file(&machine);

    // A job file that cannot be removed does not stop uninstall either.
    home.set_mode(AGENTS, 0o555);
    let (stdout, stderr) = warned(machine.uninstall());
    assert!(
        stderr.starts_with("babylon: warning: the upkeep job file was not removed: cannot remove "),
        "{stderr}"
    );
    assert_eq!(stdout, "uninstalled babylon\n");
    assert_eq!(home.read(SETTINGS), OWNER);
    assert!(!home.join(".local/bin/babylon").exists());
    // It is still something to uninstall: run again, it goes. Nothing
    // runs Babylon any more, so that run has no project left to search
    // and warns of nothing.
    home.set_mode(AGENTS, 0o755);
    let outcome = machine.uninstall();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert_eq!(outcome.stdout, machine.uninstalled());
    assert_eq!(agents(&machine), Vec::<String>::new());
}

#[test]
fn a_folder_where_the_job_file_belongs_is_a_warning_for_install_and_uninstall() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    home.write(&format!("{}/kept", job_file(home)), "not Babylon's\n");

    let (stdout, stderr) = warned(machine.install());

    assert!(
        stderr.starts_with("babylon: warning: the upkeep job file was not written: cannot write "),
        "{stderr}"
    );
    assert!(!stdout.contains("upkeep job"), "{stdout}");
    assert_hooks_work(&machine);
    // No temporary file is left beside it.
    assert_eq!(agents(&machine), [job_name(&machine)]);

    let (stdout, stderr) = warned(machine.uninstall());
    assert!(
        stderr.starts_with("babylon: warning: the upkeep job file was not removed: cannot remove "),
        "{stderr}"
    );
    assert_eq!(stdout, "uninstalled babylon\n");
    assert_eq!(home.read(SETTINGS), OWNER);
    assert_eq!(
        home.read(&format!("{}/kept", job_file(home))),
        "not Babylon's\n"
    );
}

#[test]
fn a_named_pipe_where_the_job_file_belongs_is_replaced_and_never_opened() {
    // No `Home::files` here: it would open the pipe and wait for ever. Each
    // run has a deadline, so a `babylon` that opened it would fail the test.
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let pipe = home.fifo(&job_file(home));

    let outcome = machine.install();

    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(outcome.stdout.contains(&machine.wrote_job()), "{outcome:?}");
    assert!(fs::symlink_metadata(&pipe).expect("the job file").is_file());
    assert_job_file(&machine);
    assert_hooks_work(&machine);

    fs::remove_file(&pipe).expect("remove the job file");
    home.fifo(&job_file(home));
    let outcome = machine.uninstall();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert_eq!(outcome.stdout, machine.uninstalled());
    assert_eq!(agents(&machine), Vec::<String>::new());
}

#[test]
fn a_job_file_that_is_not_text_is_written_again_by_install_and_removed_by_uninstall() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let file = home.join(&job_file(home));
    fs::create_dir_all(home.join(AGENTS)).expect("the folder");
    let not_text: &[u8] = b"\xff\xfe\x00<plist>\xc3\x28\n";
    fs::write(&file, not_text).expect("write the damaged job file");

    let outcome = machine.install();

    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(outcome.stdout.contains(&machine.wrote_job()), "{outcome:?}");
    assert_job_file(&machine);

    fs::write(&file, not_text).expect("damage the job file");
    let outcome = machine.uninstall();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert_eq!(outcome.stdout, machine.uninstalled());
    assert!(!file.exists());
}

#[test]
fn a_symlink_where_the_job_file_belongs_is_replaced_and_what_it_names_is_untouched() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let other = home.write("Documents/other.plist", "another program's\n");
    let link = home.symlink(&other, &job_file(home));
    let is_symlink = |path: &Path| {
        fs::symlink_metadata(path)
            .expect("something there")
            .is_symlink()
    };

    let outcome = machine.install();

    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(!is_symlink(&link));
    assert_job_file(&machine);
    assert_eq!(home.read("Documents/other.plist"), "another program's\n");

    fs::remove_file(&link).expect("remove the job file");
    home.symlink(&other, &job_file(home));
    let outcome = machine.uninstall();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(home.read("Documents/other.plist"), "another program's\n");
}

#[test]
fn what_an_install_killed_while_writing_the_job_file_left_is_cleared_by_the_next() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    // A killed run leaves its temporary file: half a job, under the name
    // Babylon gives its temporary files, with a process ID no run has now.
    let leftover = format!("{AGENTS}/.{}.babylon-4194304.tmp", job_name(&machine));
    home.write(&leftover, "<?xml version=\"1.0\"");

    let outcome = machine.install();

    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert_eq!(agents(&machine), [job_name(&machine)]);
    assert_job_file(&machine);

    // Also when the job file itself needs no writing.
    home.write(&leftover, "<?xml version=\"1.0\"");
    let outcome = machine.install();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(!outcome.stdout.contains("upkeep job"), "{outcome:?}");
    assert_eq!(agents(&machine), [job_name(&machine)]);
}

#[test]
fn a_launchctl_that_fails_or_is_missing_is_a_warning_and_the_hooks_are_registered() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    // Not loaded, and loading is refused, with launchctl's own words.
    let launchctl = Launchctl::running(
        home,
        "[ \"$1\" = print ] && exit 113\necho 'Bootstrap failed: 5: Input/output error' >&2\nexit 5\n",
    );

    let (stdout, stderr) = warned(run(&machine, &["install", "--launchd"], Some(&launchctl)));

    assert!(
        stderr
            .starts_with("babylon: warning: the upkeep job was not loaded: `launchctl bootstrap "),
        "{stderr}"
    );
    assert!(
        stderr.contains("failed: Bootstrap failed: 5: Input/output error. "),
        "{stderr}"
    );
    // The file was written; only the loading failed, and is not remembered.
    assert!(stdout.contains(&machine.wrote_job()), "{stdout}");
    assert!(!stdout.contains("loaded"), "{stdout}");
    assert!(!home.join(NOTE).exists());
    assert_job_file(&machine);
    assert_hooks_work(&machine);

    // No `launchctl` anywhere on `PATH`: the same, and nothing is started.
    let asked = launchctl.calls().len();
    let empty = home.folder("empty");
    let outcome = home
        .run(&machine.babylon, ["install", "--launchd"])
        .env("PATH", &empty)
        .run_within(super::DEADLINE);
    let (stdout, stderr) = warned(outcome);
    assert_eq!(
        stderr,
        "babylon: warning: the upkeep job was not loaded: `launchctl` is not on PATH, so launchd \
         cannot be asked. The hooks are registered and work without it, but upkeep will not \
         start by itself; put that right and install again\n"
    );
    assert!(!stdout.contains("loaded"), "{stdout}");
    assert_eq!(launchctl.calls().len(), asked);
    assert_hooks_work(&machine);
}

#[test]
fn a_launchctl_that_never_answers_does_not_stop_uninstall() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let outcome = machine.install();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    // `exec` makes the sleep the stand-in's own process, so stopping the
    // stand-in stops it. Babylon gives `launchctl` ten seconds.
    let launchctl = Launchctl::running(home, "exec /bin/sleep 50\n");

    let (stdout, stderr) = warned(run(&machine, &["uninstall", "--launchd"], Some(&launchctl)));

    let uid = std::os::unix::fs::MetadataExt::uid(&fs::metadata(home.path()).expect("the home"));
    let label = label(home.path());
    assert_eq!(
        stderr,
        format!(
            "babylon: warning: the upkeep job was not unloaded: `launchctl print \
             gui/{uid}/{label}` did not finish within 10 seconds. If it is still loaded, unload \
             it with: launchctl bootout gui/{uid}/{label}\n"
        )
    );
    // Everything else went as it does. The warning already says how to
    // unload the job, so standard output does not say it again.
    assert_eq!(
        stdout,
        format!(
            "removed the upkeep job file {}\nuninstalled babylon\n",
            home.join(&job_file(home)).display()
        )
    );
    assert_eq!(home.read(SETTINGS), OWNER);
    assert!(!home.join(".local/bin/babylon").exists());
    assert_eq!(agents(&machine), Vec::<String>::new());
    assert_eq!(launchctl.calls().len(), 1);
}

#[test]
fn a_damaged_note_of_what_launchd_was_given_stops_neither_command() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let launchctl = Launchctl::new(home);
    // A folder where the note belongs: it can be neither read nor removed
    // as a file.
    home.write(&format!("{NOTE}/kept"), "not a note\n");

    let outcome = run(&machine, &["install", "--launchd"], Some(&launchctl));

    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(launchctl.is_loaded());
    assert_hooks_work(&machine);

    // Something is there, so the job may be loaded: a plain uninstall says
    // how to unload it, and starts nothing.
    let asked = launchctl.calls().len();
    let outcome = run(&machine, &["uninstall"], Some(&launchctl));
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(
        outcome
            .stdout
            .contains("launchd may still have the upkeep job loaded; unload it with: launchctl "),
        "{outcome:?}"
    );
    assert!(outcome.stdout.ends_with("uninstalled babylon\n"));
    assert_eq!(launchctl.calls().len(), asked);
    assert_eq!(home.read(SETTINGS), OWNER);
}

#[test]
fn uninstall_removes_the_job_file_before_the_program_it_starts() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let outcome = machine.install();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    // Nothing can be removed from the stable symlinks' folder, so uninstall
    // stops when it gets to them.
    home.set_mode(".local/bin", 0o555);

    let outcome = machine.uninstall();

    home.set_mode(".local/bin", 0o755);
    assert_eq!(outcome.code, Some(1), "{outcome:?}");
    assert!(
        outcome.stderr.starts_with("babylon: cannot remove "),
        "{outcome:?}"
    );
    // The hook entries were out by then, and so was the job: launchd is
    // never left with a job whose program is about to go.
    assert_eq!(home.read(SETTINGS), OWNER);
    assert!(home.join(".local/bin/babylon").exists());
    assert_eq!(agents(&machine), Vec::<String>::new());

    let outcome = machine.uninstall();
    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert_eq!(outcome.stdout, "uninstalled babylon\n");
}

#[test]
fn an_install_that_refuses_writes_no_job_file() {
    let machine = Machine::with_owner_settings();
    break_registry(&machine);

    failed(machine.install());

    assert!(!machine.home.join("Library").exists());
    assert_eq!(machine.home.read(SETTINGS), OWNER);
}

#[test]
fn launchctl_is_started_only_once_the_install_lock_is_released() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    // Loading the job starts another install of the same home, which needs
    // the lock. Were the first install still holding it, the second would
    // wait for it until `launchctl` ran out of time.
    let stubs = home.folder("stubs");
    let launchctl = Launchctl::running(
        home,
        &format!(
            "[ \"$1\" = print ] && exit 113\n'{}' install > '{}' 2>&1\necho $? > '{}'\n",
            machine.babylon.display(),
            stubs.join("second.output").display(),
            stubs.join("second.status").display()
        ),
    );

    let outcome = run(&machine, &["install", "--launchd"], Some(&launchctl));

    assert_eq!((outcome.code, outcome.stderr.as_str()), (Some(0), ""));
    assert!(
        outcome.stdout.contains("\nloaded the upkeep job "),
        "{outcome:?}"
    );
    assert_eq!(home.read("stubs/second.status"), "0\n");
    assert!(
        home.read("stubs/second.output")
            .contains(": nothing changed\n"),
        "{}",
        home.read("stubs/second.output")
    );
}

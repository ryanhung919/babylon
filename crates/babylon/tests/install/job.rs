//! The upkeep job (ADR 0019) in install and uninstall: the job file under
//! the home's `Library/LaunchAgents`, and what is asked of launchd.
//!
//! No test here reaches the real launchd. A run is given a `PATH` only when
//! the test names a stand-in `launchctl`, and then the stand-in's folder is
//! the whole of it. What may go wrong around the job is in `job_failures`.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::NO_CODEX;
use super::{DEADLINE, Machine, NO_PREVIOUS, ok};
use crate::support::{Home, Outcome, upkeep_job_file, upkeep_job_text};

/// The folder launchd reads a user's own job files from.
pub const AGENTS: &str = "Library/LaunchAgents";

/// Where Babylon keeps the text of the job file launchd was last given.
pub const NOTE: &str = ".local/state/babylon/upkeep-job.loaded";

pub use crate::support::upkeep_label as label;

/// The job file of `home`, as a path inside it.
pub fn job_file(home: &Home) -> String {
    upkeep_job_file(home.path())
}

/// The launchd domain the job of `home` belongs in: the login session of
/// the user who owns the home.
pub fn domain(home: &Home) -> String {
    let uid = fs::metadata(home.path()).expect("the home").uid();
    format!("gui/{uid}")
}

/// A stand-in `launchctl` in a folder of its own. It writes each command
/// line it is started with to the file `calls` beside it.
pub struct Launchctl {
    folder: PathBuf,
}

impl Launchctl {
    /// A stand-in that behaves as launchd does: `bootstrap` loads the job,
    /// `bootout` unloads it and `print` succeeds while it is loaded. The
    /// file `loaded` beside the stand-in is the job being loaded.
    pub fn new(home: &Home) -> Launchctl {
        let folder = home.folder("stubs");
        let loaded = folder.join("loaded");
        Launchctl::running(
            home,
            &format!(
                "case \"$1\" in\n\
                 print) [ -e '{loaded}' ] ;;\n\
                 bootstrap) : > '{loaded}' ;;\n\
                 bootout) /bin/rm -f '{loaded}' ;;\n\
                 esac\n",
                loaded = loaded.display()
            ),
        )
    }

    /// A stand-in that notes its command line, then runs the shell `body`.
    pub fn running(home: &Home, body: &str) -> Launchctl {
        let folder = home.folder("stubs");
        home.write(
            "stubs/launchctl",
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\n{body}",
                folder.join("calls").display()
            ),
        );
        home.set_mode("stubs/launchctl", 0o755);
        Launchctl { folder }
    }

    /// The command lines the stand-in was started with, oldest first.
    pub fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.folder.join("calls"))
            .map(|calls| calls.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    pub fn is_loaded(&self) -> bool {
        self.folder.join("loaded").exists()
    }
}

/// Runs the machine's `babylon` with `args`. With a stand-in, its folder is
/// the whole `PATH`; without one there is no `PATH` at all.
pub fn run(machine: &Machine, args: &[&str], launchctl: Option<&Launchctl>) -> Outcome {
    let mut run = machine.home.run(&machine.babylon, args);
    if let Some(launchctl) = launchctl {
        run = run.env("PATH", &launchctl.folder);
    }
    run.run_within(DEADLINE)
}

/// Asserts the job file of the machine's home is the one install writes
/// for that home and checkout, reading it as launchd would: as a property
/// list. The expected value is written out by hand.
#[track_caller]
pub fn assert_job_file(machine: &Machine) {
    let home = machine.home.path().to_str().expect("UTF-8");
    let checkout = machine.checkout.to_str().expect("UTF-8");
    let file = machine.home.join(&job_file(&machine.home));
    let converted = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&file)
        .output()
        .expect("plutil runs");
    assert!(
        converted.status.success(),
        "{} is no property list: {}",
        file.display(),
        String::from_utf8_lossy(&converted.stdout)
    );
    let job: serde_json::Value = serde_json::from_slice(&converted.stdout).expect("JSON");
    assert_eq!(
        job,
        serde_json::json!({
            "EnvironmentVariables": { "HOME": home },
            "Label": label(machine.home.path()),
            "ProgramArguments": [format!("{home}/.local/bin/babylon"), "upkeep"],
            "RunAtLoad": true,
            "StandardErrorPath": format!("{home}/.local/state/babylon/upkeep/job.log"),
            "StandardOutPath": format!("{home}/.local/state/babylon/upkeep/job.log"),
            "StartInterval": 21600,
            "WatchPaths": [
                format!("{home}/.local/bin"),
                format!("{home}/.codex/packages/standalone"),
                format!("{checkout}/.git/logs/HEAD"),
            ],
        })
    );
    // launchd refuses a job file that others may write.
    assert_eq!(machine.home.mode(&job_file(&machine.home)), 0o644);
    // Byte for byte what the tests' healthy homes hold, which is what the
    // `upkeep-job` check compares with.
    assert_eq!(
        machine.home.read(&job_file(&machine.home)),
        upkeep_job_text(machine.home.path(), &machine.checkout)
    );
}

#[test]
fn install_writes_the_job_file_for_this_home_and_checkout_and_says_so() {
    let machine = Machine::with_owner_settings();

    let stdout = ok(machine.install());

    let file = machine.home.join(&job_file(&machine.home));
    assert_eq!(
        stdout,
        format!(
            "installed babylon 0.1.0 as release {}\n{}wrote the upkeep job file {}\n{NO_CODEX}{NO_PREVIOUS}",
            machine.release(),
            machine.left_statusline(),
            file.display()
        )
    );
    assert_job_file(&machine);
    // The label is the file's name, and nothing else is in the folder.
    let names: Vec<_> = fs::read_dir(machine.home.join(AGENTS))
        .expect("the folder")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(names, [file.file_name().expect("a name")]);
    // Nothing was said to launchd, so nothing is remembered as loaded.
    assert!(!machine.home.join(NOTE).exists());
}

#[test]
fn a_second_install_leaves_the_job_file_as_it_is() {
    let machine = Machine::with_owner_settings();
    ok(machine.install());
    let job = PathBuf::from(job_file(&machine.home));
    let before = machine.home.files();

    let stdout = ok(machine.install());

    assert!(!stdout.contains("upkeep job"), "{stdout}");
    let after = machine.home.files();
    // An entry holds the bytes and a stamp: the file number and the
    // modification time. Equal entries mean the file was not written again.
    assert!(before.contains_key(&job));
    assert!(after.get(&job) == before.get(&job));
    // Nor was anything created in its folder, even for a moment.
    assert!(after.get(Path::new(AGENTS)) == before.get(Path::new(AGENTS)));
}

#[test]
fn install_writes_a_job_file_that_was_deleted_or_changed_again() {
    let machine = Machine::with_owner_settings();
    ok(machine.install());
    let release = machine.release();
    let file = machine.home.join(&job_file(&machine.home));
    let wrote = format!(
        "installed babylon 0.1.0 as release {release}\n{}wrote the upkeep job file {}\n{NO_CODEX}{NO_PREVIOUS}",
        machine.left_statusline(),
        file.display()
    );

    fs::remove_file(&file).expect("delete the job file");
    assert_eq!(ok(machine.install()), wrote);
    assert_job_file(&machine);

    fs::write(&file, "<plist version=\"1.0\"><dict/></plist>\n").expect("change the job file");
    assert_eq!(ok(machine.install()), wrote);
    assert_job_file(&machine);
}

#[test]
fn uninstall_removes_the_job_file_and_leaves_another_programs_job_alone() {
    let machine = Machine::with_owner_settings();
    let other = format!("{AGENTS}/com.example.other.plist");
    machine
        .home
        .write(&other, "<plist version=\"1.0\"><dict/></plist>\n");
    ok(machine.install());
    let before = machine.home.files();
    let file = machine.home.join(&job_file(&machine.home));
    assert!(file.exists());

    assert_eq!(ok(machine.uninstall()), machine.uninstalled());

    assert!(!file.exists());
    let after = machine.home.files();
    // The same bytes under the same stamp: not touched.
    assert!(after.contains_key(Path::new(&other)));
    assert!(after.get(Path::new(&other)) == before.get(Path::new(&other)));
    let names: Vec<_> = fs::read_dir(machine.home.join(AGENTS))
        .expect("the folder")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(names, ["com.example.other.plist"]);

    // Again: nothing is left that uninstall would remove.
    assert_eq!(
        ok(machine.uninstall()),
        "babylon is not installed: nothing to remove\n"
    );
}

#[test]
fn a_plain_install_and_uninstall_start_no_launchctl() {
    let machine = Machine::with_owner_settings();
    let launchctl = Launchctl::new(&machine.home);

    ok(run(&machine, &["install"], Some(&launchctl)));
    // A second one, which finds the job file in place.
    ok(run(&machine, &["install"], Some(&launchctl)));
    assert_eq!(launchctl.calls(), Vec::<String>::new());
    assert!(!machine.home.join(NOTE).exists());

    ok(run(&machine, &["uninstall"], Some(&launchctl)));
    assert_eq!(launchctl.calls(), Vec::<String>::new());
}

#[test]
fn install_with_the_flag_loads_the_job_once_and_uninstall_with_it_unloads_it() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let launchctl = Launchctl::new(home);
    let label = label(home.path());
    let domain = domain(home);
    let file = home.join(&job_file(home));
    let print = format!("print {domain}/{label}");

    let stdout = ok(run(&machine, &["install", "--launchd"], Some(&launchctl)));

    let release = machine.release();
    assert_eq!(
        stdout,
        format!(
            "installed babylon 0.1.0 as release {release}\n{}wrote the upkeep job file {}\n\
             loaded the upkeep job {label}\n{NO_CODEX}{NO_PREVIOUS}",
            machine.left_statusline(),
            file.display()
        )
    );
    // Asked whether it was loaded, then loaded from the job file.
    let loading = [
        print.clone(),
        format!("bootstrap {domain} {}", file.display()),
    ];
    assert_eq!(launchctl.calls(), loading);
    assert!(launchctl.is_loaded());
    // What launchd was given is remembered: the job file's own text.
    assert_eq!(home.read(NOTE), home.read(&job_file(home)));

    // Loaded from this very file already: it is asked, and left running.
    let stdout = ok(run(&machine, &["install", "--launchd"], Some(&launchctl)));
    assert_eq!(
        stdout,
        format!(
            "babylon 0.1.0 is already installed as release {release}: nothing changed\n{}\
             the upkeep job {label} is already loaded\n{NO_CODEX}{NO_PREVIOUS}",
            machine.left_statusline()
        )
    );
    assert_eq!(launchctl.calls()[2..], [print.as_str()]);

    let stdout = ok(run(&machine, &["uninstall", "--launchd"], Some(&launchctl)));
    assert_eq!(
        stdout,
        format!(
            "unloaded the upkeep job {label}\nremoved the upkeep job file {}\n\
             uninstalled babylon\n",
            file.display()
        )
    );
    assert_eq!(
        launchctl.calls()[3..],
        [print, format!("bootout {domain}/{label}")]
    );
    assert!(!launchctl.is_loaded());
    assert!(!home.join(NOTE).exists());
    assert!(!file.exists());
}

#[test]
fn a_job_loaded_from_an_older_job_file_is_unloaded_and_loaded_again() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let launchctl = Launchctl::new(home);
    let label = label(home.path());
    let domain = domain(home);
    ok(run(&machine, &["install", "--launchd"], Some(&launchctl)));
    let release = machine.release();
    // launchd was given another text than the job file now holds.
    home.write(NOTE, "an older job file\n");

    let stdout = ok(run(&machine, &["install", "--launchd"], Some(&launchctl)));

    assert_eq!(
        stdout,
        format!(
            "babylon 0.1.0 is already installed as release {release}: nothing changed\n{}\
             loaded the upkeep job {label} again, from the job file as it is now\n{NO_CODEX}{NO_PREVIOUS}",
            machine.left_statusline()
        )
    );
    let print = format!("print {domain}/{label}");
    assert_eq!(
        launchctl.calls()[2..],
        [
            print.clone(),
            // Unloading asks once more itself, then waits until it is gone.
            print.clone(),
            format!("bootout {domain}/{label}"),
            print,
            format!(
                "bootstrap {domain} {}",
                home.join(&job_file(home)).display()
            ),
        ]
    );
    assert!(launchctl.is_loaded());
    assert_eq!(home.read(NOTE), home.read(&job_file(home)));
}

#[test]
fn a_plain_uninstall_says_how_to_unload_a_job_that_may_still_be_loaded() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let launchctl = Launchctl::new(home);
    let label = label(home.path());
    ok(run(&machine, &["install", "--launchd"], Some(&launchctl)));
    let asked = launchctl.calls().len();

    let stdout = ok(run(&machine, &["uninstall"], Some(&launchctl)));

    assert_eq!(
        stdout,
        format!(
            "removed the upkeep job file {}\nlaunchd may still have the upkeep job loaded; \
             unload it with: launchctl bootout {}/{label}\nuninstalled babylon\n",
            home.join(&job_file(home)).display(),
            domain(home)
        )
    );
    // Told, not done: no `launchctl` was started.
    assert_eq!(launchctl.calls().len(), asked);
    assert!(launchctl.is_loaded());
    assert!(!home.join(NOTE).exists());

    // With nothing else left, the flag still unloads the job.
    let stdout = ok(run(&machine, &["uninstall", "--launchd"], Some(&launchctl)));
    assert_eq!(
        stdout,
        format!(
            "unloaded the upkeep job {label}\nbabylon is not installed: nothing else to remove\n"
        )
    );
    assert!(!launchctl.is_loaded());
}

#[test]
fn a_plain_uninstall_says_how_to_unload_a_job_launchd_loaded_at_login_by_itself() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    let launchctl = Launchctl::new(home);
    let label = label(home.path());
    ok(run(&machine, &["install"], Some(&launchctl)));
    // launchd loads every file in the folder at the next login, and no
    // note is written when it does.
    assert!(!home.join(NOTE).exists());

    let stdout = ok(run(&machine, &["uninstall"], Some(&launchctl)));

    assert_eq!(
        stdout,
        format!(
            "removed the upkeep job file {}\nlaunchd may still have the upkeep job loaded; \
             unload it with: launchctl bootout {}/{label}\nuninstalled babylon\n",
            home.join(&job_file(home)).display(),
            domain(home)
        )
    );
    assert_eq!(launchctl.calls(), Vec::<String>::new());
}

#[test]
fn a_plain_uninstall_with_neither_job_file_nor_note_says_nothing_about_launchd() {
    let machine = Machine::with_owner_settings();
    ok(machine.install());
    fs::remove_file(machine.home.join(&job_file(&machine.home))).expect("the job file");
    assert!(!machine.home.join(NOTE).exists());

    assert_eq!(ok(machine.uninstall()), "uninstalled babylon\n");
}

#[test]
fn two_homes_have_different_labels_and_neither_is_in_the_real_home() {
    let first = Machine::with_owner_settings();
    let second = Machine::with_owner_settings();
    ok(first.install());
    ok(second.install());

    let mut names = Vec::new();
    for machine in [&first, &second] {
        assert_job_file(machine);
        let label = label(machine.home.path());
        // The label holds the home itself, slashes as dots.
        let name = machine
            .home
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .expect("UTF-8");
        assert!(label.ends_with(&format!(".{name}")), "{label}");
        names.push(label);
    }
    assert_ne!(names[0], names[1]);

    // Only looked at, never written: the real home has no job file of a
    // scratch home's label.
    let real = PathBuf::from(std::env::var_os("HOME").expect("the tests run with HOME set"));
    assert!(real.is_absolute());
    assert_ne!(real, first.home.path());
    for label in names {
        let file = real.join(AGENTS).join(format!("{label}.plist"));
        assert!(fs::symlink_metadata(&file).is_err(), "{}", file.display());
    }
}

#[test]
fn the_flag_is_the_only_argument_install_and_uninstall_take() {
    let machine = Machine::with_owner_settings();
    let launchctl = Launchctl::new(&machine.home);
    let before = machine.home.files();
    for (args, problem) in [
        (
            &["install", "--launchd", "--launchd"][..],
            "unexpected argument `--launchd` for install",
        ),
        (
            &["install", "--load"][..],
            "unexpected argument `--load` for install",
        ),
        (
            &["uninstall", "--launchd", "now"][..],
            "unexpected argument `now` for uninstall",
        ),
        (
            &["rollback", "--launchd"][..],
            "unexpected argument `--launchd` for rollback",
        ),
    ] {
        let outcome = run(&machine, args, Some(&launchctl));
        assert_eq!(outcome.code, Some(2), "{outcome:?}");
        assert_eq!(outcome.stdout, "", "{outcome:?}");
        assert!(
            outcome
                .stderr
                .starts_with(&format!("babylon: {problem}\nusage: babylon <command>\n")),
            "{outcome:?}"
        );
    }
    assert!(machine.home.files() == before);
    assert_eq!(launchctl.calls(), Vec::<String>::new());
}

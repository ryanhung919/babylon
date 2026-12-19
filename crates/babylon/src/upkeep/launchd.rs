//! Telling launchd about the upkeep job (ADR 0019): loading it, unloading
//! it and asking whether it is loaded, all by running `launchctl`.
//!
//! This is the only place in Babylon that starts `launchctl`, and nothing
//! here runs unless it was asked for: `babylon install --launchd` and
//! `babylon uninstall --launchd`, which only the `just` recipes pass, and
//! `babylon doctor`. A plain install or uninstall, which is what every test
//! and the live suite's scratch installs run, never gets here.
//!
//! `launchctl` is looked for in the folders of `PATH` and nowhere else.
//! A test that must show what is asked of launchd puts a stand-in there;
//! with no `PATH`, as in the tests' empty environment, none is found.
//!
//! launchd reads a job file when the job is loaded, never again. A file
//! written later changes nothing until the job is loaded anew, so the text
//! launchd was last given is kept beside the install record
//! (`upkeep-job.loaded`). A job that is loaded from the text now in the job
//! file is left alone: loading it again would stop an upkeep that is
//! running, which the install that asks may itself have set off by moving
//! the stable symlinks.

use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::job::{self, Job};
use crate::files;
use crate::health;

/// How long one run of `launchctl` may take.
const DEADLINE: Duration = Duration::from_secs(10);

/// How long launchd is given to let go of a job it was told to unload,
/// before the job is loaded again.
const SETTLE: Duration = Duration::from_secs(15);

/// The text of the job file launchd was last given, under the home.
const LOADED: &str = ".local/state/babylon/upkeep-job.loaded";

/// What [`Launchd::load`] did.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// The job was not loaded, and now is.
    Fresh,
    /// The job was loaded from an older job file: unloaded, then loaded.
    Again,
    /// The job is loaded from this very job file: nothing was done.
    Already,
}

/// `launchctl`, and the launchd domain the job of one home belongs in.
pub struct Launchd {
    program: PathBuf,
    /// `gui/<uid>`: the login session of the user who owns the home.
    domain: String,
}

/// How a run of `launchctl` ended.
struct Ran {
    success: bool,
    /// What it printed to standard error, for the message of a failure.
    said: String,
}

impl Launchd {
    /// Finds `launchctl` on `PATH` and the domain for `home`.
    pub fn find(home: &Path) -> Result<Launchd, String> {
        let folders: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|path| {
                std::env::split_paths(&path)
                    .filter(|folder| folder.is_absolute())
                    .collect()
            })
            .unwrap_or_default();
        let program = health::find_program(&folders, "launchctl")
            .ok_or_else(|| "`launchctl` is not on PATH, so launchd cannot be asked".to_string())?;
        // Rust's standard library has no call for "who am I"; the owner of
        // the home directory is the user whose login session runs the job.
        let uid = fs::metadata(home)
            .map_err(|error| format!("cannot read {}: {error}", home.display()))?
            .uid();
        Ok(Launchd {
            program,
            domain: format!("gui/{uid}"),
        })
    }

    /// The command that unloads the job `label`, for a person to paste.
    // For the `upkeep-job` check of `babylon doctor` (#52 part 2), which is
    // not written yet. `expect` fails the build once something uses this, so
    // the line cannot outlive its reason.
    #[expect(dead_code)]
    pub fn unload_command(&self, label: &str) -> String {
        format!("launchctl bootout {}/{label}", self.domain)
    }

    /// Whether launchd has the job `label` loaded. Only the exit status of
    /// `launchctl print` is used: what it prints is no stable format.
    pub fn is_loaded(&self, label: &str) -> Result<bool, String> {
        let target = format!("{}/{label}", self.domain);
        Ok(self.run(&["print", &target], DEADLINE)?.success)
    }

    /// Makes launchd run `job`, whose file must be written already. An
    /// older loaded job of the same label is unloaded first. Errs with why
    /// the job is not loaded.
    pub fn load(&self, home: &Path, job: &Job) -> Result<Loaded, String> {
        let was_loaded = self.is_loaded(&job.label)?;
        let given = files::read(&home.join(LOADED)).ok().flatten();
        if was_loaded && given.as_deref() == Some(job.text.as_bytes()) {
            return Ok(Loaded::Already);
        }
        if was_loaded {
            self.unload(home, &job.label)?;
            // launchd lets go of a running job only once its program has
            // ended, and refuses to load the label until then.
            let started = Instant::now();
            while self.is_loaded(&job.label)? {
                if started.elapsed() >= SETTLE {
                    return Err(format!(
                        "launchd still held the older job {} seconds after it was told to \
                         unload it",
                        SETTLE.as_secs()
                    ));
                }
                thread::sleep(Duration::from_millis(200));
            }
        }
        let file = job
            .file
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", job.file.display()))?;
        self.must(&["bootstrap", &self.domain, file])?;
        // Best effort: without it the next load only loads the job again.
        let _ = files::put(&home.join(LOADED), job.text.as_bytes(), 0o644);
        Ok(if was_loaded {
            Loaded::Again
        } else {
            Loaded::Fresh
        })
    }

    /// Makes launchd drop the job `label`. Says whether it was loaded.
    pub fn unload(&self, home: &Path, label: &str) -> Result<bool, String> {
        let was_loaded = self.is_loaded(label)?;
        if was_loaded {
            let target = format!("{}/{label}", self.domain);
            self.must(&["bootout", &target])?;
        }
        forget(home);
        Ok(was_loaded)
    }

    /// Runs `launchctl` with `args` and errs unless it succeeds.
    fn must(&self, args: &[&str]) -> Result<(), String> {
        let ran = self.run(args, DEADLINE)?;
        if ran.success {
            return Ok(());
        }
        let said = ran.said.trim();
        Err(format!(
            "`launchctl {}` failed{}",
            args.join(" "),
            if said.is_empty() {
                String::new()
            } else {
                format!(": {}", said.replace(['\n', '\r'], " "))
            }
        ))
    }

    /// Runs `launchctl` with `args` for at most `deadline`. One deadline
    /// covers the run and the reading of what it printed, as for `claude
    /// --version` (`health::version_of`).
    fn run(&self, args: &[&str], deadline: Duration) -> Result<Ran, String> {
        let shown = format!("`launchctl {}`", args.join(" "));
        let mut child = Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot run {}: {error}", self.program.display()))?;
        let started = Instant::now();
        let too_slow = || {
            format!(
                "{shown} did not finish within {:.0} seconds",
                deadline.as_secs_f64()
            )
        };
        let (sender, said) = mpsc::channel();
        if let Some(mut stderr) = child.stderr.take() {
            thread::spawn(move || {
                let mut text = Vec::new();
                let _ = stderr.read_to_end(&mut text);
                let _ = sender.send(String::from_utf8_lossy(&text).into_owned());
            });
        }
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(too_slow());
                }
                Err(error) => return Err(format!("cannot wait for {shown}: {error}")),
            }
        };
        let left = deadline.saturating_sub(started.elapsed());
        let said = said.recv_timeout(left).map_err(|_| too_slow())?;
        Ok(Ran {
            success: status.success(),
            said,
        })
    }
}

/// Whether launchd may still have the job of `home` loaded: it was given
/// one, and nothing has unloaded it through Babylon since. Starts no
/// program.
pub fn may_be_loaded(home: &Path) -> bool {
    fs::symlink_metadata(home.join(LOADED)).is_ok()
}

/// Forgets what launchd was given for `home`. Best effort.
pub fn forget(home: &Path) {
    let _ = fs::remove_file(home.join(LOADED));
}

/// The command that unloads the job of `home`, for a person to paste, when
/// it can be worked out without starting a program.
pub fn unload_by_hand(home: &Path) -> Option<String> {
    let uid = fs::metadata(home).ok()?.uid();
    Some(format!("launchctl bootout gui/{uid}/{}", job::label(home)))
}

#[cfg(test)]
mod tests {
    //! What happens when `launchctl` misbehaves, with a shell script for
    //! it. The real one is never started: each test names its stand-in.

    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::testing::Temp;

    /// A stand-in `launchctl` running the shell `body`, and the home whose
    /// job it is asked about.
    fn stand_in(temp: &Temp, body: &str) -> (Launchd, PathBuf) {
        let program = temp.write("stubs/launchctl", &format!("#!/bin/sh\n{body}\n"));
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("executable");
        let home = temp.join("home");
        fs::create_dir_all(home.join(".local/state/babylon")).expect("the state folder");
        let launchd = Launchd {
            program,
            domain: "gui/0".to_string(),
        };
        (launchd, home)
    }

    #[test]
    fn a_launchctl_that_never_finishes_is_stopped_at_the_deadline() {
        let temp = Temp::new();
        let (launchd, _) = stand_in(&temp, "exec /bin/sleep 60");
        let started = Instant::now();

        let outcome = launchd.run(&["print", "gui/0/x"], Duration::from_millis(300));

        assert_eq!(
            outcome.err().as_deref(),
            Some("`launchctl print gui/0/x` did not finish within 0 seconds")
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_launchctl_whose_output_stays_open_cannot_hold_the_run_past_the_deadline() {
        let temp = Temp::new();
        // The program it leaves behind keeps standard error open.
        let (launchd, _) = stand_in(&temp, "/bin/sleep 5 &\nexit 0");
        let started = Instant::now();

        let outcome = launchd.run(&["print", "gui/0/x"], Duration::from_millis(300));

        assert!(outcome.is_err());
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn a_failed_load_says_what_launchctl_said_and_is_not_remembered_as_loaded() {
        let temp = Temp::new();
        let (launchd, home) = stand_in(
            &temp,
            "case \"$1\" in\nprint) exit 113;;\n\
             bootstrap) echo 'Bootstrap failed: 5: Input/output error' >&2; exit 5;;\nesac",
        );
        let job = Job::new(&home, &temp.join("checkout")).expect("a job");

        let outcome = launchd.load(&home, &job);

        assert_eq!(
            outcome.err(),
            Some(format!(
                "`launchctl bootstrap gui/0 {}` failed: Bootstrap failed: 5: Input/output error",
                job.file.display()
            ))
        );
        assert!(!may_be_loaded(&home));
    }

    #[test]
    fn a_job_loaded_from_another_text_or_a_damaged_note_of_it_is_loaded_again() {
        let temp = Temp::new();
        let log = temp.join("log");
        let state = temp.join("loaded");
        // `print` succeeds while the state file is there; `bootout` removes
        // it and `bootstrap` makes it, as launchd would.
        let (launchd, home) = stand_in(
            &temp,
            &format!(
                "echo \"$1\" >> {log}\ncase \"$1\" in\nprint) [ -e {state} ];;\n\
                 bootout) /bin/rm {state};;\nbootstrap) : > {state};;\nesac",
                log = log.display(),
                state = state.display()
            ),
        );
        let job = Job::new(&home, &temp.join("checkout")).expect("a job");
        let asked = || {
            let text = fs::read_to_string(&log).unwrap_or_default();
            let _ = fs::remove_file(&log);
            text
        };

        assert_eq!(launchd.load(&home, &job), Ok(Loaded::Fresh));
        assert_eq!(asked(), "print\nbootstrap\n");
        assert_eq!(launchd.load(&home, &job), Ok(Loaded::Already));
        assert_eq!(asked(), "print\n");

        // The note of what launchd was given is damaged, or is of a job
        // file for another checkout: the loaded job cannot be trusted.
        fs::write(home.join(LOADED), b"\xff\x00 not a job file").expect("damage the note");
        assert_eq!(launchd.load(&home, &job), Ok(Loaded::Again));
        assert_eq!(asked(), "print\nprint\nbootout\nprint\nbootstrap\n");
        let other = Job::new(&home, &temp.join("another")).expect("a job");
        assert_eq!(launchd.load(&home, &other), Ok(Loaded::Again));
        assert_eq!(
            fs::read(home.join(LOADED)).expect("the note"),
            other.text.as_bytes()
        );
        asked();

        // Unloaded behind Babylon's back: the note alone proves nothing.
        fs::remove_file(&state).expect("unload");
        assert_eq!(launchd.load(&home, &other), Ok(Loaded::Fresh));
        assert_eq!(asked(), "print\nbootstrap\n");

        assert_eq!(launchd.unload(&home, &other.label), Ok(true));
        assert!(!may_be_loaded(&home));
        assert_eq!(launchd.unload(&home, &other.label), Ok(false));
    }
}

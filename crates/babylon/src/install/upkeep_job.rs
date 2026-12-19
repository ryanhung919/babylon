//! The upkeep job's part in install and uninstall (ADR 0019).
//!
//! Install writes the job file once the hooks are registered, and uninstall
//! removes it once they are out. Nothing here can fail either command: the
//! hooks are what matters, so every problem with the job is a warning on
//! standard error and the command goes on. `babylon doctor` reports a job
//! that is missing or not loaded.
//!
//! `launchctl` is started only when the command was given `--launchd`,
//! which only the `just` recipes pass. A plain install or uninstall, as
//! every test and the live suite's scratch installs run it, writes or
//! removes one file under the home it was given and starts no program.

use std::path::Path;

use crate::upkeep::job::{self, Job};
use crate::upkeep::launchd::{self, Launchd, Loaded};

/// What install did about the job file.
pub struct Written {
    /// The job, when its file now holds what install writes. `None` when
    /// the file could not be written, which the owner was warned about.
    job: Option<Job>,
    /// Whether this run wrote the file. A file that already held exactly
    /// the job was left untouched.
    pub changed: bool,
}

/// Writes the job file of `home` for the installed build's `checkout`. The
/// caller holds the install lock, so no other install or uninstall is
/// writing or removing the file at the same time.
pub fn write(home: &Path, checkout: &Path) -> Written {
    let written = Job::new(home, checkout).and_then(|job| {
        let changed = job.write()?;
        Ok((job, changed))
    });
    match written {
        Ok((job, changed)) => Written {
            job: Some(job),
            changed,
        },
        Err(problem) => {
            eprintln!(
                "babylon: warning: the upkeep job file was not written: {problem}. The hooks \
                 are registered and work without it, but upkeep will not start by itself; put \
                 that right and install again"
            );
            Written {
                job: None,
                changed: false,
            }
        }
    }
}

impl Written {
    /// The line install prints about the job file: one when this run wrote
    /// it, none otherwise.
    pub fn report(&self) -> String {
        match &self.job {
            Some(job) if self.changed => {
                format!("wrote the upkeep job file {}\n", job.file.display())
            }
            _ => String::new(),
        }
    }

    /// Makes launchd run the job, for `babylon install --launchd`, and
    /// returns the line to print. The caller must have released the install
    /// lock: `launchctl` can take many seconds, and a job that is loaded
    /// starts `babylon upkeep` at once.
    pub fn load(&self, home: &Path) -> String {
        let Some(job) = &self.job else {
            eprintln!(
                "babylon: warning: the upkeep job was not loaded: its job file was not written"
            );
            return String::new();
        };
        let label = &job.label;
        match Launchd::find(home).and_then(|launchd| launchd.load(home, job)) {
            Ok(Loaded::Fresh) => format!("loaded the upkeep job {label}\n"),
            Ok(Loaded::Again) => {
                format!("loaded the upkeep job {label} again, from the job file as it is now\n")
            }
            Ok(Loaded::Already) => format!("the upkeep job {label} is already loaded\n"),
            Err(problem) => {
                eprintln!(
                    "babylon: warning: the upkeep job was not loaded: {problem}. The hooks are \
                     registered and work without it, but upkeep will not start by itself; put \
                     that right and install again"
                );
                String::new()
            }
        }
    }
}

/// Uninstall's part: unloads the job when `unload_it` says `--launchd` was
/// given, removes the job file and forgets what launchd was given. Returns
/// the lines to print, one for each thing removed.
///
/// Uninstall is the command that recovers from a broken Babylon, so it must
/// finish whatever happens here: a failure is a warning.
pub fn remove(home: &Path, unload_it: bool) -> String {
    // Read first: unloading forgets it.
    let noted = launchd::may_be_loaded(home);
    let mut report = String::new();
    if unload_it {
        report.push_str(&unload(home));
    }
    let removed = match job::remove(home) {
        Ok(true) => {
            report.push_str(&format!(
                "removed the upkeep job file {}\n",
                job::file(home).display()
            ));
            true
        }
        Ok(false) => false,
        Err(problem) => {
            eprintln!(
                "babylon: warning: the upkeep job file was not removed: {problem}; delete it \
                 by hand"
            );
            false
        }
    };
    launchd::forget(home);
    if !unload_it && (noted || removed) {
        // Without the flag no program is started, so the owner is told.
        // The note is not the only sign of a loaded job: launchd loads
        // every file in the folder at login by itself, and no note is
        // written then. With no job file left, launchd drops the job at
        // the next login anyway.
        report.push_str(&format!(
            "launchd may still have the upkeep job loaded; unload it with: {}\n",
            by_hand(home)
        ));
    }
    report
}

/// Makes launchd drop the job of `home`, for `babylon uninstall --launchd`.
/// Returns a line when the job was loaded, and warns when launchd could not
/// be asked or refused.
pub fn unload(home: &Path) -> String {
    let label = job::label(home);
    match Launchd::find(home).and_then(|launchd| launchd.unload(home, &label)) {
        Ok(true) => format!("unloaded the upkeep job {label}\n"),
        Ok(false) => String::new(),
        Err(problem) => {
            eprintln!(
                "babylon: warning: the upkeep job was not unloaded: {problem}. If it is still \
                 loaded, unload it with: {}",
                by_hand(home)
            );
            String::new()
        }
    }
}

/// The command that unloads the job of `home`, for a person to paste.
fn by_hand(home: &Path) -> String {
    launchd::unload_by_hand(home)
        .unwrap_or_else(|| format!("launchctl bootout gui/$(id -u)/{}", job::label(home)))
}

//! The `upkeep-job` check: the launchd job that starts `babylon upkeep` by
//! itself is in place, as install wrote it (ADR 0019).
//!
//! At session start it starts no program and walks no folder: it compares
//! one small file, the job file, with what install would write for this
//! home and the install record's checkout. `doctor` also asks launchd
//! whether the job is loaded, which starts `launchctl`.
//!
//! Every failure has the same fix: `just install` writes the job file and
//! loads the job.

use super::{Context, Problem, install_fix, problem};
use crate::upkeep::job::{Job, Standing};
use crate::upkeep::launchd::Launchd;

/// The job file holds what install writes, and for `doctor`, launchd has
/// the job loaded.
pub(super) fn upkeep_job(context: &Context) -> Vec<Problem> {
    // With no usable install record the install-record check has failed,
    // and there is no checkout the job could be written for.
    let Ok(located) = &context.installed else {
        return Vec::new();
    };
    let fails = |text: String| vec![problem(text, install_fix(context))];
    let job = match Job::new(&context.home, &located.checkout) {
        Ok(job) => job,
        Err(text) => {
            return fails(format!(
                "no upkeep job file can be written for this home and checkout, so upkeep does \
                 not start by itself: {text}"
            ));
        }
    };
    let shown = job.file.display();
    match job.standing() {
        Standing::AsWritten => {}
        Standing::Missing => {
            return fails(format!(
                "the upkeep job file {shown} is missing, so upkeep does not start by itself"
            ));
        }
        Standing::Differs => {
            return fails(format!(
                "the upkeep job file {shown} is not what install writes for this home and \
                 checkout"
            ));
        }
        Standing::Unreadable(why) => {
            return fails(format!("the upkeep job file is unusable: {why}"));
        }
    }
    if !context.starts_programs {
        return Vec::new();
    }
    match Launchd::find(&context.home).and_then(|launchd| launchd.is_loaded(&job.label)) {
        Ok(true) => Vec::new(),
        Ok(false) => fails(format!(
            "launchd does not have the upkeep job {} loaded, so upkeep does not start by itself",
            job.label
        )),
        Err(text) => fails(format!(
            "cannot tell whether launchd has the upkeep job {} loaded: {text}",
            job.label
        )),
    }
}

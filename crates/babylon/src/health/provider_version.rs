//! The `claude-code-version` and `codex-version` checks: Babylon has been
//! verified against the installed version of each provider, as the
//! provider's result in the upkeep record says (ADR 0019, as amended by
//! ADR 0021). A provider that is not installed has nothing to verify.
//!
//! At session start it starts no program: it reads the symlink the
//! provider's installer keeps (`~/.local/bin/claude`,
//! `~/.codex/packages/standalone/current`), the upkeep record, and the
//! modification times of that symlink and of `~/.local/bin/babylon`. When
//! the symlink cannot tell the version, session start passes and `doctor`
//! asks the provider's program (`claude --version`).
//!
//! A pair with no result yet is given an hour, for upkeep to run, counted
//! from the later of the two symlinks' changes: a provider's update
//! replaces the first, an install or rollback the second. Counting from the
//! provider's symlink alone would report every fresh install as unverified
//! while its suite is still running.
//!
//! A pair whose suite got no answer (signed out, at a usage limit, offline)
//! tested nothing, and upkeep runs it again by itself, so it is given a
//! day, counted the same way. Not from the result's `finished_at`: each
//! retry renews that, and a pair that can never be verified must still be
//! reported. A failed pair is reported at once.

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::{Context, DOCTOR, Problem, find_program, problem, search_path};
use crate::provider::Provider;
use crate::upkeep::record::{self, Pair, Verdict};

/// How long a pair may go unverified before session start says so: time
/// for upkeep to run the suite after the provider changed.
const GRACE: Duration = Duration::from_secs(60 * 60);

/// How long a pair whose suite got no answer stays quiet: time for
/// upkeep's own retries, and for the owner to sign in again.
const UNREACHABLE_GRACE: Duration = Duration::from_secs(24 * 60 * 60);

/// The command that runs the suite again at once, through the stable
/// symlink, which needs nothing on `PATH`.
pub const UPKEEP_NOW: &str = "~/.local/bin/babylon upkeep --now";

/// The installed version of `provider` and the installed release have
/// passed the live suite, or the pair changed less than an hour ago, or
/// less than a day ago when its suite got no answer.
pub(super) fn verified(provider: Provider, context: &Context) -> Vec<Problem> {
    // With no usable install record the install-record check has failed,
    // and there is no installed release to name.
    let Some(release) = context
        .installed
        .as_ref()
        .ok()
        .and_then(record::installed_release)
    else {
        return Vec::new();
    };
    if context.not_installed || !provider.is_installed(&context.home) {
        return Vec::new();
    }
    let (version, provider_changed) = match provider.linked_version(&context.home) {
        Some((version, changed)) => (version, Some(changed)),
        None if !context.starts_programs => return Vec::new(),
        None => match version_from_program(provider, &context.home) {
            Ok(version) => (version, None),
            Err(problem) => return vec![problem],
        },
    };
    let installed_changed = fs::symlink_metadata(context.home.join(".local/bin/babylon"))
        .and_then(|metadata| metadata.modified())
        .ok();
    let changed = provider_changed.max(installed_changed);
    let pair = Pair { release, version };
    let title = provider.title();
    let on = format!("{title} {} with release {}", pair.version, pair.release);
    // A modification time in the future counts as just now.
    let changed_within = |grace: Duration| {
        changed.is_some_and(|changed| {
            SystemTime::now()
                .duration_since(changed)
                .map_or(true, |age| age < grace)
        })
    };
    let record = record::read(&context.home);
    match record.result_for(provider, &pair) {
        Some(suite) if suite.result == Verdict::Passed => Vec::new(),
        Some(suite)
            if suite.result == Verdict::Unreachable && changed_within(UNREACHABLE_GRACE) =>
        {
            Vec::new()
        }
        Some(suite) if suite.result == Verdict::Unreachable => vec![problem(
            format!(
                "the live suite could not reach {} on {on}: {}",
                provider.service(),
                suite.summary.as_deref().unwrap_or("no reason was recorded")
            ),
            format!(
                "upkeep tries again by itself; if {title} is signed out, sign in; \
                 `{UPKEEP_NOW}` runs it at once"
            ),
        )],
        // Failed: reported at once.
        Some(suite) => vec![problem(
            format!(
                "the live suite failed on {on}: {}",
                suite
                    .summary
                    .as_deref()
                    .unwrap_or("no summary was recorded")
            ),
            format!(
                "read the log {}, fix the cause, then run `{UPKEEP_NOW}`",
                suite.log.as_deref().map_or_else(
                    || "upkeep wrote".to_string(),
                    |log| log.display().to_string()
                )
            ),
        )],
        None if changed_within(GRACE) => Vec::new(),
        None => vec![problem(
            format!("Babylon has not been verified against {on}"),
            format!(
                "run `{UPKEEP_NOW}`: it runs the live suite, headless {title} sessions that \
                 cost tokens, on this pair and records the result in {}",
                record::path(&context.home).display()
            ),
        )],
    }
}

/// The version `provider`'s program gives, for `doctor`, or the problem.
fn version_from_program(provider: Provider, home: &Path) -> Result<String, Problem> {
    let (title, name) = (provider.title(), provider.program());
    let Some(program) = find_program(&search_path(home), name) else {
        return Err(problem(
            format!("{title} (`{name}`) is not on PATH, so its version cannot be told"),
            format!("run `{DOCTOR}` where `{name}` is on PATH"),
        ));
    };
    provider.version(&program).map_err(|text| {
        problem(
            format!("cannot tell the {title} version: {text}"),
            format!(
                "run `{} --version` to see what is wrong with it",
                program.display()
            ),
        )
    })
}

//! A provider's version, as its program prints it with `--version`. Each
//! provider says which word of that output is the version.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::run_with_deadline::{self, Failure, Stream};

/// How long `<program> --version` may take before Babylon gives up on it.
const VERSION_DEADLINE: Duration = Duration::from_secs(10);

/// The version `<program> --version` prints: the word `pick` takes from
/// its output. One deadline covers both the program's run and the reading
/// of its output ([`run_with_deadline`]).
pub fn printed(program: &Path, pick: fn(&str) -> Option<&str>) -> Result<String, String> {
    let shown = program.display();
    let finished = run_with_deadline::run(
        Command::new(program).arg("--version"),
        Stream::Stdout,
        VERSION_DEADLINE,
    )
    .map_err(|failure| match failure {
        Failure::Start(error) => format!("cannot run {shown}: {error}"),
        Failure::Wait(error) => format!("cannot wait for {shown}: {error}"),
        Failure::TooSlow => format!(
            "`{shown} --version` did not finish within {} seconds, or a program it started \
             kept its output open",
            VERSION_DEADLINE.as_secs()
        ),
    })?;
    if !finished.status.success() {
        return Err(format!("`{shown} --version` failed ({})", finished.status));
    }
    // The helper reads bytes that are not UTF-8 as U+FFFD, which no
    // version word holds. Output with no such word is treated as no output.
    pick(&finished.text)
        .filter(|word| is_version(word))
        .map(str::to_string)
        .ok_or_else(|| format!("`{shown} --version` printed nothing"))
}

/// Whether `word` may be a version: not empty, and only ASCII letters and
/// digits and `.`, `-`, `+` and `_`. U+FFFD, the stand-in for unreadable
/// bytes, is not one of them.
pub fn is_version(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
}

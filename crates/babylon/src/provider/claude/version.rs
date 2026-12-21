//! Which Claude Code is installed, as `claude --version` says.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::run_with_deadline::{self, Failure, Stream};

/// How long `claude --version` may take before `doctor` gives up on it.
const VERSION_DEADLINE: Duration = Duration::from_secs(10);

/// The version `claude --version` prints, the first word of its output.
/// One deadline covers both the program's run and the reading of its
/// output ([`run_with_deadline`]).
pub fn of(claude: &Path) -> Result<String, String> {
    let shown = claude.display();
    let finished = run_with_deadline::run(
        Command::new(claude).arg("--version"),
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
    finished
        .text
        .split_whitespace()
        .next()
        .filter(|word| word.chars().all(in_a_version))
        .map(str::to_string)
        .ok_or_else(|| format!("`{shown} --version` printed nothing"))
}

/// Whether `c` may be part of a version word: an ASCII letter or digit, or
/// one of `.`, `-`, `+` and `_`. U+FFFD, the stand-in for unreadable
/// bytes, is not.
fn in_a_version(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_')
}

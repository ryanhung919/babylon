//! The `statusline` binary. `statusline claude` renders Claude Code's
//! statusline from the payload on standard input; `statusline codex` serves
//! Codex's statusline over MCP until standard input closes;
//! `statusline --version` reports the version.

use std::io::{self, Read, Write};
use std::process::ExitCode;

use jiff::Timestamp;
use jiff::tz::TimeZone;

const USAGE: &str = "usage: statusline claude | statusline codex | statusline --version";

fn main() -> ExitCode {
    // Skip the first argument, which is the program's own path.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command] if command == "claude" => {
            claude();
            ExitCode::SUCCESS
        }
        [command] if command == "codex" => codex(),
        [flag] if flag == "--version" => {
            let version = concat!("statusline ", env!("CARGO_PKG_VERSION"));
            // A failed write to standard output is a failure, not a panic.
            match writeln!(io::stdout(), "{version}") {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            }
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// One Claude Code render. Nothing here can fail the session: unreadable
/// input renders placeholders, and the exit status is always 0.
fn claude() {
    let mut input = Vec::new();
    // Input that cannot be read, or is not UTF-8, renders as empty input.
    let payload = match io::stdin().read_to_end(&mut input) {
        Ok(_) => String::from_utf8(input).unwrap_or_default(),
        Err(_) => String::new(),
    };
    let now = Timestamp::now();
    // The system timezone: `TZ` if set, else `/etc/localtime`. If neither
    // can be read, jiff falls back to UTC.
    let timezone = TimeZone::system();
    let width = std::env::var("COLUMNS")
        .ok()
        .and_then(|columns| columns.trim().parse().ok());
    let lines = statusline::claude::render(&payload, now.as_second(), &timezone, width);
    // Claude Code shows nothing if this write fails; there is no one to tell.
    let _ = io::stdout().write_all(lines.as_bytes());
}

/// Serves Codex until it closes standard input. Each read renders at its own
/// time, in the local timezone at that time, with the repository and
/// worktree read from the snapshot's working directory. The exit status is
/// 0 when standard input closes, 1 if it or standard output fails.
fn codex() -> ExitCode {
    let served =
        statusline::codex::server::serve(io::stdin().lock(), io::stdout().lock(), |snapshot| {
            // The system timezone is looked up again on each read: jiff keeps it
            // for at most five minutes, so a change of timezone shows up.
            statusline::codex::tree_of(
                snapshot,
                Timestamp::now().as_second(),
                &TimeZone::system(),
                statusline::names::names_of,
            )
        });
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

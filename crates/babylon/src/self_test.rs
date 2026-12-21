//! The self-test a candidate release passes before `babylon install`
//! activates it (ADR 0008, 0016): its `babylon` run as each provider runs
//! a hook (`self_test/hook.rs`), and its `statusline` run as each provider
//! runs it (`self_test/statusline.rs`). This file holds what both share:
//! running the candidate once, in a scratch home, within a deadline, and
//! saying how it ended.
//!
//! The candidate is not active yet, so it must not read or write anything
//! the active release uses. It runs with an empty environment and a
//! scratch home directory.
//!
//! Nothing here uses a pipe. The candidate's standard input, output and
//! error are plain files in the scratch folder, so a candidate that writes
//! without end, or leaves a child holding its output open, cannot make
//! install wait for ever. (The statusline's Codex case must talk over
//! pipes; `self_test/statusline.rs` says how it keeps its deadline.)

use std::fs;
use std::io::{self, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

mod hook;
mod statusline;

pub use hook::{run, starts};
pub use statusline::run as run_statusline;

/// How long the self-test sleeps between two looks at a running candidate.
const POLL: Duration = Duration::from_millis(1);

/// The most of a candidate's output that is read back, and the most that is
/// quoted in an error.
const OUTPUT_LIMIT: u64 = 64 * 1024;
const QUOTE_LIMIT: usize = 300;

/// Removes the scratch folder and everything in it. Nothing there is fine.
pub fn clear(scratch: &Path) -> Result<(), String> {
    let removed = match fs::symlink_metadata(scratch) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
        // `remove_dir_all` does not follow symlinks inside the folder.
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(scratch),
        Ok(_) => fs::remove_file(scratch),
    };
    removed.map_err(|error| format!("cannot remove {}: {error}", scratch.display()))
}

/// How one run of the candidate ended.
struct Ended {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Runs `candidate` with `args` once with `payload` on standard input and
/// waits for it, at most `deadline`, which is `whose` time (for a hook,
/// "the time Codex gives a hook").
fn answer(
    candidate: &Path,
    args: &[&str],
    scratch: &Path,
    home: &Path,
    payload: &[u8],
    (deadline, whose): (Duration, &str),
) -> Result<Ended, String> {
    let (stdin, stdout, stderr) = (
        scratch.join("stdin"),
        scratch.join("stdout"),
        scratch.join("stderr"),
    );
    let opened = (|| {
        fs::write(&stdin, payload)?;
        // `File::create` empties a file left by the payload before.
        Ok::<_, io::Error>((
            fs::File::open(&stdin)?,
            fs::File::create(&stdout)?,
            fs::File::create(&stderr)?,
        ))
    })();
    let (input, output, error) =
        opened.map_err(|error| format!("cannot write under {}: {error}", scratch.display()))?;

    let mut child = candidate_command(candidate, args, home)
        .stdin(input)
        .stdout(output)
        .stderr(error)
        .spawn()
        .map_err(|error| format!("it could not be run: {error}"))?;
    let started = Instant::now();
    let Some(status) = wait_until(&mut child, started + deadline)? else {
        return Err(format!(
            "it did not answer within {}, {whose}",
            seconds(deadline)
        ));
    };
    Ok(Ended {
        status,
        stdout: read_start(&stdout),
        stderr: read_start(&stderr),
    })
}

/// `candidate` with `args` as the self-test runs it. Nothing of the
/// machine reaches the candidate but the scratch home: no real HOME, no
/// CLAUDE_CONFIG_DIR, no CODEX_HOME, no BABYLON_ROOT.
fn candidate_command(candidate: &Path, args: &[&str], home: &Path) -> Command {
    let mut run = Command::new(candidate);
    run.args(args)
        .env_clear()
        .env("HOME", home)
        .current_dir(home);
    run
}

/// Waits for `child` to end, until `deadline`. `None` means it was still
/// running then, and has been stopped.
fn wait_until(child: &mut Child, deadline: Instant) -> Result<Option<ExitStatus>, String> {
    loop {
        // `try_wait` returns at once: `Some` when the candidate has ended.
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(None);
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("it could not be waited for: {error}"));
            }
        }
    }
}

/// A duration as text, such as `5 seconds` or `0.3 seconds`.
fn seconds(duration: Duration) -> String {
    match duration.as_secs_f64() {
        1.0 => "1 second".to_string(),
        other => format!("{other} seconds"),
    }
}

/// The first [`OUTPUT_LIMIT`] bytes of a file the candidate wrote. A file
/// that cannot be read counts as empty: the exit status still decides.
fn read_start(path: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Ok(file) = fs::File::open(path) {
        let _ = file.take(OUTPUT_LIMIT).read_to_end(&mut bytes);
    }
    bytes
}

/// How the candidate ended, in words.
fn describe(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("it exited with status {code}"),
        (None, Some(signal)) => format!("it was killed by signal {signal}"),
        (None, None) => "it ended without an exit status".to_string(),
    }
}

/// Output for an error message: one line, not too long.
fn quote(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end();
    match text.char_indices().nth(QUOTE_LIMIT) {
        Some((cut, _)) => format!("`{}...`", &text[..cut]),
        None => format!("`{text}`"),
    }
}

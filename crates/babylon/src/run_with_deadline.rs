//! Running a program for at most a given time and keeping one of its two
//! output streams: `claude --version` for `doctor` and upkeep, and
//! `launchctl` for the upkeep job.
//!
//! One deadline covers both the program's run and the reading of what it
//! printed. A program that exits while one it started still holds the
//! stream open would otherwise keep the read waiting for ever, so the
//! stream is read on a thread of its own and the wait for it can end. A
//! thread still waiting when Babylon exits ends with it.

use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Which output stream of the program is kept. The other is dropped.
#[derive(Clone, Copy)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// How a run that finished in time ended.
pub struct Finished {
    pub status: ExitStatus,
    /// What the program printed to the kept stream. Bytes that are not
    /// UTF-8 become U+FFFD.
    pub text: String,
}

/// Why a run gave no [`Finished`]. The caller words the message.
#[derive(Debug)]
pub enum Failure {
    /// The program could not be started.
    Start(std::io::Error),
    /// The program was started, but waiting for it failed.
    Wait(std::io::Error),
    /// The program, or the reading of what it printed, outlasted the
    /// deadline. A program still running was killed.
    TooSlow,
}

/// Runs `command` with standard input empty, keeping `kept` and dropping
/// the other output stream, for at most `deadline`.
pub fn run(command: &mut Command, kept: Stream, deadline: Duration) -> Result<Finished, Failure> {
    let (stdout, stderr) = match kept {
        Stream::Stdout => (Stdio::piped(), Stdio::null()),
        Stream::Stderr => (Stdio::null(), Stdio::piped()),
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .map_err(Failure::Start)?;
    let started = Instant::now();
    let (sender, said) = mpsc::channel();
    let stream: Option<Box<dyn Read + Send>> = match kept {
        Stream::Stdout => child.stdout.take().map(|out| Box::new(out) as _),
        Stream::Stderr => child.stderr.take().map(|out| Box::new(out) as _),
    };
    if let Some(mut stream) = stream {
        thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stream.read_to_end(&mut text);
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
                return Err(Failure::TooSlow);
            }
            Err(error) => return Err(Failure::Wait(error)),
        }
    };
    let left = deadline.saturating_sub(started.elapsed());
    let text = said.recv_timeout(left).map_err(|_| Failure::TooSlow)?;
    Ok(Finished { status, text })
}

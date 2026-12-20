//! Running the measured program with a deadline, so that one that hangs,
//! or answers late, fails the benchmark instead of stopping it for ever.
//!
//! [`output_within`] runs a program to its end, as `Command::output` does.
//! [`Server`] talks to a program that serves requests one line at a time,
//! as Codex talks to its statusline server: a request written, its reply
//! waited for, then the next. Replies are read on a thread of their own,
//! so the wait for each can end.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

/// How long one measured process has, alone or under `/usr/bin/time`.
/// The longest, a Codex server serving a few hundred reads, takes well
/// under a second.
pub const RUN_DEADLINE: Duration = Duration::from_secs(60);

/// How often a running program is looked at while it is waited for.
const POLL: Duration = Duration::from_millis(1);

/// How often one is looked at when the wait itself is being timed
/// ([`status_within`]): the time read is late by at most this.
const TIMED_POLL: Duration = Duration::from_micros(50);

/// Runs `command` to its end, keeping what it writes to standard output
/// and error, for at most `deadline`. Its standard input is whatever the
/// caller set. Past the deadline it is killed with its whole process
/// group, so a program started under `/usr/bin/time` goes too.
pub fn output_within(command: &mut Command, deadline: Duration) -> Result<Output, String> {
    let mut child = command
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot start {command:?}: {error}"))?;
    let until = Instant::now() + deadline;
    let stdout = read_all(child.stdout.take());
    let stderr = read_all(child.stderr.take());
    let Some(status) = wait_until(&mut child, until, true, POLL)? else {
        return Err(format!(
            "{command:?} did not end within {} seconds",
            deadline.as_secs_f64()
        ));
    };
    let left = || until.saturating_duration_since(Instant::now());
    let (Ok(stdout), Ok(stderr)) = (stdout.recv_timeout(left()), stderr.recv_timeout(left()))
    else {
        return Err(format!(
            "{command:?} ended, but its output was still open {} seconds after it started",
            deadline.as_secs_f64()
        ));
    };
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Runs `command` to its end for at most `deadline` and returns its exit
/// status, with standard input, output and error as the caller set them.
/// For a run whose wall-clock time the caller takes: it is looked at
/// every [`TIMED_POLL`], so the time is late by no more than that. Past
/// the deadline it is killed.
pub fn status_within(command: &mut Command, deadline: Duration) -> Result<ExitStatus, String> {
    let mut child = command
        .spawn()
        .map_err(|error| format!("cannot start {command:?}: {error}"))?;
    wait_until(&mut child, Instant::now() + deadline, false, TIMED_POLL)?.ok_or_else(|| {
        format!(
            "{command:?} did not end within {} seconds",
            deadline.as_secs_f64()
        )
    })
}

/// A program serving requests one line at a time on its standard input
/// and output. It is killed if still running when this is dropped.
pub struct Server {
    child: Child,
    /// Its standard input; `None` once ended by [`Server::finish`].
    input: Option<ChildStdin>,
    /// Its output, a line at a time; closed when the output ends.
    lines: Receiver<String>,
}

impl Server {
    /// Starts `command` with its standard input and output as pipes and
    /// its standard error dropped.
    pub fn start(command: &mut Command) -> Result<Server, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start {command:?}: {error}"))?;
        let input = child.stdin.take();
        let output = child.stdout.take();
        let (sender, lines) = mpsc::channel();
        if let Some(output) = output {
            thread::spawn(move || {
                for line in BufReader::new(output).lines() {
                    let Ok(line) = line else { break };
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        Ok(Server {
            child,
            input,
            lines,
        })
    }

    /// Writes `message`, a notification, which gets no reply.
    pub fn tell(&mut self, message: &str) -> Result<(), String> {
        let input = self.input.as_mut().ok_or("its input has ended")?;
        input
            .write_all(format!("{message}\n").as_bytes())
            .and_then(|()| input.flush())
            .map_err(|error| format!("cannot write to it: {error}"))
    }

    /// Writes `request` and waits at most `deadline` for its reply, the
    /// next line of output, which is returned without its newline.
    pub fn ask(&mut self, request: &str, deadline: Duration) -> Result<String, String> {
        self.tell(request)?;
        self.lines
            .recv_timeout(deadline)
            .map_err(|error| match error {
                RecvTimeoutError::Timeout => {
                    format!(
                        "it did not answer within {} seconds",
                        deadline.as_secs_f64()
                    )
                }
                RecvTimeoutError::Disconnected => "it closed its output".to_string(),
            })
    }

    /// Ends its input and waits at most `deadline` for it to end.
    pub fn finish(&mut self, deadline: Duration) -> Result<ExitStatus, String> {
        drop(self.input.take());
        wait_until(&mut self.child, Instant::now() + deadline, false, POLL)?.ok_or_else(|| {
            format!(
                "it did not end within {} seconds once its input ended",
                deadline.as_secs_f64()
            )
        })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // Neither does anything to a child already waited for.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Everything `stream` gives, read to its end on a thread of its own.
fn read_all(stream: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (sender, all) = mpsc::channel();
    match stream {
        Some(mut stream) => {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = stream.read_to_end(&mut bytes);
                let _ = sender.send(bytes);
            });
        }
        None => {
            let _ = sender.send(Vec::new());
        }
    }
    all
}

/// Waits for `child` to end, until `until`, looking every `poll`. `None`
/// means it was still running then and has been killed, with its process
/// group when `group` is set (the child must then lead a group of its
/// own).
fn wait_until(
    child: &mut Child,
    until: Instant,
    group: bool,
    poll: Duration,
) -> Result<Option<ExitStatus>, String> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(Some(status)),
            Ok(None) if Instant::now() < until => thread::sleep(poll),
            Ok(None) => break,
            Err(error) => return Err(format!("cannot wait for it: {error}")),
        }
    }
    if group {
        // The group's ID is the child's process ID. The child is not waited
        // for until the group has been killed, so the ID cannot have been
        // given to another process.
        let _ = Command::new("/bin/kill")
            .args(["-s", "KILL", "--", &format!("-{}", child.id())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(None)
}

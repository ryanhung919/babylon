//! Asking Codex itself which hook entries it runs (`docs/hooks.md`,
//! "Trust"): `codex app-server`, spoken to over its standard input and
//! output, one JSON-RPC message a line. No model is called.
//!
//! Only `babylon doctor` asks. The trust records are Codex's own, and only
//! Codex computes the hash each one holds, so only its answer tells a
//! record that still matches its entry from one left behind by an entry
//! that has since changed.
//!
//! Whatever the program does, the exchange ends: one deadline covers all
//! of it, no more than [`MOST_READ`] bytes of what the program prints are
//! read, and the program is killed and waited for on every way out. Its
//! output is read on a thread of its own, so that waiting for it can end;
//! a thread still reading when Babylon exits ends with it.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// How long the whole exchange with one `codex app-server` may take.
const DEADLINE: Duration = Duration::from_secs(10);

/// The most bytes read of what `codex app-server` prints. An answer holds
/// under a thousand bytes for each hook entry.
const MOST_READ: usize = 1024 * 1024;

/// One hook entry as Codex lists it.
#[derive(Debug, PartialEq, Eq)]
pub struct Listed {
    /// The event, as Codex names it here: `preToolUse`.
    pub event: String,
    /// `trusted`, `untrusted`, `modified` or `managed`. Codex runs an entry
    /// of its hooks file only when it is `trusted`.
    pub trust: String,
    /// `false` when the entry is turned off, which Codex skips too.
    pub enabled: bool,
    /// The file Codex read the entry from, when it says.
    pub source: Option<String>,
}

/// The hook entries running exactly `command` that the Codex at `codex`
/// lists when its home folder is `folder`. The error is one line saying
/// why Codex could not be asked.
pub fn hooks_listed(codex: &Path, folder: &Path, command: &str) -> Result<Vec<Listed>, String> {
    let answer = hooks_list(codex, folder, DEADLINE)?;
    listed(&answer, command).map_err(|shape| {
        format!(
            "`{} app-server` answered `hooks/list` in a shape Babylon does not know: {shape}",
            codex.display()
        )
    })
}

/// The result of `hooks/list`, as `codex app-server` gave it.
fn hooks_list(codex: &Path, folder: &Path, deadline: Duration) -> Result<Value, String> {
    let server = format!("`{} app-server`", codex.display());
    let Some(cwd) = folder.to_str() else {
        return Err(format!(
            "{} is not UTF-8 text, so Codex cannot be asked about it",
            folder.display()
        ));
    };
    if !folder.is_dir() {
        return Err(format!("{cwd} is not a folder"));
    }
    let mut server_run = Server::start(codex, folder, deadline)
        .map_err(|error| format!("cannot run {server}: {error}"))?;
    let why = |stopped: Stopped, method: &str| match stopped {
        Stopped::Ended => format!("{server} stopped before it answered `{method}`"),
        Stopped::Slow => format!(
            "{server} did not answer `{method}` within {} seconds of being started",
            deadline.as_secs()
        ),
        Stopped::TooMuch => {
            format!("{server} printed more than {MOST_READ} bytes before it answered `{method}`")
        }
        Stopped::Refused(message) => {
            format!("{server} answered `{method}` with an error: {message}")
        }
        Stopped::NoResult => format!("{server} answered `{method}` with no result"),
    };
    server_run
        .ask(
            1,
            &json!({
                "id": 1,
                "method": "initialize",
                "params": {"clientInfo": {
                    "name": "babylon",
                    "title": null,
                    "version": env!("CARGO_PKG_VERSION"),
                }},
            }),
        )
        .map_err(|stopped| why(stopped, "initialize"))?;
    server_run.send(&json!({"method": "initialized"}));
    server_run
        .ask(
            2,
            &json!({"id": 2, "method": "hooks/list", "params": {"cwds": [cwd]}}),
        )
        .map_err(|stopped| why(stopped, "hooks/list"))
}

/// Why an exchange gave no answer.
enum Stopped {
    /// The program closed its output, or stopped reading its input.
    Ended,
    /// The deadline passed.
    Slow,
    /// The program printed [`MOST_READ`] bytes without the answer.
    TooMuch,
    /// The program answered with a JSON-RPC error: its message, as one
    /// short line.
    Refused(String),
    /// The answer holds neither a result nor an error.
    NoResult,
}

/// A running `codex app-server`. Dropping it closes the program's input,
/// which is how a client says it is done, then kills the program and waits
/// for it, so none is left running or unreaped.
struct Server {
    child: Child,
    input: Option<ChildStdin>,
    /// What the program prints, in the pieces it was read in. The reading
    /// thread hangs up at the end of the output or at [`MOST_READ`] bytes.
    printed: Receiver<Vec<u8>>,
    /// Bytes printed and not yet read as lines.
    unread: Vec<u8>,
    /// How many bytes were printed so far.
    read: usize,
    /// When the exchange must be over.
    ends: Instant,
}

impl Drop for Server {
    fn drop(&mut self) {
        drop(self.input.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// Starts the `codex` at `codex` as an app server whose home folder is
    /// `folder`, in that folder.
    fn start(codex: &Path, folder: &Path, deadline: Duration) -> std::io::Result<Server> {
        let ends = Instant::now() + deadline;
        let mut child = Command::new(codex)
            .arg("app-server")
            .env("CODEX_HOME", folder)
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take();
        let (sender, printed) = mpsc::channel();
        if let Some(output) = child.stdout.take() {
            thread::spawn(move || {
                let mut output = output.take(MOST_READ as u64);
                let mut piece = [0_u8; 8192];
                loop {
                    match output.read(&mut piece) {
                        Ok(0) => break,
                        Ok(length) => {
                            if sender.send(piece[..length].to_vec()).is_err() {
                                break;
                            }
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
            });
        }
        Ok(Server {
            child,
            input,
            printed,
            unread: Vec::new(),
            read: 0,
            ends,
        })
    }

    /// Writes `message` as one line. Whether the program took it shows in
    /// what it answers: a program that has stopped reading is found by
    /// [`Server::answer_to`], not here.
    fn send(&mut self, message: &Value) -> bool {
        let Some(input) = self.input.as_mut() else {
            return false;
        };
        let mut line = message.to_string();
        line.push('\n');
        input
            .write_all(line.as_bytes())
            .and_then(|()| input.flush())
            .is_ok()
    }

    /// Sends the request `message`, whose id is `id`, and returns the
    /// result the program answers it with.
    fn ask(&mut self, id: u64, message: &Value) -> Result<Value, Stopped> {
        if !self.send(message) {
            return Err(Stopped::Ended);
        }
        let mut answer = self.answer_to(id)?;
        if let Some(error) = answer.get("error") {
            return Err(Stopped::Refused(one_line(error)));
        }
        match answer.get_mut("result") {
            Some(result) => Ok(result.take()),
            None => Err(Stopped::NoResult),
        }
    }

    /// The answer to the request `id`: the first line printed that is a
    /// JSON-RPC response with that id. Any other line is passed over: the
    /// program also prints notifications.
    fn answer_to(&mut self, id: u64) -> Result<Value, Stopped> {
        loop {
            if let Some(answer) = self.answer_among_unread(id) {
                return Ok(answer);
            }
            if self.read >= MOST_READ {
                return Err(Stopped::TooMuch);
            }
            let left = self.ends.saturating_duration_since(Instant::now());
            match self.printed.recv_timeout(left) {
                Ok(piece) => {
                    self.read += piece.len();
                    self.unread.extend_from_slice(&piece);
                }
                Err(RecvTimeoutError::Timeout) => return Err(Stopped::Slow),
                Err(RecvTimeoutError::Disconnected) => return Err(Stopped::Ended),
            }
        }
    }

    /// Takes the complete lines out of what is unread, up to and including
    /// the answer to `id` if one is among them.
    fn answer_among_unread(&mut self, id: u64) -> Option<Value> {
        let mut taken = 0;
        let mut answer = None;
        while let Some(length) = self.unread[taken..].iter().position(|&byte| byte == b'\n') {
            let line = &self.unread[taken..taken + length];
            taken += length + 1;
            answer = response(line, id);
            if answer.is_some() {
                break;
            }
        }
        self.unread.drain(..taken);
        answer
    }
}

/// `line` as the JSON-RPC response to the request `id`, if it is one. A
/// request the program makes of its client has a `method`, and is not one.
fn response(line: &[u8], id: u64) -> Option<Value> {
    let message: Value = serde_json::from_slice(line).ok()?;
    let answers = message.get("id").and_then(Value::as_u64) == Some(id);
    (answers && message.get("method").is_none()).then_some(message)
}

/// A JSON-RPC error as one short line: its message, or the whole of it
/// when it has none.
fn one_line(error: &Value) -> String {
    match error.get("message").and_then(Value::as_str) {
        Some(message) => tidy(message),
        None => tidy(&error.to_string()),
    }
}

/// Text Codex wrote, fit for one line of `doctor`'s report: at most 200
/// characters, none of them a line break or another control character.
fn tidy(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(200)
        .collect()
}

/// The entries running exactly `command` in `result`, the result of
/// `hooks/list` for one folder: `{"data": [{"hooks": [entry, …]}]}`. An
/// entry that runs anything else is not looked at. The error says which
/// part is not as expected.
fn listed(result: &Value, command: &str) -> Result<Vec<Listed>, String> {
    let hooks = result
        .get("data")
        .and_then(|data| data.get(0))
        .and_then(|folder| folder.get("hooks"))
        .and_then(Value::as_array)
        .ok_or("it has no list of hooks at `data[0].hooks`")?;
    hooks
        .iter()
        .filter(|hook| hook.get("command").and_then(Value::as_str) == Some(command))
        .map(|hook| {
            let text = |key: &str| {
                hook.get(key)
                    .and_then(Value::as_str)
                    .map(tidy)
                    .ok_or(format!("an entry running `{command}` has no text `{key}`"))
            };
            Ok(Listed {
                event: text("eventName")?,
                trust: text("trustStatus")?,
                enabled: hook.get("enabled").and_then(Value::as_bool).ok_or(format!(
                    "an entry running `{command}` has no true or false `enabled`"
                ))?,
                source: hook.get("sourcePath").and_then(Value::as_str).map(tidy),
            })
        })
        .collect()
}

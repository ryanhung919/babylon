//! The statusline half of the self-test (ADR 0008, 0020): before install
//! activates a candidate release, its `statusline` must render for each
//! provider.
//!
//! - **Claude Code:** `statusline claude` with Claude Code's recorded full
//!   payload on standard input must exit with status 0 and print the
//!   payload's model.
//! - **Codex:** `statusline codex` is sent what Codex sends a statusline
//!   server, as Codex sends it: a discovery request, the handshake, the
//!   tool listing and one read of the footer carrying Codex's recorded full
//!   snapshot, each request waiting for its reply before the next, then the
//!   end of its standard input. It must answer each request as it comes,
//!   advertise the footer resource, return one JSON tree naming the
//!   snapshot's model, and exit with status 0 when its input ends.
//!
//! Like the hook half, it runs in the scratch home with an empty
//! environment, within a deadline. Claude Code's case goes through plain
//! files. Codex's must go through pipes, or a server that answers only
//! once its input has ended would pass, and Codex never ends it to get an
//! answer. So that the deadline still holds, the requests are written and
//! the replies read on threads of their own, the main thread waits for
//! each reply only until the deadline, and no more than [`OUTPUT_LIMIT`]
//! bytes of output are read.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{
    Ended, OUTPUT_LIMIT, answer, candidate_command, clear, describe, quote, read_start, seconds,
    wait_until,
};
use crate::files;

/// The payload and snapshot recorded from each provider, the full ones,
/// from the statusline's own fixtures.
const CLAUDE_FULL: &str =
    include_str!("../../../statusline/tests/fixtures/claude-code/2.1.353/full.json");
const CODEX_FULL: &str = include_str!("../../../statusline/tests/fixtures/codex/0.179.0/full.json");

/// The resource Codex reads for the footer (`docs/statusline.md`).
const FOOTER: &str = babylon_shared::codex::STATUSLINE_RESOURCE;

/// How long each run has: the deadline Codex gives a read, 5 seconds.
/// Claude Code documents no timeout for its statusline command, and gets
/// the same.
const DEADLINE: Duration = Duration::from_secs(5);

/// Whose time [`DEADLINE`] is, for the message when it runs out.
const STATUSLINE_TIME: &str = "the time a statusline gets";

/// Runs the statusline self-test on the `statusline` binary at
/// `candidate`. `scratch` is used as in [`super::run`] and removed again
/// before this returns. The error continues the sentence "install did not
/// activate the candidate because".
pub fn run(candidate: &Path, scratch: &Path) -> Result<(), String> {
    run_within(candidate, scratch, DEADLINE)
}

/// [`run`], with the time allowed per run given. Tests shorten it.
fn run_within(candidate: &Path, scratch: &Path, deadline: Duration) -> Result<(), String> {
    let result = exercise(candidate, scratch, deadline);
    let _ = clear(scratch);
    result.map_err(|problem| {
        format!(
            "the candidate {} failed its self-test {problem}",
            candidate.display()
        )
    })
}

/// Builds the scratch home and runs both providers' cases. An error
/// continues the sentence "the candidate failed its self-test".
fn exercise(candidate: &Path, scratch: &Path, deadline: Duration) -> Result<(), String> {
    let setup = |problem: String| format!("because it could not be set up: {problem}");
    clear(scratch).map_err(setup)?;
    files::create_folder(scratch, 0o700).map_err(setup)?;
    let home = scratch.join("home");
    // A checkout in the scratch home as the Codex thread's working
    // directory, so the adapter reads git files as it does in a real
    // thread.
    let checkout = home.join("Projects/Tower");
    let written = (|| {
        std::fs::create_dir_all(checkout.join(".git"))?;
        std::fs::write(checkout.join(".git/HEAD"), "ref: refs/heads/main\n")
    })();
    written.map_err(|error| setup(format!("cannot write under {}: {error}", scratch.display())))?;

    let case = "as Claude Code's statusline, on the recorded payload `full`";
    claude(candidate, scratch, &home, deadline).map_err(|problem| format!("{case}: {problem}"))?;
    let case = "as Codex's statusline server, through a handshake and one read of the recorded \
                snapshot `full`";
    codex(candidate, scratch, &home, &checkout, deadline)
        .map_err(|problem| format!("{case}: {problem}"))
}

/// One Claude Code render of the recorded full payload.
fn claude(candidate: &Path, scratch: &Path, home: &Path, deadline: Duration) -> Result<(), String> {
    let ended = answer(
        candidate,
        &["claude"],
        scratch,
        home,
        CLAUDE_FULL.as_bytes(),
        (deadline, STATUSLINE_TIME),
    )?;
    exited_with_0(&ended)?;
    let model = model_of(CLAUDE_FULL, &["model", "display_name"]);
    let printed = String::from_utf8_lossy(&ended.stdout);
    let lines: Vec<&str> = printed.lines().collect();
    if matches!(lines.as_slice(), [first, _] if first.starts_with(&model)) && !printed.contains('{')
    {
        return Ok(());
    }
    Err(format!(
        "it printed {}, which is not two lines of text, the first starting with the payload's \
         model `{model}`",
        quote(&ended.stdout)
    ))
}

/// A Codex statusline server's session: what Codex sends, one request at
/// a time, then the end of its input.
fn codex(
    candidate: &Path,
    scratch: &Path,
    home: &Path,
    checkout: &Path,
    deadline: Duration,
) -> Result<(), String> {
    let mut snapshot: Value =
        serde_json::from_str(CODEX_FULL).expect("the recorded snapshot is JSON");
    snapshot["thread"]["workspace"]["cwd"] = checkout.display().to_string().into();
    // Codex's first request, before `initialize`; then the handshake, the
    // tool listing that finds the footer, and one read of it.
    let requests = [
        json!({"jsonrpc": "2.0", "id": 0, "method": "server/discover", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "codex-mcp-client", "version": "0.179.0"}
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {
            "uri": FOOTER,
            "_meta": {"com.openai/codex-statusline-state": snapshot}
        }}),
    ];
    let ended = talk(candidate, scratch, home, &requests, deadline)?;
    exited_with_0(&ended)?;

    let stdout = String::from_utf8_lossy(&ended.stdout);
    let replies: Vec<&str> = stdout.lines().collect();
    if replies.len() != 4 {
        return Err(format!(
            "it gave {} replies to 4 requests: {}",
            replies.len(),
            quote(&ended.stdout)
        ));
    }
    let reply = |id: u64| -> Result<Value, String> {
        let line = replies[id as usize];
        match serde_json::from_str::<Value>(line) {
            Ok(reply) if reply["jsonrpc"] == "2.0" && reply["id"] == id => Ok(reply),
            _ => Err(format!(
                "its reply {} is not a JSON-RPC reply to request {id}",
                quote(line.as_bytes())
            )),
        }
    };
    let discover = reply(0)?;
    if discover["error"]["code"] != -32601 {
        return Err(format!(
            "it answered `server/discover` with {}, where Codex needs \"method not found\"",
            quote(discover.to_string().as_bytes())
        ));
    }
    let initialize = reply(1)?;
    if !initialize["result"].is_object() {
        return Err(format!(
            "it answered `initialize` with {}",
            quote(initialize.to_string().as_bytes())
        ));
    }
    let listing = reply(2)?;
    let advertised = listing["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["_meta"]["openai/ui"]["entrypoints"].as_array())
        .flatten()
        .any(|entry| entry["type"] == "statusline" && entry["resourceUri"] == FOOTER);
    if !advertised {
        return Err(format!(
            "its tool listing advertises no statusline at `{FOOTER}`: {}",
            quote(listing.to_string().as_bytes())
        ));
    }
    let read = reply(3)?;
    let tree = match read["result"]["contents"].as_array().map(Vec::as_slice) {
        Some([content])
            if content["uri"] == FOOTER && content["mimeType"] == "application/json" =>
        {
            content["text"]
                .as_str()
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
        }
        _ => None,
    };
    let model = model_of(CODEX_FULL, &["thread", "model", "display_name"]);
    match tree {
        Some(tree) if is_rendered(&tree, &model) => Ok(()),
        _ => Err(format!(
            "its read of the footer is not one JSON tree of two rows, the first starting with \
             the snapshot's model `{model}`: {}",
            quote(read.to_string().as_bytes())
        )),
    }
}

/// Whether `tree` is the statusline's two lines as Codex's UI tree: a
/// `col` of two `row`s, the first row's text starting with `model`, and no
/// text holding a `{`, as JSON echoed back would.
fn is_rendered(tree: &Value, model: &str) -> bool {
    let rows = match tree["children"].as_array().map(Vec::as_slice) {
        Some(rows @ [_, _]) if tree["type"] == "col" => rows,
        _ => return false,
    };
    if !rows.iter().all(|row| row["type"] == "row") {
        return false;
    }
    let mut texts = Vec::new();
    texts_of(&rows[0], &mut texts);
    let first_row_starts_with_model = texts.first().is_some_and(|text| text.starts_with(model));
    texts_of(&rows[1], &mut texts);
    first_row_starts_with_model && !texts.iter().any(|text| text.contains('{'))
}

/// The text in `node`, in order: its strings, and those of the nodes
/// under it.
fn texts_of<'a>(node: &'a Value, texts: &mut Vec<&'a str>) {
    match node {
        Value::String(text) => texts.push(text),
        _ => {
            for child in node["children"].as_array().into_iter().flatten() {
                texts_of(child, texts);
            }
        }
    }
}

/// Runs `candidate codex` and talks to it as Codex does: each request
/// written to its standard input, and each but a notification waited for
/// until its reply comes on its standard output, then its input ended and
/// its end waited for. All of it within `deadline`. What it wrote is in
/// the [`Ended`], replies and any line after them.
fn talk(
    candidate: &Path,
    scratch: &Path,
    home: &Path,
    requests: &[Value],
    deadline: Duration,
) -> Result<Ended, String> {
    let stderr = scratch.join("stderr");
    let error = fs::File::create(&stderr)
        .map_err(|error| format!("cannot write under {}: {error}", scratch.display()))?;
    let mut child = candidate_command(candidate, &["codex"], home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(error)
        .spawn()
        .map_err(|error| format!("it could not be run: {error}"))?;
    let until = Instant::now() + deadline;
    let left = || until.saturating_duration_since(Instant::now());
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        unreachable!("both streams were asked for as pipes");
    };
    let mut server = Server(child);
    let lines = lines_of(output);
    let send = writer_to(input);

    let mut stdout = Vec::new();
    for request in requests {
        let _ = send.send(format!("{request}\n"));
        if request.get("id").is_none() {
            continue;
        }
        match lines.recv_timeout(left()) {
            Ok(line) => stdout.extend(line),
            Err(RecvTimeoutError::Timeout) => {
                return Err(format!(
                    "it did not answer `{}` within {}, {STATUSLINE_TIME}",
                    request["method"].as_str().unwrap_or_default(),
                    seconds(deadline)
                ));
            }
            // Its output has ended: its exit status and the count of
            // replies, below, say how.
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(send);
    let Some(status) = wait_until(&mut server.0, until)? else {
        return Err(format!(
            "it did not end within {}, {STATUSLINE_TIME}, once its input ended",
            seconds(deadline)
        ));
    };
    while let Ok(line) = lines.recv_timeout(left()) {
        stdout.extend(line);
    }
    Ok(Ended {
        status,
        stdout,
        stderr: read_start(&stderr),
    })
}

/// A running candidate, stopped if it is still running when this is
/// dropped: on every early return from [`talk`].
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        // Neither does anything to a child already waited for.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The lines `output` gives, each with its newline, read on a thread of
/// their own: the first [`OUTPUT_LIMIT`] bytes, the last line cut there.
/// The channel closes when the output ends.
fn lines_of(output: ChildStdout) -> Receiver<Vec<u8>> {
    let (sender, lines) = mpsc::channel();
    thread::spawn(move || {
        let mut output = BufReader::new(output).take(OUTPUT_LIMIT);
        loop {
            let mut line = Vec::new();
            match output.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if sender.send(line).is_ok() => {}
                Ok(_) => break,
            }
        }
    });
    lines
}

/// Writes what is sent to `input`, on a thread of its own, so a candidate
/// that does not read cannot stop the caller. Dropping the sender ends
/// the input.
fn writer_to(mut input: ChildStdin) -> Sender<String> {
    let (sender, requests) = mpsc::channel::<String>();
    thread::spawn(move || {
        for request in requests {
            if input
                .write_all(request.as_bytes())
                .and_then(|()| input.flush())
                .is_err()
            {
                break;
            }
        }
    });
    sender
}

/// The statusline must end with status 0: Claude Code after each render,
/// Codex's server when its input ends.
fn exited_with_0(ended: &Ended) -> Result<(), String> {
    if ended.status.code() == Some(0) {
        return Ok(());
    }
    let mut problem = format!(
        "{}, where a statusline exits with status 0",
        describe(ended.status)
    );
    if !ended.stderr.is_empty() {
        problem.push_str(&format!(
            "; it wrote {} to standard error",
            quote(&ended.stderr)
        ));
    }
    Err(problem)
}

/// The model's display name at `path` in a recorded fixture.
fn model_of(fixture: &str, path: &[&str]) -> String {
    let value: Value = serde_json::from_str(fixture).expect("the fixture is JSON");
    path.iter()
        .fold(&value, |value, key| &value[key])
        .as_str()
        .expect("the fixture names its model")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Instant;

    use super::*;
    use crate::testing::{ANSWERS_AS_A_STATUSLINE_SHOULD, Temp, executable, script};

    /// Runs the statusline self-test on a stand-in candidate whose script is
    /// `body`, with the candidate's path taken out of the message.
    fn self_test(body: &str) -> Result<(), String> {
        self_test_within(body, Duration::from_secs(20))
    }

    fn self_test_within(body: &str, deadline: Duration) -> Result<(), String> {
        let temp = Temp::new();
        let candidate = temp.join("release/statusline");
        executable(&candidate, &script(body));
        let scratch = temp.join("state/self-test");
        fs::create_dir_all(temp.join("state")).expect("create the state folder");
        let result = run_within(&candidate, &scratch, deadline);
        assert!(!scratch.exists(), "the scratch folder was left behind");
        result.map_err(|problem| problem.replace(&candidate.display().to_string(), "CANDIDATE"))
    }

    /// The stand-in, with `claude` or `codex` answered by `body` instead.
    fn but(provider: &str, body: &str) -> String {
        format!("if [ \"$1\" = {provider} ]; then\n{body}\nfi\n{ANSWERS_AS_A_STATUSLINE_SHOULD}")
    }

    const CLAUDE: &str = "the candidate CANDIDATE failed its self-test as Claude Code's \
                          statusline, on the recorded payload `full`: ";
    const CODEX: &str = "the candidate CANDIDATE failed its self-test as Codex's statusline \
                         server, through a handshake and one read of the recorded snapshot \
                         `full`: ";

    #[test]
    fn a_statusline_that_answers_both_providers_as_it_should_passes() {
        assert_eq!(self_test(ANSWERS_AS_A_STATUSLINE_SHOULD), Ok(()));
    }

    #[test]
    fn a_claude_code_render_that_fails_or_crashes_fails() {
        let failing = but("claude", "echo broken >&2; exit 1");
        assert_eq!(
            self_test(&failing),
            Err(format!(
                "{CLAUDE}it exited with status 1, where a statusline exits with status 0; it \
                 wrote `broken` to standard error"
            ))
        );
        let crashing = but("claude", "kill -SEGV $$");
        assert_eq!(
            self_test(&crashing),
            Err(format!(
                "{CLAUDE}it was killed by signal 11, where a statusline exits with status 0"
            ))
        );
    }

    #[test]
    fn a_claude_code_render_that_does_not_name_the_model_fails() {
        let placeholders = but("claude", "echo '—'; echo 'ctx — │ — │ — │ cache —'; exit 0");
        assert_eq!(
            self_test(&placeholders),
            Err(format!(
                "{CLAUDE}it printed `—\nctx — │ — │ — │ cache —`, which is not two lines of \
                 text, the first starting with the payload's model `Opus 5.5`"
            ))
        );
    }

    /// Output that holds the model but is not the statusline's two lines:
    /// the payload echoed back, raw JSON after the model, a third line.
    #[test]
    fn a_claude_code_render_that_is_not_two_lines_starting_with_the_model_fails() {
        let not_rendered = [
            "while read -r line; do echo \"$line\"; done; exit 0",
            "echo 'Opus 5.5 | Medium'; echo '{\"model\":\"Opus 5.5\"}'; exit 0",
            "echo 'Opus 5.5 | Medium'; echo 'ctx 89%'; echo 'ctx 89%'; exit 0",
            "echo 'ctx 89%'; echo 'Opus 5.5 | Medium'; exit 0",
        ];
        for body in not_rendered {
            let problem = self_test(&but("claude", body)).expect_err(body);
            assert!(
                problem.starts_with(&format!("{CLAUDE}it printed `"))
                    && problem.ends_with(
                        ", which is not two lines of text, the first starting with the \
                         payload's model `Opus 5.5`"
                    ),
                "{body}: {problem}"
            );
        }
    }

    #[test]
    fn a_codex_server_that_exits_with_a_failure_fails() {
        assert_eq!(
            self_test(&but("codex", "exit 1")),
            Err(format!(
                "{CODEX}it exited with status 1, where a statusline exits with status 0"
            ))
        );
    }

    /// The stand-in, with `old` in its text replaced by `new`.
    fn stand_in_but(old: &str, new: &str) -> String {
        let stand_in = ANSWERS_AS_A_STATUSLINE_SHOULD;
        assert_eq!(stand_in.matches(old).count(), 1, "{old}");
        stand_in.replacen(old, new, 1)
    }

    /// Where the stand-in starts its answer to a Codex request.
    fn answer_to(method: &str) -> String {
        format!("*'\"method\":\"{method}\"'*)")
    }

    #[test]
    fn a_codex_server_that_ends_before_its_last_reply_fails() {
        let read = answer_to("resources/read");
        let body = stand_in_but(&read, &format!("{read} exit 0 ;;\n        x)"));
        let problem = self_test(&body).expect_err("three replies do not pass");
        assert!(
            problem.starts_with(&format!(
                "{CODEX}it gave 3 replies to 4 requests: `{{\"jsonrpc\":\"2.0\",\"id\":0,"
            )),
            "{problem}"
        );
    }

    /// A server that buffers its replies and writes them when its input
    /// ends answers nothing while Codex waits, and Codex never ends its
    /// input to get them.
    #[test]
    fn a_codex_server_that_answers_only_when_its_input_ends_fails() {
        let replies: Vec<&str> = ANSWERS_AS_A_STATUSLINE_SHOULD
            .lines()
            .filter(|line| line.contains("'\"method\":"))
            .filter_map(|line| line.split_once(") echo '").map(|(_, reply)| reply))
            .map(|reply| reply.trim_end_matches("' ;;"))
            .collect();
        assert_eq!(replies.len(), 4);
        let at_the_end: String = replies
            .iter()
            .map(|reply| format!("echo '{reply}'\n"))
            .collect();
        let body = but(
            "codex",
            &format!("while read -r _; do :; done\n{at_the_end}exit 0"),
        );
        let started = Instant::now();

        // Claude Code's case runs first, within the same deadline: long
        // enough for it on a busy machine.
        let result = self_test_within(&body, Duration::from_secs(2));

        assert_eq!(
            result,
            Err(format!(
                "{CODEX}it did not answer `server/discover` within 2 seconds, the time a \
                 statusline gets"
            ))
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_codex_server_that_does_not_end_when_its_input_ends_fails() {
        let body = stand_in_but(
            "    done\n    ;;",
            "    done\n    while :; do :; done\n    ;;",
        );
        let started = Instant::now();

        let result = self_test_within(&body, Duration::from_secs(2));

        assert_eq!(
            result,
            Err(format!(
                "{CODEX}it did not end within 2 seconds, the time a statusline gets, once \
                 its input ended"
            ))
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// The stand-in, with its reply to request `which` (0 to 3) replaced.
    fn replies_but(which: usize, replacement: &str) -> String {
        let methods = [
            "server/discover",
            "initialize",
            "tools/list",
            "resources/read",
        ];
        let start = answer_to(methods[which]);
        let line = ANSWERS_AS_A_STATUSLINE_SHOULD
            .lines()
            .find(|line| line.trim_start().starts_with(&start))
            .expect("the stand-in answers the request");
        stand_in_but(line, &format!("        {start} echo '{replacement}' ;;"))
    }

    /// A reply to the `initialized` notification is one reply too many.
    #[test]
    fn a_codex_server_that_answers_the_notification_fails() {
        let listing = answer_to("tools/list");
        let body = stand_in_but(
            &listing,
            &format!(
                "{} echo '{{\"jsonrpc\":\"2.0\",\"id\":null}}' ;;\n        {listing}",
                answer_to("notifications/initialized")
            ),
        );
        let problem = self_test(&body).expect_err("five replies do not pass");
        assert!(
            problem.starts_with(&format!("{CODEX}it gave 5 replies to 4 requests: ")),
            "{problem}"
        );
    }

    #[test]
    fn a_codex_server_that_answers_discovery_with_a_result_fails() {
        let body = replies_but(0, r#"{"jsonrpc":"2.0","id":0,"result":{}}"#);
        assert_eq!(
            self_test(&body),
            Err(format!(
                "{CODEX}it answered `server/discover` with \
                 `{{\"id\":0,\"jsonrpc\":\"2.0\",\"result\":{{}}}}`, where Codex needs \"method \
                 not found\""
            ))
        );
    }

    #[test]
    fn a_codex_server_whose_reply_is_out_of_order_fails() {
        let body = replies_but(1, r#"{"jsonrpc":"2.0","id":2,"result":{}}"#);
        assert_eq!(
            self_test(&body),
            Err(format!(
                "{CODEX}its reply `{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{}}}}` is not a \
                 JSON-RPC reply to request 1"
            ))
        );
    }

    #[test]
    fn a_codex_server_that_advertises_no_footer_fails() {
        let body = replies_but(
            2,
            r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"statusline"}]}}"#,
        );
        assert_eq!(
            self_test(&body),
            Err(format!(
                "{CODEX}its tool listing advertises no statusline at \
                 `ui://babylon-statusline/footer`: \
                 `{{\"id\":2,\"jsonrpc\":\"2.0\",\"result\":{{\"tools\":[{{\"name\":\"statusline\"}}]}}}}`"
            ))
        );
    }

    #[test]
    fn a_codex_read_that_is_not_a_tree_naming_the_model_fails() {
        let bad_reads = [
            // An error instead of the footer.
            r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32002}}"#,
            // Text that is not JSON.
            r#"{"jsonrpc":"2.0","id":3,"result":{"contents":[{"uri":"ui://babylon-statusline/footer","mimeType":"application/json","text":"{bad"}]}}"#,
            // A tree of placeholders.
            r#"{"jsonrpc":"2.0","id":3,"result":{"contents":[{"uri":"ui://babylon-statusline/footer","mimeType":"application/json","text":"null"}]}}"#,
            // The wrong kind of resource.
            r#"{"jsonrpc":"2.0","id":3,"result":{"contents":[{"uri":"ui://babylon-statusline/footer","mimeType":"text/plain","text":"\"GPT-6.3-Astra\""}]}}"#,
        ];
        for read in bad_reads {
            assert_not_a_rendered_tree(read);
        }
    }

    /// A read of the footer whose text holds the model but is not the
    /// statusline's tree: the snapshot echoed back, raw JSON in the first
    /// row, one row, the model in the second row.
    #[test]
    fn a_codex_read_that_is_not_two_rows_starting_with_the_model_fails() {
        let reply = |tree: &str| {
            json!({"jsonrpc": "2.0", "id": 3, "result": {"contents": [{
                "uri": FOOTER, "mimeType": "application/json", "text": tree
            }]}})
            .to_string()
        };
        let not_rendered = [
            reply(r#"{"thread":{"model":{"display_name":"GPT-6.3-Astra"}}}"#),
            reply(
                r#"{"type":"col","children":[{"type":"row","children":["GPT-6.3-Astra {thread: {}}"]},{"type":"row","children":["ctx 96%"]}]}"#,
            ),
            reply(r#"{"type":"col","children":[{"type":"row","children":["GPT-6.3-Astra"]}]}"#),
            reply(
                r#"{"type":"col","children":[{"type":"row","children":["ctx 96%"]},{"type":"row","children":["GPT-6.3-Astra"]}]}"#,
            ),
        ];
        for read in &not_rendered {
            assert_not_a_rendered_tree(read);
        }
    }

    /// The self-test fails a stand-in whose read of the footer is `read`.
    fn assert_not_a_rendered_tree(read: &str) {
        let problem = self_test(&replies_but(3, read)).expect_err(read);
        assert!(
            problem.starts_with(&format!(
                "{CODEX}its read of the footer is not one JSON tree of two rows, the first \
                 starting with the snapshot's model `GPT-6.3-Astra`: "
            )),
            "{read}: {problem}"
        );
    }

    #[test]
    fn a_statusline_that_hangs_is_stopped_at_the_deadline_and_fails() {
        let started = Instant::now();

        let result = self_test_within(
            &but("claude", "while :; do :; done"),
            Duration::from_millis(300),
        );

        assert_eq!(
            result,
            Err(format!(
                "{CLAUDE}it did not answer within 0.3 seconds, the time a statusline gets"
            ))
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_statusline_that_cannot_be_run_fails() {
        let temp = Temp::new();
        let candidate = temp.join("statusline");
        executable(&candidate, b"\x00\x01garbage");
        let problem = run(&candidate, &temp.join("self-test")).expect_err("garbage does not pass");
        assert!(
            problem.starts_with(&format!(
                "the candidate {} failed its self-test as Claude Code's statusline",
                candidate.display()
            )),
            "{problem}"
        );
    }

    /// What the statusline is given: an empty environment but for the
    /// scratch home, its working directory there, and for Codex a thread
    /// whose working directory is a checkout in that home.
    #[test]
    fn the_statusline_runs_with_an_empty_environment_in_a_scratch_home() {
        let temp = Temp::new();
        let candidate = temp.join("release/statusline");
        let seen = temp.join("seen");
        let read = answer_to("resources/read");
        let logged = stand_in_but(
            &read,
            &format!("{read} echo \"$request\" >> '{}';", seen.display()),
        );
        let body = format!(
            "export -p >> '{seen}'\necho \"$1 cwd=$PWD\" >> '{seen}'\n{logged}",
            seen = seen.display()
        );
        executable(&candidate, &script(&body));
        let scratch = temp.join("state/self-test");
        fs::create_dir_all(temp.join("state")).expect("create the state folder");

        assert_eq!(run(&candidate, &scratch), Ok(()));

        let home = scratch.join("home");
        let seen = fs::read_to_string(seen).expect("the candidate ran");
        let mut lines: Vec<&str> = seen.lines().collect();
        let read = lines.pop().expect("the read was seen");
        let read: Value = serde_json::from_str(read).expect("the read is JSON");
        assert_eq!(
            read["params"]["_meta"]["com.openai/codex-statusline-state"]["thread"]["workspace"]["cwd"],
            home.join("Projects/Tower").display().to_string()
        );
        // The shell itself sets OLDPWD, PWD and SHLVL; only HOME was given.
        let environment = [
            format!("export HOME=\"{}\"", home.display()),
            "export OLDPWD".to_string(),
            format!("export PWD=\"{}\"", home.display()),
            "export SHLVL=\"1\"".to_string(),
        ];
        let mut expected: Vec<String> = Vec::new();
        for provider in ["claude", "codex"] {
            expected.extend(environment.iter().cloned());
            expected.push(format!("{provider} cwd={}", home.display()));
        }
        assert_eq!(lines, expected);
    }
}

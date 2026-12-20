//! Runs the built `statusline codex` as Codex does: newline-delimited
//! JSON-RPC MCP on standard input and output, one reply per request, until
//! standard input closes. The snapshots' working directories are git
//! layouts written by hand in a temporary folder.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// The resource Codex reads for the footer.
const URI: &str = "ui://babylon-statusline/footer";

/// A temporary folder, deleted when the test ends.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "statusline-codex-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create the temporary folder");
        Temp(path)
    }

    fn join(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.join(relative);
        fs::create_dir_all(path.parent().expect("a parent")).expect("make the folders");
        fs::write(path, text).expect("write the file");
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A main checkout at `babel` whose `origin` remote names it `Tower`, and a
/// linked worktree of it at `trees/moved-here` that git calls `fix-login`.
fn repository() -> Temp {
    let temp = Temp::new();
    temp.write("babel/.git/HEAD", "ref: refs/heads/main\n");
    temp.write(
        "babel/.git/config",
        "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = git@github.com:owner/Tower.git\n",
    );
    temp.write(
        "babel/.git/worktrees/fix-login/HEAD",
        "ref: refs/heads/fix\n",
    );
    temp.write("babel/.git/worktrees/fix-login/commondir", "../..\n");
    temp.write(
        "trees/moved-here/.git",
        &format!(
            "gitdir: {}\n",
            temp.join("babel/.git/worktrees/fix-login").display()
        ),
    );
    temp
}

/// How long a reply or the exit may take before the test fails rather
/// than waits for ever.
const PATIENCE: Duration = Duration::from_secs(5);

/// The running server, its input, and the lines of its output as a thread
/// reads them, so a reply that never comes fails the test instead of
/// hanging it.
struct Server {
    child: Child,
    input: Option<ChildStdin>,
    output: Receiver<String>,
}

impl Server {
    fn start() -> Server {
        Server::start_in("UTC")
    }

    /// Starts the server with `TZ` set to `timezone`.
    fn start_in(timezone: &str) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_statusline"))
            .arg("codex")
            .env("TZ", timezone)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("statusline starts");
        let input = child.stdin.take();
        let stdout = child.stdout.take().expect("standard output is piped");
        let (sender, output) = mpsc::channel();
        // The thread ends when the server's standard output closes.
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Server {
            child,
            input,
            output,
        }
    }

    /// Sends one line, without waiting for a reply.
    fn send(&mut self, line: &str) {
        let input = self.input.as_mut().expect("standard input is open");
        writeln!(input, "{line}").expect("the line is written");
        input.flush().expect("the line is sent");
    }

    /// Sends one line and reads the one reply it gets.
    fn ask(&mut self, line: &str) -> Value {
        self.send(line);
        let reply = self
            .output
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| panic!("no reply to {line:?}"));
        serde_json::from_str(&reply).expect("the reply is JSON")
    }

    /// Sends a request and reads its reply.
    fn request(&mut self, id: Value, method: &str, params: Value) -> Value {
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.ask(&request.to_string())
    }

    /// Closes standard input and waits for the server to exit. Returns its
    /// exit status, any lines it wrote after the last reply, and its
    /// standard error.
    fn close(mut self) -> (Option<i32>, Vec<String>, String) {
        drop(self.input.take());
        let deadline = Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("the server's status") {
                break status;
            }
            assert!(Instant::now() < deadline, "the server did not exit");
            thread::sleep(Duration::from_millis(10));
        };
        let rest = self.output.iter().collect();
        let mut stderr = String::new();
        if let Some(mut pipe) = self.child.stderr.take() {
            pipe.read_to_string(&mut stderr)
                .expect("standard error is read");
        }
        (status.code(), rest, stderr)
    }
}

impl Drop for Server {
    /// A test that fails part-way leaves no server running.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// A `resources/read` of the footer carrying `snapshot` as Codex does.
fn read_params(snapshot: &Value) -> Value {
    json!({"uri": URI, "_meta": {"com.openai/codex-statusline-state": snapshot}})
}

/// The one `application/json` text resource of a read's reply, its tree
/// parsed.
fn tree_of(reply: &Value, id: Value) -> Value {
    assert_eq!(reply["jsonrpc"], "2.0");
    assert_eq!(reply["id"], id);
    let contents = reply["result"]["contents"]
        .as_array()
        .expect("contents is an array");
    assert_eq!(contents.len(), 1, "{reply}");
    assert_eq!(contents[0]["uri"], URI);
    assert_eq!(contents[0]["mimeType"], "application/json");
    let text = contents[0]["text"].as_str().expect("a text resource");
    serde_json::from_str(text).expect("the text is a JSON tree")
}

/// The texts of a line's groups, in order. Each group is one `text`
/// element whose children here are plain strings.
fn groups(tree: &Value, line: usize) -> Vec<Vec<String>> {
    let row = &tree["children"][line];
    assert_eq!(row["type"], "row");
    assert_eq!(row["props"], json!({"gap": 1, "wrap": "nowrap"}));
    row["children"]
        .as_array()
        .expect("a row has children")
        .iter()
        .filter(|child| child.is_object())
        .map(|group| {
            assert_eq!(group["type"], "text");
            group["children"]
                .as_array()
                .expect("a group has children")
                .iter()
                .map(|child| child.as_str().expect("plain text").to_owned())
                .collect()
        })
        .collect()
}

fn snapshot(cwd: &str, model: &str, effort: &str, context: Value, rate_limits: Value) -> Value {
    json!({
        "account": {"rate_limits": rate_limits},
        "app": {"cli_version": "0.179.0", "ui_extensions_version": 1, "display_mode": "standard"},
        "config": {"statusline_items": []},
        "thread": {
            "id": "00000000-0000-4000-8000-000000000000",
            "name": null,
            "agent": {"state": "ready"},
            "model": {"display_name": model, "provider": "openai", "reasoning_level": effort},
            "workspace": {"cwd": cwd},
            "usage": {"context": context}
        }
    })
}

/// `server/discover`, `initialize`, the `initialized` notification and a
/// ping, as Codex starts a server, then `tools/list`, `resources/list` and
/// `resources/templates/list`.
fn handshake_and_listing(server: &mut Server) {
    // Codex's first request, before `initialize`.
    assert_eq!(
        server.request(json!(0), "server/discover", json!({})),
        error(json!(0), -32601, "Method not found")
    );
    let initialize = server.request(
        json!(1),
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "codex-mcp-client", "version": "0.179.0"}
        }),
    );
    assert_eq!(
        initialize,
        result(
            json!(1),
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}, "resources": {}},
                "serverInfo": {"name": "babylon-statusline", "version": env!("CARGO_PKG_VERSION")}
            })
        )
    );
    // A notification gets no reply: the next line read answers the ping.
    server.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    assert_eq!(
        server.request(json!(2), "ping", json!({})),
        result(json!(2), json!({}))
    );

    assert_eq!(
        server.request(json!(3), "tools/list", json!({})),
        result(
            json!(3),
            json!({"tools": [{
                "name": "statusline",
                "title": "Babylon statusline",
                "description": "Feeds Babylon's statusline to the Codex footer, which Codex reads by itself. Calling this tool does nothing useful: it returns a short note and changes nothing.",
                "inputSchema": {"type": "object", "properties": {}},
                "_meta": {"openai/ui": {"entrypoints": [{"type": "statusline", "resourceUri": URI}]}}
            }]})
        )
    );
    assert_eq!(
        server.request(json!(4), "resources/list", json!({})),
        result(
            json!(4),
            json!({"resources": [{"uri": URI, "name": "footer", "mimeType": "application/json"}]})
        )
    );
    assert_eq!(
        server.request(json!(5), "resources/templates/list", json!({})),
        result(json!(5), json!({"resourceTemplates": []}))
    );
}

#[test]
fn codex_handshake_listing_two_reads_and_an_unknown_method_then_exit_on_closed_input() {
    let temp = repository();
    let mut server = Server::start();
    handshake_and_listing(&mut server);

    // The main checkout, with known context and quotas but no reset times.
    let main_checkout = snapshot(
        temp.join("babel").to_str().expect("a UTF-8 path"),
        "GPT-6.3-Astra",
        "high",
        json!({"used_percentage": 27.2}),
        json!([{
            "limit_id": "codex",
            "limit_name": "codex",
            "primary_limit": {"used_percent": 18.0, "window_minutes": 300, "resets_at": null},
            "secondary_limit": {"used_percent": 43.0, "window_minutes": 10080, "resets_at": null}
        }]),
    );
    let tree = tree_of(
        &server.request(json!(6), "resources/read", read_params(&main_checkout)),
        json!(6),
    );
    assert_eq!(groups(&tree, 0), [["GPT-6.3-Astra"], ["High"], ["Tower"]]);
    assert_eq!(groups(&tree, 1), [["ctx 72%"], ["82%"], ["57%"]]);

    // A linked worktree in a first-of-thread snapshot with no quotas yet.
    let linked_worktree = snapshot(
        temp.join("trees/moved-here")
            .to_str()
            .expect("a UTF-8 path"),
        "GPT-6.3-Mini",
        "low",
        json!({}),
        json!([]),
    );
    let tree = tree_of(
        &server.request(
            json!("seven"),
            "resources/read",
            read_params(&linked_worktree),
        ),
        json!("seven"),
    );
    assert_eq!(
        groups(&tree, 0),
        [["GPT-6.3-Mini"], ["Low"], ["Tower"], ["fix-login"]]
    );
    assert_eq!(groups(&tree, 1), [["ctx —"], ["—"], ["—"]]);

    assert_eq!(
        server.request(
            json!(8),
            "tools/call",
            json!({"name": "statusline", "arguments": {}})
        ),
        result(
            json!(8),
            json!({"content": [{
                "type": "text",
                "text": "Babylon's statusline is shown in the Codex footer. This tool does nothing else."
            }]})
        )
    );
    assert_eq!(
        server.request(json!(9), "prompts/list", json!({})),
        error(json!(9), -32601, "Method not found")
    );

    let (status, rest, stderr) = server.close();
    assert_eq!(status, Some(0));
    assert!(rest.is_empty(), "{rest:?}");
    assert_eq!(stderr, "");
}

/// The real clock, in whole seconds since 1970.
fn seconds_now() -> i64 {
    let since_1970 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is after 1970");
    i64::try_from(since_1970.as_secs()).expect("the seconds fit")
}

/// The part of a quota group after its time left: ` · ` and the local
/// reset time. The time left depends on when the test runs; this does not.
fn reset_time(group: &[String]) -> String {
    let text = group.concat();
    match text.split_once(" · ") {
        Some((_, reset_time)) => reset_time.to_owned(),
        None => panic!("{text:?} has no reset time"),
    }
}

#[test]
fn each_read_renders_at_the_real_time_of_that_read_in_the_tz_timezone() {
    // 2100-01-01 00:00 UTC, a Friday, is 08:00 in Singapore, which keeps no
    // daylight saving time. Far enough ahead never to have passed.
    let far_future = 4_102_444_800_i64;
    // Two seconds from now by the real clock: ahead at the first read,
    // passed by the second.
    let soon = seconds_now() + 2;
    let quotas = snapshot(
        "/",
        "GPT-6.3-Astra",
        "high",
        json!({}),
        json!([{
            "limit_id": "codex",
            "limit_name": "codex",
            "primary_limit": {"used_percent": 18.0, "window_minutes": 300, "resets_at": far_future},
            "secondary_limit": {"used_percent": 43.0, "window_minutes": 10080, "resets_at": soon}
        }]),
    );
    let mut server = Server::start_in("Asia/Singapore");

    let tree = tree_of(
        &server.request(json!(1), "resources/read", read_params(&quotas)),
        json!(1),
    );
    let line_2 = groups(&tree, 1);
    assert_eq!(line_2.len(), 3, "{line_2:?}");
    assert!(line_2[1][0].starts_with("82% "), "{line_2:?}");
    assert_eq!(reset_time(&line_2[1]), "Fri 08:00");
    // Not yet passed: 57% left, then a time left and a reset time.
    assert!(line_2[2][0].starts_with("57% "), "{line_2:?}");
    assert!(!reset_time(&line_2[2]).is_empty(), "{line_2:?}");

    // Wait until the seven-day reset time is in the past by the real clock.
    while seconds_now() <= soon {
        thread::sleep(Duration::from_millis(100));
    }
    let tree = tree_of(
        &server.request(json!(2), "resources/read", read_params(&quotas)),
        json!(2),
    );
    let line_2 = groups(&tree, 1);
    assert_eq!(reset_time(&line_2[1]), "Fri 08:00");
    // The same snapshot, read later: the seven-day quota is now stale.
    assert_eq!(line_2[2], ["—"]);

    let (status, rest, stderr) = server.close();
    assert_eq!(status, Some(0));
    assert!(rest.is_empty(), "{rest:?}");
    assert_eq!(stderr, "");
}

#[test]
fn bad_requests_get_json_rpc_errors_and_the_server_keeps_serving() {
    let mut server = Server::start();

    assert_eq!(
        server.ask("not json \u{1b}[31m"),
        error(Value::Null, -32700, "Parse error")
    );
    assert_eq!(
        server.ask("[1, 2]"),
        error(Value::Null, -32600, "Invalid request")
    );
    assert_eq!(
        server.ask(r#"{"jsonrpc":"2.0","id":3,"method":7}"#),
        error(json!(3), -32600, "Invalid request")
    );
    assert_eq!(
        server.request(json!(4), "resources/read", json!({"uri": "ui://elsewhere"})),
        error(json!(4), -32002, "Resource not found")
    );
    assert_eq!(
        server.request(json!(5), "tools/call", json!({"name": "other"})),
        error(json!(5), -32602, "Unknown tool")
    );

    // A read with no snapshot, or a snapshot that is not an object, still
    // gets a tree: the placeholders.
    for (id, params) in [
        (6, json!({"uri": URI})),
        (7, read_params(&json!("garbage"))),
    ] {
        let tree = tree_of(
            &server.request(json!(id), "resources/read", params),
            json!(id),
        );
        assert_eq!(groups(&tree, 0), [["—"]]);
        assert_eq!(groups(&tree, 1), [["ctx —"], ["—"], ["—"]]);
    }
    assert_eq!(
        server.request(json!(8), "ping", json!({})),
        result(json!(8), json!({}))
    );

    let (status, rest, stderr) = server.close();
    assert_eq!(status, Some(0));
    assert!(rest.is_empty(), "{rest:?}");
    assert_eq!(stderr, "");
}

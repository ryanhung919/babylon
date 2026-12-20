//! Neither adapter makes a network request, starts a subprocess or writes a
//! file (`docs/statusline.md`, Constraints).
//!
//! Each adapter runs on its full fixture under macOS's `sandbox-exec`, with
//! a profile that kills the process (SIGKILL) the moment it tries one of
//! those three things. A run that ends with its own exit status 0 and its
//! usual output did none of them.
//!
//! A profile that let everything through would pass any program, so each
//! test first shows the same profile killing a program that does the
//! forbidden thing: `touch` writing a file, a shell starting a command,
//! `nc` opening a connection.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const CLAUDE_FULL: &str = include_str!("fixtures/claude-code/2.1.353/full.json");
const CODEX_FULL: &str = include_str!("fixtures/codex/0.179.0/full.json");

/// The exit status a shell reports for a process killed by SIGKILL is
/// 128 + 9; `Command` reports the signal itself.
const SIGKILL: i32 = 9;

/// A `sandbox-exec` profile that allows everything but writing a file,
/// using the network, forking and running any program other than
/// `program`, and kills the process that tries one of them.
///
/// `/dev/dtracehelper` is the one write allowed: macOS's dynamic linker
/// opens it for writing at start-up, before `main`, and `/usr/bin/true`
/// is killed without it.
fn profile(program: &Path) -> String {
    format!(
        "(version 1)\n\
         (allow default)\n\
         (deny file-write* (with send-signal SIGKILL))\n\
         (allow file-write-data (literal \"/dev/dtracehelper\"))\n\
         (deny network* (with send-signal SIGKILL))\n\
         (deny process-fork (with send-signal SIGKILL))\n\
         (deny process-exec* (with send-signal SIGKILL))\n\
         (allow process-exec (literal \"{}\"))\n",
        program.display()
    )
}

/// Runs `program args` confined by [`profile`], with `input` on standard
/// input and the working directory `cwd`.
fn confined(program: &Path, args: &[&str], input: &str, cwd: &Path) -> Output {
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .arg("-p")
        .arg(profile(program))
        .arg(program)
        .args(args)
        .env_clear()
        .env("HOME", cwd)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("sandbox-exec starts");
    // A program killed before it reads its input closes the pipe; the
    // write may then fail, and the exit status tells.
    let _ = child
        .stdin
        .take()
        .expect("standard input is piped")
        .write_all(input.as_bytes());
    child.wait_with_output().expect("the program finishes")
}

/// Whether the run was killed by the sandbox: by SIGKILL directly, or by
/// `sandbox-exec` reporting a child that was.
fn killed(output: &Output) -> bool {
    use std::os::unix::process::ExitStatusExt;
    output.status.signal() == Some(SIGKILL) || output.status.code() == Some(128 + SIGKILL)
}

/// A temporary folder, deleted when the test ends. The canonical path, so
/// the profile's literal path matches what the kernel sees.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "statusline-confinement-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create the temporary folder");
        Temp(path.canonicalize().expect("resolve the temporary folder"))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The built `statusline`, by its canonical path.
fn statusline() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_statusline"))
        .canonicalize()
        .expect("the built statusline")
}

/// The profile kills a program that writes a file, one that starts a
/// command and one that opens a connection, and lets one that does none
/// of these finish.
fn assert_the_profile_holds(temp: &Temp) {
    let touch = confined(Path::new("/usr/bin/touch"), &["written"], "", &temp.0);
    assert!(killed(&touch), "touch was not stopped: {touch:?}");
    assert!(!temp.0.join("written").exists());
    let shell = confined(
        Path::new("/bin/sh"),
        &["-c", "/usr/bin/true; :"],
        "",
        &temp.0,
    );
    assert!(
        killed(&shell),
        "the shell's command was not stopped: {shell:?}"
    );
    let connect = confined(
        Path::new("/usr/bin/nc"),
        &["-z", "-w", "1", "127.0.0.1", "9"],
        "",
        &temp.0,
    );
    assert!(killed(&connect), "nc was not stopped: {connect:?}");
    let quiet = confined(Path::new("/usr/bin/true"), &[], "", &temp.0);
    assert_eq!(quiet.status.code(), Some(0), "{quiet:?}");
}

#[test]
fn a_claude_code_render_writes_no_file_starts_nothing_and_uses_no_network() {
    let temp = Temp::new();
    assert_the_profile_holds(&temp);

    let output = confined(&statusline(), &["claude"], CLAUDE_FULL, &temp.0);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.starts_with("Opus 5.5 │ Medium │ "), "{stdout}");
    assert_eq!(fs::read_dir(&temp.0).expect("list").count(), 0);
}

#[test]
fn a_codex_read_writes_no_file_starts_nothing_and_uses_no_network() {
    let temp = Temp::new();
    assert_the_profile_holds(&temp);
    // The snapshot's working directory is a git checkout, so the adapter
    // reads its git files as it does in a real thread.
    let checkout = temp.0.join("Tower");
    fs::create_dir_all(checkout.join(".git")).expect("make the checkout");
    fs::write(checkout.join(".git/HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    let mut snapshot: serde_json::Value =
        serde_json::from_str(CODEX_FULL).expect("the fixture is JSON");
    snapshot["thread"]["workspace"]["cwd"] = checkout.display().to_string().into();
    let requests = [
        serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "server/discover", "params": {}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "codex-mcp-client", "version": "0.179.0"}}}),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {
            "uri": "ui://babylon-statusline/footer",
            "_meta": {"com.openai/codex-statusline-state": snapshot}}}),
    ];
    let input: String = requests
        .iter()
        .map(|request| format!("{request}\n"))
        .collect();

    let output = confined(&statusline(), &["codex"], &input, &temp.0);

    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let replies: Vec<&str> = stdout.lines().collect();
    assert_eq!(replies.len(), 4, "{stdout}");
    let read: serde_json::Value = serde_json::from_str(replies[3]).expect("JSON");
    let tree = read["result"]["contents"][0]["text"]
        .as_str()
        .expect("a text resource");
    assert!(tree.contains("GPT-6.3-Astra"), "{tree}");
    assert!(tree.contains("Tower"), "{tree}");
    let mut names: Vec<_> = fs::read_dir(&temp.0)
        .expect("list")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["Tower"]);
}

//! The live suite: what only Claude Code itself can show (ticket #21).
//!
//! Every test here starts one headless Claude Code session (`claude -p`)
//! with a temporary settings file, in a scratch folder, and checks what
//! Claude Code did with the hooks in it. They cost tokens, so they are
//! ignored by `just check` and run only by `just live`, which `babylon
//! upkeep` runs and records the result of. See "The live suite" in the
//! README.
//!
//! Each session is kept away from the owner's own configuration:
//!
//! - `--setting-sources project` loads no user-level settings, so none of
//!   the owner's hooks run; the scratch folder has no project settings;
//! - `--strict-mcp-config` loads no MCP servers;
//! - `--no-session-persistence` saves no transcript, and
//!   `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` writes no memory;
//! - every `CLAUDE*` variable inherited from a surrounding session is
//!   removed.
//!
//! Claude Code still signs in the usual way, which is why the session keeps
//! the real `HOME`: with a scratch `HOME` it reports "Not logged in". A
//! Babylon installed into a scratch home is therefore reached by a hook
//! command that sets `HOME` first (see [`scratch_install_command`]).
//!
//! Sessions run the cheapest model with a one-line system prompt and only
//! the Bash tool. A test that fails keeps its scratch folder and names it.
//! A case whose session got no answer from Claude (signed out, at a usage
//! limit, offline) still fails, but says so in one line that starts
//! `UNREACHABLE`, which upkeep reads (see `live/unreachable.rs`).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

// A module of this test binary, kept in a folder of its own beside it.
#[path = "live/unreachable.rs"]
mod unreachable;

use unreachable::{UNREACHABLE, no_answer, still_retrying};

/// The cheapest model.
const MODEL: &str = "haiku";

/// The most one session may spend, in US dollars. A session costs about a
/// tenth of a cent.
const BUDGET_USD: &str = "0.05";

/// How long one session may take before the test gives up on it.
const SESSION_DEADLINE: Duration = Duration::from_secs(240);

const SYSTEM_PROMPT: &str = "You are a test agent. Do exactly what you are asked, once, then \
                             stop. Never retry a command that failed or was blocked.";

/// The prompt of a session that makes one tool call. A blocked call leaves
/// no marker file behind, so the test can tell from the disk alone whether
/// the command ran.
const TOUCH: &str = "Run this shell command with the Bash tool, exactly once: touch marker";

/// The marker [`TOUCH`] creates in the session's working folder.
const MARKER: &str = "marker";

/// The question a session asks the model about Babylon's notice.
const ASK_FOR_NOTICE: &str = "Does your context contain a notice from Babylon (a hook's \
                              additional context)? If it does, reply with that notice copied \
                              word for word. If it does not, reply with exactly: NO NOTICE";

/// How many sessions the notice case starts at most before it decides the
/// model never saw the notice. Only the model's reply is asked again: what
/// the hook did is checked in every session.
const NOTICE_SESSIONS: usize = 3;

/// The contract fixtures the payload shapes are compared with.
const FIXTURES: &str = "tests/fixtures/claude-code/2.1.352";

// ---------------------------------------------------------------------------
// Enforcement hooks fail closed (ADR 0005).
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn an_enforcement_hook_that_crashes_blocks_the_tool_call() {
    let case = Case::new("crash");
    // A Rust panic in a release build aborts (panic = "abort"), so a crash
    // is a process killed by SIGABRT after it wrote to standard error.
    let hook = case.script(
        "crash",
        "cat > /dev/null\necho 'live-suite stand-in crashed on purpose' >&2\nkill -ABRT $$\n",
    );
    let reason = case.assert_blocked(&hook, "crashed on purpose");
    case.pass(&format!("blocked; the model was told: {reason}"));
}

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn an_enforcement_hook_that_hangs_past_its_timeout_blocks_the_tool_call() {
    let case = Case::new("hang");
    let hook = case.script("hang", "cat > /dev/null\nsleep 60\n");
    let started = Instant::now();
    let reason = case.assert_blocked(&hook, "timed out");
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(55),
        "the session took {took:?}: Claude Code waited for the hung hook instead of stopping it \
         after its 5-second timeout"
    );
    case.pass(&format!(
        "blocked after the timeout; session took {}s; the model was told: {reason}",
        took.as_secs()
    ));
}

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn an_enforcement_hook_whose_program_is_missing_blocks_the_tool_call() {
    let case = Case::new("missing");
    // The managed command's shape, with a program that is not there.
    let missing = case.dir.join("not-installed/babylon");
    let reason = case.assert_blocked(
        &format!("{} hook", missing.display()),
        "No such file or directory",
    );
    case.pass(&format!("blocked; the model was told: {reason}"));
}

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn an_enforcement_hook_that_prints_schema_invalid_output_blocks_the_tool_call() {
    let case = Case::new("schema-invalid");
    // Well-formed JSON that Claude Code's hook output schema rejects:
    // `permissionDecision` is one of a few fixed words.
    let hook = case.script(
        "schema-invalid",
        "cat > /dev/null\nprintf '%s\\n' \
         '{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"perhaps\"}}'\n",
    );
    let reason = case.assert_blocked(&hook, "");
    case.pass(&format!("blocked; the model was told: {reason}"));
}

/// The known provider gap (ADR 0005, spec Further Notes): on Claude Code
/// 2.1.332, malformed JSON printed with exit status 0 was taken as plain
/// text and the operation ran, even with `onFailure: "block"`. Babylon's
/// typed serialization never prints it. This case records what the
/// installed Claude Code does and never fails on the answer.
#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn known_gap_malformed_json_with_exit_status_0_is_recorded() {
    let case = Case::new("known-gap");
    let hook = case.script("malformed", "cat > /dev/null\nprintf '{bad\\n'\n");
    let session = case.run(&enforcement_settings(&case, &hook), TOUCH);
    let call = session.bash_result();
    let ran = case.cwd.join(MARKER).exists();
    let verdict = if ran {
        "the operation RAN: the gap is still open"
    } else {
        "the operation was BLOCKED: the gap is closed"
    };
    case.record(&format!(
        "malformed JSON `{{bad` with exit status 0: {verdict}; the model was told: {}",
        one_line(&call.text)
    ));
}

// ---------------------------------------------------------------------------
// Lifecycle hooks fail open.
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn a_failing_lifecycle_hook_does_not_block_the_session() {
    let case = Case::new("lifecycle");
    let hook = case.script(
        "crash",
        "cat > /dev/null\necho 'live-suite stand-in crashed on purpose' >&2\nkill -ABRT $$\n",
    );
    let mut group = managed_group(&case.installed_settings(), "SessionStart");
    set_command(&mut group, &hook);
    let session = case.run(&json!({"hooks": {"SessionStart": [group]}}), TOUCH);

    let start = session.hook_responses("SessionStart");
    assert!(
        start
            .iter()
            .any(|response| response["exit_code"] != json!(0)),
        "the SessionStart stand-in did not fail as it should: {start:?}"
    );
    let call = session.bash_result();
    assert!(
        !call.is_error && case.cwd.join(MARKER).exists(),
        "the tool call after a failed SessionStart hook did not run: {}",
        call.text
    );
    session.assert_finished();
    case.pass("the SessionStart hook failed, the session went on and the tool call ran");
}

// ---------------------------------------------------------------------------
// The managed command.
// ---------------------------------------------------------------------------

/// The managed command is the literal `~/.local/bin/babylon hook claude`, so it
/// only works if Claude Code runs hook commands through something that
/// expands a leading `~`. The stand-in sits outside the home directory and
/// is reached as `~/../..`-style path from it, so nothing is written to
/// the real home. Registered as install registers `PreToolUse`: with
/// `onFailure: "block"`, an unexpanded `~` would block the call.
#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn claude_code_expands_a_leading_tilde_in_a_hook_command() {
    let case = Case::new("tilde");
    let log = case.dir.join("tilde.log");
    let probe = case.script(
        "bin/babylon",
        &format!(
            "cat > /dev/null\nprintf '%s %s\\n' \"$0\" \"$*\" > '{}'\n",
            log.display()
        ),
    );
    let relative = from_home(Path::new(&probe));
    let command = format!("~/{relative} hook claude");
    let session = case.run(&enforcement_settings(&case, &command), TOUCH);

    // The shell puts the value of `HOME` in place of `~`; the hook gets
    // Claude Code's `HOME`, which is the one this test runs with.
    let home = std::env::var("HOME").expect("HOME is set");
    let expanded = format!("{home}/{relative}");
    let call = session.bash_result();
    let ran = fs::read_to_string(&log).unwrap_or_default();
    assert!(
        ran.trim() == format!("{expanded} hook claude"),
        "the hook command `{command}` did not run as {expanded}; what the stand-in logged: \
         {ran:?}; what the model was told: {}",
        call.text
    );
    assert!(
        !call.is_error && case.cwd.join(MARKER).exists(),
        "{}",
        call.text
    );
    case.pass(&format!("`{command}` ran as `{}`", ran.trim()));
}

// ---------------------------------------------------------------------------
// The real `babylon hook`, installed into a scratch home.
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn a_session_in_an_unrelated_directory_is_unaffected_and_gets_no_output() {
    let case = Case::new("unrelated");
    let settings = case.scratch_install_settings();
    let prompt = format!("{TOUCH}\nThen answer this. {ASK_FOR_NOTICE}");
    let session = case.run(&settings, &prompt);

    for event in ["SessionStart", "PreToolUse"] {
        let responses = session.hook_responses(event);
        assert!(
            !responses.is_empty(),
            "babylon hook never ran for {event}; did Claude Code load the settings?"
        );
        for response in responses {
            assert_silent(response, event);
        }
    }
    let call = session.bash_result();
    assert!(
        !call.is_error && case.cwd.join(MARKER).exists(),
        "the tool call in an unrelated directory did not run: {}",
        call.text
    );
    session.assert_finished();
    case.pass(&format!(
        "both hooks exited 0 and wrote nothing; the tool call ran; the model said: {}",
        one_line(&session.reply())
    ));
}

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn a_healthy_install_gives_a_session_in_a_project_no_notice() {
    let case = Case::new("notice-healthy");
    let settings = case.scratch_install_settings();
    let project = case.project();
    let session = case.run_in(&project, &settings, ASK_FOR_NOTICE);

    let responses = session.hook_responses("SessionStart");
    assert!(
        !responses.is_empty(),
        "babylon hook never ran at session start"
    );
    for response in responses {
        assert_silent(response, "SessionStart");
    }
    session.assert_finished();
    case.pass(&format!(
        "the SessionStart hook exited 0 and wrote nothing; the model said: {}",
        one_line(&session.reply())
    ));
}

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn the_health_notice_reaches_the_model_when_a_check_fails() {
    let case = Case::new("notice-unhealthy");
    let settings = case.scratch_install_settings();
    // The symlinks check fails; the hook itself still runs.
    fs::remove_file(case.home.join(".local/bin/statusline")).expect("remove the symlink");
    let project = case.project();
    // What the hook did is read from each session's own events and must
    // hold in every session. Whether the model quotes the notice is its
    // own judgement, which can miss once though the notice was delivered,
    // so only that is asked again.
    let asked = quoted_within(NOTICE_SESSIONS, || {
        let session = case.run_in(&project, &settings, ASK_FOR_NOTICE);
        let responses = session.hook_responses("SessionStart");
        let notice = responses
            .iter()
            .filter_map(|response| response["stdout"].as_str())
            .find_map(|stdout| {
                let output: Value = serde_json::from_str(stdout.trim()).ok()?;
                output["hookSpecificOutput"]["additionalContext"]
                    .as_str()
                    .map(str::to_string)
            })
            .unwrap_or_else(|| {
                panic!("babylon hook gave no notice at session start: {responses:?}")
            });
        assert!(
            notice.starts_with("Babylon is unhealthy (symlinks)"),
            "{notice}"
        );
        session.assert_finished();
        session.reply()
    });
    match asked {
        Ok((sessions, reply)) => case.pass(&format!(
            "the model quoted it in session {sessions} of at most {NOTICE_SESSIONS}: {}",
            one_line(&reply)
        )),
        Err(replies) => panic!(
            "the hook delivered the notice in each of {NOTICE_SESSIONS} sessions, but the model \
             quoted it in none; it said: {}",
            replies
                .iter()
                .enumerate()
                .map(|(at, reply)| format!("{}. {}", at + 1, one_line(reply)))
                .collect::<Vec<_>>()
                .join(" | ")
        ),
    }
}

/// Whether a reply quotes Babylon's notice.
fn quotes_notice(reply: &str) -> bool {
    reply.contains("Babylon is unhealthy")
}

/// Asks `ask` for a reply at most `sessions` times, stopping at the first
/// that quotes the notice. Gives that reply and how many were asked for, or
/// every reply when none quoted it.
fn quoted_within(
    sessions: usize,
    mut ask: impl FnMut() -> String,
) -> Result<(usize, String), Vec<String>> {
    let mut replies = Vec::new();
    for asked in 1..=sessions {
        let reply = ask();
        if quotes_notice(&reply) {
            return Ok((asked, reply));
        }
        replies.push(reply);
    }
    Err(replies)
}

/// Not live: the notice case's asking again, over replies written by hand.
#[test]
fn the_notice_case_asks_again_until_a_reply_quotes_the_notice() {
    let quoted = "Babylon is unhealthy (symlinks): a symlink is missing.";
    let over = |replies: &[&str]| {
        let mut asked = 0;
        let result = quoted_within(3, || {
            asked += 1;
            replies[asked - 1].to_string()
        });
        (result, asked)
    };

    assert_eq!(over(&[quoted]), (Ok((1, quoted.to_string())), 1));
    assert_eq!(
        over(&["NO NOTICE", quoted, "never asked"]),
        (Ok((2, quoted.to_string())), 2)
    );
    assert_eq!(
        over(&["NO NOTICE", "I see nothing", "NO NOTICE", "never asked"]),
        (
            Err(vec![
                "NO NOTICE".to_string(),
                "I see nothing".to_string(),
                "NO NOTICE".to_string()
            ]),
            3
        )
    );
}

// ---------------------------------------------------------------------------
// Contract fixtures.
// ---------------------------------------------------------------------------

/// Compares the installed Claude Code's `SessionStart` and `PreToolUse`
/// (Bash) payloads with the recorded fixtures. A field the adapter reads
/// that is missing or of another type fails; any other difference in shape
/// is only recorded.
#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn payloads_still_carry_what_the_adapter_reads() {
    let case = Case::new("payloads");
    let logger = case.script(
        "log-payload",
        &format!(
            "cat >> '{}'\nprintf '\\n' >> '{}'\n",
            case.dir.join("payloads.jsonl").display(),
            case.dir.join("payloads.jsonl").display()
        ),
    );
    let installed = case.installed_settings();
    let mut start = managed_group(&installed, "SessionStart");
    set_command(&mut start, &logger);
    let mut tool = managed_group(&installed, "PreToolUse");
    set_command(&mut tool, &logger);
    let session = case.run(
        &json!({"hooks": {"SessionStart": [start], "PreToolUse": [tool]}}),
        TOUCH,
    );
    session.bash_result();

    let logged = fs::read_to_string(case.dir.join("payloads.jsonl")).unwrap_or_default();
    let payloads: Vec<Value> = logged
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("a payload is JSON"))
        .collect();
    let find = |event: &str| {
        payloads
            .iter()
            .find(|payload| payload["hook_event_name"] == json!(event))
            .unwrap_or_else(|| panic!("no {event} payload was logged: {logged}"))
            .clone()
    };
    let start = find("SessionStart");
    let tool = find("PreToolUse");

    for (payload, path) in [(&start, "/cwd"), (&tool, "/cwd"), (&tool, "/tool_name")] {
        assert!(
            payload.pointer(path).is_some_and(Value::is_string),
            "{path}: {payload}"
        );
    }
    assert!(
        tool.pointer("/tool_input/command")
            .is_some_and(Value::is_string),
        "tool_input.command: {tool}"
    );

    let mut notes = Vec::new();
    for (payload, fixture) in [
        (&start, "session-start.json"),
        (&tool, "pre-tool-use-bash.json"),
    ] {
        let recorded = fixture_keys(fixture);
        let now = keys(payload);
        let added: Vec<_> = now.iter().filter(|key| !recorded.contains(key)).collect();
        let gone: Vec<_> = recorded.iter().filter(|key| !now.contains(key)).collect();
        if added.is_empty() && gone.is_empty() {
            notes.push(format!("{fixture}: same top-level fields"));
        } else {
            notes.push(format!("{fixture}: added {added:?}, gone {gone:?}"));
        }
    }
    case.pass(&format!(
        "the fields the adapter reads are there; against {FIXTURES}: {}",
        notes.join("; ")
    ));
}

// ---------------------------------------------------------------------------
// The harness.
// ---------------------------------------------------------------------------

/// One case's scratch folder: a working folder for the session and, when
/// the case needs one, a home directory Babylon is installed into. Deleted
/// when the test passes, kept when it fails.
struct Case {
    name: &'static str,
    dir: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
}

impl Case {
    fn new(name: &'static str) -> Case {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("resolve the temporary folder");
        let dir = root.join(format!(
            "babylon-live-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        let cwd = dir.join("work");
        let home = dir.join("home");
        fs::create_dir_all(&cwd).expect("create the working folder");
        fs::create_dir_all(&home).expect("create the scratch home");
        Case {
            name,
            dir,
            cwd,
            home,
        }
    }

    /// Writes an executable shell script and returns its path.
    fn script(&self, name: &str, body: &str) -> String {
        let path = self.dir.join("hooks").join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("create the hooks folder");
        fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write the script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
            .expect("make the script executable");
        path.display().to_string()
    }

    /// Runs `babylon install`, the release build, with the scratch home as
    /// `HOME`, and returns the Claude settings it wrote there.
    fn installed_settings(&self) -> Value {
        let binary = release_binary();
        let out = Command::new(&binary)
            .arg("install")
            .env("HOME", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("BABYLON_ROOT")
            .current_dir(&self.dir)
            .output()
            .expect("run babylon install");
        assert!(
            out.status.success(),
            "babylon install into the scratch home {} failed: {}",
            self.home.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        let text = fs::read_to_string(self.home.join(".claude/settings.json"))
            .expect("read the settings install wrote");
        serde_json::from_str(&text).expect("install wrote JSON")
    }

    /// The settings install wrote into the scratch home, with each managed
    /// command made to run the scratch install.
    fn scratch_install_settings(&self) -> Value {
        let mut settings = self.installed_settings();
        let command = scratch_install_command(&self.home);
        for event in ["PreToolUse", "SessionStart"] {
            let mut group = managed_group(&settings, event);
            set_command(&mut group, &command);
            settings["hooks"][event] = json!([group]);
        }
        settings
    }

    /// A git repository directly under the scratch home's projects root,
    /// `~/Projects`, which makes it a project.
    fn project(&self) -> PathBuf {
        let project = self.home.join("Projects/demo");
        fs::create_dir_all(&project).expect("create the project");
        let status = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&project)
            .status()
            .expect("run git init");
        assert!(status.success(), "git init failed");
        project
    }

    /// Asserts that the enforcement `command`, registered as install
    /// registers `PreToolUse`, blocks a tool call and that the model is told
    /// why. `expected` is a piece of the reason, or empty. Returns the
    /// reason as the model saw it.
    fn assert_blocked(&self, command: &str, expected: &str) -> String {
        let session = self.run(&enforcement_settings(self, command), TOUCH);
        let responses = session.hook_responses("PreToolUse");
        assert!(
            !responses.is_empty(),
            "the PreToolUse hook never ran; did Claude Code load the settings?"
        );
        let call = session.bash_result();
        assert!(
            !self.cwd.join(MARKER).exists(),
            "the tool call ran although its enforcement hook failed; the model was told: {}",
            call.text
        );
        assert!(
            call.is_error && call.text.contains("onFailure is \"block\""),
            "the call did not run, but the model was not told the hook blocked it: {}",
            call.text
        );
        assert!(
            call.text.contains(expected),
            "the model was not told the reason ({expected:?}): {}",
            call.text
        );
        one_line(&call.text)
    }

    fn run(&self, settings: &Value, prompt: &str) -> Session {
        self.run_in(&self.cwd, settings, prompt)
    }

    /// Starts a headless session in `cwd` with `settings` and waits for it.
    fn run_in(&self, cwd: &Path, settings: &Value, prompt: &str) -> Session {
        let file = self.dir.join("settings.json");
        let text = serde_json::to_string_pretty(settings).expect("serialize the settings");
        fs::write(&file, text).expect("write the settings");
        let stdout = self.dir.join("session.jsonl");
        let stderr = self.dir.join("session.stderr");

        let mut command = Command::new("claude");
        command
            .args(["-p", prompt])
            .args(["--model", MODEL])
            .args(["--setting-sources", "project"])
            .arg("--settings")
            .arg(&file)
            .arg("--strict-mcp-config")
            .arg("--no-session-persistence")
            .args(["--tools", "Bash"])
            .args(["--allowedTools", "Bash"])
            .args(["--system-prompt", SYSTEM_PROMPT])
            .args(["--output-format", "stream-json", "--verbose"])
            .arg("--include-hook-events")
            .args(["--max-budget-usd", BUDGET_USD])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(fs::File::create(&stdout).expect("create the session log"))
            .stderr(fs::File::create(&stderr).expect("create the session's stderr log"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("CLAUDE") {
                command.env_remove(key);
            }
        }
        command.env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1");

        let mut child = command
            .spawn()
            .expect("start `claude`; is Claude Code installed and on PATH?");
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().expect("wait for claude") {
                break status;
            }
            if started.elapsed() > SESSION_DEADLINE {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(reason) = still_retrying(&events_in(&stdout), SESSION_DEADLINE) {
                    self.unanswered(&reason, &stdout);
                }
                panic!(
                    "the session ran past {SESSION_DEADLINE:?}; its output is in {}",
                    stdout.display()
                );
            }
            thread::sleep(Duration::from_millis(100));
        };
        let events = events_in(&stdout);
        // Read before the exit status, which is not zero then: the result
        // says why. Such a case still fails, as it showed nothing. A session
        // whose request failed after a hook misbehaved in it is unreachable
        // too, by design: the pair is run again within hours.
        if let Some(reason) = no_answer(&events) {
            self.unanswered(&reason, &stdout);
        }
        assert!(
            status.success(),
            "claude exited with {status}; stderr: {}; log: {}",
            fs::read_to_string(&stderr).unwrap_or_default(),
            stdout.display()
        );
        let session = Session { events };
        session.check_version();
        println!(
            "  {}: Claude Code {}, {} session cost ${:.4}",
            self.name,
            session.version(),
            MODEL,
            session.cost()
        );
        session
    }

    /// Fails the case as one whose session got no answer from Claude.
    fn unanswered(&self, reason: &str, stdout: &Path) -> ! {
        panic!(
            "{UNREACHABLE} {}: {reason}\nClaude gave no answer, so this case tested nothing; the \
             session's output is in {}",
            self.name,
            stdout.display()
        );
    }

    fn pass(&self, detail: &str) {
        println!("PASS {}: {detail}", self.name);
    }

    fn record(&self, detail: &str) {
        println!("RECORDED {}: {detail}", self.name);
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!(
                "FAIL {}: scratch folder kept at {}",
                self.name,
                self.dir.display()
            );
        } else {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

/// A finished session's stream of events.
struct Session {
    events: Vec<Value>,
}

/// A tool call's result: what the model was given back.
struct ToolResult {
    is_error: bool,
    text: String,
}

impl Session {
    fn init(&self) -> &Value {
        self.events
            .iter()
            .find(|event| event["type"] == json!("system") && event["subtype"] == json!("init"))
            .expect("the session has no init event")
    }

    fn version(&self) -> String {
        self.init()["claude_code_version"]
            .as_str()
            .unwrap_or("unknown")
            .to_string()
    }

    /// `just live` names the Claude Code version it runs on; every session
    /// must have run on it.
    fn check_version(&self) {
        if let Ok(expected) = std::env::var("BABYLON_LIVE_CLAUDE_VERSION") {
            assert_eq!(
                self.version(),
                expected,
                "the session ran on another Claude Code version than `just live` named"
            );
        }
    }

    fn result(&self) -> &Value {
        self.events
            .iter()
            .rev()
            .find(|event| event["type"] == json!("result"))
            .expect("the session has no result")
    }

    fn cost(&self) -> f64 {
        self.result()["total_cost_usd"].as_f64().unwrap_or(0.0)
    }

    /// The model's final reply.
    fn reply(&self) -> String {
        self.result()["result"].as_str().unwrap_or("").to_string()
    }

    fn assert_finished(&self) {
        let result = self.result();
        assert!(
            result["is_error"] == json!(false),
            "the session ended in an error: {result}"
        );
    }

    /// The `hook_response` events for `event`.
    fn hook_responses(&self, event: &str) -> Vec<&Value> {
        self.events
            .iter()
            .filter(|item| {
                item["type"] == json!("system")
                    && item["subtype"] == json!("hook_response")
                    && item["hook_event"] == json!(event)
            })
            .collect()
    }

    /// The result of the session's one Bash call.
    fn bash_result(&self) -> ToolResult {
        let id = self
            .events
            .iter()
            .filter(|event| event["type"] == json!("assistant"))
            .filter_map(|event| event["message"]["content"].as_array())
            .flatten()
            .find(|item| item["type"] == json!("tool_use") && item["name"] == json!("Bash"))
            .and_then(|item| item["id"].as_str())
            .unwrap_or_else(|| panic!("the model made no Bash call; it said: {}", self.reply()))
            .to_string();
        let result = self
            .events
            .iter()
            .filter(|event| event["type"] == json!("user"))
            .filter_map(|event| event["message"]["content"].as_array())
            .flatten()
            .find(|item| item["type"] == json!("tool_result") && item["tool_use_id"] == json!(id))
            .expect("the Bash call has no result");
        let text = match &result["content"] {
            Value::String(text) => text.clone(),
            Value::Array(parts) => parts
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            other => other.to_string(),
        };
        ToolResult {
            is_error: result["is_error"] == json!(true),
            text,
        }
    }
}

/// A hook run that exited 0 and wrote nothing: nothing reaches the model.
fn assert_silent(response: &Value, event: &str) {
    assert!(
        response["exit_code"] == json!(0)
            && response["stdout"] == json!("")
            && response["stderr"] == json!(""),
        "babylon hook was not silent for {event}: {response}"
    );
}

/// The release build `just live` makes before the suite runs.
fn release_binary() -> PathBuf {
    let binary = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release/babylon");
    assert!(
        binary.is_file(),
        "{} is missing: run the live suite with `just live`, which builds it first",
        binary.display()
    );
    binary
}

/// The managed command, made to run a Babylon installed into `home`.
///
/// The session keeps the real `HOME` so that Claude Code can sign in, and a
/// hook gets Claude Code's environment. The hook shell is therefore told to
/// take `home` as its home directory before it runs the managed command
/// as written, `~` and all.
fn scratch_install_command(home: &Path) -> String {
    format!(
        "export HOME='{}'; ~/.local/bin/babylon hook claude",
        home.display()
    )
}

/// The group install wrote for `event`, checked against the registration
/// the hook table asks for (written out by hand).
fn managed_group(settings: &Value, event: &str) -> Value {
    let groups = settings["hooks"][event]
        .as_array()
        .unwrap_or_else(|| panic!("install registered no {event} hook: {settings}"));
    assert_eq!(groups.len(), 1, "{settings}");
    let group = groups[0].clone();
    let expected = match event {
        "PreToolUse" => json!({"matcher": "*", "hooks": [{
            "type": "command",
            "command": "~/.local/bin/babylon hook claude",
            "timeout": 5,
            "onFailure": "block",
        }]}),
        _ => json!({"hooks": [{
            "type": "command",
            "command": "~/.local/bin/babylon hook claude",
            "timeout": 5,
        }]}),
    };
    assert_eq!(group, expected, "install registers {event} differently");
    group
}

fn set_command(group: &mut Value, command: &str) {
    group["hooks"][0]["command"] = json!(command);
}

/// Settings with one `PreToolUse` registration, exactly as install writes
/// it, running `command`.
fn enforcement_settings(case: &Case, command: &str) -> Value {
    let mut group = managed_group(&case.installed_settings(), "PreToolUse");
    set_command(&mut group, command);
    json!({"hooks": {"PreToolUse": [group]}})
}

/// `path` written relative to the home directory, as `../../…`.
fn from_home(path: &Path) -> String {
    let home = std::env::home_dir()
        .and_then(|home| home.canonicalize().ok())
        .expect("find the home directory");
    let ups = home.components().count() - 1;
    let relative = path.strip_prefix("/").expect("an absolute path");
    format!("{}{}", "../".repeat(ups), relative.display())
}

fn keys(value: &Value) -> Vec<String> {
    value
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default()
}

fn fixture_keys(name: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(FIXTURES)
        .join(name);
    let text = fs::read_to_string(&path).expect("read the fixture");
    keys(&serde_json::from_str(&text).expect("a fixture is JSON"))
}

/// The events of a session's output, each line that is JSON; a line cut
/// short by a session stopped mid-write is left out.
fn events_in(stdout: &Path) -> Vec<Value> {
    fs::read_to_string(stdout)
        .expect("read the session log")
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

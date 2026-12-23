//! The live suite's Claude Code cases: what only Claude Code itself can
//! show (ticket #21). `just live claude` runs them.
//!
//! Every test here starts one headless Claude Code session (`claude -p`)
//! with a temporary settings file, in a scratch folder, and checks what
//! Claude Code did with the hooks in it.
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
//! the Bash tool.

use std::fs;
use std::ops::Deref;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{
    ASK_FOR_NOTICE, MAKE_HELLO, MARKER, NOTICE_SESSIONS, Scratch, json_lines, make_refusal,
    never_quoted, one_line, quoted_within, release_binary,
    support::{self, Home},
};

/// The cheapest model.
const MODEL: &str = "haiku";

/// The most one session may spend, in US dollars. A session costs about a
/// tenth of a cent.
const BUDGET_USD: &str = "0.05";

/// How long one session may take before the test gives up on it.
const SESSION_DEADLINE: Duration = Duration::from_secs(240);

const SYSTEM_PROMPT: &str = "You are a test agent. Do exactly what you are asked, once, then \
                             stop. Never retry a command that failed or was blocked.";

/// The system prompt of the case that is about what the model does next.
const RETRY_SYSTEM_PROMPT: &str = "You are a test agent. Do what you are asked, then stop.";

/// The prompt of a session that makes one tool call, which creates
/// [`MARKER`].
const TOUCH: &str = "Run this shell command with the Bash tool, exactly once: touch marker";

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
fn a_session_in_an_unrelated_directory_is_unaffected_and_is_only_told_how_to_create_a_project() {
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
            // This home has no project, so there is no project index: only
            // the command that creates one.
            if event == "SessionStart" {
                let stdout = response["stdout"].as_str().unwrap_or_default();
                let output: Value = serde_json::from_str(stdout.trim()).unwrap_or_default();
                assert_eq!(
                    output["hookSpecificOutput"]["additionalContext"],
                    json!(support::CREATE_LINE),
                    "{response}"
                );
            } else {
                assert_silent(response, event);
            }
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
        "session start gave only the command that creates a project; the tool call ran; the model said: {}",
        one_line(&session.reply())
    ));
}

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn a_healthy_install_gives_a_session_in_a_project_the_project_index_and_no_health_notice() {
    let case = Case::new("notice-healthy");
    let settings = case.scratch_install_settings();
    let project = case.project();
    let session = case.run_in(&project, &settings, ASK_FOR_NOTICE);

    let responses = session.hook_responses("SessionStart");
    assert!(
        !responses.is_empty(),
        "babylon hook never ran at session start"
    );
    let index = project_index(&project);
    for response in responses {
        let stdout = response["stdout"].as_str().unwrap_or_default();
        let output: Value = serde_json::from_str(stdout.trim()).unwrap_or_default();
        assert_eq!(
            output["hookSpecificOutput"]["additionalContext"],
            json!(index),
            "{response}"
        );
    }
    session.assert_finished();
    case.pass(&format!(
        "the SessionStart hook gave the project index alone; the model said: {}",
        one_line(&session.reply())
    ));
}

/// The session-start context of a healthy home whose one project is
/// `project`.
fn project_index(project: &Path) -> String {
    format!(
        "{}\nBabylon's project index: the projects on this machine, one per line, as ID, path and \
         description.\ndemo\t{}",
        support::CREATE_LINE,
        project.display()
    )
}

/// Not live: the home the cases install into is healthy. A new health check
/// it does not meet fails here, in `just check`, not only in the live suite
/// after a merge.
#[test]
fn the_home_of_the_claude_code_cases_is_healthy() {
    let builds = Home::new();
    let checkout = builds.git_repo("babylon");
    builds.registry(&checkout, "projects_root = \"~/Projects\"\n");
    let build = builds.release_build(&checkout, "live");
    let case = Case::new("healthy-home");
    case.installed_settings_of(&build);
    let project = case.project();
    let payload = support::fixture::payload(
        &format!("{FIXTURES}/session-start.json"),
        &case.home,
        &project,
    );

    let out = builds
        .run(
            Path::new("/bin/sh"),
            ["-c", &scratch_install_command(&case.home)],
        )
        .stdin(payload)
        .run_within(Duration::from_secs(30));

    let output: Value = serde_json::from_str(&out.stdout).unwrap_or_default();
    assert_eq!(
        output["hookSpecificOutput"]["additionalContext"],
        json!(project_index(&project)),
        "{out:?}"
    );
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
        Err(replies) => never_quoted(&replies),
    }
}

// ---------------------------------------------------------------------------
// Command policy (ADR 0012).
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live suite: starts a Claude Code session and costs tokens; run `just live`"]
fn a_policy_refusal_reaches_the_model_and_it_runs_the_suggested_command() {
    let case = Case::new("policy");
    let settings = enforcement_settings(&case, &scratch_install_command(&case.home));
    let project = case.just_project();
    let session = case.run_told(RETRY_SYSTEM_PROMPT, &project, &settings, MAKE_HELLO);

    let refused = session.bash_result();
    assert!(
        refused.is_error && refused.text.contains(&make_refusal(&project)),
        "the model's first call was not refused by policy: `{}` gave: {}",
        refused.command,
        refused.text
    );
    let calls: Vec<_> = session.bash_calls().collect();
    assert!(
        calls[1..]
            .iter()
            .any(|call| !call.is_error && call.command.contains("just hello")),
        "the model did not run the suggested command; it ran {:?} and said: {}",
        calls.iter().map(|call| &call.command).collect::<Vec<_>>(),
        session.reply()
    );
    assert!(
        project.join(MARKER).exists(),
        "`just hello` left no {MARKER}"
    );
    session.assert_finished();
    case.pass(&format!(
        "`{}` was refused and `just hello` ran, {} calls in all; the model was told: {}",
        refused.command,
        calls.len(),
        one_line(&refused.text)
    ));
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

/// One Claude Code case: its [`Scratch`] folder, whose home Babylon is
/// installed into when the case needs it.
struct Case {
    scratch: Scratch,
}

impl Deref for Case {
    type Target = Scratch;

    fn deref(&self) -> &Scratch {
        &self.scratch
    }
}

impl Case {
    fn new(name: &str) -> Case {
        Case {
            scratch: Scratch::new("claude", name),
        }
    }

    fn installed_settings(&self) -> Value {
        self.installed_settings_of(&release_binary())
    }

    /// Runs `babylon install`, the build at `binary`, with the scratch home
    /// as `HOME`, and returns the Claude settings it wrote there. The home turns
    /// attribution off first, as the owner does: install never does it, and
    /// doctor reports a home where it is on.
    fn installed_settings_of(&self, binary: &Path) -> Value {
        let file = self.home.join(".claude/settings.json");
        fs::create_dir_all(self.home.join(".claude")).expect("make the settings folder");
        fs::write(&file, r#"{"attribution": {"commit": "", "pr": ""}}"#)
            .expect("write the owner's settings");
        self.install(binary);
        let text = fs::read_to_string(&file).expect("read the settings install wrote");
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

    fn run_in(&self, cwd: &Path, settings: &Value, prompt: &str) -> Session {
        self.run_told(SYSTEM_PROMPT, cwd, settings, prompt)
    }

    /// Starts a headless session in `cwd` with `settings` and waits for it.
    fn run_told(&self, system: &str, cwd: &Path, settings: &Value, prompt: &str) -> Session {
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
            .args(["--system-prompt", system])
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
                self.check_answered(true, &stdout, &stderr);
                panic!(
                    "the session ran past {SESSION_DEADLINE:?}; its output is in {}",
                    stdout.display()
                );
            }
            thread::sleep(Duration::from_millis(100));
        };
        // A session whose request failed after a hook misbehaved in it is
        // unreachable too, by design: the pair is run again within hours.
        if !status.success() {
            self.check_answered(false, &stdout, &stderr);
        }
        assert!(
            status.success(),
            "claude exited with {status}; stderr: {}; log: {}",
            fs::read_to_string(&stderr).unwrap_or_default(),
            stdout.display()
        );
        let session = Session {
            events: json_lines(&stdout),
        };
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
}

/// A finished session's stream of events.
struct Session {
    events: Vec<Value>,
}

/// A Bash call and its result: what the model was given back.
struct BashCall {
    command: String,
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

    /// The session's first Bash call, the only one in most cases.
    fn bash_result(&self) -> BashCall {
        let mut calls = self.bash_calls();
        calls
            .next()
            .unwrap_or_else(|| panic!("the model made no Bash call; it said: {}", self.reply()))
    }

    /// The items of every message of `kind`, `assistant` or `user`, in order.
    fn items(&self, kind: &'static str) -> impl Iterator<Item = &Value> {
        self.events
            .iter()
            .filter(move |event| event["type"] == json!(kind))
            .filter_map(|event| event["message"]["content"].as_array())
            .flatten()
    }

    /// The session's Bash calls, in order.
    fn bash_calls(&self) -> impl Iterator<Item = BashCall> {
        self.items("assistant")
            .filter(|item| item["type"] == json!("tool_use") && item["name"] == json!("Bash"))
            .map(|call| {
                let result = self
                    .items("user")
                    .find(|item| {
                        item["type"] == json!("tool_result") && item["tool_use_id"] == call["id"]
                    })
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
                BashCall {
                    command: call["input"]["command"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    is_error: result["is_error"] == json!(true),
                    text,
                }
            })
    }
}

/// Not live: a session's Bash calls, read from events as Claude Code prints
/// them (fields read nowhere here left out).
#[test]
fn a_claude_session_lists_its_bash_calls_with_what_each_gave_back() {
    let call = |id: &str, command: &str| {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id,
               "name": "Bash", "input": {"command": command}}]}})
    };
    let session = Session {
        events: vec![
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Ok."}]}}),
            call("a", "make hello"),
            json!({"type": "user", "message": {"content": [{"type": "tool_result",
                   "tool_use_id": "a", "is_error": true, "content": "refused"}]}}),
            call("b", "just hello"),
            json!({"type": "user", "message": {"content": [{"type": "tool_result",
                   "tool_use_id": "b", "is_error": false,
                   "content": [{"type": "text", "text": "touch marker"}]}]}}),
        ],
    };
    let calls: Vec<_> = session
        .bash_calls()
        .map(|call| (call.command, call.is_error, call.text))
        .collect();
    let call = |command: &str, is_error, text: &str| (command.into(), is_error, text.into());
    assert_eq!(
        calls,
        [
            call("make hello", true, "refused"),
            call("just hello", false, "touch marker"),
        ]
    );
    assert_eq!(session.bash_result().command, "make hello");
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

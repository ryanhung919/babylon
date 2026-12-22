//! The Codex cases' harness: a scratch home and `CODEX_HOME` for each case,
//! and one headless `codex exec` session in it, read back from what Codex
//! printed and from the session file it kept.

use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::unreachable::{no_answer, still_reconnecting};
use super::{Scratch, json_lines};

/// The model every session runs, with low reasoning effort: the one the
/// sessions that recorded Codex's hook contract ran (`docs/hooks.md`).
pub(super) const MODEL: &str = "gpt-6.3-astra";

/// How long one session may take before the test gives up on it.
const SESSION_DEADLINE: Duration = Duration::from_secs(240);

/// The text the model is given back for a tool call a `PreToolUse` hook
/// blocked, before the reason.
pub(super) const BLOCKED: &str = "Command blocked by PreToolUse hook: ";

/// The reason Codex gives for a call blocked because its hook failed and
/// is registered with `"onFailure": "block"`, whatever the failure.
pub(super) const FAILED_HOOK: &str =
    "PreToolUse hook failed. This hook is configured to block continuation on failure";

/// Whether Codex runs hook entries that have no trust record.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Trust {
    /// `--dangerously-bypass-hook-trust`: every enabled entry runs.
    Bypassed,
    /// As Codex runs for the owner: only entries the owner trusted run.
    Required,
}

/// One Codex case: its [`Scratch`] folder, whose home holds the case's own
/// `CODEX_HOME`, `~/.codex`.
///
/// Each session is kept away from the owner's own configuration: it runs
/// with the scratch home as `HOME` and its `.codex` as `CODEX_HOME`, so it
/// reads no `config.toml`, `hooks.json`, `AGENTS.md`, skill or plugin of
/// the owner's, and every other `CODEX_*` variable inherited from a
/// surrounding session is removed. It signs in through `auth.json`, a
/// symlink to the owner's, never a copy: a copied refresh token, once
/// used, signs the owner out. With a scratch `HOME`, the managed command
/// `~/.local/bin/babylon hook codex` runs a Babylon installed into the
/// scratch home, as written.
pub(super) struct Case {
    scratch: Scratch,
    /// The scratch home's `.codex`, the session's `CODEX_HOME`.
    pub(super) codex_home: PathBuf,
}

impl Deref for Case {
    type Target = Scratch;

    fn deref(&self) -> &Scratch {
        &self.scratch
    }
}

impl Case {
    pub(super) fn new(name: &str) -> Case {
        let scratch = Scratch::new("codex", name);
        let codex_home = scratch.home.join(".codex");
        fs::create_dir_all(&codex_home).expect("create the scratch CODEX_HOME");
        let auth = owners_codex_home().join("auth.json");
        // Without one there is nothing to link: the session then ends
        // signed out, which the case reports as unreachable.
        if auth.exists() {
            std::os::unix::fs::symlink(&auth, codex_home.join("auth.json"))
                .expect("link the owner's auth.json");
        }
        fs::write(
            codex_home.join("config.toml"),
            format!("model = \"{MODEL}\"\nmodel_reasoning_effort = \"low\"\n"),
        )
        .expect("write the scratch config.toml");
        Case {
            scratch,
            codex_home,
        }
    }

    /// Runs `babylon install` into the scratch home, which registers
    /// Babylon's managed hook entries in its `.codex/hooks.json`, and
    /// returns that file.
    pub(super) fn installed_hooks(&self) -> Value {
        self.install();
        let text = fs::read_to_string(self.codex_home.join("hooks.json"))
            .expect("read the hooks file install wrote");
        serde_json::from_str(&text).expect("install wrote JSON")
    }

    /// Writes the scratch `hooks.json`.
    pub(super) fn write_hooks(&self, hooks: &Value) {
        let text = serde_json::to_string_pretty(hooks).expect("serialize the hooks file");
        fs::write(self.codex_home.join("hooks.json"), text).expect("write the hooks file");
    }

    pub(super) fn run(&self, prompt: &str, trust: Trust) -> Session {
        self.run_in(&self.cwd, prompt, trust)
    }

    /// Starts a headless session in `cwd` and waits for it.
    pub(super) fn run_in(&self, cwd: &Path, prompt: &str, trust: Trust) -> Session {
        let stdout = self.dir.join("session.jsonl");
        let stderr = self.dir.join("session.stderr");
        let mut command = Command::new("codex");
        command
            .args([
                "exec",
                "--skip-git-repo-check",
                "-s",
                "workspace-write",
                "--json",
            ])
            .args((trust == Trust::Bypassed).then_some("--dangerously-bypass-hook-trust"))
            .arg(prompt)
            .current_dir(cwd)
            // Without it `codex exec` waits for more input.
            .stdin(Stdio::null())
            .stdout(fs::File::create(&stdout).expect("create the session log"))
            .stderr(fs::File::create(&stderr).expect("create the session's stderr log"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("CODEX") {
                command.env_remove(key);
            }
        }
        command
            .env("HOME", &self.home)
            .env("CODEX_HOME", &self.codex_home);

        let mut child = command
            .spawn()
            .expect("start `codex`; is Codex installed and on PATH?");
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().expect("wait for codex") {
                break status;
            }
            if started.elapsed() > SESSION_DEADLINE {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(reason) = still_reconnecting(&json_lines(&stdout), SESSION_DEADLINE) {
                    self.unanswered(&reason, &stdout);
                }
                panic!(
                    "the session ran past {SESSION_DEADLINE:?}; its output is in {}",
                    stdout.display()
                );
            }
            thread::sleep(Duration::from_millis(100));
        };
        let events = json_lines(&stdout);
        let errors = fs::read_to_string(&stderr).unwrap_or_default();
        if let Some(reason) = no_answer(status.success(), &events, &errors) {
            self.unanswered(&reason, &stderr);
        }
        assert!(
            status.success(),
            "codex exited with {status}; stderr: {errors}; log: {}",
            stdout.display()
        );
        let session = Session {
            rollout: self.rollout(&events),
            events,
        };
        session.check_version();
        let usage = session.usage();
        println!(
            "  {}: Codex {}, {MODEL} session used {} input tokens ({} cached), {} output tokens",
            self.name,
            session.version(),
            usage["input_tokens"],
            usage["cached_input_tokens"],
            usage["output_tokens"],
        );
        session
    }

    /// The session file Codex kept in the scratch `CODEX_HOME` for the
    /// session whose JSON output is `events`.
    fn rollout(&self, events: &[Value]) -> Vec<Value> {
        let thread = events
            .iter()
            .find(|event| event["type"] == json!("thread.started"))
            .and_then(|event| event["thread_id"].as_str())
            .expect("the session has no thread.started event");
        let mut folders = vec![self.codex_home.join("sessions")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(thread))
                {
                    return json_lines(&path);
                }
            }
        }
        panic!(
            "Codex kept no session file for thread {thread} under {}",
            self.codex_home.join("sessions").display()
        );
    }

    /// Fails the case as one whose session got no answer from the model.
    fn unanswered(&self, reason: &str, output: &Path) -> ! {
        self.scratch
            .unanswered(reason, "Codex", "Codex's model", output)
    }
}

/// The folder whose `auth.json` signs the owner's Codex in: the one
/// `CODEX_HOME` names, as Codex itself reads it, or `~/.codex`.
fn owners_codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".codex")))
        .expect("find the owner's Codex home")
}

/// A finished session: what `codex exec --json` printed, and the session
/// file Codex kept, which holds what the model was given.
pub(super) struct Session {
    events: Vec<Value>,
    rollout: Vec<Value>,
}

impl Session {
    /// The Codex version the session ran on, from its session file.
    pub(super) fn version(&self) -> String {
        self.rollout
            .iter()
            .find(|entry| entry["type"] == json!("session_meta"))
            .and_then(|entry| entry["payload"]["cli_version"].as_str())
            .unwrap_or("unknown")
            .to_string()
    }

    /// `just live` names the Codex version it runs on; every session must
    /// have run on it.
    fn check_version(&self) {
        if let Ok(expected) = std::env::var("BABYLON_LIVE_CODEX_VERSION") {
            assert_eq!(
                self.version(),
                expected,
                "the session ran on another Codex version than `just live` named"
            );
        }
    }

    /// The tokens the session's turn used.
    fn usage(&self) -> Value {
        self.events
            .iter()
            .rev()
            .find(|event| event["type"] == json!("turn.completed"))
            .map(|event| event["usage"].clone())
            .unwrap_or(Value::Null)
    }

    /// The session's turn ended as finished, not failed.
    pub(super) fn assert_finished(&self) {
        assert!(
            self.events
                .iter()
                .any(|event| event["type"] == json!("turn.completed")),
            "the session's turn did not finish: {:?}",
            self.events.last()
        );
    }

    /// The model's last message.
    pub(super) fn reply(&self) -> String {
        self.events
            .iter()
            .rev()
            .filter(|event| event["type"] == json!("item.completed"))
            .find(|event| event["item"]["type"] == json!("agent_message"))
            .and_then(|event| event["item"]["text"].as_str())
            .unwrap_or("")
            .to_string()
    }

    /// The text of every message a hook gave the model as context: the
    /// developer messages Codex marks `hooks.additional_context`.
    pub(super) fn hook_context(&self) -> Vec<String> {
        self.rollout
            .iter()
            .map(|entry| &entry["payload"])
            .filter(|payload| {
                payload["type"] == json!("message")
                    && payload["role"] == json!("developer")
                    && payload["internal_chat_message_metadata_passthrough"]["content_item_kinds"]
                        .as_array()
                        .is_some_and(|kinds| kinds.contains(&json!("hooks.additional_context")))
            })
            .flat_map(|payload| texts(&payload["content"]))
            .collect()
    }

    /// Every tool call the model made, as the JSON text of its entry: how a
    /// command stands in it depends on the tool.
    pub(super) fn calls(&self) -> Vec<String> {
        self.rollout
            .iter()
            .map(|entry| &entry["payload"])
            .filter(|payload| {
                payload["type"]
                    .as_str()
                    .is_some_and(|kind| kind.ends_with("_call"))
            })
            .map(Value::to_string)
            .collect()
    }

    /// The reason of every tool call a `PreToolUse` hook blocked, as the
    /// model was given it.
    pub(super) fn blocked(&self) -> Vec<String> {
        self.rollout
            .iter()
            .map(|entry| &entry["payload"])
            .filter(|payload| {
                payload["type"]
                    .as_str()
                    .is_some_and(|kind| kind.ends_with("_call_output"))
            })
            .flat_map(|payload| texts(&payload["output"]))
            .flat_map(|text| {
                text.lines()
                    .filter_map(|line| line.split_once(BLOCKED).map(|(_, reason)| reason))
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// Not live: the kinds of call entry named in `docs/codex-resolver-facts.md`.
#[test]
fn a_codex_session_lists_the_calls_its_model_made() {
    let entry = |payload: Value| json!({"type": "response_item", "payload": payload});
    let session = Session {
        events: Vec::new(),
        rollout: vec![
            entry(json!({"type": "message", "role": "assistant",
                         "content": [{"type": "output_text", "text": "I run just hello."}]})),
            entry(json!({"type": "function_call", "arguments": "{\"cmd\":\"make hello\"}"})),
            entry(json!({"type": "function_call_output", "output": "run `just hello`"})),
            entry(json!({"type": "custom_tool_call", "input": "just hello"})),
        ],
    };
    let calls = session.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].contains("make hello"), "{calls:?}");
    assert!(calls[1].contains("just hello"), "{calls:?}");
}

/// The texts of a message's content or a tool call's output: a string, or
/// a list of parts that each have `text`.
fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Not live: what a session says, read from output and session-file
/// entries as Codex 0.179.0 wrote them (fields read nowhere here left out).
#[test]
fn a_codex_session_says_what_hooks_gave_the_model_and_what_they_blocked() {
    let blocked = format!("Script error:\n{BLOCKED}{FAILED_HOOK}");
    let session = Session {
        events: vec![
            json!({"type": "thread.started", "thread_id": "01a2962a"}),
            json!({"type": "turn.started"}),
            json!({"type": "item.completed", "item": {"id": "item_2", "type": "agent_message",
                   "text": "Running it.", "phase": "commentary"}}),
            json!({"type": "item.completed", "item": {"id": "item_7", "type": "agent_message",
                   "text": "It was blocked.", "phase": "final_answer"}}),
            json!({"type": "turn.completed", "usage": {"input_tokens": 25948,
                   "cached_input_tokens": 22393, "output_tokens": 50}}),
        ],
        rollout: vec![
            json!({"type": "session_meta", "payload": {"id": "01a2962a", "cli_version": "0.179.0",
                   "originator": "codex_exec"}}),
            // The harness's own developer message, then a hook's.
            json!({"type": "response_item", "payload": {"type": "message", "role": "developer",
                   "content": [{"type": "input_text", "text": "<permissions instructions>"}],
                   "internal_chat_message_metadata_passthrough": {
                       "content_item_kinds": ["permissions.instructions"]}}}),
            json!({"type": "response_item", "payload": {"type": "message", "role": "developer",
                   "content": [{"type": "input_text", "text": "Babylon is unhealthy (symlinks)."}],
                   "internal_chat_message_metadata_passthrough": {
                       "content_item_kinds": ["hooks.additional_context"]}}}),
            // A call that ran, then one a hook blocked.
            json!({"type": "response_item", "payload": {"type": "custom_tool_call_output",
                   "output": [{"type": "input_text", "text": "Script completed\nOutput:\nhi\n"}]}}),
            json!({"type": "response_item", "payload": {"type": "custom_tool_call_output",
                   "output": [
                       {"type": "input_text", "text": "Script failed\nWall time 0.0 seconds\nOutput:\n"},
                       {"type": "input_text", "text": blocked}]}}),
            json!({"type": "response_item", "payload": {"type": "function_call_output",
                   "output": format!("{BLOCKED}exit2 reason from hook")}}),
        ],
    };

    assert_eq!(session.version(), "0.179.0");
    assert_eq!(session.reply(), "It was blocked.");
    assert_eq!(session.hook_context(), ["Babylon is unhealthy (symlinks)."]);
    assert_eq!(session.blocked(), [FAILED_HOOK, "exit2 reason from hook"]);
    session.assert_finished();

    let quiet = Session {
        events: session.events[..2].to_vec(),
        rollout: session.rollout[..2].to_vec(),
    };
    assert_eq!(quiet.hook_context(), Vec::<String>::new());
    assert_eq!(quiet.blocked(), Vec::<String>::new());
    assert_eq!(quiet.reply(), "");
}

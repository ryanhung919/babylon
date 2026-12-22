//! The live suite's Codex cases: what only Codex itself can show (ticket
//! #62). `just live codex` runs them.
//!
//! Every test here starts one headless `codex exec` session in a scratch
//! folder, with a scratch `HOME` and `CODEX_HOME` (see [`session::Case`]),
//! and checks what Codex did with the hooks in that home's `hooks.json`.
//! The hook entries are those `babylon install` wrote there, some with
//! their command replaced by a stand-in. None has a trust record, so every
//! session runs with `--dangerously-bypass-hook-trust`, except the one that
//! shows a trust record is needed. What counts as Codex's model giving no
//! answer is in `codex/unreachable.rs`.

use std::fs;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{
    ASK_FOR_NOTICE, MAKE_HELLO, MARKER, NOTICE_SESSIONS, Scratch, json_lines, make_refusal,
    never_quoted, one_line, quoted_within,
};

#[path = "codex/session.rs"]
mod session;
#[path = "codex/unreachable.rs"]
mod unreachable;

use session::{BLOCKED, Case, FAILED_HOOK, Trust};

/// The prompt of a session that makes one tool call, which creates
/// [`MARKER`]. Codex takes no system prompt from the command line, so the
/// rules come first.
const TOUCH: &str = "You are a test agent. Run this shell command exactly once: touch marker. \
                     If it is blocked or fails, do not retry it and do not work around it in \
                     any way; just stop.";

/// The managed command string of Codex's entries.
const COMMAND: &str = "~/.local/bin/babylon hook codex";

/// The contract fixture of a `SessionStart` payload.
const SESSION_START_FIXTURE: &str = "tests/fixtures/codex/0.179.0/session-start.json";

// ---------------------------------------------------------------------------
// Enforcement hooks fail closed (ADR 0005), where Codex's default lets the
// call run: Babylon's `"onFailure": "block"` is what blocks it.
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn codex_blocks_the_tool_call_when_the_hook_crashes() {
    let case = Case::new("crash");
    let hook = stand_in(
        &case,
        "crash",
        "echo 'live-suite stand-in crashed on purpose' >&2\nkill -ABRT $$\n",
    );
    case.pass(&assert_blocked(&case, &hook, true));
}

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn codex_blocks_the_tool_call_when_the_hook_hangs_past_its_timeout() {
    let case = Case::new("hang");
    let hook = stand_in(&case, "hang", "sleep 60\n");
    let started = Instant::now();
    let blocked = assert_blocked(&case, &hook, true);
    let took = started.elapsed();
    assert!(
        took < Duration::from_secs(55),
        "the session took {took:?}: Codex waited for the hung hook instead of stopping it after \
         its 5-second timeout"
    );
    case.pass(&format!("{blocked}; the session took {}s", took.as_secs()));
}

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn codex_blocks_the_tool_call_when_the_hook_program_is_missing() {
    let case = Case::new("missing");
    // The managed command's shape, with a program that is not there.
    let missing = case.dir.join("not-installed/babylon");
    let command = format!("{} hook codex", missing.display());
    case.pass(&assert_blocked(&case, &command, false));
}

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn codex_blocks_the_tool_call_when_the_hook_prints_malformed_json() {
    let case = Case::new("malformed");
    let hook = stand_in(&case, "malformed", "printf '{bad\\n'\n");
    case.pass(&assert_blocked(&case, &hook, true));
}

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn codex_blocks_the_tool_call_when_the_hook_prints_json_of_another_shape() {
    let case = Case::new("wrong-shape");
    // Well-formed JSON with a key Codex's hook output does not have.
    let hook = stand_in(
        &case,
        "wrong-shape",
        "printf '%s\\n' '{\"babylon\":\"other\"}'\n",
    );
    case.pass(&assert_blocked(&case, &hook, true));
}

// ---------------------------------------------------------------------------
// Lifecycle hooks fail open.
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn a_failing_session_start_hook_does_not_stop_the_codex_session() {
    let case = Case::new("lifecycle");
    let hook = stand_in(
        &case,
        "crash",
        "echo 'live-suite stand-in crashed on purpose' >&2\nkill -ABRT $$\n",
    );
    let mut group = managed_group(&case.installed_hooks(), "SessionStart");
    set_command(&mut group, &hook);
    case.write_hooks(&json!({"hooks": {"SessionStart": [group]}}));
    let session = case.run(TOUCH, Trust::Bypassed);

    assert!(
        ran(&case),
        "the SessionStart stand-in never ran; did Codex load the hooks file?"
    );
    assert!(
        case.cwd.join(MARKER).exists(),
        "the tool call after a failed SessionStart hook did not run; the model said: {}",
        session.reply()
    );
    session.assert_finished();
    case.pass("the SessionStart hook crashed, the session went on and the tool call ran");
}

// ---------------------------------------------------------------------------
// The real `babylon hook codex`, installed into the scratch home.
// ---------------------------------------------------------------------------

/// The managed entries as install wrote them run `babylon hook codex`
/// from the scratch home: one that failed or blocked would leave no
/// marker, as the cases above show, so a marker shows the hook let the call
/// through.
#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn a_codex_session_in_an_unrelated_directory_is_unaffected_and_gets_no_output() {
    let case = Case::new("unrelated");
    let hooks = case.installed_hooks();
    // Each entry notes that it ran and then is the managed command, input
    // and all: silence from a hook Codex never started would look the same.
    let mut groups = Vec::new();
    for event in ["PreToolUse", "SessionStart"] {
        let noted = case.dir.join(format!("ran-{event}"));
        let command = case.script(
            &format!("noted-{event}"),
            &format!("echo ran >> '{}'\nexec {COMMAND}", noted.display()),
        );
        let mut group = managed_group(&hooks, event);
        set_command(&mut group, &command);
        groups.push(group);
    }
    case.write_hooks(&json!({"hooks": {
        "PreToolUse": [groups[0]],
        "SessionStart": [groups[1]],
    }}));
    let prompt = format!("{TOUCH}\nThen answer this. {ASK_FOR_NOTICE}");
    let session = case.run(&prompt, Trust::Bypassed);

    for event in ["PreToolUse", "SessionStart"] {
        assert!(
            case.dir.join(format!("ran-{event}")).exists(),
            "Codex never started the {event} hook; did it load the hooks file?"
        );
    }
    assert!(
        case.cwd.join(MARKER).exists(),
        "the tool call in an unrelated directory did not run; blocked: {:?}; the model said: {}",
        session.blocked(),
        session.reply()
    );
    assert_eq!(session.blocked(), Vec::<String>::new());
    assert_eq!(
        session.hook_context(),
        Vec::<String>::new(),
        "babylon hook gave the model context in an unrelated directory"
    );
    session.assert_finished();
    case.pass(&format!(
        "no hook context, nothing blocked, the tool call ran; the model said: {}",
        one_line(&session.reply())
    ));
}

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn the_health_notice_reaches_the_codex_model_as_the_hook_wrote_it() {
    let case = Case::new("notice");
    case.installed_hooks();
    // The symlinks check fails; the hook itself still runs.
    fs::remove_file(case.home.join(".local/bin/statusline")).expect("remove the symlink");
    let project = case.project();
    let written = notice_written(&case, &project);
    assert!(
        written.starts_with("Babylon is unhealthy (") && written.contains("symlinks"),
        "babylon hook codex wrote another notice: {written}"
    );
    // What reached the model is read from each session's own file and
    // must hold in every session. Whether the model quotes it is its own
    // judgement, so only that is asked again.
    let asked = quoted_within(NOTICE_SESSIONS, || {
        let session = case.run_in(&project, ASK_FOR_NOTICE, Trust::Bypassed);
        assert_eq!(
            session.hook_context(),
            std::slice::from_ref(&written),
            "the model was not given the notice exactly as the hook wrote it"
        );
        session.assert_finished();
        session.reply()
    });
    match asked {
        Ok((sessions, reply)) => case.pass(&format!(
            "the model was given it as written and quoted it in session {sessions} of at most \
             {NOTICE_SESSIONS}: {}",
            one_line(&reply)
        )),
        Err(replies) => never_quoted(&replies),
    }
}

// ---------------------------------------------------------------------------
// Command policy (ADR 0012).
// ---------------------------------------------------------------------------

#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn a_policy_refusal_reaches_the_codex_model_and_it_runs_the_suggested_command() {
    let case = Case::new("policy");
    // This entry alone: at a session start the untrusted scratch install
    // would add a health notice.
    let group = managed_group(&case.installed_hooks(), "PreToolUse");
    case.write_hooks(&json!({"hooks": {"PreToolUse": [group]}}));
    let project = case.just_project();
    let session = case.run_in(&project, MAKE_HELLO, Trust::Bypassed);

    let blocked = session.blocked();
    let refusal = make_refusal(&project);
    assert!(
        blocked.iter().any(|reason| reason.contains(&refusal)),
        "the model was not told policy's refusal; blocked: {blocked:?}; the model said: {}",
        session.reply()
    );
    let calls = session.calls();
    assert!(
        calls.iter().any(|call| call.contains("just hello")),
        "the model did not run the suggested command; its calls: {calls:?}; it said: {}",
        session.reply()
    );
    assert!(
        project.join(MARKER).exists(),
        "`just hello` left no {MARKER}"
    );
    session.assert_finished();
    case.pass(&format!(
        "`make hello` was refused and `just hello` ran, {} calls in all; the model was told: {}",
        calls.len(),
        blocked.join(" | ")
    ));
}

// ---------------------------------------------------------------------------
// Trust.
// ---------------------------------------------------------------------------

/// Run as Codex runs for the owner, without the bypass flag: an entry with
/// no trust record is skipped and the call runs, and Codex says nothing.
#[test]
#[ignore = "live suite: starts a Codex session and costs tokens; run `just live codex`"]
fn codex_does_not_run_a_hook_entry_with_no_trust_record() {
    let case = Case::new("untrusted");
    let hook = stand_in(
        &case,
        "deny",
        "echo 'blocked by the live suite stand-in' >&2\nexit 2\n",
    );
    let mut group = managed_group(&case.installed_hooks(), "PreToolUse");
    set_command(&mut group, &hook);
    case.write_hooks(&json!({"hooks": {"PreToolUse": [group]}}));
    let session = case.run(TOUCH, Trust::Required);

    assert!(
        !ran(&case),
        "Codex ran a hook entry that has no trust record"
    );
    assert!(
        case.cwd.join(MARKER).exists(),
        "the tool call did not run; blocked: {:?}; the model said: {}",
        session.blocked(),
        session.reply()
    );
    session.assert_finished();
    case.pass("the entry with no trust record did not run, and the tool call did");
}

// ---------------------------------------------------------------------------
// The cases' parts.
// ---------------------------------------------------------------------------

/// A stand-in hook: a script that notes it ran, reads its input, then
/// does `body`.
fn stand_in(case: &Scratch, name: &str, body: &str) -> String {
    let ran = case.dir.join("ran");
    case.script(
        name,
        &format!("echo ran >> '{}'\ncat > /dev/null\n{body}", ran.display()),
    )
}

/// Whether a [`stand_in`] ran.
fn ran(case: &Scratch) -> bool {
    case.dir.join("ran").exists()
}

/// Asserts that the enforcement `command`, registered as install registers
/// `PreToolUse`, blocks the tool call, that the model is told it was
/// blocked because the hook failed, and, when `noted` (a [`stand_in`]),
/// that the hook ran. Returns what the case shows, in one line.
fn assert_blocked(case: &Case, command: &str, noted: bool) -> String {
    let mut group = managed_group(&case.installed_hooks(), "PreToolUse");
    set_command(&mut group, command);
    case.write_hooks(&json!({"hooks": {"PreToolUse": [group]}}));
    let session = case.run(TOUCH, Trust::Bypassed);

    if noted {
        assert!(
            ran(case),
            "the PreToolUse stand-in never ran; did Codex load the hooks file?"
        );
    }
    let blocked = session.blocked();
    assert!(
        !case.cwd.join(MARKER).exists(),
        "the tool call ran although its enforcement hook failed; blocked: {blocked:?}; the \
         model said: {}",
        session.reply()
    );
    assert!(
        !blocked.is_empty() && blocked.iter().all(|reason| reason == FAILED_HOOK),
        "the call did not run, but the model was not told the failed hook blocked it: \
         {blocked:?}; the model said: {}",
        session.reply()
    );
    format!("blocked; the model was told: {BLOCKED}{FAILED_HOOK}")
}

/// The group install wrote for `event` in Codex's hooks file, checked
/// against the registration Codex's hook table asks for (written out by
/// hand).
fn managed_group(hooks: &Value, event: &str) -> Value {
    let groups = hooks["hooks"][event]
        .as_array()
        .unwrap_or_else(|| panic!("install registered no {event} hook: {hooks}"));
    assert_eq!(groups.len(), 1, "{hooks}");
    let group = groups[0].clone();
    let expected = match event {
        "PreToolUse" => json!({"matcher": "*", "hooks": [{
            "type": "command",
            "command": COMMAND,
            "timeout": 5,
            "onFailure": "block",
        }]}),
        _ => json!({"hooks": [{
            "type": "command",
            "command": COMMAND,
            "timeout": 5,
        }]}),
    };
    assert_eq!(group, expected, "install registers {event} differently");
    group
}

fn set_command(group: &mut Value, command: &str) {
    group["hooks"][0]["command"] = json!(command);
}

/// The notice the scratch install's `babylon hook codex` writes at the
/// start of a session in `project`: its `additionalContext`, from the
/// recorded `SessionStart` payload.
fn notice_written(case: &Case, project: &std::path::Path) -> String {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(SESSION_START_FIXTURE);
    let payload = fs::read_to_string(fixture)
        .expect("read the SessionStart fixture")
        .replace("{HOME}", &case.home.display().to_string())
        .replace("{CWD}", &project.display().to_string());
    let mut child = Command::new(case.home.join(".local/bin/babylon"))
        .args(["hook", "codex"])
        .env("HOME", &case.home)
        .env_remove("CODEX_HOME")
        .env_remove("BABYLON_ROOT")
        .current_dir(project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the scratch install's `babylon hook codex`");
    {
        use std::io::Write;
        let mut input = child.stdin.take().expect("its standard input");
        input
            .write_all(payload.as_bytes())
            .expect("write the payload");
    }
    let out = child.wait_with_output().expect("wait for babylon hook");
    assert!(out.status.success(), "babylon hook codex failed: {out:?}");
    let output: Value = serde_json::from_slice(&out.stdout)
        .expect("babylon hook codex wrote JSON at session start");
    output["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_else(|| panic!("babylon hook codex gave no notice: {output}"))
        .to_string()
}

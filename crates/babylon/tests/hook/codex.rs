//! `babylon hook codex`: Codex's payloads, recorded from Codex 0.179.0 in
//! `tests/fixtures/codex/`, answered by the same rules as Claude Code's
//! where the path is the provider's own: reading the payload, the response
//! Codex reads strictly, and writing it.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::support::{self, Home, Outcome};
use super::{
    DEADLINE, assert_blocks, assert_blocks_without_an_agent, assert_same_answer, assert_silent,
    installed, is_one_json_line, of_the_wrong_type, with, with_a_repeated_identity, without,
};

/// Codex's recorded payloads, from `tests/fixtures/codex/`.
const CODEX_FIXTURES: &[&str] = &[
    "session-start",
    "pre-tool-use-bash",
    "pre-tool-use-bash-read",
    "pre-tool-use-apply-patch",
];

/// Codex's recorded `PreToolUse` payloads.
const CODEX_TOOL_FIXTURES: &[&str] = &[
    "pre-tool-use-bash",
    "pre-tool-use-bash-read",
    "pre-tool-use-apply-patch",
];

/// Codex's recorded payload `name`, its working directory moved to `cwd`.
fn codex_fixture(home: &Home, name: &str, cwd: &Path) -> String {
    let path = format!(
        "{}/tests/fixtures/codex/0.179.0/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = fs::read_to_string(path).expect("read fixture");
    text.replace("{CWD}", cwd.to_str().expect("UTF-8 path"))
        .replace("{HOME}", home.path().to_str().expect("UTF-8 path"))
}

/// Runs `babylon hook codex` with `payload` on standard input.
fn hook_codex(home: &Home, payload: impl Into<Vec<u8>>) -> Outcome {
    home.babylon(["hook", "codex"])
        .stdin(payload)
        .run_within(DEADLINE)
}

#[test]
fn hook_codex_answers_every_recorded_payload_in_and_outside_a_project_with_no_output() {
    let (home, _) = installed();
    for dir in [
        "Projects/dragunov",
        "SMU/x-men",
        "Projects/scratch",
        "Projects/babylon",
        "Elsewhere/unrelated",
    ] {
        let cwd = home.join(dir);
        for name in CODEX_FIXTURES {
            let out = hook_codex(&home, codex_fixture(&home, name, &cwd)).without_index();
            assert_silent(&out, &format!("{name} in {dir}"));
        }
    }
}

/// Without an install record a Codex tool call blocks, and a Codex session
/// start gets the one-line notice as Codex reads it: the event's name and
/// the context, and no other key.
#[test]
fn hook_codex_without_an_install_record_blocks_a_tool_and_gives_the_notice_codex_reads() {
    let home = Home::new();
    let cwd = home.folder("anywhere");
    let h = home.path().display();
    for name in ["pre-tool-use-bash", "pre-tool-use-apply-patch"] {
        let out = hook_codex(&home, codex_fixture(&home, name, &cwd));
        assert_blocks(&out, name);
        assert_eq!(
            out.stderr,
            format!(
                "babylon hook: Babylon blocked this operation because its hook failed: \
                 cannot tell whether this operation is in a project: \
                 Babylon is not installed: there is no install record at \
                 {h}/.local/state/babylon/install.toml.\n"
            )
        );
    }
    let out = hook_codex(&home, codex_fixture(&home, "session-start", &cwd));
    let notice = format!(
        "Babylon is broken: Babylon is not installed: there is no install record at \
         {h}/.local/state/babylon/install.toml. {}",
        support::BROKEN_UNINSTALL
    );
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        out.stdout,
        format!(
            "{{\"hookSpecificOutput\":{{\"hookEventName\":\"SessionStart\",\
             \"additionalContext\":{}}}}}\n",
            serde_json::to_string(&notice).expect("a JSON string")
        )
    );
}

/// A Codex payload that cannot be read blocks, unless it says it is a
/// session start, which stays silent.
#[test]
fn hook_codex_blocks_what_it_cannot_read_but_a_session_start() {
    let (home, _) = installed();
    let cwd = home.join("Elsewhere/unrelated");
    let patch =
        serde_json::from_str::<Value>(&codex_fixture(&home, "pre-tool-use-apply-patch", &cwd))
            .expect("JSON");
    let start =
        serde_json::from_str::<Value>(&codex_fixture(&home, "session-start", &cwd)).expect("JSON");
    for (case, payload) in [
        ("not JSON", "{bad".to_string()),
        (
            "no event",
            without(&patch, &["hook_event_name"]).to_string(),
        ),
        (
            "patch without text",
            with(&patch, "tool_input", json!({})).to_string(),
        ),
    ] {
        assert_blocks(&hook_codex(&home, payload), case);
    }
    assert_silent(
        &hook_codex(&home, without(&start, &["cwd"]).to_string()),
        "session start without cwd",
    );
}

/// As on Claude Code: a payload that does not say its agent blocks a Codex
/// tool call, and a Codex session start still gets its notice.
#[test]
fn hook_codex_a_payload_that_does_not_say_its_agent_blocks_a_tool_call_only() {
    let home = Home::new();
    let cwd = home.folder("anywhere");
    let start =
        serde_json::from_str::<Value>(&codex_fixture(&home, "session-start", &cwd)).expect("JSON");
    let expected = hook_codex(&home, start.to_string());
    assert_codex_notice(&expected, support::BROKEN_UNINSTALL);
    for (case, payload) in of_the_wrong_type(&start) {
        assert_same_answer(&hook_codex(&home, payload.to_string()), &expected, case);
    }

    let (home, _) = installed();
    for dir in ["Elsewhere/unrelated", "Projects/dragunov"] {
        let cwd = home.join(dir);
        let bash = serde_json::from_str::<Value>(&codex_fixture(&home, "pre-tool-use-bash", &cwd))
            .expect("JSON");
        for (case, payload) in of_the_wrong_type(&bash) {
            assert_blocks_without_an_agent(
                &hook_codex(&home, payload.to_string()),
                &format!("{case} in {dir}"),
            );
        }
    }
}

/// As on Claude Code: a `session_id` or `agent_id` sent twice blocks a Codex
/// tool call, and a Codex session start still gets its notice.
#[test]
fn hook_codex_a_repeated_identity_blocks_a_tool_call_only() {
    let home = Home::new();
    let cwd = home.folder("anywhere");
    let start =
        serde_json::from_str::<Value>(&codex_fixture(&home, "session-start", &cwd)).expect("JSON");
    let expected = hook_codex(&home, start.to_string());
    assert_codex_notice(&expected, support::BROKEN_UNINSTALL);
    for (case, payload) in with_a_repeated_identity(&start) {
        assert_same_answer(&hook_codex(&home, payload), &expected, case);
    }

    let (home, _) = installed();
    for dir in ["Elsewhere/unrelated", "Projects/dragunov"] {
        let cwd = home.join(dir);
        let bash = serde_json::from_str::<Value>(&codex_fixture(&home, "pre-tool-use-bash", &cwd))
            .expect("JSON");
        for (case, payload) in with_a_repeated_identity(&bash) {
            assert_blocks_without_an_agent(
                &hook_codex(&home, payload),
                &format!("{case} in {dir}"),
            );
        }
    }
}

/// Asserts `out` is the broken-Babylon notice as Codex reads it: the
/// event's name and the context, and no other key. Returns the context.
#[track_caller]
fn assert_codex_notice(out: &Outcome, ending: &str) -> String {
    let context = support::assert_broken_notice(out, ending);
    assert_eq!(
        serde_json::from_str::<Value>(&out.stdout).expect("one JSON line"),
        json!({"hookSpecificOutput": {
            "hookEventName": "SessionStart",
            "additionalContext": context,
        }})
    );
    context
}

/// ADR 0009, as on Claude Code: with neither a valid registry nor a
/// snapshot, every Codex tool call blocks wherever it runs, and a session
/// start gets the notice that says so.
#[test]
fn hook_codex_with_neither_a_valid_registry_nor_a_snapshot_every_tool_blocks_everywhere() {
    let (home, checkout) = installed();
    home.registry(&checkout, "projects_root = [not toml\n");

    for dir in [
        "Elsewhere/unrelated",
        "Projects/dragunov",
        "SMU/x-men",
        "Projects/scratch",
        "Projects/babylon",
    ] {
        let cwd = home.join(dir);
        for name in CODEX_TOOL_FIXTURES {
            let out = hook_codex(&home, codex_fixture(&home, name, &cwd));
            let case = format!("{name} in {dir}");
            assert_blocks(&out, &case);
            assert!(
                out.stderr.starts_with(
                    "babylon hook: Babylon blocked this operation because its hook failed: \
                     cannot tell whether this operation is in a project: "
                ) && out.stderr.contains("registry")
                    && out.stderr.contains("snapshot"),
                "{case}: {}",
                out.stderr
            );
        }
        let start = hook_codex(&home, codex_fixture(&home, "session-start", &cwd));
        let notice = assert_codex_notice(&start, support::BROKEN_UNINSTALL);
        assert!(notice.contains("snapshot"), "{dir}: {notice}");
    }
}

// Output (ADR 0005: the whole response or nothing, and an output failure
// exits non-zero).

/// A session start due a notice that cannot be written exits 1: non-zero,
/// so the missing answer is not taken for "nothing to say", and not 2,
/// because a lifecycle event never blocks. A tool call in the same broken
/// Babylon still blocks, whatever its standard output is.
#[test]
fn hook_codex_a_notice_that_cannot_be_written_exits_1_and_a_tool_call_still_blocks() {
    let home = Home::new();
    let cwd = home.folder("anywhere");
    let start = codex_fixture(&home, "session-start", &cwd);
    // The notice is due: with a pipe to write to, it arrives.
    assert_codex_notice(&hook_codex(&home, start.clone()), support::BROKEN_UNINSTALL);

    // `exec >&-` closes the shell's standard output, and the hook the shell
    // then turns into starts without one.
    let closed = |payload: String| {
        home.babylon_after("exec >&-", ["hook", "codex"])
            .stdin(payload)
            .run_within(DEADLINE)
    };
    let out = closed(start.clone());
    assert_eq!(
        (out.code, out.stdout.as_str(), out.stderr.as_str()),
        (
            Some(1),
            "",
            "babylon hook: cannot write the answer to standard output: it was closed when the \
             hook started\n"
        )
    );

    // A pipe nobody reads from any more.
    let broken_pipe = |payload: String| {
        let (reader, writer) = std::io::pipe().expect("a pipe");
        drop(reader);
        home.babylon(["hook", "codex"])
            .stdin(payload)
            .stdout(writer)
            .run_within(DEADLINE)
    };
    let out = broken_pipe(start.clone());
    assert_eq!(
        (out.code, out.stderr.as_str()),
        (
            Some(1),
            "babylon hook: cannot write the answer to standard output: Broken pipe (os error 32)\n"
        )
    );

    for name in CODEX_TOOL_FIXTURES {
        let payload = codex_fixture(&home, name, &cwd);
        assert_blocks(&closed(payload.clone()), &format!("{name}, closed"));
        let out = broken_pipe(payload);
        assert_blocks(&out, &format!("{name}, broken pipe"));
        assert!(
            out.stderr
                .starts_with("babylon hook: Babylon blocked this operation"),
            "{name}, broken pipe: {}",
            out.stderr
        );
    }

    // Discarding the answer on purpose is not a failure: the write works.
    let out = home
        .babylon_after("exec >/dev/null", ["hook", "codex"])
        .stdin(start)
        .run_within(DEADLINE);
    assert_silent(&out, "standard output sent to /dev/null");
}

#[test]
fn hook_codex_with_nothing_to_say_does_not_mind_a_closed_standard_output() {
    let (home, _) = installed();
    let cwd = home.join("Projects/dragunov");

    for name in CODEX_TOOL_FIXTURES {
        let out = home
            .babylon_after("exec >&-", ["hook", "codex"])
            .stdin(codex_fixture(&home, name, &cwd))
            .run_within(DEADLINE);
        assert_silent(&out, name);
    }
}

/// Whatever the payload and whatever state Babylon is in, what `babylon
/// hook codex` writes to standard output is nothing or one whole JSON
/// document on one line, and a document only ever comes with exit status
/// 0. Codex blocks a tool call on malformed JSON even with exit status 0,
/// so part of a document would be worse than none.
#[test]
fn hook_codex_standard_output_is_always_empty_or_one_complete_json_document() {
    let (healthy, _) = installed();
    let (broken, broken_checkout) = installed();
    broken.registry(&broken_checkout, "projects_root = [not toml\n");
    let never_installed = Home::new();
    never_installed.folder("Projects/dragunov");

    let mut documents = 0;
    for (state, home) in [
        ("healthy", &healthy),
        ("broken registry", &broken),
        ("never installed", &never_installed),
    ] {
        let cwd = home.join("Projects/dragunov");
        let mut payloads: Vec<(String, Vec<u8>)> = CODEX_FIXTURES
            .iter()
            .map(|name| {
                (
                    name.to_string(),
                    codex_fixture(home, name, &cwd).into_bytes(),
                )
            })
            .collect();
        let start = codex_fixture(home, "session-start", &cwd);
        payloads.push(("truncated".to_string(), start.as_bytes()[..40].to_vec()));
        payloads.push(("empty".to_string(), Vec::new()));
        payloads.push(("not UTF-8".to_string(), vec![0xff, 0xfe, b'{']));
        for (name, payload) in payloads {
            let out = hook_codex(home, payload);
            let case = format!("{name}, {state}: {out:?}");
            if out.stdout.is_empty() {
                continue;
            }
            assert!(is_one_json_line(&out.stdout), "{case}");
            assert_eq!(out.code, Some(0), "{case}");
            documents += 1;
        }
    }
    // Each session start gave one: the project index on a healthy Babylon,
    // and a notice on a broken one.
    assert_eq!(documents, 3);
}

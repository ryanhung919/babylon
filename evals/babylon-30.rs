//! What ticket #30 asks for, instructions for shell and MCP calls. Written from
//! the ticket alone: it checks no wording and no choice that the ticket leaves
//! open.

mod support;

use serde_json::{Value, json};
use support::{Home, Outcome};

/// A home with Babylon installed. `~/Projects/web` declares pnpm,
/// `~/Projects/api` uv, `~/Projects/shop` npm; `~/Projects/idea` is a new
/// folder, `~/Projects/old` is ignored and `~/Elsewhere/lib` is no project.
fn home() -> Home {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(
        &checkout,
        "projects_root = \"~/Projects\"\nignore = [\"old\"]\n",
    );
    home.healthy_install(&checkout);
    for (project, manifest, lockfile) in [
        ("Projects/web", "package.json", "pnpm-lock.yaml"),
        ("Projects/api", "pyproject.toml", "uv.lock"),
        ("Projects/shop", "package.json", "package-lock.json"),
        ("Projects/old", "package.json", "pnpm-lock.yaml"),
        ("Elsewhere/lib", "package.json", "pnpm-lock.yaml"),
    ] {
        home.git_repo(project);
        home.write(&format!("{project}/{manifest}"), "{}\n");
        home.write(&format!("{project}/{lockfile}"), "");
    }
    home.folder("Projects/web/src");
    home.folder("Projects/idea");
    home.folder("Elsewhere/unrelated");
    home
}

fn call(home: &Home, agent: &str, cwd: &str, tool: &str, input: Value) -> Outcome {
    let payload = json!({
        "hook_event_name": "PreToolUse", "session_id": "s", "agent_id": agent,
        "cwd": home.join(cwd), "tool_name": tool, "tool_input": input,
    });
    home.installed_babylon(["hook", "claude"])
        .stdin(payload.to_string())
        .run()
}

/// Each call is another agent's first.
fn shell(home: &Home, cwd: &str, command: &str) -> Outcome {
    let id = command.bytes().fold(7_u64, |id, byte| {
        id.wrapping_mul(31).wrapping_add(byte.into())
    });
    let agent = format!("agent-{id:x}");
    call(home, &agent, cwd, "Bash", json!({"command": command}))
}

/// `web` and `api` have instructions.
fn instructed() -> Home {
    let home = home();
    home.write("Projects/web/CLAUDE.md", "Prices are whole numbers.\n");
    home.write("Projects/api/CLAUDE.md", "Dates are in UTC.\n");
    home
}

const WEB: &str = "whole numbers";
const API: &str = "in UTC";
const OUTSIDE: &str = "Elsewhere/unrelated";

#[track_caller]
fn attached(out: &Outcome, texts: &[&str]) {
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    for text in texts {
        assert!(out.stdout.contains(text), "{text}: {out:?}");
    }
}

#[track_caller]
fn silent(out: &Outcome) {
    let said = (out.code, out.stdout.as_str(), out.stderr.as_str());
    assert_eq!(said, (Some(0), "", ""));
}

#[test]
fn a_command_that_names_a_project_runs_with_its_instructions() {
    let home = instructed();
    home.symlink(&home.join("Projects/web"), "Elsewhere/unrelated/link");
    let web = home.join("Projects/web");
    for command in [
        format!("cat {}/package.json", web.display()),
        format!("git -C {} status", web.display()),
        "cd ../../Projects/web && ls".to_string(),
        "cat ../../Projects/web/package.json".to_string(),
        "cat link/package.json".to_string(),
        "cat '../../Projects/web/package.json'".to_string(),
    ] {
        let out = shell(&home, OUTSIDE, &command);
        attached(&out, &[WEB]);
        assert!(!out.stdout.contains(API), "{command}: {out:?}");
    }
    attached(&shell(&home, "Projects/web", "ls"), &[WEB]);
}

#[test]
fn a_command_that_names_two_projects_gets_both() {
    let home = instructed();
    let command = "diff ../../Projects/web/package.json ../../Projects/api/pyproject.toml";
    attached(&shell(&home, OUTSIDE, command), &[WEB, API]);
}

#[test]
fn a_linked_worktree_counts_as_its_project() {
    let home = instructed();
    let web = home.join("Projects/web");
    home.write("Projects/web/CLAUDE.md", "Prices are whole numbers.\n");
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=Jo", "-c", "user.email=jo@example.com"])
            .args(args)
            .current_dir(&web)
            .env("HOME", home.path())
            .status();
        assert!(done.expect("git runs").success());
    };
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "all"]);
    git(&["worktree", "add", "-q", "../../trees/one"]);
    attached(
        &shell(&home, OUTSIDE, "cat ../../trees/one/package.json"),
        &[WEB],
    );
}

#[test]
fn an_mcp_tool_that_names_a_path_gets_them_too() {
    let home = instructed();
    let path = home.join("Projects/web/package.json");
    let tool = "mcp__files__read";
    let out = call(&home, "one", OUTSIDE, tool, json!({"path": path}));
    attached(&out, &[WEB]);
    silent(&call(
        &home,
        "two",
        OUTSIDE,
        tool,
        json!({"query": "price"}),
    ));
}

#[test]
fn a_command_that_names_none_is_silent_and_one_nobody_can_follow_is_allowed() {
    let home = instructed();
    for command in ["ls", "echo hello", "cat \"$FILE\"", "cat $(find . -name a)"] {
        silent(&shell(&home, OUTSIDE, command));
    }
    for command in ["'", "\"", "\\", "$(", "<<", "cat <<EOF", "((", "é ñ 日本"] {
        let out = shell(&home, OUTSIDE, command);
        assert_eq!(out.code, Some(0), "{command:?}: {out:?}");
    }
}

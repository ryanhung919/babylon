//! What ticket #37 asks for, a rival package manager refused. Written from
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

fn shell(home: &Home, cwd: &str, command: &str) -> Outcome {
    call(home, "a", cwd, "Bash", json!({"command": command}))
}

#[track_caller]
fn passes(home: &Home, cwd: &str, command: &str) {
    let out = shell(home, cwd, command);
    let said = (out.code, out.stdout.as_str(), out.stderr.as_str());
    assert_eq!(said, (Some(0), "", ""), "{command} in {cwd}");
}

/// It is refused, and the refusal says each of `says`.
#[track_caller]
fn refused(home: &Home, cwd: &str, command: &str, says: &[&str]) {
    let out = shell(home, cwd, command);
    assert_eq!(out.code, Some(2), "{command} in {cwd}: {out:?}");
    for text in says {
        assert!(out.stderr.contains(text), "{command} in {cwd}: {out:?}");
    }
}

#[test]
fn a_rival_is_refused_in_one_line_with_the_evidence_and_the_equivalent() {
    let home = home();
    for (cwd, command, says) in [
        (
            "Projects/web",
            "npm install axios",
            ["npm install axios", "pnpm-lock.yaml", "pnpm add axios"],
        ),
        (
            "Projects/web/src",
            "npm install axios",
            ["npm install axios", "pnpm-lock.yaml", "pnpm add axios"],
        ),
        (
            "Projects/api",
            "pip install pandas",
            ["pip install pandas", "uv.lock", "uv add pandas"],
        ),
    ] {
        refused(&home, cwd, command, &says);
        let out = shell(&home, cwd, command);
        assert_eq!(out.stderr.lines().count(), 1, "{out:?}");
    }
}

#[test]
fn each_command_of_a_line_is_judged_on_its_own() {
    let home = home();
    for command in [
        "echo start && npm install axios",
        "pnpm build; npm install axios",
        "npm install axios | tail",
        "true || npm install axios",
    ] {
        refused(&home, "Projects/web", command, &["pnpm add axios"]);
    }
}

#[test]
fn correct_commands_and_mentions_pass_in_silence() {
    let home = home();
    for (cwd, command) in [
        ("Projects/web", "pnpm add axios"),
        ("Projects/web", "pnpm install && pnpm test"),
        ("Projects/api", "uv add pandas"),
        ("Projects/api", "uv sync"),
        ("Projects/shop", "npm install axios"),
        ("Projects/web", "echo \"npm install axios\""),
        ("Projects/web", "grep npm README.md"),
        ("Projects/web", "npm install 'axios"),
        // It names the project, but runs elsewhere.
        ("Elsewhere/unrelated", "npm install ../../Projects/web"),
    ] {
        passes(&home, cwd, command);
    }
}

#[test]
fn a_folder_that_is_no_project_is_never_policed() {
    let home = home();
    for folder in ["Elsewhere/lib", "Elsewhere/unrelated", "Projects/old"] {
        passes(&home, folder, "npm install axios");
        passes(&home, folder, "pip install pandas");
    }
}

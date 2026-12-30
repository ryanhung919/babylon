//! What ticket #66 asks for, the rule on AI attribution. Written from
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

/// It is refused in one line.
#[track_caller]
fn refused(home: &Home, cwd: &str, command: &str) {
    let out = shell(home, cwd, command);
    assert_eq!(out.code, Some(2), "{command} in {cwd}: {out:?}");
    assert_eq!(out.stderr.lines().count(), 1, "{command} in {cwd}: {out:?}");
}

const CREDITED: [&str; 7] = [
    "git commit -m 'Fix it\n\nCo-Authored-By: Claude <noreply@anthropic.com>'",
    "git commit -m 'Fix it' -m 'Co-Authored-By: Claude <noreply@anthropic.com>'",
    "git commit -m \"$(cat <<'EOF'\nFix it\n\nCo-Authored-By: Claude <noreply@anthropic.com>\nEOF\n)\"",
    "git commit -m 'Fix it\n\nCo-Authored-By: Codex <noreply@openai.com>'",
    "git add -A && git commit -m 'Fix it\n\nCo-Authored-By: Claude <noreply@anthropic.com>'",
    "gh pr create --title Fix --body 'It works.\n\nGenerated with [Claude Code](https://claude.com/claude-code)'",
    "gh pr edit 3 --body 'It works.\n\nCo-Authored-By: Claude <noreply@anthropic.com>'",
];

/// The same in a repository that declares npm, and in a new folder.
#[test]
fn a_commit_or_pull_request_that_credits_an_assistant_is_refused() {
    let home = home();
    for cwd in ["Projects/web", "Projects/shop", "Projects/idea"] {
        for command in CREDITED {
            refused(&home, cwd, command);
        }
    }
}

#[test]
fn a_person_a_mention_and_a_text_from_a_file_pass() {
    let home = home();
    for command in [
        "git commit -m 'Fix it\n\nCo-Authored-By: Jo Lee <jo@example.com>'",
        "git commit -m 'Refuse a Co-Authored-By: Claude trailer'",
        "git commit -F message.txt",
        "git commit",
        "gh pr create --title Fix --body 'It works.'",
        "gh pr create --title Fix --body-file body.md",
        "git commit -m 'whatever style'",
    ] {
        passes(&home, "Projects/web", command);
    }
}

#[test]
fn the_rule_holds_nowhere_else() {
    let home = home();
    for cwd in ["Elsewhere/lib", "Elsewhere/unrelated", "Projects/old"] {
        for command in CREDITED {
            passes(&home, cwd, command);
        }
    }
}

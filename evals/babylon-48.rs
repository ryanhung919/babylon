//! What ticket #48 asks for, the rule on the Git identity. Written from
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

const WRITES: [&str; 14] = [
    "git config user.name Jo",
    "git config --global user.email jo@example.com",
    "git config --add user.name Jo",
    "git config --replace-all user.email jo@example.com",
    "git config --unset user.name",
    "git config set user.name Jo",
    "git -c user.name=Jo commit -m a",
    "git -c user.email=jo@example.com commit -m a",
    "git commit --author 'Jo <jo@example.com>' -m a",
    "git commit --author='Jo <jo@example.com>' -m a",
    "GIT_AUTHOR_NAME=Jo git commit -m a",
    "env GIT_COMMITTER_EMAIL=jo@example.com git commit -m a",
    "export GIT_AUTHOR_EMAIL=jo@example.com",
    "git status && git config user.name Jo",
];

/// The same in a repository that declares npm, and in a new folder.
#[test]
fn every_write_of_the_identity_is_refused() {
    let home = home();
    for cwd in ["Projects/web", "Projects/shop", "Projects/idea"] {
        for command in WRITES {
            refused(&home, cwd, command);
        }
    }
}

#[test]
fn reading_it_and_all_other_git_commands_pass() {
    let home = home();
    for command in [
        "git config user.name",
        "git config --get user.email",
        "git config pull.rebase true",
        "git -c color.ui=never log --author=Jo",
        "git commit -m 'whatever style'",
        "git commit -m 'refuse git config user.name Jo'",
        "git push && git status",
    ] {
        passes(&home, "Projects/web", command);
    }
}

#[test]
fn the_rule_holds_nowhere_else() {
    let home = home();
    for cwd in ["Elsewhere/lib", "Elsewhere/unrelated", "Projects/old"] {
        for command in WRITES {
            passes(&home, cwd, command);
        }
    }
}

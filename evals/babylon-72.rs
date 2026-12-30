//! What ticket #72 asks for, the way to `babylon init`. Written from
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

fn agent(does: &str) -> String {
    let id = does.bytes().fold(7_u64, |id, byte| {
        id.wrapping_mul(31).wrapping_add(byte.into())
    });
    format!("agent-{id:x}")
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

/// Each call is another agent's first: the ticket says "refused once".
fn shell(home: &Home, cwd: &str, command: &str) -> Outcome {
    call(
        home,
        &agent(command),
        cwd,
        "Bash",
        json!({"command": command}),
    )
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

fn write(home: &Home, file: &str) -> Outcome {
    let input = json!({"file_path": home.join(file), "content": "x\n"});
    call(home, &agent(file), "Projects/idea", "Write", input)
}

#[test]
fn an_initializer_in_a_new_folder_is_refused_with_the_command_to_run() {
    let home = home();
    for (command, flag) in [
        ("uv init", "--python"),
        ("pnpm init", "--typescript"),
        ("pnpm create vite .", "--typescript"),
        ("pnpm create next-app .", "--nextjs"),
        ("npm init", "--typescript"),
        ("npm create vite .", "--typescript"),
        ("cargo init", "--rust"),
    ] {
        refused(
            &home,
            "Projects/idea",
            command,
            &["babylon init idea", flag],
        );
    }
    refused(
        &home,
        "Projects",
        "cargo new tool",
        &["babylon init", "--rust"],
    );
}

#[test]
fn what_starts_no_project_there_passes() {
    let home = home();
    for command in ["git init", "npx create-next-app@latest .", "uv init /tmp/x"] {
        passes(&home, "Projects/idea", command);
    }
}

#[test]
fn an_initializer_anywhere_else_is_not_redirected() {
    let home = home();
    home.git_repo("Projects/idea/vendor");
    for cwd in [
        "Projects/api",
        "Projects/old",
        "Projects/idea/vendor",
        "Elsewhere/unrelated",
    ] {
        for command in ["uv init", "cargo init"] {
            passes(&home, cwd, command);
        }
    }
}

#[test]
fn a_manifest_written_by_hand_is_refused_and_any_other_file_is_not() {
    let home = home();
    for (file, flag) in [
        ("pyproject.toml", "--python"),
        ("package.json", "--typescript"),
        ("Cargo.toml", "--rust"),
    ] {
        let out = write(&home, &format!("Projects/idea/{file}"));
        assert_eq!(out.code, Some(2), "{file}: {out:?}");
        for text in ["babylon init idea", flag] {
            assert!(out.stderr.contains(text), "{file}: {out:?}");
        }
        assert!(!home.join(&format!("Projects/idea/{file}")).exists());
    }
    home.git_repo("Projects/idea/vendor");
    for file in [
        "Projects/idea/notes.md",
        "Projects/idea/vendor/package.json",
        "Projects/web/tools/package.json",
        "Elsewhere/unrelated/package.json",
    ] {
        let out = write(&home, file);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{file}");
    }
}

#[test]
fn a_refusal_names_no_command_that_is_refused_there_too() {
    let home = home();
    let out = shell(&home, "Projects/idea", "pip install pandas");
    assert_eq!(out.code, Some(2), "{out:?}");
    assert!(!out.stderr.contains("uv init"), "{out:?}");
}

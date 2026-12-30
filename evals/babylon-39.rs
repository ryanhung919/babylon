//! What ticket #39 asks for, reading a command line. Written from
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
fn the_command_is_found_behind_its_wrappers() {
    let home = home();
    for command in [
        "NODE_ENV=test CI=1 npm install axios",
        "env NODE_ENV=test npm install axios",
        "command npm install axios",
        "time npm install axios",
        "time env CI=1 npm install axios",
    ] {
        refused(&home, "Projects/web", command, &["pnpm add axios"]);
    }
    let command = "PYTHONUNBUFFERED=1 pip install pandas";
    refused(&home, "Projects/api", command, &["uv add pandas"]);
}

#[test]
fn an_earlier_cd_decides_which_evidence_counts() {
    let home = home();
    for (cwd, command) in [
        ("Elsewhere/lib", "cd ~/Projects/web && npm install axios"),
        ("Elsewhere/lib", "cd ../../Projects/web; npm install axios"),
        ("Projects/shop", "cd ../web && npm install axios"),
        ("Projects/web", "cd src && npm install axios"),
        // The subshell's own `cd` ends with it.
        ("Projects/web", "(cd ../shop && npm ci); npm install axios"),
    ] {
        refused(&home, cwd, command, &["pnpm add axios"]);
    }
    for (cwd, command) in [
        ("Projects/web", "cd ../shop && npm install axios"),
        (
            "Projects/web",
            "cd ../../Elsewhere/lib && npm install axios",
        ),
        // Nobody can tell where these lead.
        ("Projects/web", "cd \"$DIR\" && npm install axios"),
        ("Projects/web", "cd $(mktemp -d) && npm install axios"),
    ] {
        passes(&home, cwd, command);
    }
}

#[test]
fn text_that_mentions_a_manager_is_no_command() {
    let home = home();
    for command in [
        "git commit -m \"docs: say pnpm, not npm install axios\"",
        "echo done # npm install axios",
        "sh -c 'npm install axios'",
        "echo $(npm install axios)",
        "cat > notes.txt <<'EOF'\nnpm install axios\nEOF",
        "grep -rn 'npm install axios' docs | head",
    ] {
        passes(&home, "Projects/web", command);
    }
}

#[test]
fn a_command_in_a_pipe_or_a_subshell_is_judged() {
    let home = home();
    for command in [
        "npm install axios 2>&1 | tail -20",
        "(npm install axios) && echo ok",
    ] {
        refused(&home, "Projects/web", command, &["pnpm add axios"]);
    }
}

/// An answer for every input: allowed or refused, never a crash.
#[test]
fn no_command_text_crashes_the_hook() {
    let home = home();
    for command in [
        "",
        " ",
        "'",
        "\"",
        "\\",
        "$(",
        "`",
        "<<",
        "cat <<EOF",
        "((",
        "))",
        "env",
        "time",
        "cd",
        "env -",
        "npm '",
        "cd 'a",
        "\u{0}",
        "é ñ 日本",
        "a=",
        "&&",
        "| |",
        ";;;",
        "{ npm",
        "$'\\x'",
    ] {
        let out = shell(&home, "Projects/web", command);
        assert!(matches!(out.code, Some(0 | 2)), "{command:?}: {out:?}");
        assert!(!out.stderr.contains("panicked"), "{command:?}: {out:?}");
        assert!(!out.stderr.contains("hook failed"), "{command:?}: {out:?}");
    }
}

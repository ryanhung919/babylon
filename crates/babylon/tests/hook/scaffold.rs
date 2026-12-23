//! Scaffolding by hand in a greenfield directory is refused with the
//! `babylon init` command to run (ADR 0015). The commands are in the corpus
//! too; here are the places, the writes and what the refusal says. Verdicts
//! written by hand.

use serde_json::json;

use super::agent::*;
use super::policy::{assert_refused, assert_verdicts, corrections, run};
use super::support::{Home, Outcome};

const IDEA: &str = "Projects/idea";
const PYTHON: &str = "~/.local/bin/babylon init idea --python";
const TYPESCRIPT: &str = "~/.local/bin/babylon init idea --typescript";
const RUST: &str = "~/.local/bin/babylon init idea --rust";
const NEXTJS: &str = "~/.local/bin/babylon init idea --typescript --nextjs";

/// Every initializer, with what is named instead of it in `idea`.
const INITIALIZERS: [(&str, &str); 13] = [
    ("uv init", PYTHON),
    ("uv init --bare", PYTHON),
    ("uv init --name a --python 3.13 --lib api", PYTHON),
    ("pnpm init", TYPESCRIPT),
    ("pnpm create vite . --template react-ts", TYPESCRIPT),
    (
        "pnpm create next-app@latest . --ts --import-alias '@/*'",
        NEXTJS,
    ),
    ("npm init -y", TYPESCRIPT),
    ("npm init", TYPESCRIPT),
    ("npm create vite@latest . -- --template vue", TYPESCRIPT),
    ("npm init create-next-app", NEXTJS),
    ("yarn create vite", TYPESCRIPT),
    ("cargo new api --lib", RUST),
    ("cargo +nightly init", RUST),
];

fn write(agent: &Session, file: &str) -> Outcome {
    agent.write(file)
}

#[test]
fn every_initializer_is_refused_in_a_greenfield_directory_and_nowhere_else() {
    each(|home, agent| {
        home.folder(&format!("{IDEA}/src"));
        for cwd in [IDEA, "Projects/idea/src"] {
            for (command, instead) in INITIALIZERS {
                assert_verdicts(agent, cwd, &[(command, Some(instead))]);
            }
        }
        // A repository with no manifest is greenfield still.
        home.git_repo("Projects/fresh");
        let fresh = Some("~/.local/bin/babylon init fresh --rust");
        assert_verdicts(agent, "Projects/fresh", &[("cargo init", fresh)]);

        home.project("Projects/web", &["package.json"]);
        home.write("Projects/draft/pyproject.toml", "");
        home.git_repo("Projects/idea/vendor");
        home.folder("Projects/dragunov-archive");
        for cwd in [
            "Projects/web",
            "Projects/draft",
            "Projects/idea/vendor",
            "Projects/dragunov-archive",
            "Elsewhere/unrelated",
        ] {
            for (command, _) in INITIALIZERS {
                let out = run(agent, "a", cwd, command);
                assert!(!out.stderr.contains("babylon init"), "{command} in {cwd}");
            }
            let own = ["uv init", "pnpm init", "npm init -y", "cargo new api"];
            assert_verdicts(agent, cwd, &own.map(|command| (command, None)));
        }
    });
}

/// The folder the project is started in decides, not the one the command
/// runs in, and gives the name if `babylon init` takes it.
#[test]
fn the_folder_an_initializer_names_decides() {
    each(|home, agent| {
        home.folder(IDEA);
        home.folder("Projects/My App");
        home.project("Projects/web", &["package.json"]);
        assert_verdicts(
            agent,
            "Projects",
            &[
                ("uv init", Some("~/.local/bin/babylon init <name> --python")),
                ("uv init idea", Some(PYTHON)),
                ("uv init ./idea/api", Some(PYTHON)),
                ("pnpm create next-app idea --ts", Some(NEXTJS)),
                // Perhaps `idea` is the value of the flag.
                (
                    "pnpm create vite --template idea",
                    Some("~/.local/bin/babylon init <name> --typescript"),
                ),
                (
                    "cargo new 'My App'",
                    Some("~/.local/bin/babylon init <name> --rust"),
                ),
                ("cargo new web", None),
                ("pnpm create vite --template react-ts web", None),
                ("pnpm create vite dragunov-archive", None),
            ],
        );
        assert_verdicts(
            agent,
            IDEA,
            &[
                ("uv init /tmp/x", None),
                ("cargo new ../../Elsewhere/x", None),
                ("uv init \"$DIR\"", None),
                ("pnpm create vite --out /tmp/x", None),
                ("pnpm create $STARTER", None),
                ("HOME=/tmp; cargo new ~/Projects/x", None),
                ("uv init ../web/api", None),
            ],
        );
        assert_verdicts(
            agent,
            "Elsewhere/unrelated",
            &[
                ("cargo new ~/Projects/idea", Some(RUST)),
                ("cd ~/Projects/idea && uv init", Some(PYTHON)),
            ],
        );
    });
}

#[test]
fn what_starts_no_project_is_not_redirected() {
    each(|home, agent| {
        home.folder(IDEA);
        let passing = [
            "git init",
            "npx create-next-app@latest .",
            "npx create-vite app",
            "uv init --script a.py",
            "uv init --help",
            "uv --directory /tmp init",
            "pnpm -C /tmp init",
            "pnpm create",
            "cargo build",
            "cargo --heard-of init",
            "echo uv init",
            "sh -c 'uv init'",
        ];
        assert_verdicts(agent, IDEA, &passing.map(|command| (command, None)));
        assert_verdicts(agent, IDEA, &[("git init && uv init", Some(PYTHON))]);
    });
}

#[test]
fn the_refusal_says_why_and_names_no_command_that_is_refused_there() {
    each(|home, agent| {
        home.folder(IDEA);
        assert_refused(
            agent,
            IDEA,
            "uv init && pip install pandas",
            "Babylon refused this command and nothing in it ran: run `~/.local/bin/babylon init \
             idea --python`, not `uv init` (a new project directly under the projects root \
             starts with it); run `~/.local/bin/babylon init idea --python` and then `uv add \
             pandas`, not `pip install pandas` (uv is declared here by Babylon's default in the \
             greenfield directory ~/Projects/idea).",
        );
        let in_root =
            "~/.local/bin/babylon init <name> --python` and then, in its folder, `uv add a";
        assert_verdicts(agent, "Projects", &[("pip install a", Some(in_root))]);
        let others = [
            "npm install axios",
            "npm create vite /tmp/x",
            "npm create vite /tmp/x --framework vue",
            "yarn create vite \"$X\"",
            "npm exec create-vite",
            "poetry add a",
            "make test",
        ];
        let initializers = INITIALIZERS.map(|(command, _)| command);
        for cwd in ["Projects", IDEA] {
            for command in initializers.iter().chain(&others) {
                let found = corrections(&run(agent, "a", cwd, command), command);
                assert_eq!(found.len(), 1, "{command} in {cwd}");
                for named in found[0].0.split('`').step_by(2) {
                    assert_verdicts(agent, cwd, &[(named, None)]);
                }
            }
        }
    });
}

/// Nothing is made or recorded by a refusal, so it is the same each time.
#[test]
fn a_write_of_a_root_manifest_is_refused_in_a_greenfield_directory() {
    each(|home, agent| {
        home.folder(IDEA);
        home.git_repo("Projects/fresh");
        let refused_with = |file: &str, instead: &str, manifest: &str| {
            let expected = format!(
                "babylon hook: Babylon refused this change and nothing was written: run \
                 `~/.local/bin/babylon init {instead}`, not a `{manifest}` written by hand (a new \
                 project directly under the projects root starts with it).\n"
            );
            let out = write(agent, file);
            let said = (out.code, out.stdout.as_str(), out.stderr.as_str());
            assert_eq!(said, (Some(2), "", expected.as_str()), "{file}");
        };
        for _ in 0..2 {
            refused_with(
                "Projects/idea/pyproject.toml",
                "idea --python",
                "pyproject.toml",
            );
        }
        refused_with(
            "Projects/idea/package.json",
            "idea --typescript",
            "package.json",
        );
        refused_with("Projects/fresh/Cargo.toml", "fresh --rust", "Cargo.toml");
        // Before the folder is there, and by another way to it.
        refused_with("Projects/new/Cargo.toml", "new --rust", "Cargo.toml");
        refused_with(
            "Projects/idea/../new/Cargo.toml",
            "new --rust",
            "Cargo.toml",
        );
        refused_with("Projects/My App/Cargo.toml", "<name> --rust", "Cargo.toml");
        assert!(!home.join("Projects/new").exists());
        assert!(!home.join("Projects/idea/pyproject.toml").exists());
    });
}

#[test]
fn any_other_write_passes() {
    each(|home, agent| {
        home.folder(IDEA);
        home.write("Projects/draft/pyproject.toml", "");
        home.folder("Projects/dragunov-archive");
        home.git_repo("Projects/idea/vendor");
        for file in [
            "Projects/idea/README.md",
            "Projects/idea/api/package.json",
            "Projects/idea/vendor/Cargo.toml",
            "Projects/idea/requirements.txt",
            "Projects/package.json",
            "Projects/draft/pyproject.toml",
            "Projects/draft/package.json",
            "Projects/dragunov-archive/Cargo.toml",
            "Elsewhere/scratch/Cargo.toml",
        ] {
            let out = write(agent, file);
            assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{file}");
        }
        home.write("Projects/package.json", "{}");
        silent(&write(agent, "Projects/package.json"));
    });
}

/// A patch that makes a manifest among other files, or moves one there.
#[test]
fn one_manifest_in_a_codex_patch_refuses_all_of_it() {
    let codex = ADAPTERS.iter().find(|one| one.name == "codex");
    on(codex.expect("codex"), |home, _| {
        home.write("Projects/idea/a.toml", "");
        let cwd = home.join(IDEA);
        for body in [
            "*** Add File: a.md\n+x\n*** Add File: Cargo.toml\n+x\n",
            "*** Update File: a.toml\n*** Move to: Cargo.toml\n@@\n-a\n+b\n",
        ] {
            let patch = format!("*** Begin Patch\n{body}*** End Patch");
            let call = json!({"tool_name": "apply_patch", "tool_input": {"command": patch}});
            let out = sent(home, "codex", "PreToolUse", "s", &cwd, call);
            refused(&out, &[RUST, "`Cargo.toml` written by hand"]);
        }
    });
}

/// Claude Code's `Edit` can create a file too.
#[test]
fn a_claude_edit_that_makes_a_manifest_is_refused() {
    on(&ADAPTERS[0], |home: &Home, _: &Session| {
        let cwd = home.folder(IDEA);
        let input = json!({"file_path": "package.json", "old_string": "", "new_string": "{}"});
        let call = json!({"tool_name": "Edit", "tool_input": input});
        let out = sent(home, "claude", "PreToolUse", "s", &cwd, call);
        refused(&out, &[TYPESCRIPT]);
    });
}

/// Without a registry nothing says what is greenfield: such a call is
/// blocked, and the last registry that was good answers instead of a bad one.
/// No path or argument crashes the hook.
#[test]
fn a_broken_registry_and_odd_input_never_let_a_manifest_through_or_crash() {
    each(|home, agent| {
        home.folder(IDEA);
        for file in [
            "Projects/idea\0/Cargo.toml",
            "Projects/idea/Cargo.toml/",
            "",
            "/",
        ] {
            let code = write(agent, file).code;
            assert!(matches!(code, Some(0 | 2)), "{file:?}: {code:?}");
        }
        let many = format!("cargo new {}", "a ".repeat(50_000));
        let words = format!("pnpm create vite --x {}", "a ".repeat(50_000));
        for command in [
            &many,
            &words,
            "uv init ''",
            "uv init \0",
            "cargo new -",
            "uv init --",
        ] {
            let code = run(agent, "a", IDEA, command).code;
            assert!(matches!(code, Some(0 | 2)), "{code:?}");
        }
        home.write("Projects/babylon/config/projects.toml", "not = [toml");
        assert_eq!(write(agent, "Projects/idea/Cargo.toml").code, Some(2));
        assert_eq!(run(agent, "a", IDEA, "cargo init").code, Some(2));
    });
}

//! What a shell command, an MCP tool or an unknown tool touches (ADR 0010):
//! each scenario replayed through every adapter.

use serde_json::{Value, json};

use super::agent_state::{sent, start};
use super::gate::{Session, UNPROVEN, attached, each, refused, silent};
use super::support::{Home, Outcome};

/// The folder outside every project that calls are made from.
const OUTSIDE: &str = "Elsewhere/unrelated";
const DRAGUNOV: &str = "Projects/dragunov";
const NODAL: &str = "SMU/x-men";

/// A call of `tool` with `input` in `cwd`, by the agent `who`: each has
/// state of its own, so each call is a first one.
fn call(agent: &Session, who: &str, cwd: &str, tool: &str, input: Value) -> Outcome {
    let call = json!({"tool_name": tool, "tool_input": input, "agent_id": who});
    let cwd = agent.home.join(cwd);
    sent(
        agent.home,
        agent.adapter.name,
        "PreToolUse",
        "s",
        &cwd,
        call,
    )
}

fn shell(agent: &Session, who: &str, cwd: &str, command: &str) -> Outcome {
    call(agent, who, cwd, "Bash", json!({"command": command}))
}

/// Gives the second project instructions, and the first a linked worktree
/// with its own, reached from `OUTSIDE` as `tree`, and the project itself as
/// `link`.
fn furnish(home: &Home, agent: &Session) {
    home.write(&format!("{NODAL}/{}", agent.adapter.file), "Nodal.\n");
    home.write(&format!("{OUTSIDE}/tree/{}", agent.adapter.file), "Tree.\n");
    let git = format!("{DRAGUNOV}/.git/worktrees/tree");
    home.write(&format!("{git}/commondir"), "../..\n");
    let gitdir = format!("gitdir: {}\n", home.join(&git).display());
    home.write(&format!("{OUTSIDE}/tree/.git"), &gitdir);
    let link = home.join(&format!("{OUTSIDE}/link"));
    std::os::unix::fs::symlink(home.join(DRAGUNOV), link).expect("a symlink");
}

/// Reads and writes alike: a command is never sorted into one or the other,
/// and never refused.
#[test]
fn a_command_that_names_a_project_gets_its_chain_in_every_form() {
    each(|home, agent| {
        furnish(home, agent);
        let absolute = home.join(DRAGUNOV).display().to_string();
        let up = format!("../../{DRAGUNOV}");
        let named = [
            (OUTSIDE, format!("cd {up} && ls")),
            (OUTSIDE, format!("cd {up};ls")),
            (OUTSIDE, format!("git -C {up} status")),
            (OUTSIDE, format!("cat {absolute}/README.md")),
            (OUTSIDE, format!("echo x >'{absolute}/new file'")),
            (OUTSIDE, format!("cd ~/{DRAGUNOV}")),
            (OUTSIDE, format!("git --git-dir={up}/.git log")),
            (OUTSIDE, format!("sh -c 'cd {up} && ls'")),
            (OUTSIDE, format!("make -C{up}")),
            (OUTSIDE, format!("cc -I/no-such -I{absolute}/include a.c")),
            (OUTSIDE, format!("docker run -v {absolute}:/app node")),
            (OUTSIDE, format!("docker run -v{up}:/app node")),
            (
                OUTSIDE,
                format!("PYTHONPATH=/no-such:{absolute} python a.py"),
            ),
            (OUTSIDE, format!("echo '{absolute}/a.rs:12:3 error'")),
            (OUTSIDE, "ls link/api".to_string()),
            (OUTSIDE, "cat link".to_string()),
            ("Projects", "git -C dragunov log".to_string()),
            ("Projects", "make -C ./dragunov".to_string()),
            (DRAGUNOV, "ls".to_string()),
            (DRAGUNOV, String::new()),
        ];
        for (number, (cwd, command)) in named.iter().enumerate() {
            let out = shell(agent, &format!("a{number}"), cwd, command);
            assert_ne!(out.stdout, "", "{command}");
            attached(&out, &["Rules.", "project `dragunov`"]);
        }
        let out = shell(agent, "tree", OUTSIDE, "cat tree/a.txt");
        let text = attached(&out, &["Tree.", "project `dragunov`"]);
        assert!(!text.contains("Rules."), "{text}");
        // Down to the folder of the path it names.
        let out = shell(agent, "api", OUTSIDE, "cat link/api/a.txt");
        attached(&out, &[&format!("--- api/{} ---", agent.adapter.file)]);
    });
}

/// One command brings the chain of each project it names, and runs. What
/// else is called in that response gets no second copy: a command runs, and
/// a write is refused, since the model has seen nothing yet. After the
/// response boundary the write passes.
#[test]
fn a_command_gets_each_projects_chain_and_a_write_waits_for_the_boundary() {
    each(|home, agent| {
        furnish(home, agent);
        let agent = &Session {
            subagent: Some("a"),
            ..*agent
        };
        let command = format!("diff ~/{DRAGUNOV}/a ~/{NODAL}/b tree/c");
        let ask = || shell(agent, "a", OUTSIDE, &command);
        attached(&ask(), &["Rules.", "Nodal.", "Tree."]);
        silent(&ask());
        silent(&shell(agent, "a", NODAL, "make test"));
        let writes = [DRAGUNOV, NODAL].map(|project| format!("{project}/a.txt"));
        for file in &writes {
            let out = agent.write(file);
            refused(&out, &[UNPROVEN]);
            for text in ["Rules.", "Nodal."] {
                assert!(!out.stderr.contains(text), "{}", out.stderr);
            }
        }
        agent.boundary();
        writes.iter().for_each(|file| silent(&agent.write(file)));
        silent(&ask());
        // The other way round: the write's refusal brings the chain.
        let other = Session {
            subagent: Some("b"),
            ..*agent
        };
        refused(&other.write(&writes[0]), &["Rules."]);
        silent(&shell(agent, "b", DRAGUNOV, "make test"));
        other.boundary();
        silent(&other.write(&writes[0]));
    });
}

/// The strings of its input are what an MCP or an unknown tool names, at
/// any depth.
#[test]
fn an_mcp_tool_and_an_unknown_tool_get_the_chain_for_a_path_in_their_input() {
    each(|home, agent| {
        let path = home.join(DRAGUNOV).display().to_string();
        for (number, tool) in ["mcp__s__t", "SomeTool"].into_iter().enumerate() {
            for (deeper, input) in [
                json!({"path": path}),
                json!({"n": 1, "all": [{"to": format!("../../{DRAGUNOV}/a")}]}),
                json!({"command": format!("cd {path} && ls")}),
            ]
            .into_iter()
            .enumerate()
            {
                let out = call(agent, &format!("a{number}{deeper}"), OUTSIDE, tool, input);
                attached(&out, &["Rules."]);
            }
            let who = format!("in{number}");
            attached(&call(agent, &who, DRAGUNOV, tool, json!({})), &["Rules."]);
            // A key names nothing, and no input is invalid.
            for input in [
                json!({}),
                json!({path.clone(): 1}),
                json!(null),
                json!("a b"),
            ] {
                silent(&call(agent, "none", OUTSIDE, tool, input));
            }
        }
    });
}

/// ADR 0010's best effort: a path that is not written out in the command
/// is not seen, and the command is allowed. The last one names a folder
/// from where its own `cd` went.
#[test]
fn a_command_whose_path_cannot_be_seen_or_that_names_none_is_silent() {
    each(|home, agent| {
        home.write(
            &format!("{OUTSIDE}/run.sh"),
            &format!("cd ~/{DRAGUNOV} && ls\n"),
        );
        for command in [
            "",
            "ls -la | wc -l",
            "echo 'unclosed",
            "cat \0 \\",
            "cat $HOME/Projects/dragunov/a",
            "cat \"${DIR}/dragunov/a\"",
            "cat $(printf '%s/dragunov/a' \"$DIR\")",
            "cat ../../Projects/{dragunov,other}/a",
            "curl -d @../../Projects/dragunov/a localhost",
            "cat $'../../Projects/dragunov/a'",
            "sh run.sh",
            "cd ../../Projects && cat dragunov/a",
        ] {
            silent(&shell(agent, "a", OUTSIDE, command));
        }
    });
}

/// A patch that Codex finds inside a shell command comes as a call of its
/// own, which carries `parent_tool_use_id` (facts B6): the files it names
/// decide, as for a direct one, and not the folder it is made in. The
/// command itself comes first, and its chain is not yet seen by then.
#[test]
fn a_patch_inside_a_shell_command_is_gated_by_the_files_it_names() {
    each(|home, agent| {
        if agent.adapter.reads {
            return;
        }
        let text = |file: &str| format!("*** Begin Patch\n*** Add File: {file}\n+x\n*** End Patch");
        let patch = |who: &str, cwd: &str, file: &str| {
            let text = text(file);
            let call = json!({
                "tool_name": "apply_patch",
                "tool_input": {"command": text},
                "agent_id": who,
                "parent_tool_use_id": "exec-00000000-0000-0000-0000-000000000000",
                "workspace_cwd": home.join(OUTSIDE),
            });
            sent(home, "codex", "PreToolUse", "s", &home.join(cwd), call)
        };
        let relative = format!("../../{DRAGUNOV}/a.txt");
        refused(&patch("a", OUTSIDE, &relative), &["Rules."]);
        silent(&patch("b", OUTSIDE, "a.txt"));
        silent(&patch("c", DRAGUNOV, "../../Elsewhere/a.txt"));
        refused(&patch("d", DRAGUNOV, "a.txt"), &["Rules."]);
        let command = format!("apply_patch <<'EOF'\n{}\nEOF", text("a.txt"));
        attached(&shell(agent, "e", DRAGUNOV, &command), &["Rules."]);
        refused(&patch("e", DRAGUNOV, "a.txt"), &[UNPROVEN]);
    });
}

/// A rule that names the paths it applies to comes with a command that
/// makes such a file, and with no other.
#[test]
fn a_rule_for_some_paths_comes_with_a_command_that_names_one() {
    each(|home, agent| {
        if !agent.adapter.imports {
            return;
        }
        let rule = "---\npaths: \"*.rs\"\n---\nRust rule.\n";
        home.write(&format!("{DRAGUNOV}/.claude/rules/rust.md"), rule);
        start(home, agent.adapter.name, "s", "startup");
        let ask = |command: &str| {
            let input = json!({"tool_name": "Bash", "tool_input": {"command": command}});
            let cwd = home.join(DRAGUNOV);
            sent(home, agent.adapter.name, "PreToolUse", "s", &cwd, input)
        };
        silent(&ask("touch new.txt"));
        attached(&ask("touch new.rs"), &["Rust rule."]);
    });
}

/// However long the command, a project named early gives its chain. How long the
/// rest is looked at is tested in `src/hook.rs`, on a clock of its own.
#[test]
fn a_very_long_command_hides_no_project_named_early() {
    each(|_, agent| {
        let long = |piece: &dyn Fn(usize) -> String, count: usize| -> String {
            (0..count).map(|n| format!(" {}", piece(n))).collect()
        };
        let deep = "/x".repeat(400);
        for (number, rest) in [
            long(&|n| format!("word{n}"), 300_000),
            long(&|n| format!("../..{deep}{n}"), 3_000),
            long(&|n| format!("../x{n}"), 3_000),
        ]
        .into_iter()
        .enumerate()
        {
            let command = format!("cat ../../{DRAGUNOV}/a{rest}");
            let out = shell(agent, &format!("a{number}"), OUTSIDE, &command);
            attached(&out, &["Rules."]);
        }
    });
}

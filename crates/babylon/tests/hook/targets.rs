//! What a shell command, an MCP tool or an unknown tool touches (ADR 0010):
//! each scenario replayed through every adapter.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::agent_state::{sent, start};
use super::gate::{Session, each, refused, silent};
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

/// Reads and writes alike: a command is never sorted into one or the other.
#[test]
fn a_command_that_names_a_project_is_refused_in_every_form() {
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
            (OUTSIDE, "ls link/api".to_string()),
            (OUTSIDE, "cat link".to_string()),
            ("Projects", "git -C dragunov log".to_string()),
            ("Projects", "make -C ./dragunov".to_string()),
            (DRAGUNOV, "ls".to_string()),
            (DRAGUNOV, String::new()),
        ];
        for (number, (cwd, command)) in named.iter().enumerate() {
            let out = shell(agent, &format!("a{number}"), cwd, command);
            assert_eq!(out.code, Some(2), "{command}");
            refused(&out, &["Rules.", "project `dragunov`"]);
        }
        let out = shell(agent, "tree", OUTSIDE, "cat tree/a.txt");
        refused(&out, &["Tree.", "project `dragunov`"]);
        assert!(!out.stderr.contains("Rules."), "{}", out.stderr);
        // Down to the folder of the path it names.
        let out = shell(agent, "api", OUTSIDE, "cat link/api/a.txt");
        refused(&out, &[&format!("--- api/{} ---", agent.adapter.file)]);
    });
}

#[test]
fn a_command_that_names_several_projects_is_refused_once_with_each_chain() {
    each(|home, agent| {
        furnish(home, agent);
        let command = format!("diff ~/{DRAGUNOV}/a ~/{NODAL}/b tree/c");
        let ask = || shell(agent, "a", OUTSIDE, &command);
        refused(&ask(), &["Rules.", "Nodal.", "Tree."]);
        let boundary = json!({"kind": "sampling", "agent_id": "a"});
        let (name, event) = (agent.adapter.name, agent.adapter.boundary);
        let cwd = home.join(OUTSIDE);
        silent(&sent(home, name, event, "s", &cwd, boundary));
        silent(&ask());
        silent(&shell(agent, "a", NODAL, "make test"));
    });
}

/// The strings of its input are what an MCP or an unknown tool names, at
/// any depth.
#[test]
fn an_mcp_tool_and_an_unknown_tool_are_refused_for_a_path_in_their_input() {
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
                refused(&out, &["Rules."]);
            }
            let who = format!("in{number}");
            refused(&call(agent, &who, DRAGUNOV, tool, json!({})), &["Rules."]);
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
            "sh run.sh",
            "cd ../../Projects && cat dragunov/a",
        ] {
            silent(&shell(agent, "a", OUTSIDE, command));
        }
    });
}

/// A patch that Codex finds inside a shell command comes as a call of its
/// own, which carries `parent_tool_use_id` (facts B6): the files it names
/// decide, as for a direct one, and not the folder it is made in.
#[test]
fn a_patch_inside_a_shell_command_is_gated_by_the_files_it_names() {
    each(|home, agent| {
        if agent.adapter.reads {
            return;
        }
        let patch = |who: &str, cwd: &str, file: &str| {
            let text = format!("*** Begin Patch\n*** Add File: {file}\n+x\n*** End Patch");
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
        refused(&ask("touch new.rs"), &["Rust rule."]);
    });
}

/// However long the command, a project named early is gated, and the hook
/// ends long before the provider's timeout of 5 seconds. A project named
/// after 1,000 other paths, 5,000 names in them or 10,000 other words is
/// not looked for: the best effort the module documents.
#[test]
fn a_very_long_command_takes_bounded_time_and_hides_no_project_named_early() {
    each(|_, agent| {
        let long = |piece: &dyn Fn(usize) -> String, count: usize| -> String {
            (0..count).map(|n| format!(" {}", piece(n))).collect()
        };
        let deep = "/x".repeat(400);
        let words = long(&|n| format!("word{n}"), 300_000);
        let paths = long(&|n| format!("../..{deep}{n}"), 3_000);
        let short = long(&|n| format!("../x{n}"), 3_000);
        let few = long(&|n| format!("word{n}"), 5_000);
        let project = format!("cat ../../{DRAGUNOV}/a");
        for (number, (command, gated)) in [
            (format!("{project}{words}"), true),
            (format!("{project}{paths}"), true),
            (format!("echo{few} && {project}"), true),
            (format!("echo{words} && {project}"), false),
            (format!("echo{paths} && {project}"), false),
            (format!("{project}{short}"), true),
            (format!("echo{short} && {project}"), false),
        ]
        .into_iter()
        .enumerate()
        {
            let started = Instant::now();
            let out = shell(agent, &format!("a{number}"), OUTSIDE, &command);
            let took = started.elapsed();
            if gated {
                refused(&out, &["Rules."]);
            } else {
                silent(&out);
            }
            assert!(took < Duration::from_secs(4), "{number}: {took:?}");
        }
    });
}

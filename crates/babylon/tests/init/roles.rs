//! The roles subagents take in a new project, and the generator it owns.

use crate::machine::{Machine, fails, said, succeeds};
use crate::support::real_program;

const CATALOG: &str = "Projects/demo/docs/agents/roles.toml";
const SCOUT: &str = "Projects/demo/.claude/agents/scout.md";

#[test]
fn a_project_has_a_cheap_scout_that_only_reads_for_both_providers() {
    let machine = Machine::new();
    machine.create_demo();

    let claude = machine.home.read(SCOUT);
    let (settings, _) = claude.split_once("\n---\n").expect("frontmatter");
    for line in ["model: haiku", "tools: Bash, Read", "omitClaudeMd: true"] {
        assert!(settings.lines().any(|found| found == line), "{claude}");
    }
    let codex = machine.home.read("Projects/demo/.codex/agents/scout.toml");
    assert!(
        codex.contains("\nsandbox_mode = \"read-only\"\n"),
        "{codex}"
    );
    let config = machine.home.read("Projects/demo/.codex/config.toml");
    assert!(config.contains("max_concurrent_threads_per_session = 3"));
    for (role, settings) in [
        (
            "implementer",
            [
                "effort: medium",
                "isolation: worktree",
                "tools: Bash, Read, Edit, Write, Skill",
            ],
        ),
        (
            "reviewer",
            ["model: opus", "effort: high", "tools: Bash, Read, Skill"],
        ),
    ] {
        let text = machine
            .home
            .read(&format!("Projects/demo/.claude/agents/{role}.md"));
        for line in settings {
            assert!(text.lines().any(|found| found == line), "{text}");
        }
    }
    let agents = machine.home.read("Projects/demo/AGENTS.md");
    assert!(agents.contains("`docs/agents/roles.toml`"), "{agents}");
}

#[test]
fn the_check_fails_until_the_role_files_match_the_catalog() {
    let machine = Machine::new();
    machine.create_demo();
    succeeds(&machine.just(&["agents-check"]));
    let given = machine.home.read(SCOUT);

    machine.home.write(SCOUT, &given.replace("haiku", "opus"));
    fails(
        &machine.just(&["check"]),
        "Out of date: .claude/agents/scout.md",
    );
    succeeds(&machine.just(&["agents"]));
    assert_eq!(machine.home.read(SCOUT), given);

    let catalog = machine.home.read(CATALOG);
    let role = "\n[merger]\ndescription = \"Merges.\"\nmodel_tier = \"routine\"\n\
                effort = \"low\"\ninstructions = \"Merge it.\"\n";
    machine.home.write(CATALOG, &format!("{catalog}{role}"));
    fails(
        &machine.just(&["check"]),
        "Out of date: .codex/agents/merger.toml",
    );
    succeeds(&machine.just(&["agents"]));
    succeeds(&machine.just(&["check"]));

    // A role taken out of the catalog leaves no file behind unnoticed.
    machine.home.write(CATALOG, &catalog);
    fails(
        &machine.just(&["check"]),
        "No catalog entry for .claude/agents/merger.md",
    );
}

/// A clone needs only `just`, so a machine that can't run the generator still
/// passes its check. CI never skips one.
#[test]
fn without_uv_or_a_recent_python_only_ci_insists_on_the_comparison() {
    let machine = Machine::new();
    machine.create_demo();
    machine.stand_in("old/python3", "exit 1");
    let folder = machine.home.join("Projects/demo");
    let tools = machine.home.join("old");
    machine
        .home
        .symlink(&machine.home.join("tools/just"), "old/just");
    let path = format!("{}:/usr/bin:/bin", tools.display());
    let run = |env: &[(&str, &str)], recipe| machine.run_in(&folder, &path, env, "just", &[recipe]);

    let local = run(&[], "agents-check");
    succeeds(&local);
    assert!(said(&local).contains("this needs uv"), "{}", said(&local));
    fails(&run(&[("CI", "true")], "agents-check"), "this needs uv");
    fails(&run(&[], "agents"), "this needs uv");
}

#[test]
fn a_recent_python_does_where_there_is_no_uv() {
    let machine = Machine::new();
    machine.create_demo();
    let found = machine.in_demo("uv", &["python", "find", ">=3.11"]);
    let python = said(&found);
    machine.stand_in(
        "recent/python3",
        &format!(
            "echo \"$*\" >> \"$HOME/python-log\"\nexec '{}' \"$@\"",
            python.trim()
        ),
    );
    machine.home.symlink(&real_program("just"), "recent/just");
    let path = format!("{}:/usr/bin:/bin", machine.home.join("recent").display());
    let folder = machine.home.join("Projects/demo");

    succeeds(&machine.run_in(&folder, &path, &[("CI", "true")], "just", &["agents-check"]));

    let log = machine.home.read("python-log");
    assert!(log.ends_with("scripts/sync_agents.py --check\n"), "{log}");
}

#[test]
fn a_role_or_a_catalog_of_the_owner_stays_and_stops_no_run() {
    let mine = "---\nname: reviewer\ndescription: Mine.\n---\nReview.\n";
    let own = ".claude/agents/reviewer.md";
    let machine = Machine::new();
    machine.home.write(&format!("Projects/demo/{own}"), mine);
    machine.create_demo();
    assert_eq!(
        machine.git_says(&["show", &format!("HEAD:{own}")]),
        mine.trim_end()
    );
    succeeds(&machine.just(&["agents"]));
    assert_eq!(machine.home.read(&format!("Projects/demo/{own}")), mine);

    let machine = Machine::new();
    let catalog = "[helper]\ndescription = \"Helps.\"\nmodel_tier = \"routine\"\n\
                   effort = \"low\"\ninstructions = \"Help.\"\n";
    machine.home.write(CATALOG, catalog);
    // Only what the owner's catalog lacks files for is in the way.
    let out = machine.babylon(&["init", "demo", "--python", "--local"]);
    assert!(
        out.stderr.contains("Out of date: .claude/agents/helper.md"),
        "{out:?}"
    );
    assert!(!out.stderr.contains("No catalog entry"), "{out:?}");
    succeeds(&machine.just(&["agents"]));
    machine.create_demo();
    assert_eq!(machine.home.read(CATALOG), catalog);
    assert!(!machine.home.join(SCOUT).exists());
}

#[test]
fn a_setting_that_would_widen_a_role_unnoticed_is_refused() {
    let machine = Machine::new();
    machine.create_demo();
    let role = "[r]\ndescription = \"R.\"\nmodel_tier = \"routine\"\neffort = \"low\"\n\
                instructions = \"R.\"\n";
    let list = "tools is a list of one or more tool names";
    for (settings, why) in [
        ("tools = []", list),
        ("tools = \"Read\"", list),
        ("review_only = true\ntools = [\"Bash, Edit\"]", list),
        ("tools = [\"Read\\nmodel: opus\"]", list),
        (
            "review_only = true\ntools = [\"Edit\"]",
            "has no tool that edits",
        ),
        (
            "review_only = true\ntools = [\"Write(docs)\"]",
            "has no tool that edits",
        ),
        (
            "read_only = true\ntools = [\"Edit\"]",
            "has its tools already",
        ),
        ("read_only = \"yes\"", "are true or false"),
        ("readonly = true", "unknown settings: readonly"),
    ] {
        machine.home.write(CATALOG, &format!("{role}{settings}\n"));
        fails(&machine.just(&["agents"]), why);
    }
}

#[test]
fn a_commit_of_a_role_file_that_differs_from_the_catalog_is_stopped() {
    let machine = Machine::new();
    machine.create_demo_with_hooks();
    let given = machine.home.read(SCOUT);
    machine.home.write(SCOUT, &given.replace("haiku", "opus"));
    machine.stage();

    fails(
        &machine.commit("chore: change the scout"),
        "Out of date: .claude/agents/scout.md",
    );
}

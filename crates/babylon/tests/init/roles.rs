//! The roles subagents take in a new project, and the generator it owns.

use crate::machine::{Machine, fails, said, succeeds};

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
    let agents = machine.home.read("Projects/demo/AGENTS.md");
    for role in ["scout", "implementer", "reviewer"] {
        assert!(agents.contains(&format!("`{role}`")), "{agents}");
    }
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

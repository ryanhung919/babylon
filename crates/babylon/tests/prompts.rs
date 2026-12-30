//! `babylon prompts`: wording that costs agents tokens without better results.

mod support;

use serde_json::{Value, json};
use support::Home;

/// The report on a file `name` that holds `text`.
fn report(name: &str, text: &str) -> Value {
    let home = Home::new();
    let file = home.write(name, text);
    let out = home
        .babylon(["prompts", "--json", &file.to_string_lossy()])
        .run();
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    serde_json::from_str(&out.stdout).expect("a JSON report")
}

/// Each finding in `text`, as its line and the words found.
fn found_in(name: &str, text: &str) -> Vec<(u64, String)> {
    report(name, text)["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|finding| {
            let words = finding["found"].as_str().expect("words").to_string();
            (finding["line"].as_u64().expect("a line"), words)
        })
        .collect()
}

fn found(text: &str) -> Vec<(u64, String)> {
    found_in("rules.md", text)
}

#[test]
fn a_finding_names_the_place_the_effect_the_source_and_what_to_write() {
    let home = Home::new();
    let file = home.write(
        "rules.md",
        "# Rules\n\nRun the tests.\nThen double-check your work.\n",
    );
    let file = file.canonicalize().expect("a real path");
    let path = file.to_string_lossy().into_owned();

    let out = home.babylon(["prompts", &path]).run();

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        out.stdout,
        format!(
            "{path}:4: double check\n  \
             effect: 23% more cost, no better results \
             (https://claude.dev/blog/unhobbling-agent-harnesses/)\n  \
             instead: name the command that must pass, or the behaviour to show\n\
             1 finding in 1 file\n"
        )
    );
    assert_eq!(
        report("rules.md", "Double-check it.\n")["findings"][0]["source"],
        json!("https://claude.dev/blog/unhobbling-agent-harnesses/")
    );
}

#[test]
fn every_measured_wording_is_found() {
    for (text, words) in [
        ("Please double check the result.", "double check"),
        ("Be extra careful with dates.", "Be extra careful"),
        (
            "Always use the security specialist.",
            "Always use the security specialist",
        ),
        ("You must delegate searches.", "must delegate"),
        ("Run a reviewer after every step.", "reviewer after every"),
        (
            "First compare several approaches.",
            "compare several approaches",
        ),
        ("Think deeply about the design.", "Think deeply"),
        ("You MUST call it first.", "MUST"),
    ] {
        assert_eq!(found(text), [(1, words.to_string())], "{text}");
    }
}

#[test]
fn a_phrase_is_found_across_a_line_break_and_named_by_its_first_line() {
    assert_eq!(
        found("Now double\ncheck it.\n"),
        [(1, "double check".to_string())]
    );
}

#[test]
fn text_about_the_wording_is_not_flagged() {
    for text in [
        "Set thoroughness with the effort level, not with \"be careful\" or \"double-check\".",
        "Write a finish line instead of `double-check your work`.",
        "The phrase \"be careful\" costs tokens.",
        "The phrase \u{201c}think deeply\u{201d} costs tokens.",
        "Do not ask an agent to double-check its work.",
        "Never tell it to think deeply.",
        "```\nDouble-check your work.\n```",
        "~~~text\nYou MUST do it.\n~~~",
        "> Be extra careful.",
        "Name it `MUST_RUN`.",
    ] {
        assert_eq!(found(text), [], "{text}");
    }
}

#[test]
fn wording_after_a_closed_fence_or_an_unclosed_quote_is_still_read() {
    assert_eq!(
        found("```\ncode\n```\nThink deeply.\n"),
        [(4, "Think deeply".to_string())]
    );
    assert_eq!(
        found("A 5\" pipe. Think deeply.\n"),
        [(1, "Think deeply".to_string())]
    );
}

#[test]
fn a_denial_covers_its_own_sentence_only() {
    assert_eq!(
        found("Do not guess. Double-check the date.\n"),
        [(1, "Double check".to_string())]
    );
}

#[test]
fn an_order_after_a_colon_still_shouts() {
    assert_eq!(found("Note: NEVER do it.\n"), [(1, "NEVER".to_string())]);
}

#[test]
fn capitals_are_found_once_a_sentence_and_not_in_a_title() {
    assert_eq!(
        found("You MUST do this and NEVER that.\n"),
        [(1, "MUST".to_string())]
    );
    for label in [
        "IMPORTANT\n\nRead this.\n",
        "**Impact: CRITICAL (directly affects loading)**\n",
        "| Waterfalls | CRITICAL | `async-` |\n",
    ] {
        assert_eq!(found(label), [], "{label}");
    }
}

#[test]
fn asking_haiku_for_a_real_check_is_not_flagged() {
    let agent = |model: &str| {
        format!(
            "---\nname: scout\nmodel: {model}\n---\n\
             Double-check with the test command. Report the lines found.\n"
        )
    };
    assert_eq!(found_in("agents/scout.md", &agent("haiku")), []);
    assert_eq!(
        found_in("agents/scout.md", &agent("opus")),
        [(5, "Double check".to_string())]
    );
    assert_eq!(found("Tell Haiku to double-check with a command.\n"), []);
    // Only the check helped it.
    assert_eq!(
        found("Tell Haiku to think deeply.\n"),
        [(1, "think deeply".to_string())]
    );
}

#[test]
fn an_agent_definition_without_a_finish_line_is_reported() {
    let agent = |text: &str| format!("---\nname: scout\ndescription: Looks.\n---\n{text}\n");
    let missing = [(1, "no finish line".to_string())];
    for text in ["Look around.", "Never watch its output."] {
        assert_eq!(found_in("agents/scout.md", &agent(text)), missing, "{text}");
    }
    for finish in [
        "Report the file and line.",
        "`just check` must pass.",
        "Finish line: the tests pass.",
    ] {
        assert_eq!(found_in("agents/scout.md", &agent(finish)), [], "{finish}");
    }
    // A document in such a folder, and an agent's text elsewhere.
    assert_eq!(found_in("agents/README.md", "Look around.\n"), []);
    assert_eq!(found_in("notes/scout.md", &agent("Look around.")), []);
}

#[test]
fn a_tour_of_the_repository_is_reported_in_the_files_always_given() {
    let text = "# Shop\n\n## Project structure\n\n- `src`: code\n";
    let tour = [(3, "Project structure".to_string())];
    assert_eq!(found_in("AGENTS.md", text), tour);
    assert_eq!(found_in("CLAUDE.md", text), tour);
    assert_eq!(found_in("README.md", text), []);
}

#[test]
fn without_a_path_the_owners_and_the_repositorys_files_are_read_once_each() {
    let home = Home::new();
    let shop = home.git_repo("Projects/shop");
    let costly = "Think deeply.\n";
    let shared = home.write("rules/shared.md", costly);
    for link in [".claude/CLAUDE.md", ".codex/AGENTS.md"] {
        home.symlink(&shared, link);
    }
    home.write(".claude/skills/a/SKILL.md", costly);
    home.write(".agents/skills/b/SKILL.md", costly);
    home.write("Projects/shop/AGENTS.md", costly);
    home.write("Projects/shop/.claude/agents/c.md", costly);
    // Not given to an agent by itself, or not Markdown.
    home.write("Projects/shop/README.md", costly);
    home.write(".claude/skills/a/run.sh", costly);
    // Not the owner's to edit.
    home.write(".claude/skills/.trash/d/SKILL.md", costly);
    home.write(".claude/skills/synced/e/SKILL.md", costly);
    // A folder that holds itself.
    home.symlink(&home.join(".claude/skills"), ".claude/skills/a/again");
    let below = home.folder("Projects/shop/src");
    let before = home.files();

    let out = home
        .babylon(["prompts", "--json"])
        .current_dir(&below)
        .run();

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    let report: Value = serde_json::from_str(&out.stdout).expect("a JSON report");
    let root = home.path().canonicalize().expect("a real path");
    let mut files: Vec<_> = report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|finding| {
            let file = finding["file"].as_str().expect("a file");
            let file = std::path::Path::new(file).strip_prefix(&root);
            file.expect("in the home").to_string_lossy().into_owned()
        })
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            ".agents/skills/b/SKILL.md",
            ".claude/skills/a/SKILL.md",
            "Projects/shop/.claude/agents/c.md",
            "Projects/shop/AGENTS.md",
            "rules/shared.md",
        ]
    );
    assert_eq!(report["files"], 5);
    assert!(support::changes(&before, &home.files()).is_empty());
    assert!(shop.exists());
}

#[test]
fn a_folder_that_is_named_is_read_whole() {
    let home = Home::new();
    home.write("skills/.hidden/a.md", "Think deeply.\n");
    home.write("skills/synced/b.md", "Think deeply.\n");
    let folder = home.join("skills").to_string_lossy().into_owned();
    let out = home.babylon(["prompts", &folder]).run();
    assert!(out.stdout.ends_with("2 findings in 2 files\n"), "{out:?}");
}

#[test]
fn a_path_that_is_not_there_is_an_error_and_a_flag_it_does_not_know_a_usage_error() {
    let home = Home::new();
    let out = home.babylon(["prompts", "/nowhere/at/all.md"]).run();
    assert_eq!(
        (out.code, out.stderr.as_str()),
        (Some(1), "babylon: there is no /nowhere/at/all.md\n")
    );
    let out = home.babylon(["prompts", "--fix"]).run();
    assert_eq!(out.code, Some(2));
}

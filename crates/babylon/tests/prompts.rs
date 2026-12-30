//! `babylon prompts`: wording that costs agents tokens without better results.

mod support;

use std::path::Path;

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

/// The figures are those of the ticket and of the page each finding names.
#[test]
fn every_wording_is_found_with_its_effect_and_source() {
    const ANTHROPIC: &str = "https://claude.dev/blog/unhobbling-agent-harnesses/";
    const REASONING: &str = "https://arxiv.org/html/2608.01347";
    let groups: [(&str, &str, &[&str]); 7] = [
        (
            "23% more cost, no better results",
            ANTHROPIC,
            &[
                "Please [double check] the result.",
                "Finish by [double checking] it.",
            ],
        ),
        (
            "11% more cost",
            ANTHROPIC,
            &[
                "[Be extra careful] with dates.",
                "[Be very careful] here.",
                "[Be careful] here.",
            ],
        ),
        (
            "55% more cost",
            ANTHROPIC,
            &[
                "[Always use the security specialist].",
                "You [must use a specialist].",
                "[Always use a subagent].",
                "You [must use the search subagent].",
                "You [must use the subagent] `scout`.",
                "You [must delegate] searches.",
                "[Always delegate] searches.",
            ],
        ),
        (
            "89% more cost, no better results",
            ANTHROPIC,
            &[
                "Run a [reviewer after every step].",
                "Run a [reviewer after each step].",
                "Put a [reviewer on every tool call].",
                "Ask for a [review after every edit].",
                "Ask for a [review after each change].",
                "[Review every step].",
                "[Review each step].",
            ],
        ),
        (
            "2.4 to 7.4 times the reasoning, no more tasks solved",
            REASONING,
            &[
                "First [compare several approaches].",
                "[Develop several distinct approaches] to this fix.",
                "[Consider multiple approaches].",
                "[Explore multiple possible approaches].",
            ],
        ),
        (
            "1.6 to 2.2 times the reasoning, no better results",
            REASONING,
            &["[Think deeply] about it.", "[Think very deeply]."],
        ),
        (
            "not measured; Anthropic advises plain wording for recent models",
            "https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/\
             claude-prompting-best-practices",
            &[
                "You [MUST] call it first.",
                "[ALWAYS] run it.",
                "Do it and [NEVER] stop.",
                "YOU [MUST] RUN THE TESTS.",
                "[IMPORTANT]: run it in the background.",
                "[CRITICAL]: do not push.",
                "[MANDATORY]: you run it.",
            ],
        ),
    ];
    for (effect, source, texts) in groups {
        for text in texts {
            let words = &text[text.find('[').unwrap() + 1..text.find(']').unwrap()];
            let report = report("rules.md", &text.replace(['[', ']'], ""));
            let findings = report["findings"].as_array().expect("findings");
            assert_eq!(findings.len(), 1, "{text}: {findings:?}");
            assert_eq!(
                [
                    &findings[0]["found"],
                    &findings[0]["effect"],
                    &findings[0]["source"]
                ],
                [words, effect, source],
                "{text}"
            );
        }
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
        "The phrase \"be careful\" costs money.",
        "The phrase \u{201c}think deeply\u{201d} costs money.",
        "The phrase \u{2018}think deeply\u{2019} costs money.",
        "The phrase 'be careful with dates' costs money.",
        "Think `twice` deeply.",
        "Do not ask an agent to double-check its work.",
        "Do not ask any of the agents in this repository to double-check their work.",
        "Don\u{2019}t double-check your work.",
        "Never tell it to think deeply.",
        "Avoid having it think deeply.",
        "Name the command instead of having it double-check.",
        "Not always delegate.",
        "Telling an agent to double-check costs 23% more and helps nobody.",
        "Asking to think deeply",
        "Do not write MUST in capitals.",
        "```\nDouble-check your work.\n```",
        "~~~text\nYou MUST do it.\n~~~",
        "````\n```\nThink deeply.\n```\nThink deeply.\n````",
        "```\nThink deeply.\n``` sh\nThink deeply.\n```",
        "> Be extra careful.",
        "Name it `MUST_RUN` or MUST_RUN.",
        "1. ```\n   Think deeply.\n   ```",
        "``Think deeply``",
        "``a ` think deeply``",
        "<!-- think deeply -->",
        "<!--\nthink deeply\n\nthink deeply\n-->",
        "Run it. <!-- think deeply --> Then stop.",
    ] {
        assert_eq!(found(text), [], "{text}");
    }
}

/// Each reads as an order when only the words next to it are looked at.
#[test]
fn a_sentence_that_advises_against_the_wording_or_reports_a_wish_is_not_flagged() {
    for text in [
        "Do not re-read files, double-check edits, or run the tests twice.",
        "Never plan ahead, think deeply, or review each step.",
        "Do not, under any circumstances, double-check the diff.",
        "Avoid: be careful, think deeply, double-check.",
        "Avoid phrases like double-check, be careful and think deeply.",
        "Don't:\n\n- double-check your work\n- think deeply",
        "**Never do these:**\n1. double-check your work\n2. think deeply",
        "You do not have to always use a subagent.",
        "Do not assume you must delegate.",
        "There is no rule that you must use a subagent.",
        "You cannot always delegate.",
        "It is unnecessary to double-check the output.",
        "Skip the double-check when the tests pass.",
        "Stop double-checking finished work.",
        "Avoid words such as MUST and ALWAYS.",
        "Do not write MUST or NEVER in rules.",
        "Writing ALWAYS or NEVER in all caps is a yellow flag.",
        "Use when the user wants to compare several approaches.",
        "When the user asks you to double-check a number, run the script.",
        "- CRITICAL: must fix before merge",
        "- IMPORTANT: should fix",
        "Be careful not to commit secrets.",
        "Be careful: the script deletes the database.",
        "Run the review after each ticket is finished.",
    ] {
        assert_eq!(found(text), [], "{text}");
    }
    for word in [
        "not",
        "never",
        "without",
        "avoid",
        "don't",
        "no",
        "than",
        "instead",
        "nor",
        "neither",
        "cannot",
        "can't",
        "doesn't",
        "isn't",
        "needn't",
        "shouldn't",
        "won't",
        "unnecessary",
        "needless",
        "skip",
        "stop",
    ] {
        assert_eq!(found(&format!("It {word} x, think deeply.")), [], "{word}");
    }
    // The denial does not open the list.
    assert_eq!(
        found("## Do not guess\n\n- think deeply\n"),
        [(3, "think deeply".to_string())]
    );
    // The list has ended.
    assert_eq!(
        found("Don't:\n\n- guess\n\nHere:\n\n- think deeply\n"),
        [(7, "think deeply".to_string())]
    );
}

#[test]
fn its_own_documentation_is_not_flagged() {
    assert_eq!(found(include_str!("../../../docs/prompts.md")), []);
}

#[test]
fn a_specialist_may_be_named_in_code() {
    assert_eq!(
        found("You must use the `scout` subagent.\n"),
        [(1, "must use the subagent".to_string())]
    );
}

#[test]
fn a_phrase_does_not_reach_across_a_comma_or_a_list_item() {
    assert_eq!(found("Must use grep, not a subagent, for one name.\n"), []);
    assert_eq!(found("- You think\n- deeply nested lists\n"), []);
}

#[test]
fn wording_after_a_closed_fence_or_comment_or_an_unclosed_quote_is_still_read() {
    for comment in ["<!-- note -->", "<!-- note\n-->"] {
        let text = format!("{comment}\n\nThink deeply.\n");
        let line = text.lines().count() as u64;
        assert_eq!(found(&text), [(line, "Think deeply".to_string())], "{text}");
    }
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
fn a_denial_covers_what_follows_it_in_its_sentence_only() {
    for text in [
        "Do not guess. Think deeply.\n",
        "Think deeply, do not guess.\n",
        "- Do not guess\n- Think deeply\n",
    ] {
        let words = text.find("hink").map(|at| &text[at - 1..at + 11]);
        let line = text.trim_end().lines().count() as u64;
        assert_eq!(found(text), [(line, words.unwrap().to_string())], "{text}");
    }
}

#[test]
fn an_order_after_a_colon_still_shouts() {
    assert_eq!(found("Note: NEVER do it.\n"), [(1, "NEVER".to_string())]);
}

#[test]
fn capitals_are_found_once_a_sentence_and_not_as_a_title_or_a_grade() {
    assert_eq!(
        found("You MUST do this and NEVER that.\n"),
        [(1, "MUST".to_string())]
    );
    for text in [
        "IMPORTANT\n\nRead this.\n",
        "**Impact: CRITICAL (directly affects loading)**\n",
        "| Waterfalls | CRITICAL | `async-` |\n",
        "Report CRITICAL issues first.\n",
        "- CRITICAL: data loss\n",
    ] {
        assert_eq!(found(text), [], "{text}");
    }
}

#[test]
fn a_heading_is_read_too() {
    assert_eq!(
        found("# Rules\n\n## Always double-check your work\n"),
        [(3, "double check".to_string())]
    );
}

#[test]
fn a_description_is_read_however_it_is_written() {
    let must = |line| [(line, "MUST".to_string())];
    let skill = |description: &str| format!("---\nname: a\n{description}\n---\nText.\n");
    for description in [
        "description: You MUST use this.",
        "description: \"You MUST use this.\"",
        "description: 'You MUST use this.'",
        "description: Use this\n  when you MUST.",
        "description: >-\n  You MUST use this.",
        "description: |\n  You MUST use this.",
    ] {
        let line = if description.contains('\n') { 4 } else { 3 };
        assert_eq!(
            found_in("SKILL.md", &skill(description)),
            must(line),
            "{description}"
        );
    }
    assert_eq!(found_in("SKILL.md", &skill("license: You MUST ask.")), []);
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
    assert_eq!(
        found("You run on Haiku. Double-check with `just test`.\n"),
        []
    );
    // Only the check helped it.
    assert_eq!(
        found("Tell Haiku to think deeply.\n"),
        [(1, "think deeply".to_string())]
    );
}

#[test]
fn an_agent_definition_without_a_finish_line_is_reported() {
    let agent = |text: &str| {
        format!("---\nname: scout\ndescription: Use when a user files a report.\n---\n{text}\n")
    };
    let missing = [(1, "no finish line".to_string())];
    for text in [
        "Look around.",
        "Never watch its output.",
        "Read the bug report and look around.",
        "If a function returns null, look closer.",
    ] {
        assert_eq!(found_in("agents/scout.md", &agent(text)), missing, "{text}");
    }
    for finish in [
        "Report the file and line.",
        "When you are done, report each file.",
        "`just check` must pass.",
        "You are done once `just check` passes.",
        "It is done when the tests pass.",
        "Finish line: the tests pass.",
        "## Finish line\n\n`just check` passes.",
        "## Report\n\n- The files",
        "3. Return a list of files.",
        "Respond with a list of file paths, then stop.",
        "Answer with one entry per claim.",
        "Reply only `explained`, or `unclear`.",
        "Read the file and return its JSON content.",
        "Provide a comprehensive report.",
        "Your analysis output should be structured as follows.",
        "## Your Output Format\n\nA list.",
        "Always report findings by severity.",
        "Report findings by severity.",
        "You must report all findings.",
        "Then return a list of files.",
        "Stop when `just check` passes.",
        "Work until every test passes.",
        "End with a verdict: pass or changes needed.",
        "## What to return\n\n- The files",
        "## Reporting\n\nBy severity.",
    ] {
        assert_eq!(found_in("agents/scout.md", &agent(finish)), [], "{finish}");
    }
    // The description is for whoever starts the agent, and a word further on
    // is no order.
    let described = "---\nname: scout\ndescription: Report the files.\n---\nLook around.\n";
    assert_eq!(found_in("agents/scout.md", described), missing);
    assert_eq!(
        found_in(".claude/agents/review/scout.md", &agent("Look around.")),
        missing
    );
    // A document in such a folder, and an agent's text elsewhere.
    assert_eq!(found_in("agents/README.md", "Look around.\n"), []);
    assert_eq!(found_in("notes/scout.md", &agent("Look around.")), []);
}

#[test]
fn an_agent_file_is_known_by_where_it_is_however_it_is_named() {
    let home = Home::new();
    home.write(
        ".claude/agents/scout.md",
        "---\nname: scout\n---\nLook around.\n",
    );
    for name in ["scout.md", "./scout.md", "."] {
        let out = home
            .babylon(["prompts", name])
            .current_dir(&home.join(".claude/agents"))
            .run();
        assert!(
            out.stdout.contains(":1: no finish line\n"),
            "{name}: {out:?}"
        );
        assert!(
            out.stdout.contains(
                "effect: not measured; Anthropic advises completion criteria \
                 (https://claude.dev/blog/unhobbling-agent-harnesses/)"
            ),
            "{out:?}"
        );
    }
}

#[test]
fn a_tour_of_the_repository_is_reported_in_the_files_always_given() {
    let text = |heading: &str| format!("# Shop\n\n## {heading}\n\n- `src`: code\n");
    for name in [
        "AGENTS.md",
        "AGENTS.override.md",
        "CLAUDE.md",
        "CLAUDE.local.md",
    ] {
        for heading in [
            "Project structure",
            "Project Structure & Module Organization",
            "Repository layout",
        ] {
            assert_eq!(
                found_in(name, &text(heading)),
                [(3, heading.to_string())],
                "{name}"
            );
        }
    }
    let finding = &report("AGENTS.md", &text("Project structure"))["findings"][0];
    assert_eq!(
        [&finding["effect"], &finding["source"]],
        [
            "no help in finding files; such context files cost over 20% more as a whole",
            "https://arxiv.org/html/2602.11988v3"
        ]
    );
    assert_eq!(found_in("README.md", &text("Project structure")), []);
    assert_eq!(found_in("AGENTS.md", &text("Commands")), []);
}

#[test]
fn a_linked_file_is_what_its_link_says() {
    let home = Home::new();
    let rules = home.write("core/RULES.md", "## Project structure\n");
    let scout = home.write("core/scout.md", "---\nname: scout\n---\nLook around.\n");
    home.symlink(&rules, ".claude/CLAUDE.md");
    home.symlink(&scout, ".claude/agents/scout.md");

    let out = home.babylon(["prompts"]).run();

    assert!(
        out.stdout.contains("RULES.md:1: Project structure\n"),
        "{out:?}"
    );
    assert!(
        out.stdout.contains("scout.md:1: no finish line\n"),
        "{out:?}"
    );
    assert!(out.stdout.ends_with("2 findings in 2 files\n"), "{out:?}");
}

#[test]
fn without_a_path_every_place_agents_read_is_checked_once() {
    let home = Home::new();
    home.git_repo("Projects/shop");
    let costly = "Think deeply.\n";
    let shared = home.write("core/shared.md", costly);
    for link in [".claude/CLAUDE.md", ".codex/AGENTS.md"] {
        home.symlink(&shared, link);
    }
    let mut expected = vec![
        ".agents/skills/b/SKILL.md",
        ".claude/agents/a.md",
        ".claude/commands/a.md",
        ".claude/rules/a.md",
        ".claude/skills/a/SKILL.md",
        ".codex/AGENTS.override.md",
        ".codex/skills/a/SKILL.md",
        "Projects/shop/.agents/skills/a/SKILL.md",
        "Projects/shop/.claude/CLAUDE.md",
        "Projects/shop/.claude/agents/c.md",
        "Projects/shop/.claude/commands/c.md",
        "Projects/shop/.claude/rules/c.md",
        "Projects/shop/.claude/skills/synced/SKILL.md",
        "Projects/shop/AGENTS.md",
        "Projects/shop/AGENTS.override.md",
        "Projects/shop/CLAUDE.local.md",
        "Projects/shop/CLAUDE.md",
    ];
    for file in &expected {
        home.write(file, costly);
    }
    expected.push("core/shared.md");
    // Not given to an agent by itself, or not Markdown.
    home.write("Projects/shop/README.md", costly);
    home.write(".claude/skills/a/run.sh", costly);
    // Not the owner's to edit.
    home.write(".claude/skills/.trash/d/SKILL.md", costly);
    home.write(".claude/skills/synced/e/SKILL.md", costly);
    home.write(".agents/skills/synced/e/SKILL.md", costly);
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
    let findings = report["findings"].as_array().expect("findings");
    let mut files: Vec<_> = findings
        .iter()
        .map(|finding| {
            let file = Path::new(finding["file"].as_str().expect("a file"));
            let file = file.strip_prefix(&root).expect("in the home");
            file.to_string_lossy().into_owned()
        })
        .collect();
    files.sort();
    assert_eq!(files, expected);
    assert_eq!(report["files"], expected.len());
    assert!(support::changes(&before, &home.files()).is_empty());
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_the_rest_is_checked() {
    let home = Home::new();
    home.write("rules/a.md", "Think deeply.\n");
    home.write("rules/b.md", "Think deeply.\n");
    home.set_mode("rules/b.md", 0o000);
    let folder = home.join("rules").to_string_lossy().into_owned();
    let out = home.babylon(["prompts", &folder]).run();
    assert!(out.stdout.ends_with("1 finding in 2 files\n"), "{out:?}");
    assert!(out.stderr.contains("cannot read"), "{out:?}");
    assert!(out.stderr.contains("rules/b.md"), "{out:?}");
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
    // Nothing found in a file that was not checked would read as clean.
    let file = home.write("rules.txt", "Think deeply.\n");
    let out = home.babylon(["prompts", &file.to_string_lossy()]).run();
    assert_eq!(out.code, Some(1));
    assert!(
        out.stderr.ends_with("rules.txt is not a Markdown file\n"),
        "{out:?}"
    );
    let out = home.babylon(["prompts", "--fix"]).run();
    assert_eq!(out.code, Some(2));
}

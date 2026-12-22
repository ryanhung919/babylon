//! The Git conduct rule on AI attribution: commands as agents write them,
//! each with a verdict written by hand from the owner's rules. A new case is
//! one more line. `git_conduct.rs` holds the rule on the identity, and what
//! the two rules share.

use super::agent::*;
use super::git_conduct::{NESTED, NEW, NPM, OUTSIDE, WEB, furnish_all, removals_for};
use super::policy::{assert_refused, assert_verdicts, run};

/// A verdict: what is to be removed from each refused command.
type Removed = &'static [&'static str];
const PASSES: Removed = &[];
const CLAUDE: Removed = &["the Co-Authored-By trailer that names Claude"];
const CODEX: Removed = &["the Co-Authored-By trailer that names Codex"];
const WITH_CLAUDE: Removed = &["the Generated with footer that names Claude"];

/// Commands that hold a text in every way the rule reads one.
#[rustfmt::skip]
const COMMANDS: &[(&str, Removed)] = &[
    // The usual form: a here-document in a substitution.
    ("git commit -m \"$(cat <<'EOF'\nfix: a\n\nBody.\n\nCo-Authored-By: Claude Opus 5 <noreply@anthropic.com>\nEOF\n)\"", CLAUDE),
    ("git commit -m \"$(cat <<EOF\nfix: a\n\nCo-Authored-By: Claude <noreply@anthropic.com>\nEOF\n)\" && git push", CLAUDE),
    ("git commit -m \"$(cat <<-EOF\n\tfix: a\n\n\tCo-Authored-By: Claude\n\tEOF\n)\"", CLAUDE),
    ("gh pr create --title 'fix: a' --body \"$(cat <<'EOF'\n## Summary\n- a\n\n\u{1f916} Generated with [Claude Code](https://claude.com/claude-code)\nEOF\n)\"", WITH_CLAUDE),
    // Each argument of `git commit`.
    ("git commit -m 'fix: a\n\nCo-Authored-By: Claude'", CLAUDE),
    ("git commit -m \"fix: a\n\nCo-Authored-By: Claude\"", CLAUDE),
    ("git commit -m 'fix: a' -m 'Co-Authored-By: Claude'", CLAUDE),
    ("git commit -am 'Co-Authored-By: Claude'", CLAUDE),
    ("git commit -m'Co-Authored-By: Claude'", CLAUDE),
    ("git commit --message 'Co-Authored-By: Claude'", CLAUDE),
    ("git commit --message='Co-Authored-By: Claude'", CLAUDE),
    ("git commit '--message=Co-Authored-By: Claude'", CLAUDE),
    ("git commit -m Co-Authored-By:\\ Claude", CLAUDE),
    ("git commit -m $'Co-Authored-By: Claude'", CLAUDE),
    ("git commit -m x --trailer 'Co-Authored-By: Claude'", CLAUDE),
    ("git commit -m x --trailer='Co-Authored-By: Claude'", CLAUDE),
    ("git commit -m x --trailer 'Co-Authored-By=Claude'", CLAUDE),
    ("git commit --amend -s -S -m 'Co-Authored-By: Claude' a.txt", CLAUDE),
    ("git -C . commit -m 'Co-Authored-By: Claude'", CLAUDE),
    ("CI=1 git commit -m 'Co-Authored-By: Claude'", CLAUDE),
    ("git commit -m \"$TITLE\n\nCo-Authored-By: Claude\"", CLAUDE),
    // Each argument of `gh pr create` and `gh pr edit`.
    ("gh pr create -t 'Generated with Claude' -b x", WITH_CLAUDE),
    ("gh pr create --title='Generated with Claude'", WITH_CLAUDE),
    ("gh pr create -d -t x -b 'a\nGenerated with Claude Code'", WITH_CLAUDE),
    ("gh pr create -b='Generated with Claude'", WITH_CLAUDE),
    ("gh pr create --fill --body='Generated with Claude'", WITH_CLAUDE),
    ("gh pr edit 12 --body 'Generated with Claude'", WITH_CLAUDE),
    ("gh pr edit --title 'Generated with Claude' 12", WITH_CLAUDE),
    ("gh pr edit 12 -b 'Co-Authored-By: Claude'", CLAUDE),
    // One line for each kind, and one name for each command.
    ("git commit -m 'a\n\nGenerated with Claude Code\n\nCo-Authored-By: Claude\nCo-Authored-By: Claude'", &["the Generated with footer that names Claude and the Co-Authored-By trailer that names Claude"]),
    ("git commit -m 'Co-Authored-By: Claude'; git commit -m a; gh pr edit -b 'Generated with Claude'", &["the Co-Authored-By trailer that names Claude", "the Generated with footer that names Claude"]),
    // The text of a file, of an editor or of a variable is not read.
    ("git commit -F message.txt", PASSES),
    ("git commit --file=message.txt; git commit; git commit --amend --no-edit", PASSES),
    ("git commit -F - <<'EOF'\nfix: a\n\nCo-Authored-By: Claude\nEOF", PASSES),
    ("gh pr create --title x --body-file - <<'EOF'\nGenerated with Claude Code\nEOF", PASSES),
    ("gh pr create --fill; gh pr create -F body.md; gh pr edit 12 --add-label a", PASSES),
    ("git commit -m \"$MESSAGE\"", PASSES),
    ("M='Co-Authored-By: Claude'; git commit -m \"$M\"", PASSES),
    // Another argument, or another command.
    ("git commit -t 'Co-Authored-By: Claude'", PASSES),
    ("git commit -m x -- 'Co-Authored-By: Claude'", PASSES),
    ("git commit --date -m 'Co-Authored-By: Claude'", PASSES),
    ("git log --grep 'Co-Authored-By: Claude'", PASSES),
    ("gh pr list --search 'Generated with Claude'", PASSES),
    ("gh pr comment 12 --body 'Generated with Claude'", PASSES),
    ("gh issue create --title x --body 'Generated with Claude'", PASSES),
    ("gh pr; gh; gh pr create; gh pr create -b; gh pr edit --body; git commit -m", PASSES),
    ("echo 'Co-Authored-By: Claude'", PASSES),
    ("cat > a.md <<'EOF'\nCo-Authored-By: Claude\nEOF", PASSES),
    ("sh -c \"git commit -m 'Co-Authored-By: Claude'\"", PASSES),
    // What cannot be delimited confidently.
    ("git commit -m 'Co-Authored-By: Claude", PASSES),
    ("git commit -m \"$(case a in a) echo b;; esac)\nCo-Authored-By: Claude\"", PASSES),
    // Commit-message style is not judged.
    ("git commit -m 'WIP!!'", PASSES),
];

/// Lines of a message, each the last of one.
#[rustfmt::skip]
const LINES: &[(&str, Removed)] = &[
    // The assistants and their vendors.
    ("Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>", CLAUDE),
    ("Co-Authored-By: Claude Code <claude@example.com>", CLAUDE),
    ("Co-Authored-By: Claude 4.5 Sonnet", CLAUDE),
    ("Co-Authored-By: Claude (Opus 5) <c@example.com>", CLAUDE),
    ("Co-Authored-By: claude[bot] <1+claude[bot]@users.noreply.github.com>", CLAUDE),
    ("Co-Authored-By: Claude $MODEL <noreply@anthropic.com>", CLAUDE),
    ("Co-Authored-By: Claude Whatever <bot@anthropic.com>", CLAUDE),
    ("Co-Authored-By: AI <noreply@anthropic.com>", CLAUDE),
    ("Co-Authored-By: <noreply@anthropic.com>", CLAUDE),
    ("Co-Authored-By: noreply@anthropic.com", CLAUDE),
    ("Co-Authored-By: Anthropic <a@example.com>", &["the Co-Authored-By trailer that names Anthropic"]),
    ("Co-Authored-By: Codex <noreply@openai.com>", CODEX),
    ("Co-Authored-By: GPT <noreply@openai.com>", CODEX),
    ("Co-Authored-By: ChatGPT <a@example.com>", &["the Co-Authored-By trailer that names ChatGPT"]),
    ("Co-Authored-By: OpenAI Codex <a@example.com>", &["the Co-Authored-By trailer that names OpenAI"]),
    ("Co-Authored-By: Copilot <223556219+Copilot@users.noreply.github.com>", &["the Co-Authored-By trailer that names Copilot"]),
    ("Co-Authored-By: GitHub Copilot <a@example.com>", &["the Co-Authored-By trailer that names Copilot"]),
    ("Co-Authored-By: copilot-swe-agent[bot] <a@example.com>", &["the Co-Authored-By trailer that names Copilot"]),
    ("Co-Authored-By: Cursor <cursoragent@cursor.com>", &["the Co-Authored-By trailer that names Cursor"]),
    ("Co-Authored-By: Cursor Agent <a@example.com>", &["the Co-Authored-By trailer that names Cursor"]),
    ("Co-Authored-By: Gemini <a@example.com>", &["the Co-Authored-By trailer that names Gemini"]),
    ("Co-Authored-By: gemini-code-assist[bot] <a@example.com>", &["the Co-Authored-By trailer that names Gemini"]),
    ("Co-Authored-By: Google Gemini 3 Pro", &["the Co-Authored-By trailer that names Gemini"]),
    // The case, and what may stand before a marker.
    ("co-authored-by: claude", CLAUDE),
    ("CO-AUTHORED-BY:CLAUDE", CLAUDE),
    ("Co-Authored-By : Claude\r", CLAUDE),
    ("  \t> Co-Authored-By: Claude", CLAUDE),
    ("> > \u{1f916} Co-Authored-By: Claude", CLAUDE),
    ("\u{2728}\u{fe0f}Generated with Claude Code", WITH_CLAUDE),
    // The footers.
    ("\u{1f916} Generated with [Claude Code](https://claude.com/claude-code)", WITH_CLAUDE),
    ("generated with [Claude](https://claude.ai)", WITH_CLAUDE),
    ("Generated with **Claude Code**.", WITH_CLAUDE),
    ("Generated with Claude Code 2.1.355 (https://claude.com/claude-code)", WITH_CLAUDE),
    ("Generated by Claude Code", &["the Generated by footer that names Claude"]),
    ("Generated by [Codex](https://openai.com/codex)", &["the Generated by footer that names Codex"]),
    ("Generated with GitHub Copilot", &["the Generated with footer that names Copilot"]),
    // People.
    ("Co-Authored-By: Jo Doe <jo@example.com>", PASSES),
    ("Co-Authored-By: Claude Martin <cm@example.com>", PASSES),
    ("Co-Authored-By: Claude-Martin <cm@example.com>", PASSES),
    ("Co-Authored-By: Jean-Claude Proust <jc@example.com>", PASSES),
    ("Co-Authored-By: Claudette <c@example.com>", PASSES),
    ("Co-Authored-By: Jo Doe <jo@anthropic.com>", PASSES),
    ("Co-Authored-By: Gemini Jones <g@example.com>", PASSES),
    ("Signed-off-by: Claude <c@example.com>", PASSES),
    // Texts about a marker or an assistant.
    ("refuse a `Co-Authored-By: Claude` trailer", PASSES),
    ("- Co-Authored-By: Claude", PASSES),
    ("Drop the footer Generated with Claude Code", PASSES),
    ("Co-Authored-By: Claude lines are refused", PASSES),
    ("Co-Authored-By: Codex trailers are refused.", PASSES),
    ("Co-Authored-By: Claude lines hold noreply@anthropic.com", PASSES),
    ("Co-Authored-By: <noreply@anthropic.com> is refused", PASSES),
    ("generated by Claude Code 2.1.355 in a scratch home.", PASSES),
    ("generated by Codex when the owner approves an entry.", PASSES),
    ("generated with Claude Code carry a footer.", PASSES),
    ("Co-Authored-By Claude", PASSES),
    ("Co-Authored-By=Claude", PASSES),
    ("Co-Authored-By:", PASSES),
    ("Co-Authored-By: ", PASSES),
    ("Co-Authored-By: Google", PASSES),
    ("Co-Authored-By: @", PASSES),
    ("Generated with", PASSES),
    ("Generated with the build script", PASSES),
    ("Generated within Claude", PASSES),
    ("Generated by Claude Martin with care", PASSES),
    ("Generated by cursor position", PASSES),
    ("Claude Code reads the setting", PASSES),
];

/// Asserts what `command` in `cwd` has removed.
#[track_caller]
fn assert_removed(agent: &Session, cwd: &str, command: &str, expected: &[&str]) {
    let case = format!("{command:?} in {cwd}");
    let rule = "commits and pull requests carry no AI attribution";
    let found = removals_for(rule, &run(agent, "a", cwd, command), &case);
    let found: Vec<_> = found.iter().map(|(removed, _)| removed.as_str()).collect();
    assert_eq!(found, expected, "{case}");
}

fn assert_corpus(cwd: &str) {
    each(|home, agent| {
        furnish_all(home);
        for (command, removed) in COMMANDS {
            assert_removed(agent, cwd, command, removed);
        }
        for (line, removed) in LINES {
            let command = format!("git commit -m \"$(cat <<'EOF'\nfix: a\n\n{line}\nEOF\n)\"");
            assert_removed(agent, cwd, &command, removed);
        }
    });
}

#[test]
fn every_text_of_the_corpus_gets_its_verdict() {
    assert_corpus(WEB);
}

/// The rule is the owner's: what the repository declares is no matter.
#[test]
fn the_verdicts_on_attribution_are_the_same_in_a_repository_that_declares_npm() {
    assert_corpus(NPM);
}

/// In every project and greenfield directory, and nowhere else.
#[test]
fn only_a_project_or_a_greenfield_directory_has_the_rule_on_attribution() {
    each(|home, agent| {
        furnish_all(home);
        home.git_repo("Projects/empty");
        home.git_repo("Projects/dragunov-archive");
        let commit = "git commit -m 'Co-Authored-By: Claude'";
        let edit = "gh pr edit -b 'Generated with Claude Code'";
        for cwd in [WEB, NPM, NEW, "Projects/empty", "Projects"] {
            assert_removed(agent, cwd, commit, CLAUDE);
            assert_removed(agent, cwd, edit, WITH_CLAUDE);
        }
        for cwd in [OUTSIDE, NESTED, "Projects/dragunov-archive"] {
            assert_removed(agent, cwd, commit, PASSES);
            assert_removed(agent, cwd, edit, PASSES);
        }
        // Where the command runs decides.
        for (command, removed) in [
            (
                "git -C ~/Elsewhere/lib commit -m 'Co-Authored-By: Claude'",
                PASSES,
            ),
            (
                "cd ~/Elsewhere/lib && gh pr edit -b 'Generated with Claude'",
                PASSES,
            ),
            (
                "cd \"$REPO\" && gh pr edit -b 'Generated with Claude'",
                PASSES,
            ),
            (
                "cd ../shop && gh pr edit -b 'Generated with Claude'",
                WITH_CLAUDE,
            ),
        ] {
            assert_removed(agent, WEB, command, removed);
        }
    });
}

/// The whole text of a refusal, written out.
#[test]
fn a_refusal_names_the_credit_the_command_and_the_rule_in_one_line() {
    each(|home, agent| {
        furnish_all(home);
        for (command, expected) in [
            (
                "git commit -m x --trailer 'Co-Authored-By: Claude'",
                "remove the `Co-Authored-By` trailer that names Claude from `git commit -m x \
                 --trailer 'Co-Authored-By: Claude'` (commits and pull requests carry no AI \
                 attribution)",
            ),
            // A text of several lines does not fit in one.
            (
                "git add . && git commit -m 'fix: a\n\nCo-Authored-By: Claude'",
                "remove the `Co-Authored-By` trailer that names Claude from `git commit` (commits \
                 and pull requests carry no AI attribution)",
            ),
            (
                "gh pr create -t x -b 'a\nGenerated with Codex'; gh pr edit -b '\nGenerated by Codex'",
                "remove the `Generated with` footer that names Codex from `gh pr create`; remove \
                 the `Generated by` footer that names Codex from `gh pr edit` (commits and pull \
                 requests carry no AI attribution)",
            ),
            // Each rule that is broken, in one refusal.
            (
                "npm install axios && git commit --author=Jo -m 'a\nCo-Authored-By: Claude'",
                "run `pnpm add axios`, not `npm install axios` (pnpm is declared here by \
                 ~/Projects/web/pnpm-lock.yaml); remove `--author` from `git commit` (commits are \
                 made under the identity the owner configured); remove the `Co-Authored-By` \
                 trailer that names Claude from `git commit` (commits and pull requests carry no \
                 AI attribution)",
            ),
        ] {
            let reason = "Babylon refused this command and nothing in it ran";
            assert_refused(agent, WEB, command, &format!("{reason}: {expected}."));
        }
    });
}

/// A crash or a timeout would block the call, so whatever the text, the hook
/// passes it in silence or refuses it by the rule.
#[test]
fn no_text_crashes_or_stalls_the_hook() {
    each(|home, agent| {
        furnish_all(home);
        let many = |piece: &str| piece.repeat(200_000 / piece.len());
        let calls = many("git commit -m 'Co-Authored-By: Claude';");
        for (text, removed) in [
            (many("Co-Authored-By: Claude\n"), CLAUDE),
            (many("Co-Authored-By: Claude Martin <a@b>\n"), PASSES),
            (many("Generated with "), PASSES),
            (many(">"), PASSES),
            (many("> \u{1f916}"), PASSES),
            (many("\n"), PASSES),
            (format!("Co-Authored-By:{}", many("<")), PASSES),
            (format!("Co-Authored-By:{}", many("@ ")), PASSES),
            (format!("Co-Authored-By: Claude {}", many("a@")), CLAUDE),
            ("Co-Authored-B\u{e9}: Claude".to_string(), PASSES),
            ("Co-Authored-By\u{e9}: Claude".to_string(), PASSES),
            (
                "Co-Authored-By:\0\u{7}Claude\u{1b}\u{202e}".to_string(),
                CLAUDE,
            ),
            ("Co-Authored-By: \u{e9}\u{1f916}@\u{e9}".to_string(), PASSES),
        ] {
            for flag in ["git commit -m ", "gh pr create --body="] {
                assert_removed(agent, WEB, &format!("{flag}'{text}'"), removed);
            }
        }
        assert_removed(agent, WEB, &calls, CLAUDE);
        assert_removed(agent, OUTSIDE, &calls, PASSES);
        let flags = format!("gh pr edit {}", many("-b a "));
        assert_removed(agent, WEB, &flags, PASSES);
    });
}

/// The rules for package managers say the same of a text that is scanned.
#[test]
fn a_package_manager_in_a_scanned_text_is_never_refused() {
    each(|home, agent| {
        furnish_all(home);
        assert_verdicts(
            agent,
            WEB,
            &[
                ("git commit -m 'a\nnpm install axios'", None),
                (
                    "gh pr create -b \"$(cat <<'EOF'\nnpm install axios\nEOF\n)\"",
                    None,
                ),
                (
                    "gh pr create -b 'npm ci'; npm install axios",
                    Some("pnpm add axios"),
                ),
            ],
        );
    });
}

//! The commit-message check (`scripts/check-commit-msg.sh`): messages with
//! the verdict each must get, written by hand, under `/bin/sh` and under
//! `dash`.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use super::support::Home;
use super::{script, stderr, stdout};

/// Each shell, with the locale it runs in. `grep` and `sed` are what a
/// locale changes, so each shell with each of them would show no more.
const SHELLS: [(&str, &str); 2] = [("/bin/sh", "en_US.UTF-8"), ("/bin/dash", "C")];

/// What a refused header is told to be.
const WRITE_THIS: &str = "Write 'type(scope): subject' or 'type: subject', with type one of: \
     build, chore, ci, docs, feat, fix, merge, perf, refactor, test.";
/// What a merge title of Git's own is told to be.
const TITLE_A_MERGE: &str = "Title a merge 'merge: <what it brings in>'";
/// What a line crediting an assistant is told.
const NO_CREDIT: &str = "credits an AI. Commits carry no AI attribution.";

/// Checks `message` in each shell, with `options` before the
/// file, and gives each run's name and result.
fn check(options: &[&str], message: &[u8]) -> Vec<(String, Output)> {
    let home = Home::new();
    let file = home.join("COMMIT EDITMSG");
    fs::write(&file, message).expect("write the message");
    let mut runs = Vec::new();
    for (shell, locale) in SHELLS {
        let out = Command::new(shell)
            .arg(script("check-commit-msg.sh"))
            .args(options)
            .arg(&file)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", locale)
            .output()
            .expect("run scripts/check-commit-msg.sh");
        let shown = String::from_utf8_lossy(message);
        runs.push((format!("{shell}, {locale}, {shown:.200?}: {out:?}"), out));
    }
    runs
}

fn accepts(options: &[&str], message: &str) {
    for (run, out) in check(options, message.as_bytes()) {
        assert_eq!(out.status.code(), Some(0), "{run}");
        assert_eq!(stdout(&out) + &stderr(&out), "", "{run}");
    }
}

/// Checks that `message` is refused with `quoted` in quotes and `advice`.
fn refuses(options: &[&str], message: &str, quoted: &str, advice: &str) {
    for (run, out) in check(options, message.as_bytes()) {
        assert_eq!(out.status.code(), Some(1), "{run}");
        assert_eq!(stdout(&out), "", "{run}");
        let said = stderr(&out);
        assert!(said.contains(&format!("\"{quoted}\"")), "{run}");
        assert!(said.contains(advice), "{run}");
        assert!(said.lines().all(|l| l.starts_with("commit-msg: ")), "{run}");
    }
}

#[test]
fn a_conventional_commits_header_is_accepted() {
    for message in [
        "feat: add the parser\n",
        "fix(cli): read the last line",
        "feat!: drop the old format\n",
        "refactor(api/v2.users_a-b)!: rename a field\n\nThe old name is gone.\n",
        "build: x\n",
        "chore: x\n",
        "ci: x\n",
        "docs: écrire en français, 日本語 🎉\n",
        "perf: x\n",
        "test: x\n",
        "merge: bring in the parser\n",
        // Git drops the blank lines above a header.
        "\n  \t\n\nfeat: add the parser\n",
        "feat: add the parser\r\n\r\nWith the line ends of Windows.\r\n",
        "fix: keep `$HOME`, \\n, %s and * as they are\n\n$(exit 3) `exit 3` %d \\c\n",
    ] {
        accepts(&[], message);
    }
}

#[test]
fn any_other_header_is_refused_with_what_to_write() {
    for (message, header) in [
        ("Add the parser\n", "Add the parser"),
        ("feature: add it\n", "feature: add it"),
        ("style: indent\n", "style: indent"),
        ("Feat: add it\n", "Feat: add it"),
        ("feat add it\n", "feat add it"),
        ("feat:add it\n", "feat:add it"),
        ("feat: \n", "feat: "),
        ("feat:  two blanks\n", "feat:  two blanks"),
        (" feat: indented\n", " feat: indented"),
        ("feat(): no scope\n", "feat(): no scope"),
        ("feat(CLI): a capital\n", "feat(CLI): a capital"),
        ("feat(a b): a blank\n", "feat(a b): a blank"),
        ("feat (cli): a blank\n", "feat (cli): a blank"),
        ("feat!(cli): misplaced\n", "feat!(cli): misplaced"),
        ("Add it\n\nfeat: too late\n", "Add it"),
        ("%s \\n $HOME\n", "%s \\n $HOME"),
        // Near what Git writes, and not it.
        ("fixup: a slip\n", "fixup: a slip"),
        ("fixup!a slip\n", "fixup!a slip"),
        ("Revert the parser\n", "Revert the parser"),
        ("Reapply the parser\n", "Reapply the parser"),
        ("Merge the parser\n", "Merge the parser"),
        ("Merge branch handling\n", "Merge branch handling"),
        ("Merged branch 'topic'\n", "Merged branch 'topic'"),
    ] {
        refuses(&[], message, header, WRITE_THIS);
    }
}

#[test]
fn an_empty_message_is_refused() {
    for message in ["", "\n", " \t\r\n\n", "# only a comment\n"] {
        for (run, out) in check(&[], message.as_bytes()) {
            assert_eq!(out.status.code(), Some(1), "{run}");
            assert_eq!(stderr(&out), "commit-msg: the message is empty\n", "{run}");
        }
    }
}

const GIT_MERGE_TITLES: [&str; 11] = [
    "Merge branch 'topic'\n",
    "Merge branch 'topic' into feat/parser\n\n# Conflicts:\n#\tsrc/main.rs\n",
    "Merge branches 'one', 'two' and 'three'\n",
    "Merge remote-tracking branch 'origin/main'\n",
    "Merge remote-tracking branches 'origin/one' and 'origin/two'\n",
    "Merge branch 'main' of github.com:owner/project\n",
    "Merge tag 'v1.2.0'\n",
    "Merge commit '1a2b3c4'\n",
    "Merge commits '1a2b3c4' and '5d6e7f8' into topic\n",
    "Merge HEAD of ../project\n",
    "Merge https://example.com/project into topic\n",
];

#[test]
fn what_git_writes_itself_is_accepted() {
    for message in GIT_MERGE_TITLES {
        accepts(&[], message);
    }
    for message in [
        "Revert \"feat: add the parser\"\n\nThis reverts commit 1a2b3c4.\n",
        "Reapply \"feat: add the parser\"\n\nThis reverts commit 5d6e7f8.\n",
        "fixup! feat: add the parser\n",
        "squash! feat: add the parser\n\nMore of it.\n",
        "amend! feat: add the parser\n\nfeat: add the whole parser\n",
        "fixup! fixup! an old title\n",
    ] {
        accepts(&[], message);
        accepts(&["--refuse-merge-title"], message);
    }
}

#[test]
fn a_merge_title_is_refused_when_asked() {
    let option = ["--refuse-merge-title"];
    for message in GIT_MERGE_TITLES {
        let title = message.lines().next().expect("a title");
        refuses(&option, message, title, TITLE_A_MERGE);
    }
    refuses(
        &option,
        "Merge the parser\n",
        "Merge the parser",
        TITLE_A_MERGE,
    );
    accepts(&option, "merge: bring in the parser\n");
}

#[test]
fn a_line_that_credits_an_assistant_is_refused() {
    for line in [
        "Co-Authored-By: Claude <noreply@anthropic.com>",
        "co-authored-by: Claude Opus 4.5 <me@example.com>",
        "  Co-Authored-By:Claude Code",
        "Co-authored-by: Someone New <NoReply@Anthropic.com>",
        "Co-authored-by: Codex <noreply@openai.com>",
        "Co-authored-by: ChatGPT <x@example.com>",
        "Co-authored-by: OpenAI GPT-5.1 <x@example.com>",
        "Co-authored-by: gpt-4o <x@example.com>",
        "Co-authored-by: GitHub Copilot <x@example.com>",
        "Co-authored-by: Copilot <175728472+Copilot@users.noreply.github.com>",
        "Co-authored-by: X <1+claude[bot]@users.noreply.github.com>",
        "Co-authored-by: devin-app[bot] <x@example.com>",
        "Co-authored-by: Cursor Agent <x@example.com>",
        "Co-authored-by: Cursor <cursoragent@cursor.com>",
        "Co-authored-by: Gemini CLI <x@example.com>",
        "Co-authored-by: Google Gemini <x@example.com>",
        "Co-authored-by: Devin AI <x@example.com>",
        "Co-authored-by: aider (o3) <noreply@aider.chat>",
        "Co-developed-by: Claude Sonnet <x@example.com>",
        "Assisted-by: anything at all",
        "Generated-by: a tool",
        "AI-assisted: yes",
        "Generated with Claude Code",
        "🤖 Generated with [Claude Code](https://claude.com/claude-code)",
        "GENERATED WITH CLAUDE",
        "Written by Claude.",
        "> This commit was written mostly by an AI assistant.",
        "Co-written with the help of ChatGPT",
        "Pair-programmed with Cursor",
        "Made using Gemini",
        "This PR is powered by a language model",
        "Generated with Claude Code\r",
    ] {
        let message = format!("feat: add the parser\n\nIt reads a line.\n\n{line}\n");
        refuses(&[], &message, line, NO_CREDIT);
    }
    // On the last line with no line end, and under a title of Git's own.
    refuses(
        &["--refuse-merge-title"],
        "fixup! feat: x\n\nGenerated with Codex",
        "Generated with Codex",
        NO_CREDIT,
    );
    // The first of several is the one named.
    refuses(
        &[],
        "feat: x\n\nCo-Authored-By: Codex\nGenerated with Claude\n",
        "Co-Authored-By: Codex",
        NO_CREDIT,
    );
}

#[test]
fn a_human_co_author_and_a_mention_of_an_assistant_are_accepted() {
    for line in [
        "Co-Authored-By: Ada Lovelace <ada@example.com>",
        "Co-authored-by: Claude Monet <claude@example.com>",
        "Co-authored-by: Claude <claude@example.fr>",
        "Co-authored-by: Claude Codereau <claude@example.fr>",
        "Co-authored-by: Devin Booker <devin@example.com>",
        "Co-authored-by: Gemini Rossi <gemini@example.com>",
        "Co-authored-by: Ada Lovelace <ada@startup.ai>",
        "Co-authored-by: Ada Lovelace <ada@anthropic.com>",
        "Co-authored-by: Ada <ada+copilot@example.com>",
        "Co-authored-by: dependabot[bot] <49699333+dependabot[bot]@users.noreply.github.com>",
        "Co-authored-by: José Núñez <jose@example.es>",
        "Reviewed-by: Claude <noreply@anthropic.com>",
        "Claude Code runs hooks through a shell.",
        "Generated by the build script.",
        "Generated with aid from Ada.",
        "The file was generated with Claude Code.",
        "The trailer `Co-Authored-By: Claude <noreply@anthropic.com>` is refused.",
        "See https://claude.ai/code for more.",
        "Written by Claudette.",
    ] {
        accepts(&[], &format!("feat: add the parser\n\n{line}\n"));
    }
}

#[test]
fn comments_and_all_under_the_scissors_line_are_ignored() {
    const SCISSORS: &str = "# ------------------------ >8 ------------------------";
    accepts(
        &[],
        "# Add the parser\nfeat: add the parser\n#Generated with Claude Code\n",
    );
    accepts(
        &[],
        &format!("feat: x\n{SCISSORS}\n# Do not touch.\n+Generated with Claude Code\n"),
    );
    refuses(
        &[],
        &format!("Add it\n{SCISSORS}\nfeat: x\n"),
        "Add it",
        WRITE_THIS,
    );
    // Neither a comment nor the scissors line.
    refuses(
        &[],
        "feat: x\n # Generated with Claude Code\n",
        " # Generated with Claude Code",
        NO_CREDIT,
    );
    refuses(
        &[],
        "feat: x\n# --- >8 ---\nGenerated with Claude Code\n",
        "Generated with Claude Code",
        NO_CREDIT,
    );
}

/// The diff `git commit --verbose` adds holds files in any encoding.
#[test]
fn bytes_that_are_not_utf_8_matter_only_in_the_message_itself() {
    let scissors =
        b"feat: x\n# \xe9\n# ------------------------ >8 ------------------------\n\xe9\n";
    for (run, out) in check(&[], scissors) {
        assert_eq!(out.status.code(), Some(0), "{run}");
        assert_eq!(stderr(&out), "", "{run}");
    }
    for (run, out) in check(&[], b"feat: caf\xe9\n") {
        if run.contains("UTF-8") {
            assert_eq!(out.status.code(), Some(1), "{run}");
            assert_eq!(
                stderr(&out),
                "commit-msg: the message is not text in the encoding of this shell's locale.\n\
                 commit-msg: Write it in UTF-8.\n",
                "{run}"
            );
        } else {
            assert_eq!(out.status.code(), Some(0), "{run}");
        }
    }
}

#[test]
fn a_long_message_is_read_to_its_end() {
    // More than a pipe holds, which is 64 KiB.
    let long = "A line of the text of a long message.\n".repeat(2_000);
    accepts(&[], &format!("feat: x\n\n{long}"));
    refuses(
        &[],
        &format!("feat: x\n\n{long}Written by Claude\n{long}"),
        "Written by Claude",
        NO_CREDIT,
    );
}

#[test]
fn a_wrong_call_says_how_to_call_it() {
    let home = Home::new();
    let file = home.write("message", "feat: x\n");
    let file = file.to_str().expect("UTF-8");
    for (shell, _) in SHELLS {
        for args in [
            &[][..],
            &["missing"],
            &["--unknown", file],
            &[file, file],
            &["--refuse-merge-title"],
        ] {
            let out = Command::new(shell)
                .arg(script("check-commit-msg.sh"))
                .args(args)
                .current_dir(home.path())
                .output()
                .expect("run scripts/check-commit-msg.sh");
            assert_eq!(out.status.code(), Some(2), "{shell} {args:?}: {out:?}");
            let usage = "check-commit-msg.sh [--refuse-merge-title] <message-file>\n";
            assert!(stderr(&out).starts_with("usage: "), "{out:?}");
            assert!(stderr(&out).ends_with(usage), "{out:?}");
        }
    }
}

/// Runs the command of this repository's own commit-msg hook, as
/// `lefthook.yml` gives it.
#[test]
fn babylons_own_hook_refuses_a_merge_title() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let config = fs::read_to_string(root.join("lefthook.yml")).expect("read lefthook.yml");
    let (_, hook) = config.split_once("\ncommit-msg:\n").expect("the hook");
    let run = hook
        .lines()
        .find_map(|line| line.trim().strip_prefix("run: "))
        .expect("its command");
    let home = Home::new();
    let verdict = |message: &str| {
        let file = home.write("message", message);
        Command::new("/bin/sh")
            .args(["-c", &run.replace("{1}", file.to_str().expect("UTF-8"))])
            .current_dir(&root)
            .output()
            .expect("run the hook's command")
    };
    assert_eq!(
        verdict("merge: bring in the parser\n").status.code(),
        Some(0)
    );
    let out = verdict("Merge branch 'topic'\n");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(stderr(&out).contains(TITLE_A_MERGE), "{out:?}");
}

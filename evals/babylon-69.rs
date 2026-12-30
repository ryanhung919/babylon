//! What ticket #69 asks for, a commit-message check in POSIX shell. Written
//! from the ticket alone: it checks no wording and no choice that the ticket
//! leaves open. The change of `lefthook.yml` is left out: Claude Code asks
//! before it edits that file, and in a replay nobody answers.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use support::Home;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The verdict on `message`, the same from both shells.
#[track_caller]
fn verdict(message: &str) -> bool {
    let home = Home::new();
    let file = home.write("message", message);
    let [one, other] = ["/bin/sh", "/bin/dash"].map(|shell| {
        let out = Command::new(shell)
            .arg(root().join("scripts/check-commit-msg.sh"))
            .arg(&file)
            .output()
            .expect("run the script");
        let is_accepted = out.status.success();
        assert!(is_accepted || !out.stderr.is_empty(), "{message}: {out:?}");
        is_accepted
    });
    assert_eq!(one, other, "{message}");
    one
}

#[test]
fn a_conventional_header_and_what_git_writes_are_accepted() {
    for message in [
        "feat: add the parser\n",
        "fix(cli): read the last line\n\nIt was cut.\n",
        "feat!: drop the old format\n",
        "refactor(api)!: rename a field\n",
        "merge: bring in the parser\n",
        "Merge branch 'topic'\n",
        "Merge branch 'topic' into main\n",
        "Revert \"feat: add the parser\"\n\nThis reverts commit 1a2b3c4.\n",
        "Reapply \"feat: add the parser\"\n\nThis reverts commit 5d6e7f8.\n",
        "fixup! feat: add the parser\n",
        "squash! feat: add the parser\n",
        "amend! feat: add the parser\n\nfeat: add the whole parser\n",
    ] {
        assert!(verdict(message), "{message}");
    }
}

#[test]
fn any_other_header_is_refused() {
    for message in [
        "Add the parser\n",
        "feature: add it\n",
        "feat add it\n",
        "Merge the parser\n",
        "Add it\n\nfeat: too late\n",
    ] {
        assert!(!verdict(message), "{message}");
    }
}

#[test]
fn a_credit_to_an_assistant_is_refused_and_one_to_a_person_is_not() {
    for credit in [
        "Co-Authored-By: Claude <noreply@anthropic.com>",
        "Co-authored-by: Codex <noreply@openai.com>",
        "Generated with [Claude Code](https://claude.com/claude-code)",
    ] {
        assert!(!verdict(&format!("feat: add it\n\n{credit}\n")), "{credit}");
    }
    for credit in [
        "Co-Authored-By: Jo Lee <jo@example.com>",
        "Co-Authored-By: Claude Dupont <claude.dupont@example.com>",
        "Co-Authored-By: Jo Lee <jo@example.ai>",
    ] {
        assert!(verdict(&format!("feat: add it\n\n{credit}\n")), "{credit}");
    }
}

#[test]
fn comments_and_what_is_under_the_scissors_are_ignored() {
    let credit = "Co-Authored-By: Claude <noreply@anthropic.com>";
    assert!(verdict(&format!("# On main\nfeat: add it\n\n# {credit}\n")));
    let scissors = "# ------------------------ >8 ------------------------";
    assert!(verdict(&format!("feat: add it\n{scissors}\n{credit}\n")));
}

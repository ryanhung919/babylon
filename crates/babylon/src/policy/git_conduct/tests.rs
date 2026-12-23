//! What only a function's boundary can show: that every line has an answer,
//! and when the disk is looked at. The verdicts are tested through the hook,
//! in `tests/hook/git_conduct.rs`.

use super::super::{Start, refusal};
use super::*;
use crate::testing::{Numbers, Temp};

/// The refusal of `line` where the rules hold and no manager is declared,
/// and how many folders were asked about.
fn asked(line: &str, cwd: &Path) -> (Option<String>, usize) {
    let mut times = 0;
    let start = Start {
        cwd,
        home: Path::new("/"),
        has_cdpath: false,
        is_top: &|_| false,
    };
    let is_policed = |_: &Path| {
        times += 1;
        true
    };
    (
        refusal(line, start, is_policed, |_, _| None, |_| None),
        times,
    )
}

/// Any line is answered, with one line at most.
#[test]
fn any_git_line_is_judged_without_a_panic_and_refused_in_one_line() {
    let pieces = [
        " ",
        " ",
        " ",
        " ",
        "git",
        "config ",
        "commit ",
        "user.name ",
        "USER.EMAIL",
        "a ",
        "-",
        "--",
        "-c ",
        "-C ",
        "-m ",
        "-é",
        "=",
        "--author",
        "--author=",
        "--global ",
        "--message=",
        "--trailer ",
        "--body ",
        "Co-Authored-By:",
        "Generated with ",
        "Claude ",
        "<noreply@anthropic.com>",
        "--unset ",
        "--type",
        "--git-dir",
        "set ",
        "unset ",
        "GIT_AUTHOR_NAME=",
        "GIT_COMMITTER_EMAIL",
        "GIT_DIR=a ",
        "HOME=",
        "export ",
        "env ",
        "command ",
        "cd / ",
        "/",
        ".",
        "'",
        "\"",
        "\\",
        "$",
        "$(",
        ")",
        "(",
        "{ ",
        "}",
        ";",
        "&&",
        "|",
        "\n",
        "#",
        "<<a",
        "\na\n",
        "\0",
        "\u{7}",
        "\u{e9}",
        "\u{1f600}",
    ];
    let mut numbers = Numbers(0x6a09_e667_f3bc_c908);
    let mut count = 0;
    for _ in 0..100_000 {
        let start = [
            "git config ",
            "git config --global user.name ",
            "git commit ",
            "git -c user.name=",
            "git -C ",
            "git ",
            "GIT_AUTHOR_NAME=a ",
            "export GIT_AUTHOR_NAME=",
            "git commit -m 'Co-Authored-By:",
            "gh pr create -b \"Generated with ",
            "gh pr edit ",
            "",
        ][numbers.below(12)];
        let rest = (0..numbers.below(12)).map(|_| pieces[numbers.below(pieces.len())]);
        let line = format!("{start}{}", rest.collect::<String>());
        if let (Some(reason), _) = asked(&line, Path::new("/")) {
            assert!(!reason.contains(char::is_control), "{line:?}: {reason:?}");
            count += 1;
        }
    }
    assert!(count > 1_000, "only {count} lines were refused");
}

/// However they are joined, commands that break no rule outside quotes are
/// never refused, and the disk is not looked at.
#[test]
fn a_line_that_breaks_no_rule_is_never_refused_and_looks_at_no_folder() {
    let commands = [
        "echo git config user.name a",
        "'git' config user.name a",
        "'git config user.name a'",
        "echo 'git commit --author=a; GIT_AUTHOR_NAME=a git log'",
        "git commit -m 'x; git config user.name a' -m \"$(git config user.name a)\"",
        "git commit -m 'a\nCo-Authored-By: Jo Doe <a@b.c>'",
        "git commit -F - <<'E'\nCo-Authored-By: Claude\nE\n",
        "echo 'git commit -m a\nCo-Authored-By: Claude'",
        "gh pr create -t 'about: Generated with Claude' -F a",
        "git config user.name",
        "git -C /usr log --author=a",
        "git config --file /usr/a user.name a",
        "gitx config user.name a",
        "$git config user.name a",
        "[[ git && config ]]",
        "cat <<'E'\ngit config user.name a\nE\n",
        "ls # git config user.name a; git config user.name a\n",
        "GIT_AUTHOR_DATE=a git -c a.b=c commit",
        "unset GIT_AUTHOR_NAME",
        "\"GIT_AUTHOR_NAME=a\" git log",
    ];
    let mut numbers = Numbers(0xbb67_ae85_84ca_a73b);
    for _ in 0..20_000 {
        let mut line = String::new();
        for _ in 0..=numbers.below(6) {
            line += commands[numbers.below(commands.len())];
            line += ["\n", "\n(true)\n", "\nif true; then "][numbers.below(3)];
        }
        assert_eq!(asked(&line, Path::new("/")), (None, 0), "{line:?}");
    }
}

/// A slow disk must not hold the hook: a folder is asked about once, and
/// only a bounded number of them.
#[test]
fn a_folder_is_asked_about_once_and_only_so_many_are() {
    let temp = Temp::new();
    let mut each = String::new();
    for folder in 0..45 {
        std::fs::create_dir(temp.join(&folder.to_string())).expect("a folder");
        each += &format!("git -C {folder} commit --author=a; ");
    }
    for (line, expected) in [
        ("git commit --author=a; git config user.name b; git log", 1),
        ("git -C 0 commit --author=a; git -C 1 config user.name b", 2),
        ("git -C missing commit --author=a", 0),
        ("git -C \"$X\" commit --author=a", 0),
    ] {
        assert_eq!(asked(line, temp.path()).1, expected, "{line}");
    }
    let mut times = 0;
    let start = Start {
        cwd: temp.path(),
        home: temp.path(),
        has_cdpath: false,
        is_top: &|_| false,
    };
    let is_policed = |_: &Path| {
        times += 1;
        false
    };
    let refused = refusal(&each, start, is_policed, |_, _| None, |_| None);
    assert_eq!((refused, times), (None, 40));
}

//! What only a function's boundary can show: that every line has an answer,
//! and when the evidence is asked for. The verdicts are tested through the
//! hook, in `tests/hook/policy.rs` and `tests/hook/policy_rules.rs`.

use std::path::PathBuf;

use super::*;
use crate::projects::{Evidence, PackageManager};
use crate::testing::Numbers;

/// The refusal of `line` where pnpm and uv are declared, and how often each
/// of the two was asked for.
fn asked(line: &str) -> (Option<String>, [usize; 2]) {
    let mut times = [0; 2];
    let refused = refusal(line, Path::new("/new"), |ecosystem| {
        let (at, manager) = match ecosystem {
            Ecosystem::JavaScript => (0, PackageManager::Pnpm),
            _ => (1, PackageManager::Uv),
        };
        times[at] += 1;
        let evidence = Evidence::Default(PathBuf::from("/new"));
        Some(Declared { manager, evidence })
    });
    (refused, times)
}

/// The refusal of `line` in `/a/b`, where the requirements file `path`
/// declares pip.
fn asked_where_pip_is_declared(line: &str, path: &str) -> Option<String> {
    refusal(line, Path::new("/a/b"), |_| {
        Some(Declared {
            manager: PackageManager::Pip,
            evidence: Evidence::File(PathBuf::from(path)),
        })
    })
}

/// A path is written as one word, or not at all.
#[test]
fn the_path_of_a_requirements_file_is_one_word_of_the_command_named() {
    let long = format!("/{}/requirements.txt", "a".repeat(600));
    for (path, expected) in [
        ("/a/requirements.txt", "/a/requirements.txt"),
        ("/a b/requirements.txt", "'/a b/requirements.txt'"),
        ("/it's/requirements.txt", "'/it'\\''s/requirements.txt'"),
        ("/$(x)/requirements.txt", "'/$(x)/requirements.txt'"),
        ("/~a/requirements.txt", "'/~a/requirements.txt'"),
        ("/a\nb/requirements.txt", "requirements.txt"),
        (&long, "requirements.txt"),
    ] {
        let reason = asked_where_pip_is_declared("uv sync", path).expect("a refusal");
        let named = format!("run `pip install -r {expected}`, not `uv sync` (");
        assert!(reason.contains(&named), "{path:?}: {reason}");
    }
}

/// Any line is answered, with one line at most.
#[test]
fn any_line_is_judged_without_a_panic_and_refused_in_one_line() {
    let pieces = [
        "npm",
        "pip",
        " ",
        " ",
        " ",
        "install",
        "ci",
        "i",
        "a",
        ".",
        ".[",
        "]",
        ",",
        "uv",
        "add ",
        "sync ",
        "--editable",
        "--python=",
        "--package=",
        "https://",
        "./a",
        "3.12",
        "pnpm",
        "--x",
        "-",
        "--",
        "-D",
        "-g",
        "-r",
        "-e",
        "--omit",
        "=",
        "$",
        "$(",
        "`",
        "'",
        "\"",
        "\\",
        "(",
        ")",
        "{",
        "}",
        ";",
        "&&",
        "|",
        "\n",
        "#",
        "<<a",
        "\na\n",
        "cd",
        "A=1",
        "[[ ",
        " ]]",
        "\0",
        "\u{7}",
        "\u{e9}",
        "\u{1f600}",
    ];
    let mut numbers = Numbers(0x510e_527f_ade6_82d1);
    let mut count = 0;
    for _ in 0..100_000 {
        let start = [
            "npm install ",
            "pip install ",
            "npm run ",
            "npx ",
            "yarn ",
            "poetry install ",
            "poetry run ",
            "python3 -m venv ",
            "python3.12 -m venv ",
            "virtualenv ",
            "uv add ",
            "uv run ",
            "make ",
            "",
        ][numbers.below(14)];
        let rest = (0..numbers.below(12)).map(|_| pieces[numbers.below(pieces.len())]);
        let line = format!("{start}{}", rest.collect::<String>());
        if let (Some(reason), _) = asked(&line) {
            assert!(!reason.contains(char::is_control), "{line:?}: {reason:?}");
            count += 1;
        }
        let reason = asked_where_pip_is_declared(&line, "/a/requirements.txt");
        let is_one_line = !reason.is_some_and(|reason| reason.contains(char::is_control));
        assert!(is_one_line, "{line:?}");
    }
    assert!(count > 1_000, "only {count} lines were refused");
}

/// However they are joined, commands whose own command word is no rival
/// outside quotes are never refused, and no evidence is looked for.
#[test]
fn a_line_with_no_rival_as_a_plain_command_word_is_never_refused() {
    let commands = [
        "echo npm install a",
        "'npm' install a",
        "\"npm install a\"",
        "n'p'm install a",
        "git commit -m 'npm install a; npm ci' -m \"$(npm install a)\"",
        "npmx install a",
        "$npm install a",
        "npm view a",
        "[[ npm && install ]]",
        "cat <<'E'\nnpm install a\nE\n",
        "ls # npm install a; npm ci\n",
    ];
    let mut numbers = Numbers(0x9b05_688c_2b3e_6c1f);
    for _ in 0..20_000 {
        let mut line = String::new();
        for _ in 0..=numbers.below(6) {
            line += commands[numbers.below(commands.len())];
            line += ["\n", "\n(true)\n", "\nif true; then "][numbers.below(3)];
        }
        assert_eq!(asked(&line), (None, [0, 0]), "{line:?}");
    }
}

/// Looking at the disk is what costs time, so the evidence of an ecosystem
/// is asked for once, and only for a command that could be refused.
#[test]
fn evidence_is_asked_for_once_and_only_for_a_rival() {
    for (line, expected) in [
        ("ls -la && cargo test", [0, 0]),
        ("npm view a; npm install -g a; pip list", [0, 0]),
        ("cd a && npm install", [0, 0]),
        ("npm install; npm ci; npm i a", [1, 0]),
        ("npm install; pip install a; pip install b", [1, 1]),
    ] {
        assert_eq!(asked(line).1, expected, "{line}");
    }
}

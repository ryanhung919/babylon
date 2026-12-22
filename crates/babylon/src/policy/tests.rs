//! What only a function's boundary can show: that every line has an answer,
//! and when the evidence is asked for. The verdicts are tested through the
//! hook, in `tests/hook/policy.rs`.

use std::path::PathBuf;

use super::*;
use crate::projects::{Evidence, PackageManager};
use crate::testing::Numbers;

/// The refusal of `line` where pnpm and uv are declared, and how often each
/// of the two was asked for.
fn asked(line: &str) -> (Option<String>, [usize; 2]) {
    let mut times = [0; 2];
    let start = Start {
        cwd: Path::new("/"),
        home: Path::new("/"),
        has_cdpath: false,
    };
    let refused = refusal(line, start, |_, ecosystem| {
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
        " env ",
        " -C / ",
        " -S ",
        "command ",
        "time ",
        " cd / ",
        "export ",
        "||",
        "if ",
        "do ",
        "\0",
        "\u{7}",
        "\u{e9}",
        "\u{1f600}",
    ];
    let mut numbers = Numbers(0x510e_527f_ade6_82d1);
    let mut count = 0;
    for _ in 0..100_000 {
        let start = ["npm install ", "pip install ", "npm ", ""][numbers.below(4)];
        let rest = (0..numbers.below(12)).map(|_| pieces[numbers.below(pieces.len())]);
        let line = format!("{start}{}", rest.collect::<String>());
        if let (Some(reason), _) = asked(&line) {
            assert!(!reason.contains(char::is_control), "{line:?}: {reason:?}");
            count += 1;
        }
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
        "pnpm install",
        "npmx install a",
        "$npm install a",
        "npm view a",
        "[[ npm && install ]]",
        "cat <<'E'\nnpm install a\nE\n",
        "ls # npm install a; npm ci\n",
        "uv pip install a",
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

/// Whatever surrounds them, rivals that stand only inside quotes are never
/// refused.
#[test]
fn a_rival_inside_quotes_is_never_refused() {
    let pieces = [
        "'npm install a'",
        "\"pip install a\"",
        "'npm'",
        "\"npm ci\n\"",
        "';npm ci;'",
        " ",
        " ",
        " ",
        "install",
        "a",
        "A=",
        "env ",
        "env -C / ",
        "env -S ",
        "command ",
        "time ",
        "-p ",
        "sh -c ",
        "eval ",
        "export ",
        "cd / ",
        "{ ",
        "}",
        "(",
        ")",
        "$(",
        "${",
        "`",
        "$",
        ";",
        "&&",
        "||",
        "|",
        "&",
        "\n",
        " # ",
        "<<a ",
        "\na\n",
        "[[ ",
        " ]]",
        "if ",
        "do ",
        "case ",
        ">",
        "\u{e9}",
    ];
    let mut numbers = Numbers(0x1376_78a5_94fa_2c4b);
    for _ in 0..100_000 {
        let rest = (0..numbers.below(16)).map(|_| pieces[numbers.below(pieces.len())]);
        let line = rest.collect::<String>();
        assert_eq!(asked(&line), (None, [0, 0]), "{line:?}");
    }
}

/// A line that installs in very many folders has the evidence of a bounded
/// number of them looked up; it passes for the others.
#[test]
fn only_so_many_folders_are_judged() {
    let temp = crate::testing::Temp::new();
    let mut line = String::new();
    for folder in 0..JUDGED + 5 {
        std::fs::create_dir(temp.join(&folder.to_string())).expect("a folder");
        line += &format!("(cd {folder} && npm ci); ");
    }
    let start = Start {
        cwd: temp.path(),
        home: temp.path(),
        has_cdpath: false,
    };
    let mut times = 0;
    let refused = refusal(&line, start, |_, _| {
        times += 1;
        None
    });
    assert_eq!((refused, times), (None, JUDGED));
}

/// Looking at the disk is what costs time, so the evidence of an ecosystem
/// is asked for once, and only for a command that could be refused.
#[test]
fn evidence_is_asked_for_once_and_only_for_a_rival() {
    for (line, expected) in [
        ("ls -la && cargo test", [0, 0]),
        ("npm view a; npm install -g a; pip list", [0, 0]),
        ("cd /no-such && npm install", [0, 0]),
        ("npm install; cd /usr; npm install; cd /; npm ci", [2, 0]),
        ("PIP_USER=1 pip install a; command -v npm install", [0, 0]),
        ("npm install; npm ci; npm i a", [1, 0]),
        ("npm install; pip install a; pip install b", [1, 1]),
    ] {
        assert_eq!(asked(line).1, expected, "{line}");
    }
}

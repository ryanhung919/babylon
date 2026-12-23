//! Where a command runs, checked against bash and zsh themselves; what
//! stands in front of a program; and that no line takes long or crashes.

use std::fs;
use std::process::Command;

use super::*;
use crate::testing::{Numbers, Temp};

/// A folder with `a`, `a/b`, `b`, and `link`, a symlink to `a/b`.
fn folders() -> (Temp, std::path::PathBuf) {
    let temp = Temp::new();
    for folder in ["a/b", "b/a", "home/a"] {
        fs::create_dir_all(temp.join(folder)).expect("a folder");
    }
    std::os::unix::fs::symlink("a/b", temp.join("link")).expect("a symlink");
    let top = fs::canonicalize(temp.path()).expect("the folder");
    (temp, top)
}

fn from<'a>(cwd: &'a Path, home: &'a Path) -> Option<Start<'a>> {
    Some(Start {
        cwd,
        home,
        has_cdpath: false,
        is_top: &|_| false,
    })
}

/// Random lines of `cd`s, loops and `say`s, each `say` with its own number.
fn random_lines(count: usize) -> Vec<String> {
    let commands = [
        "cd a",
        "cd b",
        "cd a/b",
        "cd ..",
        "cd link",
        "cd link/..",
        "cd no",
        "cd no/../a",
        "cd",
        "cd -",
        "cd ~/a",
        "cd 'a'",
        "cd -- b",
        "cd $X",
        "cd a b",
        "cd ''",
        "cd [ab]",
        "chdir a",
        "A=1 cd a",
        "command cd a",
        "true",
        "false",
        "! cd a",
        "! true",
        "time cd a",
        "eval cd a",
        "export CDPATH=home",
        "HOME=$PWD/b",
        "for i in 1; do true; done",
        "cd a && for i in 1; do true; done & true",
        "cd b && for i in 1\ndo true\ndone & true",
        "cd a && for i in 1; { true; } & true",
        "cd b && for i do\n{ true; }\ndone & true",
        "cd a && select i in 1; do true; done & true",
    ];
    let joints = [" && ", " && ", " || ", "; ", "; ", "\n", " | ", " & "];
    let mut numbers = Numbers(0x243f_6a88_85a3_08d3);
    let mut lines = Vec::new();
    for _ in 0..count {
        let (mut line, mut open) = (String::new(), Vec::new());
        for n in 0..2 + numbers.below(6) {
            if n > 0 {
                line += joints[numbers.below(joints.len())];
            }
            if numbers.below(5) == 0 {
                let (start, end) = [
                    ("(", ")"),
                    ("{ ", "; }"),
                    ("if true; then ", "; fi"),
                    ("for i in 1; do ", "; done"),
                    ("for i in 1; { ", "; }"),
                ][numbers.below(5)];
                line += start;
                open.push(end);
            }
            line += &match numbers.below(2) {
                0 => commands[numbers.below(commands.len())].to_string(),
                _ => format!("{}say {n}", ["", "env -C a ", "command "][numbers.below(3)]),
            };
            if numbers.below(3) == 0 {
                line += open.pop().unwrap_or_default();
            }
        }
        open.iter().rev().for_each(|end| line += end);
        lines.push(line);
    }
    lines
}

/// Random lines, run by both shells. Wherever a folder is known, both ran
/// the command there.
#[test]
fn a_known_folder_is_where_bash_and_zsh_both_run_the_command() {
    let (_temp, top) = folders();
    let home = top.join("home");
    let (lines, mut checked) = (random_lines(250), 0);
    // `say` is a program, so that `env` finds it.
    let say = top.join("say");
    let script = b"#!/bin/sh\necho \"$1 $(/bin/pwd -P)\" >>\"$OUT\"\n";
    crate::testing::executable(&say, script);
    for shell in ["/bin/bash", "/bin/zsh"] {
        for (at, line) in lines.iter().enumerate() {
            let out = top.join("out");
            let _ = fs::remove_file(&out);
            let ran = Command::new(shell)
                .args(["-c", &format!("{line}\nwait")])
                .current_dir(&top)
                .env_clear()
                .env("PATH", format!("{}:/usr/bin:/bin", top.display()))
                .env("HOME", &home)
                .env("OUT", &out)
                .output();
            ran.expect("the shell runs");
            let said = fs::read_to_string(&out).unwrap_or_default();
            for call in calls(line, from(&top, &home)).filter(|call| call.program == "say") {
                let Some(folder) = &call.folder else { continue };
                let number = call.arguments()[0].raw;
                let known = fs::canonicalize(folder).expect("a known folder is there");
                let real = said
                    .lines()
                    .find_map(|line| line.split_once(' ').filter(|(n, _)| *n == number));
                if let Some((_, real)) = real {
                    assert_eq!(
                        known,
                        Path::new(real),
                        "{shell}, line {at}, {number}: {line:?}"
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 200, "only {checked} commands were checked");
}

/// Random lines that make folders and fill them, each `say` with its own
/// number. Some fill `n` before they make a folder. `say` is in a pipeline
/// only beside a command that writes nothing: they run at the same time, so
/// another could fill its folder while it looks.
fn lines_that_make_folders(count: usize) -> Vec<String> {
    let commands = [
        "mkdir n",
        "mkdir n",
        "mkdir -p n/m",
        "mkdir n/m",
        "mkdir a n",
        "mkdir -p a n",
        "mkdir -- n a/n",
        "mkdir -m 700 n",
        "mkdir -p a/n link/n",
        "mkdir link/../n",
        "mkdir gone/../n",
        "mkdir ../n",
        "mkdir -p $X/n",
        "mkdir n | true",
        "true | mkdir n",
        "cp f n | true",
        "true | cp f n",
        "cd n | true",
        "true | cd n",
        "cp -R d n",
        "cd n",
        "cd n",
        "cd n",
        "cd n/m",
        "cd m",
        "cd a/n",
        "cd link/n",
        "cd ../n",
        "cd n/..",
        "cd ..",
        "cd a",
        "git init",
        "cp f n",
        "cp f n",
        "cp f n",
        "cp ../f .",
        "cp ../f .",
        "cp ../f .",
        "cd . > g",
        "> g",
        "> n/g",
        "true 2>/dev/null",
        "false",
        "! mkdir n",
    ];
    let starts = [
        "mkdir n",
        "mkdir n",
        "mkdir n",
        "mkdir n",
        "cp -R d n; mkdir n",
        "cp -R d n && mkdir -p n/m",
        "cp -R d a/n; mkdir n",
        "cp f n; mkdir n",
    ];
    // After a `&` the line waits: what follows would run beside the command
    // that is looked at, and could fill its folder at any moment.
    let joints = [" && ", " && ", " && ", "; ", "\n", " || ", " & wait; "];
    let mut numbers = Numbers(0x3c6e_f372_fe94_f82b);
    let line = |_| {
        let mut line = starts[numbers.below(starts.len())].to_string();
        for n in 0..2 + numbers.below(5) {
            line += joints[numbers.below(joints.len())];
            let command = commands[numbers.below(commands.len())];
            line += &match numbers.below(7) {
                0 => format!("(say {n})"),
                1 | 2 => format!("say {n}"),
                3 => format!("({command} && say {n})"),
                4 => format!("env -C n say {n}"),
                5 => format!("say {n} | true"),
                _ => command.to_string(),
            };
        }
        line += " && say 9";
        line
    };
    (0..count).map(line).collect()
}

/// A folder with what [`lines_that_make_folders`] work on.
fn place(at: std::path::PathBuf) -> std::path::PathBuf {
    for folder in ["a/b", "d"] {
        fs::create_dir_all(at.join(folder)).expect("a folder");
    }
    for file in ["f", "d/f"] {
        fs::write(at.join(file), "").expect("a file");
    }
    std::os::unix::fs::symlink("a/b", at.join("link")).expect("a symlink");
    at
}

/// The number of each `say` of `line`, run in `place`, that is known to run
/// in a folder the line makes, with that folder.
fn says_in_new_folders<'a>(line: &'a str, place: &'a Path) -> Vec<(&'a str, Rc<Path>)> {
    calls_in_new_folders(line, from(place, place).expect("a start"))
        .filter(|call| call.program == "say")
        .filter_map(|call| {
            let folder = call.folder.clone().filter(|folder| !folder.exists())?;
            Some((call.arguments()[0].raw, folder))
        })
        .collect()
}

/// Random lines that make folders and fill them, each run by both shells in a
/// place of its own. Where the line is said to have made the folder a command
/// runs in, both ran it there and nothing had put a file in it.
#[test]
fn a_folder_known_to_be_made_by_the_line_is_new_and_without_a_file() {
    let (_temp, top) = folders();
    // The number of files, counted without another program.
    let script = b"#!/bin/sh\nn=0\nfor f in *; do [ ! -f \"$f\" ] || n=1; done\npwd=$(pwd -P)\necho \"$1 $n $pwd\" >>\"$OUT\"\n";
    crate::testing::executable(&top.join("say"), script);
    // No line runs in this one, so it says which are worth a place.
    let untouched = place(top.join("untouched"));
    let mut lines = lines_that_make_folders(1500);
    lines.retain(|line| !says_in_new_folders(line, &untouched).is_empty());
    let mut checked = 0;
    for (at, line) in lines.iter().enumerate() {
        for shell in ["/bin/bash", "/bin/zsh"] {
            let place = place(top.join(format!("{at}{}", &shell[5..])));
            // What is known before the line runs.
            let known = says_in_new_folders(line, &place);
            let out = top.join("out");
            let _ = fs::remove_file(&out);
            Command::new(shell)
                .args(["-c", &format!("{line}\nwait")])
                .current_dir(&place)
                .env_clear()
                .env("PATH", format!("{}:/usr/bin:/bin", top.display()))
                .env("OUT", &out)
                .output()
                .expect("the shell runs");
            let said = fs::read_to_string(&out).unwrap_or_default();
            for (number, folder) in known {
                let mut each = said.lines().filter_map(|line| line.split_once(' '));
                if let Some((_, found)) = each.find(|(n, _)| *n == number) {
                    let expected = format!("0 {}", folder.display());
                    assert_eq!(found, expected, "{shell}, {number}: {line:?}");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 80, "only {checked} commands were checked");
}

/// Each line with the folder its `p` runs in, from the top; `?` when it is
/// not known, which it never is without following what the line makes.
#[test]
fn a_folder_the_line_makes_is_known_only_where_that_is_asked_for() {
    let (_temp, top) = folders();
    let home = top.join("home");
    let start = from(&top, &home).expect("a start");
    for (line, expected) in [
        ("mkdir n && cd n && p", "n"),
        ("mkdir -p n/m; cd n/m/..; p", "?"),
        ("mkdir ~/n && cd ~/n && p", "home/n"),
        ("mkdir link/n && cd link/n && p", "link/n"),
        ("mkdir link/../n && cd link/../n && p", "?"),
        ("mkdir a/../n && cd a/../n && p", "n"),
        ("mkdir n && cd n/. && p", "n"),
        ("mkdir n; cd n; p", "n"),
        ("true && mkdir n; cd n; p", "?"),
        ("mkdir n || mkdir m; cd m; p", "?"),
        ("mkdir say/n; cd say/n; p", "?"),
        ("mkdir -p f/n && cd f/n && p", "?"),
        ("mkdir '' && cd n && p", "?"),
        // Something may have made and filled it before.
        ("cp -R d n && mkdir -p n/m && cd n/m && p", "?"),
        ("cd . > g; mkdir -p n && cd n && p", "?"),
        ("cp -R d n; mkdir n && cd n && p", "n"),
        ("cp -R d n; mkdir n; cd n; p", "?"),
        ("cp -R d n; mkdir n\ncd n && p", "?"),
        ("cd a && mkdir -p n && cd n && p", "a/n"),
    ] {
        fs::write(top.join("f"), "").expect("a file");
        let folder = |mut each: Calls| {
            let call = each.find(|call| call.program == "p").expect("a p");
            call.folder.map_or("?".to_string(), |folder| {
                let below = folder.strip_prefix(&top).expect("below the top");
                below.to_str().expect("UTF-8").to_string()
            })
        };
        assert_eq!(
            folder(calls_in_new_folders(line, start)),
            expected,
            "{line}"
        );
        assert_eq!(folder(calls(line, Some(start))), "?", "{line}");
    }
}

/// Each line with its programs, the folder of each from the top (`?` when it
/// is not known) and the variables it sets, written by hand.
#[test]
fn the_program_is_found_behind_what_stands_in_front_of_it() {
    let (_temp, top) = folders();
    let home = top.join("home");
    for (line, expected) in [
        ("A=1 B+=2 c[0]=x p", "p [] A,B,c"),
        ("env A=1 'B b=2' p x=1", "p [] A,B b"),
        (
            "X=1 env -i -u N -uN --unset=N --unset N - -iv -- A=1 command -p p",
            "p [] X,A",
        ),
        ("time -p command env time -l p", "p [] "),
        ("env -C a p; env --chdir=a -C b p", "p [a]  ; p [b] "),
        ("env -iCa env -C b p", "p [a/b] "),
        (
            "env -C no p; env -C~ p; env -C $X p",
            "p [?]  ; p [?]  ; p [?] ",
        ),
        ("env -C ~/a p", "p [home/a] "),
        (
            "command -v p; command -pv p; command $X p; A=1; env; time",
            "$X [] ",
        ),
        ("env -S 'p' p; env -P x p; env -0 p; env --no p; env -u", ""),
        (
            "export A=1 -p B; export \"$X\"",
            "export [] A,B ; export [] $X",
        ),
        (
            "declare -x A=1 +r B; command typeset -gx C; A=1 git clone b; p",
            "declare [] A,B ; typeset [] C ; git [] A",
        ),
        (
            "command A=1 p; 'env' p; \\time p",
            "A=1 []  ; 'env' []  ; \\time [] ",
        ),
    ] {
        let shown = calls(line, from(&top, &home)).map(|call| {
            let below = |folder: &Rc<Path>| {
                let below = folder.strip_prefix(&top).expect("below the top");
                below.to_str().expect("UTF-8").to_string()
            };
            let folder = call.folder.as_ref().map_or("?".to_string(), below);
            format!("{} [{folder}] {}", call.program, call.variables.join(","))
        });
        let shown: Vec<_> = shown.collect();
        assert_eq!(shown.join(" ; "), expected, "{line}");
    }
}

/// A slow disk must not hold the hook, so a line has a bounded number of
/// folders looked up, and without a start none.
#[test]
fn only_so_many_folders_are_looked_up_on_disk() {
    let (_temp, top) = folders();
    let is_known = |count: usize, start| {
        let line = format!("{}cd {}/a && p", "cd .; ".repeat(count), top.display());
        let last = calls(&line, start).last().expect("a command");
        last.program == "p" && last.folder.is_some()
    };
    assert!(is_known(49, from(&top, &top)));
    assert!(!is_known(50, from(&top, &top)));
    assert!(!is_known(0, None));
}

/// Lines made of one piece without end, also with folders to look up.
#[test]
fn a_very_long_line_is_read_in_proportion_to_its_length() {
    let (_temp, top) = folders();
    for piece in [
        "cd a;",
        "cd ..;",
        "cd a && ",
        "cd a || ",
        "cd a | ",
        "(cd a;",
        "{ cd a;",
        "if ",
        "while ",
        "do ",
        "} ",
        "! ",
        "time ",
        "command ",
        "env ",
        "env -C a ",
        "A=1 ",
        "env A=1 ",
        "export npm_config_a=1;npm i;",
        "declare A=1;",
        "A=1;",
        "for ",
        "for i;",
        "for i;{ cd a;",
        "git ",
        "eval cd;",
        "cd a & ",
        "mkdir n;",
        "mkdir n;cd n;",
        "mkdir -p n/n;cd n && ",
        "(mkdir n && ",
        "mkdir ",
        "git init;",
        "> a;",
        "((",
        "../",
    ] {
        for start in ["", "cd ", "mkdir -p "] {
            let line = format!("{start}{}", piece.repeat(100_000 / piece.len()));
            assert!(calls(&line, from(&top, &top)).count() <= line.len());
            let start = from(&top, &top).expect("a start");
            assert!(calls_in_new_folders(&line, start).count() <= line.len());
        }
    }
}

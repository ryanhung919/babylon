//! `babylon verify`: a repository's own check, run once for the same code.

mod support;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;
use support::{Home, Outcome, Run};

/// A home with a project `shop` whose check is a script that notes each run.
struct Shop {
    home: Home,
    checkout: PathBuf,
    project: PathBuf,
}

/// Prints what cargo test does.
const PASSES: &str = "echo 'test result: ok. 3 passed; 0 failed; 0 ignored'\n";

impl Shop {
    /// `script` is the check, after a line that notes the run.
    fn new(script: &str) -> Shop {
        let home = Home::new();
        let checkout = home.git_repo("Projects/babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        let project = home.git_repo("Projects/shop");
        home.write("Projects/shop/price", "1\n");
        home.write("Projects/shop/.gitignore", "ignored\n");
        let shop = Shop {
            home,
            checkout,
            project,
        };
        shop.check_is(script);
        shop.home.commit_all(&shop.project);
        shop
    }

    fn check_is(&self, script: &str) {
        let script = format!("echo run >> \"$HOME/runs\"\n{script}");
        self.home.write("Projects/shop/check.sh", &script);
    }

    fn started(&self, folder: &Path, args: &[&str]) -> Run {
        self.home
            .babylon(["verify"].iter().chain(args))
            .dev_override(&self.checkout)
            .current_dir(folder)
            .env("PATH", std::env::var("PATH").expect("PATH is set"))
    }

    fn verify(&self) -> Outcome {
        self.started(&self.project, &["--", "sh", "check.sh"]).run()
    }

    fn runs(&self) -> usize {
        match self.home.join("runs").exists() {
            true => self.home.read("runs").lines().count(),
            false => 0,
        }
    }

    /// Runs the check twice and says how often it ran.
    fn runs_after(&self, change: impl Fn()) -> usize {
        self.verify();
        change();
        self.verify();
        self.runs()
    }
}

#[test]
fn a_pass_is_a_few_lines_and_is_not_run_again() {
    let shop = Shop::new(&format!("seq 1 5000\n{PASSES}"));

    let first = shop.verify();
    let second = shop.verify();

    assert_eq!((first.code, second.code), (Some(0), Some(0)));
    let lines: Vec<_> = first.stdout.lines().collect();
    assert!(
        lines[0].starts_with("passed: sh check.sh, 3 tests, "),
        "{first:?}"
    );
    assert!(lines[1].starts_with("log: "), "{first:?}");
    assert_eq!(lines.len(), 2, "{first:?}");
    let log = std::fs::read_to_string(&lines[1]["log: ".len()..]).expect("the log");
    assert_eq!(log.lines().count(), 5001);
    assert!(
        second.stdout.contains(
            "\nnot run again: the code, the check and the tools are those of 0 min ago\n"
        ),
        "{second:?}"
    );
    assert_eq!(shop.runs(), 1);
}

#[test]
fn a_result_stands_in_every_worktree_with_the_same_code() {
    let shop = Shop::new(PASSES);
    let other = shop.home.worktree(&shop.project, "other");
    shop.verify();
    let out = shop.started(&other, &["--", "sh", "check.sh"]).run();
    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(shop.runs(), 1);
}

#[test]
fn a_check_that_is_named_runs_where_it_was_named() {
    let shop = Shop::new(PASSES);
    let part = "echo 'test result: ok. 9 passed; 0 failed'\n";
    shop.home.write("Projects/shop/part/check.sh", part);
    let below = shop.home.join("Projects/shop/part");
    assert!(shop.verify().stdout.contains(", 3 tests, "));
    for _ in 0..2 {
        let out = shop.started(&below, &["--", "sh", "check.sh"]).run();
        assert!(out.stdout.contains(", 9 tests, "), "{out:?}");
    }
    assert_eq!(shop.runs(), 1);
}

#[test]
fn any_change_to_the_code_runs_it_again_and_one_to_an_ignored_file_does_not() {
    let shop = || Shop::new(PASSES);

    let one = shop();
    let price = || drop(one.home.write("Projects/shop/price", "2\n"));
    assert_eq!(one.runs_after(price), 2, "a tracked file");
    let one = shop();
    let added = || drop(one.home.write("Projects/shop/new", "2\n"));
    assert_eq!(one.runs_after(added), 2, "an untracked file");
    let one = shop();
    let mode = || one.home.set_mode("Projects/shop/price", 0o755);
    assert_eq!(one.runs_after(mode), 2, "a mode");
    let one = shop();
    let gone = || std::fs::remove_file(one.home.join("Projects/shop/price")).unwrap();
    assert_eq!(one.runs_after(gone), 2, "a removed file");
    let one = shop();
    let ignored = || drop(one.home.write("Projects/shop/ignored", "2\n"));
    assert_eq!(one.runs_after(ignored), 1, "an ignored file");
    // Committing what was checked changes no file.
    let one = shop();
    one.home.write("Projects/shop/price", "2\n");
    assert_eq!(
        one.runs_after(|| one.home.commit_all(&one.project)),
        1,
        "a commit"
    );
    let one = shop();
    std::fs::remove_file(one.home.join("Projects/shop/price")).unwrap();
    assert_eq!(
        one.runs_after(|| one.home.commit_all(&one.project)),
        2,
        "a commit that removes"
    );
    let one = shop();
    one.home.write("Projects/shop/new", "");
    let commit = || one.home.commit_all(&one.project);
    assert_eq!(one.runs_after(commit), 2, "a file that git now tracks");
    // Nor does going back.
    let one = shop();
    one.verify();
    one.home.write("Projects/shop/price", "2\n");
    one.verify();
    one.home.write("Projects/shop/price", "1\n");
    one.verify();
    assert_eq!(one.runs(), 2, "the same code as before");
}

#[test]
fn another_check_or_tool_or_variable_runs_it_again() {
    let shop = Shop::new(PASSES);
    shop.home.write("bin/tool", "#!/bin/sh\necho 1.0\n");
    shop.home.set_mode("bin/tool", 0o755);
    let path = std::env::var("PATH").expect("PATH is set");
    let path = format!("{}:{path}", shop.home.join("bin").display());
    let run = |args: &[&str], ci: &str| {
        let out = shop
            .started(&shop.project, args)
            .env("PATH", &path)
            .env("CI", ci)
            .run();
        assert_eq!(out.code, Some(0), "{out:?}");
        shop.runs()
    };
    assert_eq!(run(&["--", "sh", "check.sh"], ""), 1);
    assert_eq!(run(&["--", "sh", "check.sh", "all"], ""), 2);
    assert_eq!(run(&["--", "sh", "check.sh"], "true"), 3);
    assert_eq!(run(&["--", "sh", "check.sh"], ""), 3);

    // The check's own program.
    assert_eq!(run(&["--", "tool"], ""), 3);
    shop.home.write(
        "bin/tool",
        "#!/bin/sh\necho run >> \"$HOME/runs\"\necho 1.0\n",
    );
    assert_eq!(
        run(&["--", "tool"], ""),
        4,
        "called once, and only as the check"
    );
    assert_eq!(run(&["--", "tool"], ""), 4);

    // A variable of the repository's own counts, one of a session does not.
    for (name, more) in [("QUICK", 1), ("ORCA_TAB_ID", 0)] {
        let before = shop.runs();
        let out = shop.started(&shop.project, &["--", "tool"]);
        out.env("PATH", &path).env("CI", "").env(name, "1").run();
        assert_eq!(shop.runs(), before + more, "{name}");
    }

    // A project's own interpreter, and one that a program on the path only
    // passes a call on to.
    shop.home
        .write("Projects/shop/.gitignore", "ignored\n.venv\n");
    shop.home.write("Projects/shop/back/requirements.txt", "");
    let python = "Projects/shop/back/.venv/bin/python";
    shop.home.write(python, "1");
    shop.home
        .write("bin/python3", "#!/bin/sh\ncat \"$HOME/version\"\n");
    shop.home.set_mode("bin/python3", 0o755);
    shop.home.write("version", "3.13");
    let count = |again: usize| {
        let before = shop.runs();
        let out = shop.started(&shop.project, &["--", "tool"]);
        out.env("PATH", &path).env("CI", "").run();
        assert_eq!(shop.runs(), before + again);
    };
    count(1);
    count(0);
    shop.home.write(python, "11");
    count(1);
    shop.home.write("version", "3.14");
    count(1);
    count(0);
    shop.home.write("bin/go", "#!/bin/sh\necho 1.0\n");
    shop.home.set_mode("bin/go", 0o755);
    count(1);
    count(0);
    shop.home.write("bin/go", "#!/bin/sh\necho 1.10\n");
    count(1);
}

#[test]
fn a_failure_names_the_tests_and_the_first_error_and_is_run_again() {
    let shop = Shop::new(
        "seq 1 3000\necho 'error: the price is wrong'\necho 'it is 1'\n\
         for n in $(seq 1 12); do echo \"test price::t$n ... FAILED\"; done\n\
         echo 'test result: FAILED. 1 passed; 12 failed; 0 ignored'\nexit 101\n",
    );

    let out = shop.verify();

    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stdout.starts_with("failed: sh check.sh, 13 tests, "),
        "{out:?}"
    );
    assert!(
        out.stdout
            .contains("\nfailing:\n  price::t1\n  price::t2\n"),
        "{out:?}"
    );
    assert!(
        out.stdout.contains("\n  price::t10\n  and 2 more\n"),
        "{out:?}"
    );
    assert!(
        out.stdout
            .contains("\nfirst error:\n  error: the price is wrong\n  it is 1\n"),
        "{out:?}"
    );
    assert!(out.stdout.lines().count() < 30, "{out:?}");
    shop.verify();
    assert_eq!(shop.runs(), 2);
}

#[test]
fn a_check_that_ran_nothing_fails() {
    for script in [
        "",
        "echo 'test result: ok. 0 passed; 0 failed; 0 ignored'\n",
        "echo '2 skipped in 0.01s'\n",
        "printf 'ok  \\ta\\t0.1s [no tests to run]\\n?   \\tb\\t[no test files]\\n'\n",
    ] {
        let shop = Shop::new(script);
        let out = shop.verify();
        assert_eq!(out.code, Some(1), "{out:?}");
        assert!(
            out.stdout
                .starts_with("failed, as it checked nothing: sh check.sh"),
            "{out:?}"
        );
        shop.verify();
        assert_eq!(shop.runs(), 2);
    }
}

#[test]
fn a_check_without_a_known_number_of_tests_says_so() {
    let shop = Shop::new("echo 'All checks passed!'\n");
    let out = shop.verify();
    assert_eq!(out.code, Some(0), "{out:?}");
    assert!(
        out.stdout
            .contains("\nno number of tests was found in what it printed\n"),
        "{out:?}"
    );
}

/// Both see the same code: one runs it, the other waits and takes the result,
/// be it a failure.
#[test]
fn two_agents_that_ask_at_once_share_one_run() {
    for (last, code) in [(PASSES, 0), ("echo 'error: no'; exit 3\n", 1)] {
        let shop = Shop::new(&format!(
            "while ! test -e \"$HOME/go\"; do sleep 0.05; done\n{last}"
        ));
        let args = ["--", "sh", "check.sh"];
        let outs = std::thread::scope(|scope| {
            let first = scope.spawn(|| shop.started(&shop.project, &args).run());
            wait_for(|| shop.runs() == 1);
            let second = scope.spawn(|| {
                let waits = "for n in $(seq 400); do test -s waits && break; sleep 0.05; done; \
                             touch go";
                let told = std::process::Command::new("sh")
                    .args(["-c", waits])
                    .current_dir(shop.home.path())
                    .spawn();
                let waits = std::fs::File::create(shop.home.join("waits")).expect("a file");
                let out = shop.started(&shop.project, &args).stderr(waits).run();
                told.expect("sh runs").wait().expect("it ends");
                out
            });
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert_eq!(
            outs.each_ref().map(|out| out.code),
            [Some(code); 2],
            "{outs:?}"
        );
        assert_eq!(shop.runs(), 1);
        assert!(outs[1].stdout.contains("\nnot run again"), "{outs:?}");
        assert_eq!(
            shop.home.read("waits"),
            "babylon: waiting for another check of this repository to end\n"
        );
    }
}

fn wait_for(is_so: impl Fn() -> bool) {
    let started = Instant::now();
    while !is_so() {
        assert!(started.elapsed() < Duration::from_secs(60), "it never was");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_run_that_is_stopped_or_killed_leaves_no_result() {
    let slow = format!("echo $$ > \"$HOME/id\"; test -e \"$HOME/quick\" || sleep 100\n{PASSES}");
    let shop = Shop::new(&slow);
    let args = ["--minutes", "0.01", "--", "sh", "check.sh"];
    let out = shop.started(&shop.project, &args).run();
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stdout.starts_with("stopped at its time limit: "),
        "{out:?}"
    );
    shop.home.write("quick", "");
    assert!(shop.verify().stdout.starts_with("passed: "));
    assert_eq!(shop.runs(), 2);

    // Killed in the middle, which ends the check too.
    let shop = Shop::new(&slow);
    let mut child = shop.started(&shop.project, &args[2..]).spawn();
    wait_for(|| shop.runs() == 1 && shop.home.join("id").exists());
    child.kill().expect("kill it");
    child.wait().expect("it ends");
    let id = shop.home.read("id");
    let is_running = || {
        let asked = std::process::Command::new("/bin/kill")
            .args(["-0", id.trim()])
            .output();
        asked.expect("kill runs").status.success()
    };
    wait_for(|| !is_running());
    shop.home.write("quick", "");
    assert!(!shop.verify().stdout.contains("not run again"));
    assert_eq!(shop.runs(), 2);
}

/// Git would call each of these the same code, or not look at it.
#[test]
fn what_git_does_not_see_of_the_code_still_counts() {
    let config = |name: &'static str, value: &'static str| {
        move |shop: &Shop| {
            shop.home.git(&shop.project, ["config", name, value]);
        }
    };
    type Step = Box<dyn Fn(&Shop)>;
    let write = |file: &'static str, text: &'static str| -> Step {
        Box::new(move |shop| drop(shop.home.write(&format!("Projects/shop/{file}"), text)))
    };
    let git = |args: &'static [&'static str]| -> Step {
        Box::new(move |shop| drop(shop.home.git(&shop.project, args)))
    };
    let cases: [(&str, Step, Vec<Step>); 7] = [
        (
            "a file git was told not to look at",
            write("other", "1\n"),
            vec![
                git(&["update-index", "--assume-unchanged", "price"]),
                write("price", "2\n"),
            ],
        ),
        (
            "one it was told to leave out",
            write("other", "1\n"),
            vec![
                git(&["update-index", "--skip-worktree", "price"]),
                write("price", "2\n"),
            ],
        ),
        (
            "a sparse checkout",
            write("part/file", "1\n"),
            vec![git(&["sparse-checkout", "set", "--no-cone", "/check.sh"])],
        ),
        (
            "line ends that git makes the same",
            write(".gitattributes", "* text=auto\n"),
            vec![write("price", "1\r\n")],
        ),
        (
            "a change that a filter takes out",
            Box::new(move |shop| {
                config("filter.same.clean", "echo 1")(shop);
                shop.home
                    .write("Projects/shop/.gitattributes", "price filter=same\n");
            }),
            vec![write("price", "2\n")],
        ),
        (
            "a mode that git ignores",
            Box::new(move |shop| {
                config("core.fileMode", "false")(shop);
                shop.home.write("Projects/shop/other", "1\n");
            }),
            vec![Box::new(|shop| {
                shop.home.set_mode("Projects/shop/price", 0o755);
            })],
        ),
        (
            "a file outside that a link leads to",
            Box::new(|shop| {
                let outside = shop.home.write("outside", "1\n");
                shop.home.symlink(&outside, "Projects/shop/link");
            }),
            vec![Box::new(|shop| drop(shop.home.write("outside", "2\n")))],
        ),
    ];
    for (what, before, changes) in cases {
        let shop = Shop::new(PASSES);
        before(&shop);
        shop.home.commit_all(&shop.project);
        assert_eq!(shop.runs_after(|| ()), 1, "{what}: before");
        let change = || changes.iter().for_each(|change| change(&shop));
        assert_eq!(shop.runs_after(change), 2, "{what}");
    }
}

#[test]
fn a_result_does_not_stand_when_the_code_changed_meanwhile_or_is_not_all_seen() {
    // It changes in the first run only, and is changed back in the second.
    for script in [
        "test -e new || echo x > new",
        "test -e \"$HOME/again\" || { : > \"$HOME/again\"; echo 2 > price; echo 1 > price; }",
        "test -e \"$HOME/again\" || { : > \"$HOME/again\"; echo 2 > link; echo 1 > link; }",
    ] {
        let shop = Shop::new(&format!("{script}\n{PASSES}"));
        let outside = shop.home.write("outside", "1\n");
        shop.home.symlink(&outside, "Projects/shop/link");
        let out = shop.verify();
        assert_eq!(out.code, Some(0), "{out:?}");
        assert!(
            out.stdout
                .contains("\nthe next call runs it again: the code changed while it ran\n"),
            "{out:?}"
        );
        shop.verify();
        assert_eq!(shop.runs(), 2);
        shop.verify();
        assert_eq!(shop.runs(), 2);
    }

    type Add = fn(&Shop);
    let cases: [(&str, Add); 3] = [
        (": inner is a repository of its own", |shop| {
            shop.home.git_repo("Projects/shop/inner");
        }),
        (": link leads to a folder outside", |shop| {
            let outside = shop.home.folder("outside");
            shop.home.symlink(&outside, "Projects/shop/link");
        }),
        ("cannot read closed: Permission denied", |shop| {
            shop.home.write("Projects/shop/closed", "");
            shop.home.set_mode("Projects/shop/closed", 0o000);
        }),
    ];
    for (why, add) in cases {
        let shop = Shop::new(PASSES);
        add(&shop);
        let out = shop.verify();
        let note = out.stdout.lines().nth(1).expect("a second line");
        assert!(note.starts_with("the next call runs it again: "), "{out:?}");
        assert!(note.contains(why), "{out:?}");
        shop.verify();
        assert_eq!(shop.runs(), 2, "{why}");
    }
}

/// The link has one key whether its folder is there or not.
#[test]
fn a_result_does_not_stand_once_something_is_no_longer_looked_at() {
    let shop = Shop::new("test ! -e link/bad && echo fine\n");
    let outside = shop.home.join("outside");
    shop.home.symlink(&outside, "Projects/shop/link");
    assert_eq!(shop.verify().code, Some(0));
    shop.home.write("outside/bad", "");
    let out = shop.verify();
    assert_eq!(out.code, Some(1), "{out:?}");
}

/// Each is outside the repository, or chosen for one folder of it.
#[test]
fn a_program_that_is_named_by_its_place_and_a_folders_own_version_count() {
    let shop = Shop::new(PASSES);
    let outside = |last: &str| {
        let script = format!("#!/bin/sh\necho run >> \"$HOME/runs\"\n{last}");
        shop.home.write("Projects/check.sh", &script);
        shop.home.set_mode("Projects/check.sh", 0o755);
    };
    let verify = || shop.started(&shop.project, &["--", "../check.sh"]).run();
    outside(PASSES);
    assert_eq!([verify().code, verify().code], [Some(0); 2]);
    assert_eq!(shop.runs(), 1);
    outside("exit 3\n");
    assert_eq!(verify().code, Some(1));

    let shop = Shop::new(PASSES);
    shop.home.write("Projects/shop/Cargo.toml", "");
    shop.home
        .write("Projects/shop/part/rust-toolchain", "stable\n");
    let rustc = "#!/bin/sh\ncase $PWD in */part) cat \"$HOME/version\";; esac\n";
    shop.home.write("tools/rustc", rustc);
    shop.home.set_mode("tools/rustc", 0o755);
    let path = std::env::var("PATH").expect("PATH is set");
    let path = format!("{}:{path}", shop.home.join("tools").display());
    let verify = || {
        shop.started(&shop.project, &["--", "sh", "check.sh"])
            .env("PATH", &path)
            .run()
    };
    shop.home.write("version", "1.90\n");
    verify();
    verify();
    assert_eq!(shop.runs(), 1);
    shop.home.write("version", "1.91\n");
    verify();
    assert_eq!(shop.runs(), 2);
}

/// The check that is a file of the repository is the same in each worktree.
#[test]
fn a_program_of_the_repository_shares_its_result_between_worktrees() {
    let shop = Shop::new(PASSES);
    let script = format!("#!/bin/sh\n{}", shop.home.read("Projects/shop/check.sh"));
    shop.home.write("Projects/shop/check.sh", &script);
    shop.home.set_mode("Projects/shop/check.sh", 0o755);
    shop.home.commit_all(&shop.project);
    let other = shop.home.worktree(&shop.project, "other");
    for folder in [&shop.project, &other] {
        let out = shop.started(folder, &["--", "./check.sh"]).run();
        assert_eq!(out.code, Some(0), "{out:?}");
    }
    assert_eq!(shop.runs(), 1);
}

#[test]
fn a_shorter_time_limit_is_not_passed_on() {
    let shop = Shop::new(&format!("test -e \"$HOME/quick\" || sleep 20\n{PASSES}"));
    let args = ["--minutes", "0.03", "--", "sh", "check.sh"];
    let outs = std::thread::scope(|scope| {
        let first = scope.spawn(|| shop.started(&shop.project, &args).run());
        wait_for(|| shop.runs() == 1);
        shop.home.write("quick", "");
        let second = shop.verify();
        [first.join().unwrap(), second]
    });
    assert!(
        outs[0].stdout.starts_with("stopped at its time limit"),
        "{outs:?}"
    );
    assert!(outs[1].stdout.starts_with("passed: "), "{outs:?}");
}

#[test]
fn the_check_is_the_task_that_the_repository_declares() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, "projects_root = \"~/Projects\"\n");
    for (nth, (files, expected)) in [
        (&[("justfile", "check:\n    echo\n")][..], "just check"),
        (&[("Makefile", "check: lint\n")], "make check"),
        (
            &[
                ("package.json", "{\"scripts\": {\"check\": \"vitest\"}}"),
                ("pnpm-lock.yaml", ""),
            ],
            "pnpm run check",
        ),
        (
            &[
                ("package.json", "{\"scripts\": {\"check\": \"vitest\"}}"),
                ("justfile", "test:\ncheck: test\n"),
            ],
            "just check",
        ),
        (
            &[
                ("package.json", "{\"scripts\": {\"check\": \"vitest\"}}"),
                ("justfile", "import 'more.just'\n"),
                ("more.just", "check filter='':\n    echo\n"),
            ],
            "just check",
        ),
        (
            &[
                ("package.json", "{\"scripts\": {\"check\": \"vitest\"}}"),
                ("justfile", "test:\n    echo\n"),
            ],
            "pnpm run check",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = format!("Projects/p{nth}");
        let project = home.git_repo(&folder);
        for (name, text) in files {
            home.write(&format!("{folder}/{name}"), text);
        }
        // Each program only says how it was called.
        for name in ["just", "make", "pnpm"] {
            // `just --show` ends well when there is such a recipe.
            let script = format!(
                "#!/bin/sh\n[ \"$1\" = --show ] && exec grep -q '^check' justfile *.just\n\
                 echo \"called: {name} $*\"\n"
            );
            home.write(&format!("bin/{name}"), &script);
            home.set_mode(&format!("bin/{name}"), 0o755);
        }
        let out = home
            .babylon(["verify", "--json"])
            .dev_override(&checkout)
            .current_dir(&project)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", home.join("bin").display()),
            )
            .run();
        assert_eq!(out.code, Some(0), "{out:?}");
        let report: Value = serde_json::from_str(&out.stdout).expect("JSON");
        let log = std::fs::read_to_string(report["log"].as_str().expect("a log"));
        assert_eq!(log.expect("the log"), format!("called: {expected}\n"));
    }
    let bare = home.git_repo("Projects/bare");
    let out = home
        .babylon(["verify"])
        .dev_override(&checkout)
        .current_dir(&bare)
        .run();
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(
        out.stderr.contains("babylon verify -- <command>"),
        "{out:?}"
    );
}

#[test]
fn nothing_is_written_in_the_repository_and_old_results_go() {
    let shop = Shop::new(PASSES);
    shop.home.write("Projects/shop/new", "x\n");
    let project = |home: &Home| -> Vec<_> {
        let files = home.files().into_iter();
        files
            .filter(|(path, _)| path.starts_with("Projects/shop"))
            .collect()
    };
    let before = project(&shop.home);
    shop.verify();
    let after = project(&shop.home);
    let changed: Vec<_> = after.iter().filter(|file| !before.contains(file)).collect();
    assert!(changed.is_empty(), "{changed:?}");
    assert_eq!(after.len(), before.len());

    for n in 0..22 {
        shop.home.write("Projects/shop/new", &format!("{n}\n"));
        shop.verify();
    }
    let kept = |extension: &str| {
        let files = shop.home.files().into_keys();
        files
            .filter(|path| path.starts_with(".local/state/babylon/checks"))
            .filter(|path| path.extension().is_some_and(|found| found == extension))
            .count()
    };
    assert_eq!((kept("json"), kept("log")), (20, 20));
}

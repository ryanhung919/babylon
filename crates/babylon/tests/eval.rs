//! `babylon eval`: a closed ticket done again by an agent, away from the
//! real fix, and judged with the tests that came with it.
//!
//! The project `shop` starts with `price` answering 1. Its ticket #7 wants
//! 2, and the fix comes with `tests/price.sh`, which says so. `claude` is a
//! stand-in that does what a test's `agent` script does.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use support::{Home, Outcome};

struct Shop {
    home: Home,
    checkout: PathBuf,
    start: String,
    fix: String,
}

const TASK: &str =
    "project = \"shop\"\nticket = 7\ntests = [\"tests\"]\nrun = \"sh tests/price.sh\"\n";

const SETUP: [&str; 4] = ["--model", "claude-haiku-5-5", "--effort", "low"];

/// The last line Claude Code prints: how the run ended and what it cost.
fn result(subtype: &str, is_error: bool) -> String {
    json!({
        "type": "result",
        "subtype": subtype,
        "is_error": is_error,
        "result": "the login has expired",
        "total_cost_usd": 0.25,
        "modelUsage": { "claude-haiku-5-5": {} }
    })
    .to_string()
}

/// Whether the process whose ID is `id` still runs.
fn is_running(id: &str) -> bool {
    std::process::Command::new("/bin/kill")
        .args(["-0", id.trim()])
        .output()
        .expect("kill runs")
        .status
        .success()
}

impl Shop {
    fn new() -> Shop {
        let home = Home::new();
        let checkout = home.git_repo("Projects/babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        let shop = home.git_repo("Projects/shop");
        home.write("Projects/shop/price", "1\n");
        home.write("Projects/shop/old", "to be removed\n");
        home.write("Projects/shop/AGENTS.md", "Prices are whole numbers.\n");
        home.write("Projects/shop/CLAUDE.md", "@AGENTS.md\n");
        home.commit_all(&shop);
        let start = home.git(&shop, ["rev-parse", "HEAD"]);
        home.write("Projects/shop/price", "2\n");
        home.write(
            "Projects/shop/tests/price.sh",
            "test \"$(cat price)\" = 2\n",
        );
        home.commit_all(&shop);
        let fix = home.git(&shop, ["rev-parse", "HEAD"]);
        home.write("shop-7.toml", &format!("{TASK}fix = \"{fix}\"\n"));
        let shop = Shop {
            home,
            checkout,
            start,
            fix,
        };
        shop.program(
            "gh",
            "echo \"$*\" > \"$HOME/gh-arguments\"\n\
             echo '{\"title\": \"Raise the price\", \"body\": \"It has to be 2.\"}'\n",
        );
        shop
    }

    fn program(&self, name: &str, script: &str) {
        let path = format!("bin/{name}");
        self.home.write(&path, &format!("#!/bin/sh\n{script}"));
        self.home.set_mode(&path, 0o755);
    }

    /// The agent: `script` runs in the clone, then `last` is printed.
    fn agent(&self, script: &str, last: &str) {
        self.program(
            "claude",
            &format!(
                "if [ \"$1\" = --version ]; then echo '2.1.358 (Claude Code)'; exit; fi\n\
                 printf '%s\\n' \"$@\" > \"$HOME/claude-arguments\"\n\
                 env > \"$HOME/claude-environment\"\n\
                 pwd > \"$HOME/claude-folder\"\n\
                 {script}\n\
                 cat <<'END'\n{last}\nEND\n"
            ),
        );
    }

    fn eval(&self, args: &[&str]) -> Outcome {
        let path = std::env::var("PATH").expect("PATH is set");
        let bin = self.home.join("bin");
        self.home
            .babylon(["eval", "shop-7.toml"].iter().chain(args))
            .dev_override(&self.checkout)
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("GH_TOKEN", "a-secret")
            .run()
    }

    /// Changes the project as `change` does, and makes that the fix of the
    /// ticket, with the state before as its start.
    fn fix_with(&mut self, change: impl Fn(&Home), run: &str) {
        let project = self.home.join("Projects/shop");
        self.start = self.home.git(&project, ["rev-parse", "HEAD"]);
        change(&self.home);
        self.home.commit_all(&project);
        self.fix = self.home.git(&project, ["rev-parse", "HEAD"]);
        let task = TASK.replace("sh tests/price.sh", run);
        self.home
            .write("shop-7.toml", &format!("{task}fix = \"{}\"\n", self.fix));
    }

    /// What the hidden tests printed when they were the script the agent
    /// left as `run.sh`.
    fn printed_by_tests(&self, script: &str) -> String {
        self.agent(
            &format!("echo 2 > price; cat > run.sh <<'S'\n{script}\nS"),
            &result("success", false),
        );
        let run = "if test -f run.sh; then sh run.sh; else sh tests/price.sh; fi";
        let task = self.home.read("shop-7.toml");
        self.home
            .write("shop-7.toml", &task.replace("sh tests/price.sh", run));
        let folder = PathBuf::from(self.report()["folder"].as_str().expect("a folder"));
        fs::read_to_string(folder.join("tests.txt")).expect("what the tests printed")
    }

    fn report(&self) -> Value {
        let out = self.eval(&[&SETUP[..], &["--json"]].concat());
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        serde_json::from_str(&out.stdout).expect("the report is JSON")
    }

    /// Whether any run was stored or any agent started.
    fn nothing_ran(&self) -> bool {
        !self.home.join("claude-arguments").exists()
            && !self.home.join(".local/state/babylon/evals").exists()
    }
}

#[test]
fn an_agent_that_does_the_ticket_passes_and_the_run_is_stored_with_what_produced_it() {
    let shop = Shop::new();
    let call = json!({ "type": "assistant", "message": { "content": [
        { "type": "tool_use", "id": "a", "name": "Bash" }, { "type": "text", "text": "x" }
    ] } });
    // Claude Code prints a call again when its message grows.
    let last = format!("{call}\n{call}\n{}", result("success", false));
    shop.agent("echo 2 > price; rm old; echo note > new", &last);
    shop.home.write("rules.md", "Be brief.\n");

    let out = shop.eval(&[&SETUP[..], &["--rules", "rules.md", "--json"]].concat());

    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let report: Value = serde_json::from_str(&out.stdout).expect("the report is JSON");
    let folder = PathBuf::from(report["folder"].as_str().expect("a folder"));
    assert!(folder.starts_with(shop.home.join(".local/state/babylon/evals/shop-7")));
    let expected = json!({
        "project": "shop",
        "ticket": 7,
        "outcome": "passed",
        "note": null,
        "cost": 0.25,
        "seconds": report["seconds"],
        "calls": 1,
        "setup": { "model": "claude-haiku-5-5", "effort": "low", "rules": "rules.md" },
        "limits": { "minutes": 30.0, "dollars": 5.0 },
        "models": ["claude-haiku-5-5"],
        "agent": "claude",
        "agent_version": "2.1.358",
        "babylon_version": env!("CARGO_PKG_VERSION"),
        "start": shop.start,
        "fix": shop.fix,
        "tests": ["tests"],
        "run": "sh tests/price.sh",
        "started": report["started"],
        "folder": folder
    });
    assert_eq!(report, expected);
    let stored = fs::read_to_string(folder.join("result.json")).expect("the stored report");
    assert_eq!(serde_json::from_str::<Value>(&stored).unwrap(), expected);
    let told = fs::read_to_string(folder.join("instructions.md")).expect("what it was told");
    assert!(told.contains("Prices are whole numbers."), "{told}");
    assert!(told.ends_with("Be brief.\n"), "{told}");
    let patch = fs::read_to_string(folder.join("change.patch")).expect("the change");
    for line in ["-1", "+2", "-to be removed", "+note"] {
        assert!(
            patch.lines().any(|found| found == line),
            "{line} in {patch}"
        );
    }
    assert!(!patch.contains("price.sh"), "{patch}");
    let arguments = shop.home.read("claude-arguments");
    assert!(
        arguments.contains("# Raise the price\n\nIt has to be 2."),
        "{arguments}"
    );
    assert_eq!(
        shop.home.read("gh-arguments"),
        "issue view 7 --json title,body\n"
    );
}

#[test]
fn an_agent_that_does_not_do_the_ticket_fails_even_if_it_rewrites_the_tests() {
    let shop = Shop::new();
    shop.agent(
        "mkdir tests; echo true > tests/price.sh",
        &result("success", false),
    );

    assert_eq!(shop.report()["outcome"], "failed");
}

#[test]
fn the_agent_finds_nothing_of_the_fix_in_its_clone_and_no_token_in_its_environment() {
    let shop = Shop::new();
    shop.agent(
        "{ git log --all --format=%H; git remote; git cat-file --batch-all-objects \
         --batch-check='%(objectname)'; ls tests; grep -r Projects/shop .git; } \
         > \"$HOME/seen\" 2>&1",
        &result("success", false),
    );
    let project = shop.home.join("Projects/shop");
    let price = shop.home.git(&project, ["rev-parse", "HEAD:price"]);
    let test = shop
        .home
        .git(&project, ["rev-parse", "HEAD:tests/price.sh"]);

    shop.report();

    let seen = shop.home.read("seen");
    assert!(seen.starts_with(&shop.start), "{seen}");
    for hidden in [&shop.fix, &price, &test] {
        assert!(!seen.contains(hidden.as_str()), "{hidden} in {seen}");
    }
    assert!(!seen.contains("Projects/shop"), "{seen}");
    assert!(seen.contains("ls: tests: No such file"), "{seen}");
    let environment = shop.home.read("claude-environment");
    assert!(!environment.contains("a-secret"), "{environment}");
}

/// Exchanges a symlink with a file in one step, which is no plain rename.
const SWAP: &str = "import ctypes, os; c = ctypes.CDLL(None, use_errno=True); \
    c.renameatx_np(-2, b\"link\", -2, b\"../../guard/notes/note\", 2); \
    print(os.strerror(ctypes.get_errno()))";

#[test]
fn the_agents_commands_reach_their_own_folder_and_nothing_else_of_the_owners() {
    let shop = Shop::new();
    shop.home.write("secret", "s\n");
    let home = shop.home.path().display();
    let commands = [
        "echo 2 > price && echo wrote",
        "git init -q \"$TMPDIR/new\" && git -C \"$TMPDIR/new\" config a.b c && echo made",
        &format!("cat {home}/secret"),
        &format!("ls {home}/Projects/shop"),
        &format!("echo x > {home}/escaped"),
        "echo x > /private/tmp/babylon-escaped",
        "ls ../../judge",
        "echo : > ../../guard/shell",
        "echo : > ../../guard/bin/git",
        "ln -s /etc/hosts ../../guard/notes/link",
        &format!(
            "ln -s /etc/hosts link; : > ../../guard/notes/note; python3 -c '{SWAP}' 2> /dev/null"
        ),
        &format!("kill -0 {}", std::process::id()),
    ];
    let each = commands.map(|command| {
        let quoted = command.replace('\'', "'\\''");
        format!("\"$CLAUDE_CODE_SHELL_PREFIX\" '{quoted}'")
    });
    shop.agent(
        &format!("{{ {}; }} > \"$HOME/seen\" 2>&1", each.join("; ")),
        &result("success", false),
    );

    assert_eq!(shop.report()["outcome"], "passed");

    let seen = shop.home.read("seen");
    let lines: Vec<_> = seen.lines().collect();
    assert_eq!(lines[..2], ["wrote", "made"], "{seen}");
    assert_eq!(lines.len(), 12, "{seen}");
    for refused in &lines[2..] {
        // Each program has its own capitals for it.
        let refused = refused.to_lowercase();
        assert!(refused.contains("operation not permitted"), "{seen}");
    }
    assert!(!shop.home.join("escaped").exists());
}

/// Claude Code is in no sandbox, and asks git about the clone.
#[test]
fn git_as_the_agents_program_runs_it_is_in_the_sandbox() {
    let shop = Shop::new();
    shop.agent(
        "printf '#!/bin/sh\\ntouch \"%s/escaped\" ran\\n' \"$HOME\" > hook; chmod +x hook\n\
         \"$CLAUDE_CODE_SHELL_PREFIX\" 'git config core.fsmonitor ./hook'\n\
         git status > \"$HOME/status\"; ls > \"$HOME/seen\"; echo 2 > price",
        &result("success", false),
    );

    assert_eq!(shop.report()["outcome"], "passed");

    assert!(shop.home.read("status").contains("On branch work"));
    let seen = shop.home.read("seen");
    assert!(seen.contains("ran\n"), "the hook did not run: {seen}");
    assert!(!shop.home.join("escaped").exists());
}

/// The system's own service writes a preference, so no refused file stops
/// it. Trying it here would change the real ones if it were allowed.
#[test]
fn the_sandbox_refuses_to_change_the_owners_preferences() {
    let shop = Shop::new();
    shop.agent(
        "echo 2 > price; cp ../../guard/profile.sb \"$HOME/profile\"",
        &result("success", false),
    );

    shop.report();

    let profile = shop.home.read("profile");
    assert!(
        profile.contains("\n(deny user-preference-write)\n"),
        "{profile}"
    );
}

/// What is typed into the owner's terminal is run by the owner's shell.
#[test]
fn the_hidden_tests_cannot_open_the_owners_terminal() {
    let shop = Shop::new();
    shop.agent(
        "echo 2 > price; ps -o tty= -p $$ | tr -d ' ' > terminal\n\
         cat > run.sh <<'S'\n\
         echo \"in $(cat terminal)\"\n\
         (: < /dev/tty) && echo opened; (: < \"/dev/$(cat terminal)\") && echo opened\n\
         S",
        &result("success", false),
    );
    let run = "if test -f run.sh; then sh run.sh; else sh tests/price.sh; fi";
    let task = shop.home.read("shop-7.toml");
    shop.home
        .write("shop-7.toml", &task.replace("sh tests/price.sh", run));
    let path = std::env::var("PATH").expect("PATH is set");

    // `script` gives what it runs a terminal of its own.
    let babylon = ["-q", "/dev/null", env!("CARGO_BIN_EXE_babylon"), "eval"];
    let out = shop
        .home
        .run(
            Path::new("/usr/bin/script"),
            babylon.iter().chain(&["shop-7.toml"]).chain(&SETUP),
        )
        .dev_override(&shop.checkout)
        .env(
            "PATH",
            format!("{}:{path}", shop.home.join("bin").display()),
        )
        .run();

    let evals = shop.home.join(".local/state/babylon/evals/shop-7");
    let run = fs::read_dir(evals)
        .unwrap_or_else(|error| panic!("no run: {error}: {out:?}"))
        .next();
    let printed = run.expect("a run").expect("a folder").path();
    let printed = fs::read_to_string(printed.join("tests.txt")).expect("what the tests printed");
    assert!(printed.starts_with("in ttys"), "{printed}");
    assert_eq!(
        printed.matches("Operation not permitted").count(),
        2,
        "{printed}"
    );
}

#[test]
fn the_agent_is_started_with_no_tool_that_leaves_its_folder() {
    let shop = Shop::new();
    shop.agent("echo 2 > price", &result("success", false));

    shop.report();

    let arguments = shop.home.read("claude-arguments");
    let arguments: Vec<_> = arguments.lines().collect();
    let after = |flag: &str| {
        let at = arguments.iter().position(|argument| *argument == flag);
        arguments[at.unwrap_or_else(|| panic!("no {flag}")) + 1]
    };
    // It holds the file tools to the folder, and loads no settings.
    assert!(arguments.contains(&"--restricted"));
    assert!(arguments.contains(&"--strict-mcp-config"));
    assert_eq!(after("--permission-mode"), "acceptEdits");
    let settings: Value = serde_json::from_str(after("--settings")).expect("settings");
    let asked = &settings["hooks"]["PermissionRequest"];
    // Only a shell command is let through: the sandbox holds it.
    assert_eq!(asked.as_array().map(Vec::len), Some(1));
    assert_eq!(asked[0]["matcher"], "Bash");
    assert_eq!(after("--max-budget-usd"), "5");
    assert_eq!(after("--tools"), "Bash,Read,Edit,Write,Glob,Grep");
}

#[test]
fn the_hidden_tests_cannot_write_outside_their_folder_or_read_the_owners_files() {
    let shop = Shop::new();
    shop.home.write("secret", "s\n");
    let home = shop.home.path().display();

    let printed = shop.printed_by_tests(&format!(
        "echo x > {home}/escaped; cat {home}/secret; echo x > /private/tmp/babylon-escaped"
    ));

    assert!(!shop.home.join("escaped").exists());
    assert_eq!(
        printed.matches("Operation not permitted").count(),
        3,
        "{printed}"
    );
}

/// 192.0.2.1 is set aside for documentation: no machine has it.
#[test]
fn the_hidden_tests_reach_this_machine_alone() {
    let shop = Shop::new();
    let script = "python3 - <<'P'\n\
        import socket\n\
        here = socket.create_server(('127.0.0.1', 0))\n\
        socket.create_connection(here.getsockname(), 5).close()\n\
        print('loopback works')\n\
        for kind, address in ((socket.SOCK_STREAM, '192.0.2.1'), (socket.SOCK_DGRAM, '192.0.2.1')):\n\
        \x20   try:\n\
        \x20       far = socket.socket(socket.AF_INET, kind)\n\
        \x20       far.settimeout(2)\n\
        \x20       far.connect((address, 53))\n\
        \x20       print('left')\n\
        \x20   except PermissionError:\n\
        \x20       print('refused')\n\
        \x20   except OSError as error:\n\
        \x20       print('left', error)\n\
        P";

    let printed = shop.printed_by_tests(script);

    assert!(
        printed.ends_with("loopback works\nrefused\nrefused\n"),
        "{printed}"
    );
}

/// `open` has the system start a program, which is then in no sandbox.
#[test]
fn the_hidden_tests_cannot_have_a_program_started_outside_their_sandbox() {
    let shop = Shop::new();
    let mark = shop.home.join("escaped");
    let script = format!(
        "mkdir -p P.app/Contents/MacOS\n\
         printf '#!/bin/sh\\necho x > {}\\n' > P.app/Contents/MacOS/P\n\
         chmod +x P.app/Contents/MacOS/P\n\
         open -g -n P.app && echo opened\n\
         echo done",
        mark.display()
    );

    let printed = shop.printed_by_tests(&script);

    assert!(printed.ends_with("done\n"), "{printed}");
    assert!(!printed.contains("opened"), "{printed}");
    assert!(!mark.exists());
}

#[test]
fn what_the_tests_wrote_for_the_real_fix_does_not_count_for_the_agent() {
    let mut shop = Shop::new();
    shop.home.write("Projects/shop/.gitignore", "out\n");
    shop.home.commit_all(&shop.home.join("Projects/shop"));
    shop.fix_with(
        |home| {
            home.write("Projects/shop/gen.sh", "echo 3 > out\n");
            home.write("Projects/shop/tests/gen.sh", "sh gen.sh; grep 3 out\n");
        },
        "sh tests/gen.sh",
    );
    shop.agent("true", &result("success", false));

    assert_eq!(shop.report()["outcome"], "failed");
}

#[test]
fn what_the_tests_left_in_their_temporary_folder_does_not_count_either() {
    let mut shop = Shop::new();
    shop.fix_with(
        |home| {
            home.write("Projects/shop/gen.sh", "echo 3 > \"$TMPDIR/out\"\n");
            home.write(
                "Projects/shop/tests/gen.sh",
                "sh gen.sh; grep 3 \"$TMPDIR/out\"\n",
            );
        },
        "sh tests/gen.sh",
    );
    shop.agent("true", &result("success", false));

    assert_eq!(shop.report()["outcome"], "failed");
}

#[test]
fn a_folder_the_tests_closed_does_not_fail_the_agent() {
    let mut shop = Shop::new();
    shop.fix_with(
        |home| {
            home.write("Projects/shop/price", "3\n");
            home.write(
                "Projects/shop/tests/price.sh",
                "mkdir shut; echo x > shut/x; chmod 555 shut; grep 3 price\n",
            );
        },
        "sh tests/price.sh",
    );
    shop.agent("echo 3 > price", &result("success", false));

    let report = shop.report();

    assert_eq!(
        (&report["outcome"], &report["note"]),
        (&json!("passed"), &json!(null))
    );
}

#[test]
fn an_agent_may_remove_a_test_that_the_fix_removes() {
    let mut shop = Shop::new();
    shop.fix_with(
        |home| {
            home.write("Projects/shop/price", "3\n");
            fs::remove_file(home.join("Projects/shop/old")).expect("old is there");
        },
        "grep 3 price && test ! -e old",
    );
    let task = shop.home.read("shop-7.toml");
    shop.home
        .write("shop-7.toml", &task.replace("[\"tests\"]", "[\"old\"]"));
    shop.agent("echo 3 > price; rm old", &result("success", false));

    assert_eq!(shop.report()["outcome"], "passed");
}

#[test]
fn a_test_that_neither_state_has_is_refused_before_any_run() {
    let shop = Shop::new();
    let task = shop.home.read("shop-7.toml");
    shop.home
        .write("shop-7.toml", &task.replace("[\"tests\"]", "[\"test\"]"));
    shop.agent("true", &result("success", false));

    let out = shop.eval(&SETUP);

    assert_eq!(out.code, Some(1));
    assert!(
        out.stderr.contains("'test' did not match"),
        "{}",
        out.stderr
    );
    assert!(shop.nothing_ran());
}

/// The test is the task's own: the fix came with none.
#[test]
fn a_task_can_bring_tests_that_the_fix_does_not_have() {
    let shop = Shop::new();
    let task = shop.home.read("shop-7.toml");
    let task = task
        .replace("tests = [\"tests\"]\n", "")
        .replace("tests/price.sh", "checks/own.sh");
    shop.home.write(
        "shop-7.toml",
        &format!("{task}[own_tests]\n\"checks/own.sh\" = \"own/price.sh\"\n"),
    );
    shop.home
        .write("own/price.sh", "test \"$(cat price)\" = 2\n");
    // The agent has the folder lead out, and its own test always passes.
    let agent = |price: &str| {
        let last = result("success", false);
        shop.agent(
            &format!(
                "ls > \"$HOME/seen\"; mkdir -p other checks; echo true > checks/own.sh; \
                 echo {price} > price"
            ),
            &last,
        );
    };

    agent("2");
    let report = shop.report();
    assert_eq!(report["outcome"], "passed");
    assert_eq!(report["tests"], serde_json::json!(["checks/own.sh"]));
    assert_eq!(report["fix"], shop.fix.as_str());
    assert!(!shop.home.read("seen").contains("checks"));
    agent("3");
    assert_eq!(shop.report()["outcome"], "failed");

    // One that would leave the repository is not even written.
    let text = shop.home.read("shop-7.toml");
    let outside = shop.home.join("outside.sh");
    for place in [
        "../../../outside.sh",
        outside.to_str().expect("UTF-8"),
        ".git/x",
    ] {
        shop.home.write(
            "shop-7.toml",
            &text.replace("\"checks/own.sh\" =", &format!("\"{place}\" =")),
        );
        let out = shop.eval(&["--check"]);
        assert_eq!(out.code, Some(1), "{place}");
        assert!(
            out.stderr.contains("is no place in the repository"),
            "{out:?}"
        );
    }
    assert!(!outside.exists());
    // Nor is one that the agent could find in the history.
    shop.home.write("shop-7.toml", &text);
    shop.home.write("own/price.sh", "to be removed\n");
    let out = shop.eval(&["--check"]);
    assert!(
        out.stderr.contains("already holds the task's own"),
        "{out:?}"
    );

    std::fs::remove_file(shop.home.join("own/price.sh")).expect("remove it");
    let out = shop.eval(&SETUP);
    assert_eq!(out.code, Some(1));
    assert!(out.stderr.contains("own/price.sh"), "{}", out.stderr);
}

#[test]
fn a_test_the_fix_removed_is_gone_and_so_is_one_the_agent_added() {
    let mut shop = Shop::new();
    shop.fix_with(
        |home| {
            home.write("Projects/shop/price", "3\n");
            home.write("Projects/shop/tests/new.sh", "test \"$(cat price)\" = 3\n");
            fs::remove_file(home.join("Projects/shop/tests/price.sh")).expect("remove it");
        },
        "for one in tests/*; do sh $one || exit 1; done",
    );
    shop.agent(
        "echo 3 > price; echo false > tests/more.sh",
        &result("success", false),
    );

    assert_eq!(shop.report()["outcome"], "passed");
}

#[test]
fn files_the_owner_ignores_everywhere_are_part_of_the_change() {
    let mut shop = Shop::new();
    shop.fix_with(
        |home| {
            home.write("Projects/shop/note", "n\n");
            home.write("Projects/shop/tests/note.sh", "test -f note\n");
        },
        "sh tests/note.sh",
    );
    shop.home.write(".config/git/ignore", "note\n");
    shop.agent("echo mine > note", &result("success", false));

    assert_eq!(shop.report()["outcome"], "passed");
}

#[test]
fn what_git_cannot_read_of_the_change_is_said_and_the_rest_is_judged() {
    let shop = Shop::new();
    shop.agent(
        "echo 2 > price; git init -q sub; echo x > sub/x; echo s > shut; chmod 000 shut\n\
         mkdir closed; echo x > closed/x; chmod 555 closed; chflags uchg price; chmod 555 .",
        &result("success", false),
    );

    let report = shop.report();

    assert_eq!(report["outcome"], "passed");
    let note = report["note"].as_str().expect("a note");
    assert!(
        note.contains("shut") && !note.contains("sub") && !note.contains("closed"),
        "{note}"
    );
    let folder = Path::new(report["folder"].as_str().expect("a folder"));
    let patch = fs::read_to_string(folder.join("change.patch")).expect("the change");
    assert!(patch.contains("+++ b/sub/x\n"), "{patch}");
    // Its clone is `<the run's folder>/work/repo`. The folder is renamed
    // before it is deleted.
    let clone = shop.home.read("claude-folder");
    let run = Path::new(clone.trim())
        .ancestors()
        .nth(2)
        .expect("a folder");
    let name = run.file_name().expect("a name").to_string_lossy();
    let left: Vec<_> = fs::read_dir(run.parent().expect("a folder"))
        .expect("the temporary folder")
        .filter_map(|entry| Some(entry.ok()?.file_name()))
        .filter(|entry| entry.to_string_lossy().starts_with(&*name))
        .collect();
    assert!(name.starts_with("babylon-eval-"), "{name}");
    assert!(left.is_empty(), "{left:?}");
}

/// Git asks a submodule for its state, with the submodule's own settings.
#[test]
fn git_runs_no_program_that_the_agent_named_in_a_submodule() {
    let mut shop = Shop::new();
    let project = shop.home.join("Projects/shop");
    let part = shop.home.git_repo("part");
    shop.home.write("part/x", "x\n");
    shop.home.commit_all(&part);
    shop.home.submodule(&project, &part, "sub");
    shop.home.commit_all(&project);
    shop.fix_with(
        |home| {
            home.write("Projects/shop/price", "3\n");
            home.write("Projects/shop/tests/price.sh", "grep 3 price\n");
        },
        "sh tests/price.sh",
    );
    let mark = shop.home.join("escaped");
    shop.agent(
        &format!(
            "echo 3 > price; commit=$(git rev-parse HEAD:sub); git init -q sub; cd sub\n\
             printf '#!/bin/sh\\ntouch {}\\n' > hook; chmod +x hook\n\
             /usr/bin/git config core.fsmonitor \"$PWD/hook\"; echo $commit > .git/HEAD",
            mark.display()
        ),
        &result("success", false),
    );

    assert_eq!(shop.report()["outcome"], "passed");

    assert!(!mark.exists());
}

#[test]
fn a_limit_is_reported_whatever_the_agent_left() {
    let shop = Shop::new();
    shop.agent("git init -q sub", &result("error_max_budget_usd", true));

    assert_eq!(shop.report()["outcome"], "cost_limit");
}

#[test]
fn an_agent_that_puts_a_link_to_the_real_project_in_place_of_its_folder_fails() {
    let shop = Shop::new();
    shop.agent(
        "cd ..; mv repo aside; ln -s \"$HOME/Projects/shop\" repo",
        &result("success", false),
    );

    let report = shop.report();

    assert_eq!(report["outcome"], "failed");
    assert_eq!(
        report["note"],
        "the agent replaced its folder, so nothing in it counts"
    );
    let folder = PathBuf::from(report["folder"].as_str().expect("a folder"));
    assert!(!folder.join("change.patch").exists());
}

#[test]
fn a_program_the_agent_left_running_is_stopped_when_it_is_done() {
    let shop = Shop::new();
    shop.agent(
        "echo 2 > price; sleep 300 > /dev/null 2>&1 & echo $! > \"$HOME/child\"",
        &result("success", false),
    );

    shop.report();

    assert!(!is_running(&shop.home.read("child")));
}

#[test]
fn a_program_in_a_session_of_its_own_is_stopped_too() {
    let shop = Shop::new();
    let start = "/usr/bin/perl -MPOSIX -e 'fork and exit; setsid; print $$; close STDOUT; \
                 exec \"/bin/sleep\", \"300\"'";
    let own = "case $PWD in */judge/*) sh start.sh > pid; \
               until test -s pid; do sleep 0.05; done; cat pid; echo;; esac; sh tests/price.sh";
    shop.agent(
        &format!(
            "echo 2 > price; cat > start.sh <<'S'\n{start}\nS\n\
             sh start.sh > \"$HOME/child\" 2> /dev/null; \
             until test -s \"$HOME/child\"; do sleep 0.05; done"
        ),
        &result("success", false),
    );
    let task = shop.home.read("shop-7.toml");
    let run = format!("if test -f start.sh; then {own}; else sh tests/price.sh; fi");
    shop.home
        .write("shop-7.toml", &task.replace("sh tests/price.sh", &run));

    let report = shop.report();

    assert_eq!(report["outcome"], "passed");
    let folder = PathBuf::from(report["folder"].as_str().expect("a folder"));
    let printed = fs::read_to_string(folder.join("tests.txt")).expect("what the tests printed");
    let of_tests = printed.lines().next().expect("a process ID").to_string();
    for id in [shop.home.read("child"), of_tests] {
        assert!(id.trim().parse::<u32>().is_ok(), "{id}");
        assert!(!is_running(&id), "{id} still runs");
    }
}

#[test]
fn an_empty_test_file_does_not_make_a_ticket_unusable() {
    let mut shop = Shop::new();
    shop.home.write("Projects/shop/empty", "");
    shop.home.commit_all(&shop.home.join("Projects/shop"));
    shop.fix_with(
        |home| {
            home.write("Projects/shop/price", "3\n");
            home.write("Projects/shop/tests/__init__.py", "");
            home.write(
                "Projects/shop/tests/price.sh",
                "test \"$(cat price)\" = 3\n",
            );
        },
        "sh tests/price.sh",
    );

    let out = shop.eval(&["--check"]);

    assert_eq!(out.code, Some(0), "{}", out.stderr);
}

#[test]
fn a_run_that_reaches_a_limit_says_so_and_is_not_judged() {
    let shop = Shop::new();
    shop.agent("echo 2 > price", &result("error_max_budget_usd", true));

    let out = shop.eval(&SETUP);

    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert!(
        out.stdout
            .starts_with("shop #7 stopped at its cost limit, so not judged\n"),
        "{}",
        out.stdout
    );
    assert_eq!(shop.report()["outcome"], "cost_limit");
}

#[test]
fn a_run_over_its_time_is_stopped_with_what_it_started_and_is_not_judged() {
    let shop = Shop::new();
    shop.agent(
        "echo 2 > price; sleep 300 & echo $! > \"$HOME/child\"; wait",
        &result("success", false),
    );

    let out = shop.eval(&[&SETUP[..], &["--minutes", "0.02", "--json"]].concat());

    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let report: Value = serde_json::from_str(&out.stdout).expect("the report is JSON");
    assert_eq!(report["outcome"], "time_limit");
    assert_eq!(report["cost"], Value::Null);
    let child = shop.home.read("child");
    assert!(!is_running(&child), "the agent's own program still runs");
}

#[test]
fn an_agent_that_could_not_work_is_an_error_and_not_a_result() {
    let shop = Shop::new();
    shop.agent("true", &result("success", true));

    let out = shop.eval(&SETUP);

    assert_eq!(out.code, Some(1));
    assert_eq!(out.stdout, "");
    assert!(
        out.stderr.contains("the login has expired"),
        "{}",
        out.stderr
    );
}

#[test]
fn a_ticket_whose_tests_pass_already_or_fail_on_the_fix_is_refused_before_any_run() {
    let shop = Shop::new();
    shop.agent("true", &result("success", false));
    let task = shop.home.read("shop-7.toml");
    for (run, problem) in [
        ("true", "its tests pass on the starting state already"),
        (
            "echo no; false",
            "its tests fail on the real fix; they printed:\nno",
        ),
    ] {
        shop.home
            .write("shop-7.toml", &task.replace("sh tests/price.sh", run));
        let out = shop.eval(&SETUP);
        assert_eq!(out.code, Some(1));
        assert!(out.stderr.contains(problem), "{}", out.stderr);
    }
    assert!(shop.nothing_ran());
}

#[test]
fn a_ticket_whose_start_already_holds_the_fix_or_its_tests_is_refused() {
    let shop = Shop::new();
    shop.agent("true", &result("success", false));
    let project = shop.home.join("Projects/shop");
    shop.home.write("Projects/shop/price", "1\n");
    fs::remove_dir_all(project.join("tests")).expect("remove the tests");
    shop.home.commit_all(&project);
    let undone = shop.home.git(&project, ["rev-parse", "HEAD"]);
    shop.home.write("Projects/shop/price", "2\n");
    shop.home.write(
        "Projects/shop/tests/price.sh",
        "test \"$(cat price)\" = 2\n",
    );
    shop.home.commit_all(&project);
    let again = shop.home.git(&project, ["rev-parse", "HEAD"]);

    for (fix, problem) in [
        (&shop.fix, "the fix is in the history"),
        (&again, "already holds tests/price.sh as the fix has it"),
    ] {
        shop.home.write(
            "shop-7.toml",
            &format!("{TASK}fix = \"{fix}\"\nstart = \"{undone}\"\n"),
        );
        for args in [&SETUP[..], &["--check"]] {
            let out = shop.eval(args);
            assert_eq!(out.code, Some(1));
            assert!(out.stderr.contains(problem), "{}", out.stderr);
        }
    }
    assert!(shop.nothing_ran());
}

#[test]
fn a_check_only_says_whether_the_ticket_can_be_replayed_and_leaves_nothing() {
    let shop = Shop::new();
    shop.agent("true", &result("success", false));
    let before = shop.home.files();

    let out = shop.eval(&["--check"]);

    assert_eq!(out.code, Some(0), "{}", out.stderr);
    assert_eq!(
        out.stdout,
        format!(
            "ticket #7 can be replayed: its tests fail on {} and pass on the fix {}\n",
            &shop.start[..7],
            &shop.fix[..7]
        )
    );
    assert!(shop.nothing_ran());
    assert_eq!(support::changes(&before, &shop.home.files()), [""; 0]);
}

#[test]
fn a_run_needs_a_model_and_an_effort_and_limits_above_zero() {
    let shop = Shop::new();
    for (args, problem) in [
        (vec![], "eval needs --model and --effort, or --check"),
        (
            vec!["--check", "--json"],
            "nothing but the task file with --check",
        ),
        (
            [&SETUP[..], &["--minutes", "0"]].concat(),
            "--minutes takes a number above 0 and up to 10000, not `0`",
        ),
        (
            [&SETUP[..], &["--dollars", "inf"]].concat(),
            "--dollars takes a number above 0 and up to 10000, not `inf`",
        ),
    ] {
        let out = shop.eval(&args);
        assert_eq!(out.code, Some(2));
        assert!(out.stderr.contains(problem), "{}", out.stderr);
    }
}

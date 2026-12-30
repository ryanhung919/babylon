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

#[test]
fn the_agent_is_started_with_a_sandbox_around_its_own_folder() {
    let shop = Shop::new();
    shop.agent("echo 2 > price", &result("success", false));

    shop.report();

    let arguments = shop.home.read("claude-arguments");
    let arguments: Vec<_> = arguments.lines().collect();
    let after = |flag: &str| {
        let at = arguments.iter().position(|argument| *argument == flag);
        arguments[at.unwrap_or_else(|| panic!("no {flag}")) + 1]
    };
    assert!(arguments.contains(&"--restricted"));
    assert!(arguments.contains(&"--strict-mcp-config"));
    assert_eq!(after("--max-budget-usd"), "5");
    assert_eq!(after("--tools"), "Bash,Read,Edit,Write,Glob,Grep");
    let folder = shop.home.read("claude-folder");
    let work = Path::new(folder.trim()).parent().expect("a folder above");
    let settings: Value = serde_json::from_str(after("--settings")).expect("settings");
    let sandbox = &settings["sandbox"];
    assert_eq!(sandbox["enabled"], true);
    assert_eq!(sandbox["failIfUnavailable"], true);
    assert_eq!(sandbox["allowUnsandboxedCommands"], false);
    assert_eq!(sandbox["network"]["allowedDomains"], json!([]));
    assert_eq!(sandbox["network"]["strictAllowlist"], true);
    let files = &sandbox["filesystem"];
    assert_eq!(files["allowWrite"], json!([format!("/{}", work.display())]));
    // The folders of other sessions, where Claude Code would let it write.
    assert_eq!(files["denyWrite"], json!(["//private/tmp/claude-*/*/**/*"]));
    let hidden = files["denyRead"].as_array().expect("a list");
    for path in [shop.home.path(), Path::new("/private/var/folders")] {
        assert!(hidden.contains(&json!(format!("/{}", path.display()))));
    }
}

#[test]
fn the_hidden_tests_cannot_write_outside_their_folder_or_read_the_owners_files() {
    let shop = Shop::new();
    shop.home.write("secret", "s\n");
    let escape = format!(
        "echo x > {0}/escaped; cat {0}/secret > stolen; cp stolen \"$TMPDIR/../../work/\"\n\
         ls -l stolen; test \"$(cat price)\" = 2\n",
        shop.home.path().display()
    );
    shop.agent(
        &format!("echo 2 > price; cat > run.sh <<'S'\n{escape}S"),
        &result("success", false),
    );
    let task = shop.home.read("shop-7.toml");
    let run = "run = \"if test -f run.sh; then sh run.sh; else sh tests/price.sh; fi\"";
    shop.home.write(
        "shop-7.toml",
        &task.replace("run = \"sh tests/price.sh\"", run),
    );

    let report = shop.report();

    assert_eq!(report["outcome"], "passed");
    assert!(!shop.home.join("escaped").exists());
    let folder = PathBuf::from(report["folder"].as_str().expect("a folder"));
    let printed = fs::read_to_string(folder.join("tests.txt")).expect("what the tests printed");
    assert_eq!(
        printed.matches("Operation not permitted").count(),
        3,
        "{printed}"
    );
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
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", child.trim()])
        .output()
        .expect("kill runs");
    assert!(
        !alive.status.success(),
        "the agent's own program still runs"
    );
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
        let out = shop.eval(&SETUP);
        assert_eq!(out.code, Some(1));
        assert!(out.stderr.contains(problem), "{}", out.stderr);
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

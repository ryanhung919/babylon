//! `babylon compare`: two setups over the same closed tickets.
//!
//! The project `shop` has five tickets, `a` to `e`, each to raise the price
//! to 2, two of them held out. The stand-in `claude` does it at the model's
//! price, unless a test says that the model fails.

mod support;

use serde_json::Value;
use support::{Home, Outcome};

struct Shop {
    home: Home,
    checkout: std::path::PathBuf,
}

/// Does the ticket for 1 dollar as `dear` and for 0.5 as `cheap`. A model
/// listed in `failing` leaves the work undone, `limited` hits its cost limit
/// and `expired` has no login; `clumsy` fails at its first run only. Notes how many run at once.
const CLAUDE: &str = r#"#!/bin/sh
if [ "$1" = --version ]; then echo '2.1.358 (Claude Code)'; exit; fi
while [ $# -gt 0 ]; do [ "$1" = --model ] && model=$2; shift; done
echo "$model" >> "$HOME/started"
mkdir -p "$HOME/now"; : > "$HOME/now/$$"; ls "$HOME/now" | wc -l >> "$HOME/at-once"
sleep 0.3; rm "$HOME/now/$$"
is() { grep -qx "$model" "$HOME/$1" 2> /dev/null; }
is clumsy && [ "$(grep -cx "$model" "$HOME/started")" = 1 ] || is failing || echo 2 > price
cost=1; [ "$model" = cheap ] && cost=0.5
subtype=success; is limited && subtype=error_max_budget_usd
error=false; is expired && error=true
echo "{\"type\":\"result\",\"subtype\":\"$subtype\",\"is_error\":$error,\"result\":\"no login\",\"total_cost_usd\":$cost,\"modelUsage\":{}}"
"#;

const GH: &str = "#!/bin/sh\necho '{\"title\": \"Raise the price\", \"body\": \"To 2.\"}'\n";

const SETUPS: &str = "tickets = \"tickets.toml\"\n\
    [baseline]\nmodel = \"dear\"\neffort = \"high\"\n\
    [candidate]\nmodel = \"cheap\"\neffort = \"high\"\n";

impl Shop {
    fn new() -> Shop {
        let home = Home::new();
        let checkout = home.git_repo("Projects/babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        let shop = home.git_repo("Projects/shop");
        home.write("Projects/shop/price", "1\n");
        home.commit_all(&shop);
        home.write("Projects/shop/price", "2\n");
        home.write(
            "Projects/shop/tests/price.sh",
            "test \"$(cat price)\" = 2\n",
        );
        home.commit_all(&shop);
        let fix = home.git(&shop, ["rev-parse", "HEAD"]);
        for (number, name) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            home.write(
                &format!("evals/{name}.toml"),
                &format!(
                    "project = \"shop\"\nticket = {number}\ntests = [\"tests\"]\n\
                     run = \"sh tests/price.sh\"\nfix = \"{fix}\"\n"
                ),
            );
        }
        home.write(
            "evals/tickets.toml",
            "tickets = [\"a.toml\", \"b.toml\", \"c.toml\"]\nheld_out = [\"d.toml\", \"e.toml\"]\n",
        );
        home.write("evals/setups.toml", SETUPS);
        for (name, script) in [("claude", CLAUDE), ("gh", GH)] {
            home.write(&format!("bin/{name}"), script);
            home.set_mode(&format!("bin/{name}"), 0o755);
        }
        Shop { home, checkout }
    }

    fn compare(&self, args: &[&str]) -> Outcome {
        let path = std::env::var("PATH").expect("PATH is set");
        let bin = self.home.join("bin");
        self.home
            .babylon(["compare", "evals/setups.toml"].iter().chain(args))
            .dev_override(&self.checkout)
            .env("PATH", format!("{}:{path}", bin.display()))
            .run()
    }

    fn report(&self, args: &[&str]) -> Value {
        let out = self.compare(&[args, &["--json"]].concat());
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        serde_json::from_str(&out.stdout).expect("the report is JSON")
    }

    fn started(&self) -> usize {
        match self.home.join("started").exists() {
            true => self.home.read("started").lines().count(),
            false => 0,
        }
    }
}

#[test]
fn without_a_total_it_says_what_it_would_run_and_starts_nothing() {
    let shop = Shop::new();
    let out = shop.compare(&["--runs", "2", "--dollars", "3"]);
    assert_eq!(out.code, Some(0), "{out:?}");
    // Three tickets, two setups, two runs.
    assert_eq!(
        out.stdout,
        "12 runs to make, 2 at once\n\
         expected: unknown, as no run with dear, high effort was made yet\n\
         at most: $36.00\n\
         nothing was started: --total DOLLARS starts them\n"
    );
    assert_eq!(shop.started(), 0);
    let out = shop.compare(&["--json"]);
    assert_eq!((out.code, shop.started()), (Some(2), 0), "{out:?}");
    let out = shop.compare(&["--dollars", "3", "--total", "2"]);
    assert_eq!((out.code, shop.started()), (Some(1), 0), "{out:?}");
}

#[test]
fn a_cheaper_setup_is_kept_only_once_the_held_out_tickets_agree() {
    let shop = Shop::new();
    let tuned = shop.report(&["--runs", "1", "--total", "100"]);
    assert_eq!(tuned["verdict"], "inconclusive");
    assert_eq!(
        tuned["reasons"][0],
        "the held-out tickets were not run: add --final"
    );
    assert_eq!(shop.started(), 6);

    let out = shop.compare(&["--runs", "1", "--total", "100", "--final"]);

    // The six runs made before are not made again.
    assert_eq!(shop.started(), 10);
    assert!(out.stderr.starts_with("4 runs to make, 2 at once\nexpected: about $3.00, by what runs with these models and efforts cost so far\nat most: $20.00\nstops before $100.00, of which $4.50 is spent\n"), "{out:?}");
    let runs = out.stdout.lines().last().expect("a last line");
    assert_eq!(
        out.stdout,
        format!(
            "keep the candidate\n  \
             no ticket was lost and the cost is lower by more than chance\n\
             baseline: dear, high effort: 5 of 5 runs passed, $5.00, $1.00 for each run that passed\n\
             candidate: cheap, high effort: 5 of 5 runs passed, $2.50, $0.50 for each run that passed\n\
             each run, baseline then candidate (P passed, F failed, - stopped):\n  \
             a: P P\n  b: P P\n  c: P P\n  d: P P\n  e: P P\n{runs}\n"
        )
    );
    assert!(runs.starts_with("runs: /"), "{runs}");
}

#[test]
fn a_ticket_that_is_lost_or_gained_is_named() {
    let shop = Shop::new();
    shop.home.write("failing", "cheap\n");
    let report = shop.report(&["--runs", "3", "--total", "200", "--final"]);
    assert_eq!(report["verdict"], "reject");
    assert_eq!(report["lost"], serde_json::json!(["a", "b", "c", "d", "e"]));
    assert_eq!(report["candidate"]["cost_per_pass"], Value::Null);
    assert_eq!(report["tickets"][0]["candidate"][2], "failed");

    let shop = Shop::new();
    shop.home.write("failing", "dear\n");
    let out = shop.compare(&["--runs", "1", "--total", "100", "--final"]);
    assert!(out.stdout.starts_with("keep the candidate\n"), "{out:?}");
    assert!(out.stdout.contains("\ngained: a, b, c, d, e\n"), "{out:?}");
}

#[test]
fn a_setup_is_never_kept_against_itself() {
    let shop = Shop::new();
    shop.home.write("evals/one.md", "Be brief.\n");
    shop.home.write("evals/two.md", "Be brief.\n");
    let setup = |rules: &str| format!("model = \"dear\"\neffort = \"high\"\nrules = \"{rules}\"\n");
    let write = |baseline: &str, candidate: &str| {
        let text = format!(
            "tickets = \"tickets.toml\"\n[baseline]\n{}[candidate]\n{}",
            setup(baseline),
            setup(candidate)
        );
        shop.home.write("evals/setups.toml", &text);
    };
    write("one.md", "two.md");
    let report = shop.report(&["--runs", "1", "--total", "100", "--final"]);
    assert_eq!(report["verdict"], "inconclusive");
    assert_eq!(report["reasons"][0], "both setups are the same");
    // Other rules are another comparison, which starts afresh.
    shop.home.write("evals/two.md", "Be long.\n");
    let report = shop.report(&["--runs", "1", "--total", "100", "--final"]);
    assert_eq!(
        report["reasons"],
        serde_json::json!(["the cost is not lower by more than chance"])
    );
    assert_eq!(shop.started(), 20);
}

#[test]
fn it_stops_before_the_total_and_goes_on_from_there() {
    let shop = Shop::new();
    // A run may cost 2 and costs 1 or 0.5: after 1, 1.5, 2 and 3 dollars
    // the next could still end within 5, and after 4 it could not.
    let args = ["--runs", "1", "--at-once", "1", "--dollars", "2", "--total"];
    let report = shop.report(&[&args[..], &["5", "--final"]].concat());
    assert_eq!(report["verdict"], "inconclusive");
    assert_eq!(report["reasons"][0], "not every run was made");
    assert_eq!(shop.started(), 5);
    // The same call again has the same 5 dollars, 4 of them spent.
    shop.report(&[&args[..], &["5", "--final"]].concat());
    assert_eq!(shop.started(), 5);
    let report = shop.report(&[&args[..], &["100", "--final"]].concat());
    assert_eq!(report["verdict"], "keep");
    assert_eq!(shop.started(), 10);
}

#[test]
fn no_more_run_at_once_than_told_and_the_setups_take_turns() {
    let shop = Shop::new();
    shop.report(&["--runs", "1", "--at-once", "1", "--total", "100"]);
    // And so does which of them goes first.
    let models = "dear cheap cheap dear dear cheap";
    assert_eq!(shop.home.read("started").replace('\n', " ").trim(), models);
    let most = |shop: &Shop| {
        let counts = shop.home.read("at-once");
        let counts = counts.lines().map(|line| line.trim().parse().unwrap());
        counts.max().unwrap_or(0_usize)
    };
    assert_eq!(most(&shop), 1);
    let shop = Shop::new();
    shop.report(&["--runs", "2", "--at-once", "3", "--total", "100"]);
    assert!((2..=3).contains(&most(&shop)), "{}", most(&shop));
}

#[test]
fn a_run_that_hit_its_limit_is_no_failure_and_keeps_nothing() {
    let shop = Shop::new();
    shop.home.write("limited", "cheap\n");
    let report = shop.report(&["--runs", "1", "--total", "100", "--final"]);
    assert_eq!(report["verdict"], "inconclusive");
    assert_eq!(report["lost"], serde_json::json!([]));
    assert_eq!(report["tickets"][0]["candidate"][0], "cost_limit");
}

#[test]
fn an_agent_that_cannot_work_stops_the_comparison_and_the_runs_are_kept() {
    let shop = Shop::new();
    shop.home.write("expired", "cheap\n");
    let args = ["--runs", "1", "--at-once", "1", "--total", "100", "--final"];
    let out = shop.compare(&args);
    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
    assert!(out.stderr.contains("no login"), "{out:?}");
    assert!(
        out.stderr.contains("the same command goes on from there"),
        "{out:?}"
    );
    assert_eq!(shop.started(), 2);
    shop.home.write("expired", "");
    assert_eq!(shop.report(&args)["verdict"], "keep");
    assert_eq!(shop.started(), 11);
}

#[test]
fn a_run_of_a_task_that_was_changed_does_not_count() {
    let shop = Shop::new();
    shop.report(&["--runs", "1", "--total", "100"]);
    let task = shop.home.read("evals/a.toml");
    shop.home
        .write("evals/a.toml", &format!("# Clearer.\n{task}"));
    shop.report(&["--runs", "1", "--total", "100"]);
    assert_eq!(shop.started(), 8);
    // So is one whose own test was.
    let own = "[own_tests]\n\"own.sh\" = \"own.sh\"\n";
    shop.home.write("evals/own.sh", "true\n");
    shop.home.write("evals/a.toml", &format!("{task}{own}"));
    shop.report(&["--runs", "1", "--total", "100"]);
    assert_eq!(shop.started(), 10);
    shop.home.write("evals/own.sh", "true # clearer\n");
    shop.report(&["--runs", "1", "--total", "100"]);
    assert_eq!(shop.started(), 12);
}

#[test]
fn a_run_that_failed_counts_in_the_cost_of_those_that_passed() {
    let shop = Shop::new();
    shop.home.write("clumsy", "cheap\n");
    let report = shop.report(&["--runs", "2", "--at-once", "1", "--total", "100"]);
    // Six runs for 3 dollars, five of which passed.
    assert_eq!(report["candidate"]["passed"], 5);
    assert_eq!(report["candidate"]["cost_per_pass"], 0.6);
}

#[test]
fn a_set_without_a_ticket_is_refused() {
    let shop = Shop::new();
    shop.home.write("evals/tickets.toml", "tickets = []\n");
    let out = shop.compare(&["--total", "100"]);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(out.stderr.contains("names no ticket"), "{out:?}");
}

/// The rules and a task change while the first runs are made: all runs are
/// told what the files said at the start.
#[test]
fn what_changes_during_a_comparison_changes_none_of_its_runs() {
    let shop = Shop::new();
    shop.home.write("evals/rules.md", "Be brief.\n");
    let same = "model = \"dear\"\neffort = \"high\"\nrules = \"rules.md\"\n";
    let text = format!("tickets = \"tickets.toml\"\n[baseline]\n{same}[candidate]\n{same}");
    shop.home.write("evals/setups.toml", &text);
    let edits = "echo 'Be long.' > \"$HOME/evals/rules.md\"; \
                 echo broken > \"$HOME/evals/c.toml\"\n";
    let claude = CLAUDE.replace("sleep 0.3;", &format!("{edits}sleep 0.3;"));
    shop.home.write("bin/claude", &claude);
    let report = shop.report(&["--runs", "1", "--total", "100", "--final"]);
    assert_eq!(report["reasons"][0], "both setups are the same");
    assert_eq!(shop.started(), 10);
    let told = std::fs::read_dir(shop.home.join(".local/state/babylon/evals"))
        .expect("the runs")
        .map(|ticket| ticket.expect("a folder").path())
        .filter(|ticket| !ticket.ends_with("compared"))
        .flat_map(|ticket| std::fs::read_dir(ticket).expect("its runs"))
        .map(|run| run.expect("a run").path().join("instructions.md"))
        .map(|told| std::fs::read_to_string(told).expect("what it was told"));
    let told: Vec<_> = told.collect();
    assert_eq!(told.len(), 10);
    assert!(told.iter().all(|told| told == "Be brief.\n"), "{told:?}");
}

#[test]
fn two_calls_at_once_do_not_pay_twice() {
    let shop = Shop::new();
    let args = ["--runs", "1", "--total", "100"];
    let outs = std::thread::scope(|scope| {
        let first = scope.spawn(|| shop.compare(&args));
        while shop.started() == 0 {
            assert!(!first.is_finished(), "it started nothing");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let second = shop.compare(&args);
        [first.join().expect("it ends"), second]
    });
    assert_eq!(outs.each_ref().map(|out| out.code), [Some(0), Some(1)]);
    assert!(outs[1].stderr.contains("already running"), "{outs:?}");
    assert_eq!(shop.started(), 6);
}

#[test]
fn a_line_that_was_cut_short_costs_no_later_run() {
    let shop = Shop::new();
    let args = ["--runs", "1", "--total", "100"];
    let report = shop.report(&args);
    let journal = report["journal"].as_str().expect("a path");
    let text = std::fs::read_to_string(journal).expect("the journal");
    std::fs::write(journal, &text.trim_end()[..text.trim_end().len() - 9]).expect("cut it");
    shop.report(&args);
    assert_eq!(shop.started(), 7);
    shop.report(&args);
    assert_eq!(shop.started(), 7);
}

#[test]
fn a_ticket_listed_twice_is_refused_and_so_are_more_than_twenty() {
    let shop = Shop::new();
    let refused = |set: &str, why: &str| {
        shop.home.write("evals/tickets.toml", set);
        let out = shop.compare(&["--total", "100"]);
        assert_eq!(out.code, Some(1), "{out:?}");
        assert!(out.stderr.contains(why), "{out:?}");
    };
    let task = shop.home.read("evals/a.toml");
    shop.home.write("evals/copy.toml", &task);
    refused(
        "tickets = [\"a.toml\"]\nheld_out = [\"copy.toml\"]\n",
        "twice",
    );
    let mut names = Vec::new();
    for number in 1..=21 {
        let name = format!("many-{number}.toml");
        let task = task.replace("ticket = 0", &format!("ticket = {number}"));
        shop.home.write(&format!("evals/{name}"), &task);
        names.push(format!("\"{name}\""));
    }
    refused(&format!("tickets = [{}]\n", names.join(", ")), "at most 20");
    assert_eq!(shop.started(), 0);
}

#[test]
fn what_it_will_cost_is_told_from_runs_of_the_same_model_and_effort() {
    let shop = Shop::new();
    shop.report(&["--runs", "1", "--total", "100"]);
    for (model, effort) in [("cheap", "low"), ("other", "high")] {
        let setups = SETUPS.replace(
            "model = \"cheap\"\neffort = \"high\"",
            &format!("model = \"{model}\"\neffort = \"{effort}\""),
        );
        shop.home.write("evals/setups.toml", &setups);
        let out = shop.compare(&[]);
        let unknown = format!("expected: unknown, as no run with {model}, {effort} effort");
        assert!(out.stdout.contains(&unknown), "{out:?}");
    }
}

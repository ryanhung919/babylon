//! `babylon spend`: what the session logs say agents cost.
//!
//! Every amount below is worked out by hand from the published prices, in
//! dollars for a million tokens: Opus 5.6 takes 4 for input, 5 and 8 to
//! write the cache for five minutes and an hour, 0.20 to read it and 20 for
//! output; Haiku 5.5 takes 0.10, 0.125, 0.20, 0.01 and 0.50.

mod support;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use support::Home;

const OPUS: &str = "claude-opus-5-6";
const HAIKU: &str = "claude-haiku-5-5";

/// A period that reaches back before every time the tests use.
const ALWAYS: &str = "36500";

/// A home with a Babylon checkout and a project `shop`.
fn home() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, "projects_root = \"~/Projects\"\n");
    home.git_repo("Projects/shop");
    (home, checkout)
}

/// One line of a log: a part of the response `id` that `model` gave at
/// `time` on 1 June 2026, in `cwd`. `tokens` are its input, what it wrote to
/// the cache for five minutes and for an hour, what it read, and its output.
fn part(id: &str, model: &str, time: &str, cwd: &Path, tokens: [u64; 5], part: Value) -> String {
    let [input, five_minutes, hour, read, output] = tokens;
    let line = json!({
        "type": "assistant",
        "timestamp": format!("2026-06-01T{time}Z"),
        "cwd": cwd,
        "message": {
            "id": id,
            "model": model,
            "content": [part],
            "usage": {
                "input_tokens": input,
                "cache_creation_input_tokens": five_minutes + hour,
                "cache_read_input_tokens": read,
                "output_tokens": output,
                "cache_creation": {
                    "ephemeral_5m_input_tokens": five_minutes,
                    "ephemeral_1h_input_tokens": hour
                },
                "speed": "standard",
                "inference_geo": "global"
            }
        }
    });
    format!("{line}\n")
}

fn text() -> Value {
    json!({ "type": "text", "text": "private words" })
}

fn bash(command: &str) -> Value {
    json!({ "type": "tool_use", "name": "Bash", "input": { "command": command } })
}

fn call(tool: &str, input: Value) -> Value {
    json!({ "type": "tool_use", "name": tool, "input": input })
}

fn session_log(home: &Home, session: &str, lines: &[String]) {
    home.write(
        &format!(".claude/projects/-shop/{session}.jsonl"),
        &lines.concat(),
    );
}

fn subagent_log(home: &Home, session: &str, id: &str, agent_type: &str, lines: &[String]) {
    let file = format!(".claude/projects/-shop/{session}/subagents/agent-{id}");
    home.write(&format!("{file}.jsonl"), &lines.concat());
    home.write(
        &format!("{file}.meta.json"),
        &json!({ "agentType": agent_type }).to_string(),
    );
}

fn spend_json(home: &Home, checkout: &Path, days: &str) -> Value {
    let out = home
        .babylon(["spend", "--json", "--days", days])
        .dev_override(checkout)
        .run();
    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    serde_json::from_str(&out.stdout).expect("one JSON document")
}

#[test]
fn adds_up_by_project_agent_model_and_step() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let elsewhere = home.folder("notes");
    session_log(
        &home,
        "s1",
        &[
            // 100k written for an hour, 1k out: 0.8 + 0.02.
            part(
                "m1",
                OPUS,
                "10:00:00",
                &shop,
                [0, 0, 100_000, 0, 1_000],
                call("Agent", json!({})),
            ),
            // 100k read, 10k written, 2k out: 0.02 + 0.08 + 0.04.
            part(
                "m2",
                OPUS,
                "10:01:00",
                &shop,
                [0, 0, 10_000, 100_000, 2_000],
                call("Edit", json!({ "file_path": "a" })),
            ),
        ],
    );
    session_log(
        &home,
        "s2",
        &[
            // Started in no project. 50k in, 500 out: 0.2 + 0.01.
            part(
                "m3",
                OPUS,
                "10:02:00",
                &elsewhere,
                [50_000, 0, 0, 0, 500],
                text(),
            ),
        ],
    );
    subagent_log(
        &home,
        "s1",
        "a",
        "scout",
        &[
            // 40k written for five minutes, 2k out: 0.005 + 0.001.
            part(
                "m4",
                HAIKU,
                "10:00:10",
                &shop,
                [0, 40_000, 0, 0, 2_000],
                bash("rg main | head"),
            ),
            // 40k read, 8k in, 4k out: 0.0004 + 0.0008 + 0.002.
            part(
                "m5",
                HAIKU,
                "10:00:20",
                &shop,
                [8_000, 0, 0, 40_000, 4_000],
                bash("cargo test"),
            ),
        ],
    );

    let report = spend_json(&home, &checkout, ALWAYS);

    let group = |name: &str, cost: f64, responses: u64| json!({ "name": name, "cost_usd": cost, "responses": responses });
    assert_eq!(
        report,
        json!({
            "days": 36500,
            "cost_usd": 1.1792,
            "responses": 5,
            "conversations": 3,
            "tokens": {
                "input": 58_000,
                "cache_write_5m": 40_000,
                "cache_write_1h": 110_000,
                "cache_read": 140_000,
                "output": 9_500
            },
            "by_project": [group("shop", 0.9692, 4), group("(no project)", 0.21, 1)],
            "by_agent": [group("main session", 1.17, 3), group("scout", 0.0092, 2)],
            "by_model": [group(OPUS, 1.17, 3), group(HAIKU, 0.0092, 2)],
            "by_step": [
                group("delegate", 0.82, 1),
                group("reply", 0.21, 1),
                group("edit", 0.14, 1),
                group("read or search", 0.006, 1),
                group("build or test", 0.0032, 1)
            ],
            "cache_expiries": { "count": 0, "median_wait_seconds": 0, "cost_usd": 0.0 },
            "starting_prompt": {
                "main_session": { "conversations": 2, "median_tokens": 50_000 },
                "subagent": { "conversations": 1, "median_tokens": 40_000 }
            },
            "unpriced_models": [],
            "skipped_lines": 0,
            "unread_files": 0
        })
    );
}

#[test]
fn a_response_counts_once_with_its_last_usage_though_lines_and_logs_repeat_it() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let first = [
        part("m1", OPUS, "10:00:00", &shop, [0, 0, 100_000, 0, 1], text()),
        part(
            "m1",
            OPUS,
            "10:00:01",
            &shop,
            [0, 0, 100_000, 0, 1],
            bash("ls"),
        ),
        // 0.8 + 0.02.
        part(
            "m1",
            OPUS,
            "10:00:02",
            &shop,
            [0, 0, 100_000, 0, 1_000],
            call("Write", json!({ "file_path": "a" })),
        ),
    ];
    session_log(&home, "s2", &first);
    // A resumed session's log starts with a copy of the one before. Its own
    // response reads 100k, 5k out: 0.02 + 0.1.
    let own = part(
        "m2",
        OPUS,
        "10:05:00",
        &shop,
        [0, 0, 0, 100_000, 5_000],
        text(),
    );
    session_log(&home, "s1", &[first.concat(), own]);

    let report = spend_json(&home, &checkout, ALWAYS);

    assert_eq!(report["responses"], 2);
    assert_eq!(report["cost_usd"], 0.94);
    assert_eq!(
        report["by_step"],
        json!([
            { "name": "edit", "cost_usd": 0.82, "responses": 1 },
            { "name": "reply", "cost_usd": 0.12, "responses": 1 }
        ])
    );
    assert_eq!(
        report["starting_prompt"]["main_session"]["conversations"],
        1
    );
}

#[test]
fn a_cache_that_ran_out_is_reported_with_the_wait_and_what_it_cost() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    subagent_log(
        &home,
        "s1",
        "a",
        "builder",
        &[
            part("a1", OPUS, "10:00:00", &shop, [0, 100_000, 0, 0, 0], text()),
            // Ten minutes, over the five its cache is kept: 100k written at
            // 5 where reading takes 0.20, so 0.48 is lost. The 20k more are
            // new.
            part("a2", OPUS, "10:10:00", &shop, [0, 120_000, 0, 0, 0], text()),
            // Four minutes: whatever emptied the cache, it did not run out.
            part("a3", OPUS, "10:14:00", &shop, [0, 120_000, 0, 0, 0], text()),
            // Twenty minutes, and the cache was still there.
            part("a4", OPUS, "10:34:00", &shop, [0, 0, 0, 120_000, 0], text()),
            // Another model has a cache of its own.
            part("a5", HAIKU, "10:54:00", &shop, [0, 90_000, 0, 0, 0], text()),
        ],
    );
    session_log(
        &home,
        "s1",
        &[
            part("b1", OPUS, "10:00:00", &shop, [0, 0, 50_000, 0, 0], text()),
            // Forty minutes, within the hour this cache is kept.
            part("b2", OPUS, "10:40:00", &shop, [0, 0, 50_000, 0, 0], text()),
            // Two hours: 50k at 8 instead of 0.20, so 0.39 is lost.
            part("b3", OPUS, "12:40:00", &shop, [0, 0, 50_000, 0, 0], text()),
        ],
    );

    let report = spend_json(&home, &checkout, ALWAYS);

    assert_eq!(
        report["cache_expiries"],
        json!({ "count": 2, "median_wait_seconds": 600, "cost_usd": 0.87 })
    );
}

#[test]
fn a_cache_is_kept_as_long_as_the_last_write_said_and_counts_without_a_price() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    session_log(
        &home,
        "s1",
        &[
            part("a1", OPUS, "10:00:00", &shop, [0, 0, 100_000, 0, 0], text()),
            // It wrote nothing, so the cache is still the one kept an hour.
            part("a2", OPUS, "10:01:00", &shop, [0, 0, 0, 100_000, 0], text()),
            part("a3", OPUS, "10:41:00", &shop, [0, 0, 100_000, 0, 0], text()),
        ],
    );
    let unpriced = "claude-next-9";
    session_log(
        &home,
        "s2",
        &[
            part(
                "b1",
                unpriced,
                "10:00:00",
                &shop,
                [0, 0, 100_000, 0, 0],
                text(),
            ),
            part(
                "b2",
                unpriced,
                "12:00:00",
                &shop,
                [0, 0, 100_000, 0, 0],
                text(),
            ),
        ],
    );

    let report = spend_json(&home, &checkout, ALWAYS);

    assert_eq!(
        report["cache_expiries"],
        json!({ "count": 1, "median_wait_seconds": 7200, "cost_usd": 0.0 })
    );
}

/// 50k of input at 4 is 0.20: twice that in the fast mode, and a tenth more
/// when it stays in the United States.
#[test]
fn the_fast_mode_and_staying_in_the_united_states_cost_more() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let normal = part("m1", OPUS, "10:00:00", &shop, [50_000, 0, 0, 0, 0], text());
    for (from, to, cost) in [
        ("\"standard\"", "\"fast\"", 0.4),
        ("\"global\"", "\"us\"", 0.22),
    ] {
        session_log(&home, "s1", &[normal.replace(from, to)]);
        assert_eq!(
            spend_json(&home, &checkout, ALWAYS)["cost_usd"],
            cost,
            "{to}"
        );
    }
}

#[test]
fn a_line_that_cannot_be_read_is_skipped_and_counted() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let whole = part("m1", OPUS, "10:00:00", &shop, [50_000, 0, 0, 0, 0], text());
    let cut = &part("m2", OPUS, "10:00:09", &shop, [50_000, 0, 0, 0, 0], text())[..90];
    let lines = [
        "not JSON\n".to_string(),
        "[1]\n".to_string(),
        "\n".to_string(),
        r#"{"type":"assistant","message":{"id":7}}"#.to_string() + "\n",
        r#"{"type":"assistant"}"#.to_string() + "\n",
        // Other lines are no concern of the report, whatever they hold.
        r#"{"type":"user","message":"hello"}"#.to_string() + "\n",
        r#"{"type":"assistant","timestamp":"2026-06-01T10:00:00Z","message":{"id":"e","model":"<synthetic>","usage":{},"content":[]}}"#.to_string() + "\n",
        whole,
        // No request has that many tokens.
        part("m3", OPUS, "10:00:05", &shop, [u64::MAX, 0, 0, 0, 0], text()),
        cut.to_string(),
    ];
    session_log(&home, "s1", &lines);
    // A result a session keeps is no log.
    home.write(
        ".claude/projects/-shop/s1/tool-results/x.jsonl",
        "plain text\n",
    );

    let report = spend_json(&home, &checkout, ALWAYS);

    assert_eq!(report["skipped_lines"], 6);
    assert_eq!(report["responses"], 1);
    assert_eq!(report["cost_usd"], 0.2);
}

#[test]
fn a_model_without_a_known_price_is_named_and_left_out_of_the_cost() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let lines = [
        part(
            "m1",
            "claude-next-9",
            "10:00:00",
            &shop,
            [50_000, 0, 0, 0, 0],
            text(),
        ),
        part("m2", OPUS, "10:00:01", &shop, [50_000, 0, 0, 0, 0], text()),
    ];
    session_log(&home, "s1", &lines);

    let report = spend_json(&home, &checkout, ALWAYS);

    assert_eq!(report["cost_usd"], 0.2);
    assert_eq!(report["responses"], 2);
    assert_eq!(
        report["unpriced_models"],
        json!([{ "model": "claude-next-9", "responses": 1 }])
    );
}

#[test]
fn only_the_period_asked_for_counts() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let old = part("m1", OPUS, "10:00:00", &shop, [50_000, 0, 0, 0, 0], text());
    // Later than any day these tests run on.
    let new = part("m2", OPUS, "10:00:00", &shop, [100_000, 0, 0, 0, 0], text());
    let new = new.replace("2026-06-01", "2999-06-01");
    session_log(&home, "s1", &[old.replace("2026", "2020"), new]);

    let report = spend_json(&home, &checkout, "1");

    assert_eq!(report["responses"], 1);
    assert_eq!(report["cost_usd"], 0.4);
    // The conversation did not start in the period.
    assert_eq!(
        report["starting_prompt"]["main_session"]["conversations"],
        0
    );
}

#[test]
fn work_in_a_worktree_counts_for_its_project_even_once_it_is_removed() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let worktree = home.worktree(&shop, "elsewhere/shop-7");
    let removed = home.join("elsewhere/shop-8");
    session_log(
        &home,
        "s1",
        &[part(
            "m1",
            OPUS,
            "10:00:00",
            &shop,
            [50_000, 0, 0, 0, 0],
            text(),
        )],
    );
    for (id, cwd) in [("a", &worktree), ("b", &removed)] {
        let line = part(id, OPUS, "10:00:05", cwd, [50_000, 0, 0, 0, 0], text());
        subagent_log(&home, "s1", id, "builder", &[line]);
    }

    let report = spend_json(&home, &checkout, ALWAYS);

    assert_eq!(
        report["by_project"],
        json!([{ "name": "shop", "cost_usd": 0.6, "responses": 3 }])
    );
}

#[test]
fn the_text_shows_the_groups_and_no_word_of_a_session_and_changes_no_file() {
    let (home, checkout) = home();
    let shop = home.join("Projects/shop");
    let lines = [
        part(
            "m1",
            OPUS,
            "10:00:00",
            &shop,
            [0, 0, 100_000, 0, 1_000],
            text(),
        ),
        part(
            "m2",
            OPUS,
            "13:00:00",
            &shop,
            [0, 0, 100_000, 0, 0],
            bash("cat private"),
        ),
        part(
            "m3",
            "claude-next-9",
            "13:00:01",
            &shop,
            [1, 0, 0, 0, 0],
            text(),
        ),
        "{\n".to_string(),
    ];
    session_log(&home, "s1", &lines);
    let before = home.files();

    let out = home
        .babylon(["spend", "--days", ALWAYS])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        "\
last 36500 days at API prices: $1.62 for 3 responses in 1 conversation

project        cost  share  responses
shop          $1.62   100%          3

agent               cost  share  responses
main session       $1.62   100%          3

model                  cost  share  responses
claude-opus-5-6       $1.62   100%          2
claude-next-9         $0.00     0%          1

step                  cost  share  responses
reply                $0.82    51%          2
read or search       $0.80    49%          1

expired prompt caches: 1, costing $0.78, after a median wait of 3 h 0 min
starting prompt, median: 100000 tokens for a main session, none for a subagent
no known price, so not in the cost: claude-next-9 (1 response)
log lines that could not be read: 1
"
    );
    assert_eq!(out.code, Some(0));
    assert_eq!(home.files(), before);
}

#[test]
fn a_machine_without_logs_has_an_empty_report() {
    let (home, checkout) = home();

    let report = spend_json(&home, &checkout, "30");

    assert_eq!(report["responses"], 0);
    assert_eq!(report["by_project"], json!([]));
}

#[test]
fn a_wrong_period_or_argument_is_a_usage_error() {
    let (home, checkout) = home();
    let cases: [&[&str]; 6] = [
        &["--days"],
        &["--days", "0"],
        &["--days", "-3"],
        &["--days", "week"],
        &["--days", "1", "--days", "2"],
        &["shop"],
    ];
    for arguments in cases {
        let out = home
            .babylon([&["spend"], arguments].concat())
            .dev_override(&checkout)
            .run();
        assert_eq!(out.code, Some(2), "{arguments:?}");
        assert_eq!(out.stdout, "", "{arguments:?}");
    }
}

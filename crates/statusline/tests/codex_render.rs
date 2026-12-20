//! The Codex adapter's pure render: a snapshot, the time and the local
//! timezone in, the UI tree Codex lays out in its footer out. Expected trees
//! are written by hand from `docs/statusline.md`.
//!
//! The repository and worktree names come from the git files of the
//! snapshot's working directory. Here a stand-in answers for the fixtures'
//! working directories, which do not exist on this machine; the process
//! test reads real git files.

use std::path::Path;

use jiff::tz::{self, TimeZone};
use serde_json::{Value, json};
use statusline::names::Names;

use statusline::codex;

const FULL: &str = include_str!("fixtures/codex/0.179.0/full.json");
const FIRST_OF_THREAD: &str = include_str!("fixtures/codex/0.179.0/first-of-thread.json");
const LINKED_WORKTREE: &str = include_str!("fixtures/codex/0.179.0/linked-worktree.json");

/// 2026-12-20 06:26:40 UTC, Sunday 14:26:40 in Singapore: 8067 seconds
/// (2h 14m 27s) before the fixtures' five-hour reset time, Sun 16:41 in
/// Singapore, and 594867 (6d 21h 14m 27s) before their seven-day one,
/// Sun 11:41 a week later.
const NOW: i64 = 1_797_748_000;
/// The fixtures' five-hour and seven-day reset times.
const FIVE_HOUR_RESETS_AT: i64 = 1_797_756_067;
const SEVEN_DAY_RESETS_AT: i64 = 1_798_342_867;

/// Singapore, UTC+8 all year.
const SINGAPORE: &TimeZone = &TimeZone::fixed(tz::offset(8));

/// The names a stand-in git layout gives each fixture's working directory.
/// Any other path is in no repository.
fn names_of(path: &Path) -> Names {
    let named = |repository: &str, worktree: Option<&str>| Names {
        repository: Some(repository.to_owned()),
        worktree: worktree.map(str::to_owned),
    };
    match path.to_str() {
        Some("/Users/owner/Projects/capture-folder") => named("capture-remote", None),
        Some("/Users/owner/Projects/wt-folder") => named("capture-remote", Some("wt-name")),
        _ => Names::default(),
    }
}

fn render(snapshot: &str) -> Value {
    codex::tree(snapshot, NOW, SINGAPORE, names_of)
}

/// Text in the terminal's default colour.
fn text(children: Value) -> Value {
    json!({"type": "text", "children": children})
}

/// A value token in the terminal's yellow or red.
fn toned(colour: &str, value: &str) -> Value {
    json!({"type": "text", "props": {"color": colour}, "children": [value]})
}

/// One line: a row that does not wrap, with `│` between its groups.
fn line(groups: Vec<Value>) -> Value {
    let mut children = Vec::new();
    for (index, group) in groups.into_iter().enumerate() {
        if index > 0 {
            children.push(json!("│"));
        }
        children.push(group);
    }
    json!({"type": "row", "props": {"gap": 1, "wrap": "nowrap"}, "children": children})
}

/// Both lines, one above the other.
fn lines(first: Vec<Value>, second: Vec<Value>) -> Value {
    json!({"type": "col", "props": {"gap": 0}, "children": [line(first), line(second)]})
}

/// What a snapshot that cannot be read renders: `—`, then
/// `ctx — │ — │ —`.
fn placeholder() -> Value {
    lines(
        vec![text(json!(["—"]))],
        vec![
            text(json!(["ctx —"])),
            text(json!(["—"])),
            text(json!(["—"])),
        ],
    )
}

/// 2026-12-20 10:30:00 UTC, Sunday 18:30 in Singapore, minutes after the
/// full fixture was captured: 17465 seconds (4h 51m 5s) before its
/// five-hour reset time, Sun 23:21 in Singapore, and 580267 (6d 17h 11m 7s)
/// before its seven-day one, Sun 11:41 a week later.
const AFTER_FULL: i64 = 1_797_762_600;

#[test]
fn a_full_snapshot_shows_every_group_of_both_lines() {
    assert_eq!(
        codex::tree(FULL, AFTER_FULL, SINGAPORE, names_of),
        lines(
            vec![
                text(json!(["GPT-6.3-Astra"])),
                text(json!(["Medium"])),
                text(json!(["capture-remote"])),
            ],
            vec![
                text(json!(["ctx 96%"])),
                text(json!(["99% 4h 51m · Sun 23:21"])),
                text(json!(["84% 6d 17h · Sun 11:41"])),
            ],
        )
    );
}

#[test]
fn a_first_of_thread_snapshot_shows_no_context_and_a_used_up_five_hour_quota_in_red() {
    assert_eq!(
        render(FIRST_OF_THREAD),
        lines(
            vec![
                text(json!(["GPT-6.3-Astra"])),
                text(json!(["Medium"])),
                text(json!(["capture-remote"])),
            ],
            vec![
                text(json!(["ctx —"])),
                text(json!([toned("red", "0%"), " 2h 14m · Sun 16:41"])),
                text(json!(["84% 6d 21h · Sun 11:41"])),
            ],
        )
    );
}

#[test]
fn a_linked_worktree_snapshot_names_the_worktree_after_the_repository() {
    assert_eq!(
        render(LINKED_WORKTREE),
        lines(
            vec![
                text(json!(["GPT-6.3-Astra"])),
                text(json!(["Medium"])),
                text(json!(["capture-remote"])),
                text(json!(["wt-name"])),
            ],
            vec![
                text(json!(["ctx —"])),
                text(json!([toned("red", "0%"), " 2h 14m · Sun 16:41"])),
                text(json!(["84% 6d 21h · Sun 11:41"])),
            ],
        )
    );
}

#[test]
fn malformed_and_empty_snapshots_render_the_placeholder_tree() {
    for snapshot in ["", "not json", "[1, 2]", "null", "{}", "{\"thread\": 3}"] {
        assert_eq!(render(snapshot), placeholder(), "{snapshot:?}");
    }
}

/// The first-of-thread fixture, changed by `edit`.
fn edited(edit: impl FnOnce(&mut Value)) -> String {
    let mut snapshot: Value = serde_json::from_str(FIRST_OF_THREAD).expect("the fixture is JSON");
    edit(&mut snapshot);
    snapshot.to_string()
}

/// The `codex` rate limit entry's window at `key`, `primary_limit` or
/// `secondary_limit`.
fn window<'a>(snapshot: &'a mut Value, key: &str) -> &'a mut Value {
    &mut snapshot["account"]["rate_limits"][0][key]
}

/// Line 1 of both fixtures in the main checkout.
fn first_line() -> Vec<Value> {
    vec![
        text(json!(["GPT-6.3-Astra"])),
        text(json!(["Medium"])),
        text(json!(["capture-remote"])),
    ]
}

#[test]
fn remaining_context_is_100_minus_the_used_percentage_rounded_down() {
    let snapshot = edited(|snapshot| {
        snapshot["thread"]["usage"]["context"] =
            json!({"context_window_size": 272000, "used_tokens": 73984, "used_percentage": 27.2});
        window(snapshot, "primary_limit")["used_percent"] = json!(18.0);
    });

    assert_eq!(
        render(&snapshot),
        lines(
            first_line(),
            vec![
                text(json!(["ctx 72%"])),
                text(json!(["82% 2h 14m · Sun 16:41"])),
                text(json!(["84% 6d 21h · Sun 11:41"])),
            ],
        )
    );
}

#[test]
fn a_value_in_warning_is_yellow_and_one_that_is_critical_is_red() {
    let snapshot = edited(|snapshot| {
        snapshot["thread"]["usage"]["context"] = json!({"used_percentage": 74.5});
        window(snapshot, "primary_limit")["used_percent"] = json!(90.0);
        window(snapshot, "secondary_limit")["used_percent"] = json!(75.0);
    });

    assert_eq!(
        render(&snapshot),
        lines(
            first_line(),
            vec![
                text(json!(["ctx ", toned("yellow", "25%")])),
                text(json!([toned("red", "10%"), " 2h 14m · Sun 16:41"])),
                text(json!([toned("yellow", "25%"), " 6d 21h · Sun 11:41"])),
            ],
        )
    );
}

#[test]
fn a_quota_over_100_percent_used_shows_0_percent_in_red() {
    let snapshot = edited(|snapshot| {
        window(snapshot, "secondary_limit")["used_percent"] = json!(112.5);
    });

    assert_eq!(
        render(&snapshot),
        lines(
            first_line(),
            vec![
                text(json!(["ctx —"])),
                text(json!([toned("red", "0%"), " 2h 14m · Sun 16:41"])),
                text(json!([toned("red", "0%"), " 6d 21h · Sun 11:41"])),
            ],
        )
    );
}

#[test]
fn a_quota_whose_reset_time_has_passed_is_stale() {
    let tree = codex::tree(FIRST_OF_THREAD, FIVE_HOUR_RESETS_AT, SINGAPORE, names_of);

    // 586800 seconds, 6d 19h, before the seven-day reset time.
    assert_eq!(SEVEN_DAY_RESETS_AT - FIVE_HOUR_RESETS_AT, 586_800);
    assert_eq!(
        tree,
        lines(
            first_line(),
            vec![
                text(json!(["ctx —"])),
                text(json!(["—"])),
                text(json!(["84% 6d 19h · Sun 11:41"])),
            ],
        )
    );
}

#[test]
fn quotas_are_told_apart_by_window_length_not_by_position() {
    let snapshot = edited(|snapshot| {
        let entry = &mut snapshot["account"]["rate_limits"][0];
        let primary = entry["primary_limit"].take();
        entry["primary_limit"] = entry["secondary_limit"].take();
        entry["secondary_limit"] = primary;
    });

    assert_eq!(render(&snapshot), render(FIRST_OF_THREAD));
}

#[test]
fn only_the_rate_limit_entry_named_codex_feeds_the_quotas() {
    let other = json!({
        "limit_id": "other",
        "limit_name": null,
        "primary_limit": {"used_percent": 50.0, "window_minutes": 300, "resets_at": 1_797_750_000},
        "secondary_limit": {"used_percent": 50.0, "window_minutes": 10080, "resets_at": 1_797_750_000}
    });
    let before = edited(|snapshot| {
        let entries = snapshot["account"]["rate_limits"]
            .as_array_mut()
            .expect("an array");
        entries.insert(0, other.clone());
    });
    let alone = edited(|snapshot| snapshot["account"]["rate_limits"] = json!([other]));

    assert_eq!(render(&before), render(FIRST_OF_THREAD));
    assert_eq!(
        render(&alone),
        lines(
            first_line(),
            vec![
                text(json!(["ctx —"])),
                text(json!(["—"])),
                text(json!(["—"]))
            ],
        )
    );
}

#[test]
fn control_characters_and_escape_sequences_in_snapshot_strings_are_stripped() {
    let snapshot = edited(|snapshot| {
        snapshot["thread"]["model"]["display_name"] = json!("GPT\u{1b}[31m-6\u{7}");
        snapshot["thread"]["model"]["reasoning_level"] = json!("\u{1b}]0;title\u{7}high\n");
    });

    assert_eq!(
        render(&snapshot)["children"][0],
        line(vec![
            text(json!(["GPT-6"])),
            text(json!(["High"])),
            text(json!(["capture-remote"])),
        ])
    );
}

#[test]
fn strings_longer_than_codex_accepts_render_the_placeholder_tree() {
    // Codex rejects a tree with more than 16 KiB of text, then stops reading.
    let snapshot = edited(|snapshot| {
        snapshot["thread"]["model"]["display_name"] = json!("x".repeat(16 * 1024));
    });

    assert_eq!(render(&snapshot), placeholder());
}

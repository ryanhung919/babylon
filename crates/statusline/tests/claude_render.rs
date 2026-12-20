//! Golden tests of the Claude Code render, `statusline::claude::render`: a
//! payload, a time, a timezone and a width in, two lines out.
//!
//! Every expected line is written by hand from the fixture and the spec
//! (`docs/statusline.md`). Reset times were worked out with `date -r` in the
//! named timezone, never with the code under test.

use jiff::tz::{self, TimeZone};
use statusline::claude::render;

const FULL: &str = include_str!("fixtures/claude-code/2.1.353/full.json");
const FIRST_OF_SESSION: &str = include_str!("fixtures/claude-code/2.1.353/first-of-session.json");
const LINKED_WORKTREE: &str = include_str!("fixtures/claude-code/2.1.353/linked-worktree.json");

/// 2026-12-20 06:26:40 UTC: 2255 seconds before the full fixture's cache
/// expires, 2319 before the linked-worktree fixture's.
const NOW: i64 = 1_797_748_000;
/// Singapore, UTC+8 all year.
const SINGAPORE: &TimeZone = &TimeZone::fixed(tz::offset(8));
/// New York in winter, UTC-5.
const NEW_YORK_WINTER: &TimeZone = &TimeZone::fixed(tz::offset(-5));

#[test]
fn full_payload_renders_both_lines() {
    assert_eq!(
        render(FULL, NOW, SINGAPORE, None),
        "Opus 5.5 │ Medium │ capture-remote\n\
         ctx 89% │ 5h 85% · Sun 16:30 │ 7d 57% · Fri 08:00 │ cache 38m\n"
    );
}

#[test]
fn first_payload_of_a_session_keeps_every_group_of_line_2() {
    assert_eq!(
        render(FIRST_OF_SESSION, NOW, SINGAPORE, None),
        "Opus 5.5 │ Medium │ capture-remote\n\
         ctx — │ 5h — │ 7d — │ cache —\n"
    );
}

#[test]
fn linked_worktree_payload_shows_the_worktree_after_the_repository() {
    assert_eq!(
        render(LINKED_WORKTREE, NOW, SINGAPORE, None),
        "Opus 5.5 │ Medium │ capture-remote │ wt-admin\n\
         ctx 89% │ 5h 85% · Sun 16:30 │ 7d 57% · Fri 08:00 │ cache 39m\n"
    );
}

#[test]
fn reset_times_are_shown_in_the_given_timezone() {
    // In New York the seven-day reset time falls on the evening before.
    assert_eq!(
        render(FULL, NOW, NEW_YORK_WINTER, None),
        "Opus 5.5 │ Medium │ capture-remote\n\
         ctx 89% │ 5h 85% · Sun 03:30 │ 7d 57% · Thu 19:00 │ cache 38m\n"
    );
}

#[test]
fn a_reset_time_after_a_daylight_saving_change_shows_its_own_offset() {
    // New York's rule since 2007: UTC-5, and UTC-4 from the second Sunday
    // of March to the first Sunday of November.
    let new_york = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").expect("a valid POSIX TZ string");
    // Now is Thursday 2027-03-11 19:00 in New York, UTC-5. The seven-day
    // reset time falls after clocks go forward on Sunday 2027-03-14: Monday
    // 20:00 at UTC-4, not the 19:00 that now's offset would give.
    let now = 1_804_809_600;
    let payload =
        r#"{"rate_limits": {"seven_day": {"used_percentage": 43, "resets_at": 1805155200}}}"#;
    assert_eq!(
        render(payload, now, &new_york, None),
        "—\nctx — │ 5h — │ 7d 57% · Mon 20:00 │ cache —\n"
    );
}

/// The two lines a payload that cannot be read renders.
const PLACEHOLDERS: &str = "—\nctx — │ 5h — │ 7d — │ cache —\n";

#[test]
fn empty_input_renders_placeholders() {
    assert_eq!(render("", NOW, SINGAPORE, None), PLACEHOLDERS);
}

#[test]
fn malformed_json_renders_placeholders() {
    assert_eq!(
        render("{\"model\": {\"display_name\": ", NOW, SINGAPORE, None),
        PLACEHOLDERS
    );
}

#[test]
fn json_that_is_not_an_object_renders_placeholders() {
    assert_eq!(render("[1, 2, 3]", NOW, SINGAPORE, None), PLACEHOLDERS);
    assert_eq!(render("\"Opus 5.5\"", NOW, SINGAPORE, None), PLACEHOLDERS);
}

#[test]
fn a_field_of_the_wrong_type_is_absent_and_the_rest_still_render() {
    let payload = r#"{
        "model": "Opus 5.5",
        "effort": {"level": "high"},
        "workspace": {"repo": {"name": "dragunov"}},
        "context_window": {"remaining_percentage": "73"},
        "rate_limits": {"five_hour": {"used_percentage": 38, "resets_at": "soon"}}
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "High │ dragunov\n\
         ctx — │ 5h 62% │ 7d — │ cache —\n"
    );
}

#[test]
fn unknown_fields_are_ignored() {
    let payload = r#"{
        "model": {"display_name": "Opus 5.5", "colour": "red"},
        "something_new": {"nested": [1, 2, 3]},
        "effort": {"level": "high", "budget": 9}
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "Opus 5.5 │ High\n\
         ctx — │ 5h — │ 7d — │ cache —\n"
    );
}

#[test]
fn repository_falls_back_to_the_last_component_of_the_project_directory() {
    let payload = r#"{
        "model": {"display_name": "Opus 5.5"},
        "workspace": {"project_dir": "/Users/owner/Projects/research-engine"}
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "Opus 5.5 │ research-engine\n\
         ctx — │ 5h — │ 7d — │ cache —\n"
    );
}

#[test]
fn repository_name_from_the_payload_wins_over_the_project_directory() {
    let payload = r#"{
        "workspace": {
            "project_dir": "/Users/owner/Projects/folder-name",
            "repo": {"name": "remote-name"}
        }
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "remote-name\nctx — │ 5h — │ 7d — │ cache —\n"
    );
}

#[test]
fn the_main_checkout_shows_no_worktree_segment() {
    // The full fixture was captured in a main checkout.
    let first_line = render(FULL, NOW, SINGAPORE, None);
    assert!(!first_line.contains("wt-admin"));
    assert!(first_line.starts_with("Opus 5.5 │ Medium │ capture-remote\n"));
}

#[test]
fn absent_line_1_segments_are_left_out() {
    let payload = r#"{
        "model": {"display_name": "Opus 5.5"},
        "workspace": {"git_worktree": "research"}
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "Opus 5.5 │ research\nctx — │ 5h — │ 7d — │ cache —\n"
    );
}

#[test]
fn a_known_object_with_no_line_1_segment_shows_a_dash() {
    assert_eq!(render("{}", NOW, SINGAPORE, None), PLACEHOLDERS);
}

#[test]
fn an_absent_reset_time_is_dropped_with_its_dot() {
    let payload = r#"{
        "rate_limits": {
            "five_hour": {"used_percentage": 15},
            "seven_day": {"used_percentage": 43, "resets_at": null}
        }
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "—\nctx — │ 5h 85% │ 7d 57% │ cache —\n"
    );
}

#[test]
fn a_reset_time_without_a_known_quota_is_not_shown() {
    let payload = r#"{"rate_limits": {"five_hour": {"resets_at": 1797755400}}}"#;
    assert_eq!(render(payload, NOW, SINGAPORE, None), PLACEHOLDERS);
}

#[test]
fn percentages_are_remaining_rounded_down_and_never_below_zero() {
    let payload = r#"{
        "context_window": {"remaining_percentage": 73.9},
        "rate_limits": {
            "five_hour": {"used_percentage": 37.2},
            "seven_day": {"used_percentage": 104.5}
        }
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "—\nctx 73% │ 5h 62% │ 7d \u{1b}[31m0%\u{1b}[39m │ cache —\n"
    );
}

#[test]
fn cache_minutes_round_up_to_two_digits() {
    // 61 seconds left is two minutes; one second left is one.
    let at = |seconds_left: i64| {
        format!(
            r#"{{"prompt_cache": {{"expires_at": {}}}}}"#,
            NOW + seconds_left
        )
    };
    assert_eq!(
        render(&at(61), NOW, SINGAPORE, None),
        "—\nctx — │ 5h — │ 7d — │ cache 02m\n"
    );
    assert_eq!(
        render(&at(1), NOW, SINGAPORE, None),
        "—\nctx — │ 5h — │ 7d — │ cache 01m\n"
    );
    assert_eq!(
        render(&at(-30), NOW, SINGAPORE, None),
        "—\nctx — │ 5h — │ 7d — │ cache 00m\n"
    );
}

#[test]
fn escape_sequences_and_control_characters_in_payload_strings_are_stripped() {
    // A colour change, a window title, a cursor movement, a bell, a
    // newline and a carriage return, spread over the line 1 strings.
    let payload = r#"{
        "model": {"display_name": "\u001b[31mOpus\u001b[0m 5.5"},
        "effort": {"level": "\u001b]0;pwned\u0007high"},
        "workspace": {
            "repo": {"name": "drag\u001b[2Aunov\u0007"},
            "git_worktree": "re\nsearch\r\u009b1;1H"
        }
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "Opus 5.5 │ High │ dragunov │ research\n\
         ctx — │ 5h — │ 7d — │ cache —\n"
    );
}

#[test]
fn a_segment_made_only_of_control_characters_is_left_out() {
    let payload = r#"{
        "model": {"display_name": "\u001b[2J"},
        "workspace": {"repo": {"name": "dragunov"}}
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "dragunov\nctx — │ 5h — │ 7d — │ cache —\n"
    );
}

#[test]
fn a_quota_whose_reset_time_has_passed_is_stale() {
    // The five-hour reset time passed a second ago; the seven-day one is
    // still a minute away.
    let payload = format!(
        r#"{{"rate_limits": {{
            "five_hour": {{"used_percentage": 15, "resets_at": {}}},
            "seven_day": {{"used_percentage": 43, "resets_at": {}}}
        }}}}"#,
        NOW - 1,
        NOW + 60
    );
    assert_eq!(
        render(&payload, NOW, SINGAPORE, None),
        "—\nctx — │ 5h — │ 7d 57% · Sun 14:27 │ cache —\n"
    );
}

/// ANSI yellow (warning), ANSI red (critical), and back to the terminal's
/// default foreground after the coloured value.
const YELLOW: &str = "\u{1b}[33m";
const RED: &str = "\u{1b}[31m";
const DEFAULT: &str = "\u{1b}[39m";

#[test]
fn remaining_context_is_a_warning_at_25_percent_and_critical_at_10() {
    let ctx = |remaining: &str| {
        let payload = format!(r#"{{"context_window": {{"remaining_percentage": {remaining}}}}}"#);
        render(&payload, NOW, SINGAPORE, None)
    };
    assert_eq!(ctx("26"), "—\nctx 26% │ 5h — │ 7d — │ cache —\n");
    assert_eq!(
        ctx("25"),
        format!("—\nctx {YELLOW}25%{DEFAULT} │ 5h — │ 7d — │ cache —\n")
    );
    assert_eq!(
        ctx("11"),
        format!("—\nctx {YELLOW}11%{DEFAULT} │ 5h — │ 7d — │ cache —\n")
    );
    assert_eq!(
        ctx("10"),
        format!("—\nctx {RED}10%{DEFAULT} │ 5h — │ 7d — │ cache —\n")
    );
}

#[test]
fn the_tone_follows_the_percentage_shown() {
    // 25.9% is shown as 25%, so it is a warning like any other 25%.
    let ctx = |remaining: &str| {
        let payload = format!(r#"{{"context_window": {{"remaining_percentage": {remaining}}}}}"#);
        render(&payload, NOW, SINGAPORE, None)
    };
    assert_eq!(
        ctx("25.9"),
        format!("—\nctx {YELLOW}25%{DEFAULT} │ 5h — │ 7d — │ cache —\n")
    );
    assert_eq!(
        ctx("10.9"),
        format!("—\nctx {RED}10%{DEFAULT} │ 5h — │ 7d — │ cache —\n")
    );
}

#[test]
fn a_quota_is_a_warning_at_25_percent_remaining_and_critical_at_10() {
    // Both quotas used by the same amount; the five-hour one with its
    // reset time a minute away, Sun 14:27 in Singapore, left uncoloured.
    let quotas = |used: &str| {
        let payload = format!(
            r#"{{"rate_limits": {{
                "five_hour": {{"used_percentage": {used}, "resets_at": {}}},
                "seven_day": {{"used_percentage": {used}}}
            }}}}"#,
            NOW + 60
        );
        render(&payload, NOW, SINGAPORE, None)
    };
    assert_eq!(
        quotas("74"),
        "—\nctx — │ 5h 26% · Sun 14:27 │ 7d 26% │ cache —\n"
    );
    assert_eq!(
        quotas("75"),
        format!(
            "—\nctx — │ 5h {YELLOW}25%{DEFAULT} · Sun 14:27 │ 7d {YELLOW}25%{DEFAULT} │ cache —\n"
        )
    );
    assert_eq!(
        quotas("89"),
        format!(
            "—\nctx — │ 5h {YELLOW}11%{DEFAULT} · Sun 14:27 │ 7d {YELLOW}11%{DEFAULT} │ cache —\n"
        )
    );
    assert_eq!(
        quotas("90"),
        format!("—\nctx — │ 5h {RED}10%{DEFAULT} · Sun 14:27 │ 7d {RED}10%{DEFAULT} │ cache —\n")
    );
}

#[test]
fn a_quota_more_than_100_percent_used_is_critical_at_0() {
    let payload = format!(
        r#"{{"rate_limits": {{"five_hour": {{"used_percentage": 104.5, "resets_at": {}}}}}}}"#,
        NOW + 60
    );
    assert_eq!(
        render(&payload, NOW, SINGAPORE, None),
        format!("—\nctx — │ 5h {RED}0%{DEFAULT} · Sun 14:27 │ 7d — │ cache —\n")
    );
}

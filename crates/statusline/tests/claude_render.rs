//! Golden tests of the Claude Code render, `statusline::claude::render`: a
//! payload, a time, a timezone and a width in, two lines out.
//!
//! Every expected line is written by hand from the fixture and the spec
//! (`docs/statusline.md`). Reset times were worked out with `date -r` in the
//! named timezone, never with the code under test. Narrow terminals are
//! tested in `claude_width.rs`.

mod common;

use common::*;
use jiff::tz::TimeZone;
use statusline::claude::render;

#[test]
fn full_payload_renders_both_lines() {
    assert_eq!(
        render(FULL, NOW, SINGAPORE, None),
        "Opus 5.5 │ Medium │ capture-remote\n\
         ctx 89% │ 85% 2h 3m · Sun 16:30 │ 57% 4d 17h · Fri 08:00 │ cache 38m\n"
    );
}

#[test]
fn first_payload_of_a_session_keeps_every_group_of_line_2() {
    assert_eq!(
        render(FIRST_OF_SESSION, NOW, SINGAPORE, None),
        "Opus 5.5 │ Medium │ capture-remote\n\
         ctx — │ — │ — │ cache —\n"
    );
}

#[test]
fn linked_worktree_payload_shows_the_worktree_after_the_repository() {
    assert_eq!(
        render(LINKED_WORKTREE, NOW, SINGAPORE, None),
        "Opus 5.5 │ Medium │ capture-remote │ wt-admin\n\
         ctx 89% │ 85% 2h 3m · Sun 16:30 │ 57% 4d 17h · Fri 08:00 │ cache 39m\n"
    );
}

#[test]
fn reset_times_are_shown_in_the_given_timezone() {
    // In New York the seven-day reset time falls on the evening before.
    // The time left does not depend on the timezone.
    assert_eq!(
        render(FULL, NOW, NEW_YORK_WINTER, None),
        "Opus 5.5 │ Medium │ capture-remote\n\
         ctx 89% │ 85% 2h 3m · Sun 03:30 │ 57% 4d 17h · Thu 19:00 │ cache 38m\n"
    );
}

#[test]
fn a_reset_time_after_a_daylight_saving_change_shows_its_own_offset() {
    // New York's rule since 2007: UTC-5, and UTC-4 from the second Sunday
    // of March to the first Sunday of November.
    let new_york = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").expect("a valid POSIX TZ string");
    // Now is Thursday 2027-03-11 19:00 in New York, UTC-5. The seven-day
    // reset time falls after clocks go forward on Sunday 2027-03-14: Monday
    // 20:00 at UTC-4, not the 19:00 that now's offset would give. It is
    // exactly four days of seconds away.
    let now = 1_804_809_600;
    let payload =
        r#"{"rate_limits": {"seven_day": {"used_percentage": 43, "resets_at": 1805155200}}}"#;
    assert_eq!(
        render(payload, now, &new_york, None),
        "—\nctx — │ — │ 57% 4d 0h · Mon 20:00 │ cache —\n"
    );
}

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
         ctx — │ 62% │ — │ cache —\n"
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
         ctx — │ — │ — │ cache —\n"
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
         ctx — │ — │ — │ cache —\n"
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
        "remote-name\nctx — │ — │ — │ cache —\n"
    );
}

#[test]
fn an_empty_or_control_only_repository_name_falls_back_to_the_project_directory() {
    for name in ["", "\\u001b[2J\\u0007"] {
        let payload = format!(
            r#"{{
                "workspace": {{
                    "project_dir": "/Users/owner/Projects/folder-name",
                    "repo": {{"name": "{name}"}}
                }}
            }}"#
        );
        assert_eq!(
            render(&payload, NOW, SINGAPORE, None),
            "folder-name\nctx — │ — │ — │ cache —\n",
            "{name}"
        );
    }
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
        "Opus 5.5 │ research\nctx — │ — │ — │ cache —\n"
    );
}

#[test]
fn a_known_object_with_no_line_1_segment_shows_a_dash() {
    assert_eq!(render("{}", NOW, SINGAPORE, None), PLACEHOLDERS);
}

#[test]
fn an_absent_reset_time_drops_the_time_left_and_the_dot() {
    let payload = r#"{
        "rate_limits": {
            "five_hour": {"used_percentage": 15},
            "seven_day": {"used_percentage": 43, "resets_at": null}
        }
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "—\nctx — │ 85% │ 57% │ cache —\n"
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
        format!("—\nctx 73% │ 62% │ {RED}0%{DEFAULT} │ cache —\n")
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
         ctx — │ — │ — │ cache —\n"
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
        "dragunov\nctx — │ — │ — │ cache —\n"
    );
}

#[test]
fn reset_and_expiry_times_in_fractional_epoch_seconds_are_read() {
    // The full fixture's five-hour reset time and cache expiry, each with
    // a fraction of a second, which is dropped.
    let payload = r#"{
        "prompt_cache": {"expires_at": 1797750255.5},
        "rate_limits": {"five_hour": {"used_percentage": 15, "resets_at": 1797755400.9}}
    }"#;
    assert_eq!(
        render(payload, NOW, SINGAPORE, None),
        "—\nctx — │ 85% 2h 3m · Sun 16:30 │ — │ cache 38m\n"
    );
}

#[test]
fn a_quota_whose_reset_time_has_passed_is_stale() {
    // The five-hour reset time passed a second ago; the seven-day one is a
    // minute away, Sun 14:27 in Singapore.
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
        "—\nctx — │ — │ 57% 1m · Sun 14:27 │ cache —\n"
    );
}

#[test]
fn a_quota_is_stale_from_the_second_of_its_reset_time() {
    let payload = format!(
        r#"{{"rate_limits": {{"five_hour": {{"used_percentage": 15, "resets_at": {NOW}}}}}}}"#
    );
    assert_eq!(render(&payload, NOW, SINGAPORE, None), PLACEHOLDERS);
}

/// Renders a payload holding only a remaining context percentage.
fn ctx(remaining: &str) -> String {
    let payload = format!(r#"{{"context_window": {{"remaining_percentage": {remaining}}}}}"#);
    render(&payload, NOW, SINGAPORE, None)
}

#[test]
fn remaining_context_is_a_warning_at_25_percent_and_critical_at_10() {
    assert_eq!(ctx("26"), "—\nctx 26% │ — │ — │ cache —\n");
    assert_eq!(
        ctx("25"),
        format!("—\nctx {YELLOW}25%{DEFAULT} │ — │ — │ cache —\n")
    );
    assert_eq!(
        ctx("11"),
        format!("—\nctx {YELLOW}11%{DEFAULT} │ — │ — │ cache —\n")
    );
    assert_eq!(
        ctx("10"),
        format!("—\nctx {RED}10%{DEFAULT} │ — │ — │ cache —\n")
    );
}

#[test]
fn the_tone_follows_the_percentage_shown() {
    // 25.9% is shown as 25%, so it is a warning like any other 25%.
    assert_eq!(
        ctx("25.9"),
        format!("—\nctx {YELLOW}25%{DEFAULT} │ — │ — │ cache —\n")
    );
    assert_eq!(
        ctx("10.9"),
        format!("—\nctx {RED}10%{DEFAULT} │ — │ — │ cache —\n")
    );
}

/// Renders a payload with one quota, `window` (`five_hour` or
/// `seven_day`), used by `used` percent, its reset time a minute from now:
/// Sun 14:27 in Singapore.
fn quota(window: &str, used: &str) -> String {
    let payload = format!(
        r#"{{"rate_limits": {{"{window}": {{"used_percentage": {used}, "resets_at": {}}}}}}}"#,
        NOW + 60
    );
    render(&payload, NOW, SINGAPORE, None)
}

#[test]
fn the_five_hour_quota_is_a_warning_at_25_percent_and_critical_at_10() {
    // Only the value is coloured, never the time left or reset time.
    assert_eq!(
        quota("five_hour", "74"),
        "—\nctx — │ 26% 1m · Sun 14:27 │ — │ cache —\n"
    );
    assert_eq!(
        quota("five_hour", "75"),
        format!("—\nctx — │ {YELLOW}25%{DEFAULT} 1m · Sun 14:27 │ — │ cache —\n")
    );
    assert_eq!(
        quota("five_hour", "89"),
        format!("—\nctx — │ {YELLOW}11%{DEFAULT} 1m · Sun 14:27 │ — │ cache —\n")
    );
    assert_eq!(
        quota("five_hour", "90"),
        format!("—\nctx — │ {RED}10%{DEFAULT} 1m · Sun 14:27 │ — │ cache —\n")
    );
}

#[test]
fn the_seven_day_quota_is_a_warning_at_25_percent_and_critical_at_10() {
    assert_eq!(
        quota("seven_day", "74"),
        "—\nctx — │ — │ 26% 1m · Sun 14:27 │ cache —\n"
    );
    assert_eq!(
        quota("seven_day", "75"),
        format!("—\nctx — │ — │ {YELLOW}25%{DEFAULT} 1m · Sun 14:27 │ cache —\n")
    );
    assert_eq!(
        quota("seven_day", "89"),
        format!("—\nctx — │ — │ {YELLOW}11%{DEFAULT} 1m · Sun 14:27 │ cache —\n")
    );
    assert_eq!(
        quota("seven_day", "90"),
        format!("—\nctx — │ — │ {RED}10%{DEFAULT} 1m · Sun 14:27 │ cache —\n")
    );
}

#[test]
fn a_quota_more_than_100_percent_used_is_critical_at_0() {
    assert_eq!(
        quota("five_hour", "104.5"),
        format!("—\nctx — │ {RED}0%{DEFAULT} 1m · Sun 14:27 │ — │ cache —\n")
    );
}

/// Line 2 for a five-hour quota with 40% left whose reset time is
/// `seconds_left` from now.
fn time_left(seconds_left: i64) -> String {
    let payload = format!(
        r#"{{"rate_limits": {{"five_hour": {{"used_percentage": 60, "resets_at": {}}}}}}}"#,
        NOW + seconds_left
    );
    let lines = render(&payload, NOW, SINGAPORE, None);
    lines.lines().nth(1).expect("two lines").to_owned()
}

#[test]
fn time_left_is_rounded_down_in_its_two_largest_units() {
    let line = |quota: &str| format!("ctx — │ 40% {quota} │ — │ cache —");
    // Under a minute.
    assert_eq!(time_left(59), line("0m · Sun 14:27"));
    // Minutes.
    assert_eq!(time_left(60), line("1m · Sun 14:27"));
    assert_eq!(time_left(3599), line("59m · Sun 15:26"));
    // Hours and minutes.
    assert_eq!(time_left(3600), line("1h 0m · Sun 15:26"));
    assert_eq!(time_left(3660), line("1h 1m · Sun 15:27"));
    assert_eq!(time_left(86399), line("23h 59m · Mon 14:26"));
    // Days and hours.
    assert_eq!(time_left(86400), line("1d 0h · Mon 14:26"));
    assert_eq!(time_left(90000), line("1d 1h · Mon 15:26"));
}

/// Renders a payload holding only a cache expiry `seconds_left` from now.
fn cache(seconds_left: i64) -> String {
    let payload = format!(
        r#"{{"prompt_cache": {{"expires_at": {}}}}}"#,
        NOW + seconds_left
    );
    render(&payload, NOW, SINGAPORE, None)
}

#[test]
fn cache_is_a_warning_from_10_minutes_and_critical_only_when_expired() {
    // 601 seconds is 11 minutes rounded up; 600 is exactly 10.
    assert_eq!(cache(601), "—\nctx — │ — │ — │ cache 11m\n");
    assert_eq!(
        cache(600),
        format!("—\nctx — │ — │ — │ cache {YELLOW}10m{DEFAULT}\n")
    );
    // 61 seconds is two minutes; one second is one.
    assert_eq!(
        cache(61),
        format!("—\nctx — │ — │ — │ cache {YELLOW}02m{DEFAULT}\n")
    );
    assert_eq!(
        cache(1),
        format!("—\nctx — │ — │ — │ cache {YELLOW}01m{DEFAULT}\n")
    );
    assert_eq!(
        cache(0),
        format!("—\nctx — │ — │ — │ cache {RED}00m{DEFAULT}\n")
    );
    assert_eq!(
        cache(-30),
        format!("—\nctx — │ — │ — │ cache {RED}00m{DEFAULT}\n")
    );
}

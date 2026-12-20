//! Narrow terminals at the Claude Code render: what each line drops, and in
//! which order, when it is wider than the width Claude Code gives
//! (`COLUMNS`). Widths were counted by hand: every character of these lines,
//! `│`, `·` and `—` included, takes one column, and colour escapes take none.

mod common;

use common::*;
use statusline::claude::render;

/// The full fixture's values with both quotas low, so their values are
/// coloured: 18% of the five-hour allowance left and 9% of the seven-day.
fn low_quotas() -> String {
    format!(
        r#"{{
            "model": {{"display_name": "Opus 5.5"}},
            "effort": {{"level": "medium"}},
            "workspace": {{"repo": {{"name": "capture-remote"}}}},
            "context_window": {{"remaining_percentage": 89}},
            "prompt_cache": {{"expires_at": 1797750255}},
            "rate_limits": {{
                "five_hour": {{"used_percentage": 82, "resets_at": {FIVE_HOUR_RESETS_AT}}},
                "seven_day": {{"used_percentage": 91, "resets_at": {SEVEN_DAY_RESETS_AT}}}
            }}
        }}"#
    )
}

/// Line 1 or 2 of the render at `width` columns.
fn line(number: usize, width: Option<usize>) -> String {
    let lines = render(&low_quotas(), NOW, SINGAPORE, width);
    lines.lines().nth(number - 1).expect("two lines").to_owned()
}

/// Line 2 in full, 67 columns:
/// `ctx 89% │ 18% 2h 3m · Sun 16:30 │ 9% 4d 17h · Fri 08:00 │ cache 38m`
fn line_2_full() -> String {
    format!(
        "ctx 89% │ {YELLOW}18%{DEFAULT} 2h 3m · Sun 16:30 │ \
         {RED}9%{DEFAULT} 4d 17h · Fri 08:00 │ cache 38m"
    )
}

#[test]
fn without_a_width_both_lines_render_in_full() {
    assert_eq!(line(1, None), "Opus 5.5 │ Medium │ capture-remote");
    assert_eq!(line(2, None), line_2_full());
}

#[test]
fn line_2_that_fits_is_kept_whole() {
    assert_eq!(line(2, Some(67)), line_2_full());
}

#[test]
fn line_2_drops_the_seven_day_reset_time_first() {
    // 55 columns.
    let expected = format!(
        "ctx 89% │ {YELLOW}18%{DEFAULT} 2h 3m · Sun 16:30 │ {RED}9%{DEFAULT} 4d 17h │ cache 38m"
    );
    assert_eq!(line(2, Some(66)), expected);
    assert_eq!(line(2, Some(55)), expected);
}

#[test]
fn line_2_drops_the_five_hour_reset_time_second() {
    // 43 columns.
    let expected =
        format!("ctx 89% │ {YELLOW}18%{DEFAULT} 2h 3m │ {RED}9%{DEFAULT} 4d 17h │ cache 38m");
    assert_eq!(line(2, Some(54)), expected);
    assert_eq!(line(2, Some(43)), expected);
}

#[test]
fn line_2_drops_the_seven_day_time_left_third() {
    // 36 columns.
    let expected = format!("ctx 89% │ {YELLOW}18%{DEFAULT} 2h 3m │ {RED}9%{DEFAULT} │ cache 38m");
    assert_eq!(line(2, Some(42)), expected);
    assert_eq!(line(2, Some(36)), expected);
}

#[test]
fn line_2_drops_the_five_hour_time_left_fourth() {
    // 30 columns.
    let expected = format!("ctx 89% │ {YELLOW}18%{DEFAULT} │ {RED}9%{DEFAULT} │ cache 38m");
    assert_eq!(line(2, Some(35)), expected);
    assert_eq!(line(2, Some(30)), expected);
}

#[test]
fn line_2_drops_the_cache_group_last() {
    // 18 columns.
    let expected = format!("ctx 89% │ {YELLOW}18%{DEFAULT} │ {RED}9%{DEFAULT}");
    assert_eq!(line(2, Some(29)), expected);
    assert_eq!(line(2, Some(18)), expected);
}

#[test]
fn line_2_keeps_the_quota_values_and_is_not_cut_however_narrow() {
    let expected = format!("ctx 89% │ {YELLOW}18%{DEFAULT} │ {RED}9%{DEFAULT}");
    assert_eq!(line(2, Some(17)), expected);
    assert_eq!(line(2, Some(0)), expected);
}

#[test]
fn line_1_that_fits_is_kept_whole() {
    // 34 columns.
    assert_eq!(line(1, Some(34)), "Opus 5.5 │ Medium │ capture-remote");
}

#[test]
fn line_1_drops_the_effort_first() {
    // 25 columns.
    assert_eq!(line(1, Some(33)), "Opus 5.5 │ capture-remote");
    assert_eq!(line(1, Some(25)), "Opus 5.5 │ capture-remote");
}

#[test]
fn line_1_drops_the_model_second() {
    // 14 columns.
    assert_eq!(line(1, Some(24)), "capture-remote");
    assert_eq!(line(1, Some(14)), "capture-remote");
}

#[test]
fn line_1_is_not_cut_however_narrow() {
    assert_eq!(line(1, Some(13)), "capture-remote");
    assert_eq!(line(1, Some(0)), "capture-remote");
}

#[test]
fn each_line_is_fitted_on_its_own() {
    // At 30 columns line 1 drops only its effort, and line 2 drops both
    // reset times and both times left.
    assert_eq!(
        render(&low_quotas(), NOW, SINGAPORE, Some(30)),
        format!(
            "Opus 5.5 │ capture-remote\n\
             ctx 89% │ {YELLOW}18%{DEFAULT} │ {RED}9%{DEFAULT} │ cache 38m\n"
        )
    );
}

/// Line 1 of a payload whose repository and worktree names hold wide
/// characters, at `width` columns.
fn wide_line_1(width: usize) -> String {
    let payload = r#"{
        "model": {"display_name": "Opus 5.5"},
        "effort": {"level": "medium"},
        "workspace": {"repo": {"name": "東京"}, "git_worktree": "🚀"}
    }"#;
    let lines = render(payload, NOW, SINGAPORE, Some(width));
    lines.lines().next().expect("two lines").to_owned()
}

#[test]
fn wide_characters_take_two_columns() {
    // `東`, `京` and `🚀` each take two columns on screen, so the line in
    // full is 8 + 3 + 6 + 3 + 4 + 3 + 2 = 29 columns, though it holds 25
    // characters.
    assert_eq!(wide_line_1(29), "Opus 5.5 │ Medium │ 東京 │ 🚀");
    // 20 columns without the effort.
    assert_eq!(wide_line_1(28), "Opus 5.5 │ 東京 │ 🚀");
    assert_eq!(wide_line_1(20), "Opus 5.5 │ 東京 │ 🚀");
    // 9 columns without the model.
    assert_eq!(wide_line_1(19), "東京 │ 🚀");
}

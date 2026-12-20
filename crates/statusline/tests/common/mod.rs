//! What the Claude render tests share: the fixtures, the time and timezones
//! they render at, and the colours they expect.
//!
//! A file in a folder of its own under `tests/` is not a test of its own;
//! each test file that needs it says `mod common;`.

// Each test file uses only some of these.
#![allow(dead_code)]

use jiff::tz::{self, TimeZone};

pub const FULL: &str = include_str!("../fixtures/claude-code/2.1.353/full.json");
pub const FIRST_OF_SESSION: &str =
    include_str!("../fixtures/claude-code/2.1.353/first-of-session.json");
pub const LINKED_WORKTREE: &str =
    include_str!("../fixtures/claude-code/2.1.353/linked-worktree.json");

/// 2026-12-20 06:26:40 UTC, Sunday 14:26:40 in Singapore: 2255 seconds
/// before the full fixture's cache expires, 2319 before the
/// linked-worktree fixture's, 7400 (2h 3m 20s) before both fixtures'
/// five-hour reset time and 408800 (4d 17h 33m 20s) before their seven-day
/// one.
pub const NOW: i64 = 1_797_748_000;
/// The fixtures' five-hour reset time: Sun 16:30 in Singapore.
pub const FIVE_HOUR_RESETS_AT: i64 = 1_797_755_400;
/// The fixtures' seven-day reset time: Fri 08:00 in Singapore.
pub const SEVEN_DAY_RESETS_AT: i64 = 1_798_156_800;

/// Singapore, UTC+8 all year.
pub const SINGAPORE: &TimeZone = &TimeZone::fixed(tz::offset(8));
/// New York in winter, UTC-5.
pub const NEW_YORK_WINTER: &TimeZone = &TimeZone::fixed(tz::offset(-5));

/// ANSI yellow (warning), ANSI red (critical), and back to the terminal's
/// default foreground after the coloured value.
pub const YELLOW: &str = "\u{1b}[33m";
pub const RED: &str = "\u{1b}[31m";
pub const DEFAULT: &str = "\u{1b}[39m";

/// The two lines a payload that cannot be read renders.
pub const PLACEHOLDERS: &str = "—\nctx — │ — │ — │ cache —\n";

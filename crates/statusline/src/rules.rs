//! The readout and the shared rules that turn it into the statusline's two
//! lines (ADR 0020). Nothing here knows which provider filled the readout:
//! every provider shows the same lines by these rules.

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// What the statusline shows in place of a value it does not know.
pub const ABSENT: &str = "—";

/// The provider-neutral values one render shows. `None` means the provider
/// did not report the value this time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Readout {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub repository: Option<String>,
    /// Set only inside a linked worktree; the main checkout has none.
    pub worktree: Option<String>,
    /// Remaining context, in percent.
    pub context_remaining: Option<f64>,
    pub five_hour: Quota,
    pub seven_day: Quota,
    pub cache: Cache,
}

/// One usage allowance: how much of it is used, and when it resets.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Quota {
    /// Used capacity, in percent. It can exceed 100.
    pub used_percent: Option<f64>,
    /// When the allowance resets, in seconds since the Unix epoch.
    pub resets_at: Option<i64>,
}

/// What a provider says about its prompt cache.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Cache {
    /// The provider reports a cache but gave no expiry this time: the group
    /// is kept and shows `cache —`.
    #[default]
    Unknown,
    /// The cache goes cold at this time, in seconds since the Unix epoch.
    ExpiresAt(i64),
    /// The provider never reports a cache: the group is not shown at all.
    NotReported,
}

/// The two lines of one render, before an emitter writes them out.
#[derive(Debug, Clone, PartialEq)]
pub struct Lines {
    /// Line 1: model, effort, repository and worktree, absent ones left
    /// out. Never empty: with nothing known it holds [`ABSENT`] alone.
    pub first: Vec<Part>,
    /// Line 2: the `ctx` group, the five-hour and seven-day quota groups and
    /// the `cache` group, in that order.
    pub second: Vec<Group>,
}

/// A piece of a line that a narrow terminal may drop: a segment of line 1,
/// or a quota's time left or reset time.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub text: String,
    /// When this part is dropped from a line that does not fit: every part
    /// of rank 1 goes first, then rank 2, and so on. `None`: never dropped.
    pub drop_rank: Option<u8>,
}

/// How much a value should draw the eye. An emitter decides what each tone
/// looks like in its medium.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tone {
    /// Nothing needs attention, or the value is unknown.
    #[default]
    Default,
    /// Running low.
    Warning,
    /// Nearly out, or already gone.
    Critical,
}

/// One group of line 2, such as `ctx 89%` or `85% 2h 3m · Sun 16:30`.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The label before the value, such as `ctx`. Quotas have none: their
    /// place on the line says which one they are.
    pub label: Option<&'static str>,
    /// The value token, or [`ABSENT`].
    pub value: String,
    /// The value token's tone. Nothing else in a group is ever toned.
    pub tone: Tone,
    /// The time left until a quota's reset time, after the value: `2h 3m`.
    pub time_left: Option<Part>,
    /// A quota's reset time, shown after `·`: `Sun 16:30`.
    pub reset_time: Option<Part>,
    /// When the whole group is dropped, as for [`Part::drop_rank`].
    pub drop_rank: Option<u8>,
}

impl Group {
    fn new(label: Option<&'static str>, (value, tone): (String, Tone)) -> Self {
        Group {
            label,
            value,
            tone,
            time_left: None,
            reset_time: None,
            drop_rank: None,
        }
    }
}

/// The drop order of line 1: effort, then model.
const EFFORT_DROP_RANK: u8 = 1;
const MODEL_DROP_RANK: u8 = 2;

/// The drop order of line 2: the seven-day reset time, the five-hour
/// reset time, the seven-day time left, the five-hour time left, then the cache
/// group. The `ctx` group and the quota values are never dropped.
const SEVEN_DAY_RESET_TIME_DROP_RANK: u8 = 1;
const FIVE_HOUR_RESET_TIME_DROP_RANK: u8 = 2;
const SEVEN_DAY_TIME_LEFT_DROP_RANK: u8 = 3;
const FIVE_HOUR_TIME_LEFT_DROP_RANK: u8 = 4;
const CACHE_DROP_RANK: u8 = 5;

/// Turns a readout into the two lines. `now` is in seconds since the Unix
/// epoch; `timezone` is the local timezone, which reset times are shown in.
pub fn lines(readout: &Readout, now: i64, timezone: &TimeZone) -> Lines {
    Lines {
        first: first_line(readout),
        second: second_line(readout, now, timezone),
    }
}

fn first_line(readout: &Readout) -> Vec<Part> {
    let clean = |value: &Option<String>| value.as_deref().map(strip_controls);
    let segments: Vec<Part> = [
        (clean(&readout.model), Some(MODEL_DROP_RANK)),
        (
            clean(&readout.effort).map(|effort| capitalise_first(&effort)),
            Some(EFFORT_DROP_RANK),
        ),
        (clean(&readout.repository), None),
        (clean(&readout.worktree), None),
    ]
    .into_iter()
    .filter_map(|(text, drop_rank)| {
        Some(Part {
            text: text?,
            drop_rank,
        })
    })
    .filter(|segment| !segment.text.is_empty())
    .collect();
    if segments.is_empty() {
        vec![Part {
            text: ABSENT.to_owned(),
            drop_rank: None,
        }]
    } else {
        segments
    }
}

fn second_line(readout: &Readout, now: i64, timezone: &TimeZone) -> Vec<Group> {
    let mut groups = vec![
        Group::new(Some("ctx"), percent(readout.context_remaining)),
        quota_group(
            readout.five_hour,
            now,
            timezone,
            FIVE_HOUR_TIME_LEFT_DROP_RANK,
            FIVE_HOUR_RESET_TIME_DROP_RANK,
        ),
        quota_group(
            readout.seven_day,
            now,
            timezone,
            SEVEN_DAY_TIME_LEFT_DROP_RANK,
            SEVEN_DAY_RESET_TIME_DROP_RANK,
        ),
    ];
    let cache = match readout.cache {
        Cache::NotReported => None,
        Cache::Unknown => Some((ABSENT.to_owned(), Tone::Default)),
        Cache::ExpiresAt(at) => Some(cache_minutes(at, now)),
    };
    if let Some(cache) = cache {
        groups.push(Group {
            drop_rank: Some(CACHE_DROP_RANK),
            ..Group::new(Some("cache"), cache)
        });
    }
    groups
}

/// A quota shows its remaining capacity, `100 - used`, then the time left
/// until its reset time and the reset time itself, both only alongside a
/// known value
/// and a known reset time. A quota whose reset time has come is stale: the
/// allowance has started again since it was measured, so its value is
/// unknown until new telemetry arrives. The drop ranks are those of its
/// time left and its reset time.
fn quota_group(
    quota: Quota,
    now: i64,
    timezone: &TimeZone,
    time_left_drop_rank: u8,
    reset_time_drop_rank: u8,
) -> Group {
    let unknown = Group::new(None, percent(None));
    if quota.resets_at.is_some_and(|at| at <= now) {
        return unknown;
    }
    // `let ... else` runs the `else` block, which must leave the function,
    // when the pattern does not match.
    let Some(used) = quota.used_percent else {
        return unknown;
    };
    let mut group = Group::new(None, percent(Some(100.0 - used)));
    let Some(at) = quota.resets_at else {
        return group;
    };
    let Some(shown) = reset_time(at, timezone) else {
        return group;
    };
    group.time_left = Some(Part {
        text: time_left(at - now),
        drop_rank: Some(time_left_drop_rank),
    });
    group.reset_time = Some(Part {
        text: shown,
        drop_rank: Some(reset_time_drop_rank),
    });
    group
}

/// Remaining capacity at or below this percentage is a warning.
const PERCENT_WARNING: u64 = 25;
/// Remaining capacity at or below this percentage is critical.
const PERCENT_CRITICAL: u64 = 10;

/// A remaining percentage, rounded down and never below 0 (`89%`), and its
/// tone. The tone follows the percentage shown, so `25.9` remaining is shown
/// as `25%` and toned as 25.
fn percent(remaining: Option<f64>) -> (String, Tone) {
    match remaining {
        Some(remaining) => {
            // `as u64` turns the whole-number float into an integer.
            let shown = remaining.floor().max(0.0) as u64;
            let tone = if shown <= PERCENT_CRITICAL {
                Tone::Critical
            } else if shown <= PERCENT_WARNING {
                Tone::Warning
            } else {
                Tone::Default
            };
            (format!("{shown}%"), tone)
        }
        None => (ABSENT.to_owned(), Tone::Default),
    }
}

/// A cache with this many minutes left, or fewer, is a warning.
const CACHE_WARNING_MINUTES: u64 = 10;

/// Minutes until the cache goes cold, rounded up, two digits: `42m`, `01m`,
/// and `00m` once it has expired. Expired is critical.
fn cache_minutes(expires_at: i64, now: i64) -> (String, Tone) {
    // A negative number of seconds left (already expired) becomes 0.
    let seconds = u64::try_from(expires_at.saturating_sub(now)).unwrap_or(0);
    let minutes = seconds.div_ceil(60);
    let tone = match minutes {
        0 => Tone::Critical,
        1..=CACHE_WARNING_MINUTES => Tone::Warning,
        _ => Tone::Default,
    };
    (format!("{minutes:02}m"), tone)
}

const SECONDS_PER_MINUTE: i64 = 60;
const SECONDS_PER_HOUR: i64 = 60 * SECONDS_PER_MINUTE;
const SECONDS_PER_DAY: i64 = 24 * SECONDS_PER_HOUR;

/// The time left until a reset time, rounded down, in its two largest units
/// without padding: `3d 4h`, `2h 2m`, `42m`, and `0m` under a minute.
fn time_left(seconds: i64) -> String {
    let days = seconds / SECONDS_PER_DAY;
    let hours = seconds % SECONDS_PER_DAY / SECONDS_PER_HOUR;
    let minutes = seconds % SECONDS_PER_HOUR / SECONDS_PER_MINUTE;
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

/// A reset time in local time, as an English three-letter weekday and
/// 24-hour time: `Tue 03:00`. The timezone's offset is the one in force at
/// that moment, so a reset time after a daylight-saving change shows its own
/// local time. `None` for a time too far out to represent.
fn reset_time(at: i64, timezone: &TimeZone) -> Option<String> {
    let at = Timestamp::from_second(at).ok()?;
    // `%a` is always the English weekday abbreviation, whatever the locale.
    Some(timezone.to_datetime(at).strftime("%a %H:%M").to_string())
}

/// `medium` becomes `Medium`. The rest of the word is left as it is.
fn capitalise_first(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Removes control characters and terminal escape sequences, so telemetry
/// cannot move the cursor, change colours or set the window title.
pub fn strip_controls(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // ESC starts a sequence; what follows decides how long it runs.
            '\u{1b}' => match chars.next() {
                Some('[') => skip_control_sequence(&mut chars),
                Some(']' | 'P' | 'X' | '^' | '_') => skip_control_string(&mut chars),
                // A two-character escape, such as ESC c, or ESC at the end.
                _ => {}
            },
            // The one-character forms of the same introducers.
            '\u{9b}' => skip_control_sequence(&mut chars),
            '\u{90}' | '\u{98}' | '\u{9d}' | '\u{9e}' | '\u{9f}' => {
                skip_control_string(&mut chars);
            }
            c if c.is_control() => {}
            c => kept.push(c),
        }
    }
    kept
}

/// Skips the rest of a control sequence such as `ESC [ 3 1 m`: parameters,
/// then one final character from `@` to `~`.
fn skip_control_sequence(chars: &mut impl Iterator<Item = char>) {
    for c in chars.by_ref() {
        if ('\u{40}'..='\u{7e}').contains(&c) {
            break;
        }
    }
}

/// Skips the rest of a control string such as a window title (`ESC ] … BEL`),
/// which ends at BEL, at the string terminator (`ESC \` or its one-character
/// form) or at the end of the text.
fn skip_control_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while let Some(c) = chars.next() {
        match c {
            '\u{7}' | '\u{9c}' => break,
            '\u{1b}' => {
                if chars.peek() == Some(&'\\') {
                    chars.next();
                }
                break;
            }
            _ => {}
        }
    }
}

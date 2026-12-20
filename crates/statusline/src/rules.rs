//! The readout and the shared rules that turn it into the statusline's two
//! lines (ADR 0020). Nothing here knows which provider filled the readout:
//! every provider shows the same lines by these rules.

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
    pub first: Vec<String>,
    /// Line 2: the `ctx`, `5h`, `7d` and `cache` groups, in that order.
    pub second: Vec<Group>,
}

/// One group of line 2, such as `5h 85% · Sun 16:30`.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub label: &'static str,
    /// The value token, or [`ABSENT`].
    pub value: String,
    /// The reset time shown after `·`, if there is one.
    pub reset_time: Option<String>,
}

/// Turns a readout into the two lines. `now` is in seconds since the Unix
/// epoch; `offset_seconds` is the local timezone's offset from UTC, which
/// reset times are shown in.
pub fn lines(readout: &Readout, now: i64, offset_seconds: i32) -> Lines {
    Lines {
        first: first_line(readout),
        second: second_line(readout, now, offset_seconds),
    }
}

fn first_line(readout: &Readout) -> Vec<String> {
    let clean = |value: &Option<String>| value.as_deref().map(strip_controls);
    let segments: Vec<String> = [
        clean(&readout.model),
        clean(&readout.effort).map(|effort| capitalise_first(&effort)),
        clean(&readout.repository),
        clean(&readout.worktree),
    ]
    .into_iter()
    .flatten()
    .filter(|segment| !segment.is_empty())
    .collect();
    if segments.is_empty() {
        vec![ABSENT.to_owned()]
    } else {
        segments
    }
}

fn second_line(readout: &Readout, now: i64, offset_seconds: i32) -> Vec<Group> {
    let mut groups = vec![
        Group {
            label: "ctx",
            value: percent(readout.context_remaining),
            reset_time: None,
        },
        quota_group("5h", readout.five_hour, offset_seconds),
        quota_group("7d", readout.seven_day, offset_seconds),
    ];
    let cache = match readout.cache {
        Cache::NotReported => None,
        Cache::Unknown => Some(ABSENT.to_owned()),
        Cache::ExpiresAt(at) => Some(cache_minutes(at, now)),
    };
    if let Some(value) = cache {
        groups.push(Group {
            label: "cache",
            value,
            reset_time: None,
        });
    }
    groups
}

/// A quota shows its remaining capacity, `100 - used`. Its reset time is
/// shown only alongside a known value.
fn quota_group(label: &'static str, quota: Quota, offset_seconds: i32) -> Group {
    let remaining = quota.used_percent.map(|used| 100.0 - used);
    let reset_time = match remaining {
        Some(_) => quota
            .resets_at
            .and_then(|at| reset_time(at, offset_seconds)),
        None => None,
    };
    Group {
        label,
        value: percent(remaining),
        reset_time,
    }
}

/// A remaining percentage, rounded down and never below 0: `89%`.
fn percent(remaining: Option<f64>) -> String {
    match remaining {
        // `as u64` turns the whole-number float into an integer.
        Some(remaining) => format!("{}%", remaining.floor().max(0.0) as u64),
        None => ABSENT.to_owned(),
    }
}

/// Minutes until the cache goes cold, rounded up, two digits: `42m`, `01m`,
/// and `00m` once it has expired.
fn cache_minutes(expires_at: i64, now: i64) -> String {
    // A negative number of seconds left (already expired) becomes 0.
    let seconds = u64::try_from(expires_at.saturating_sub(now)).unwrap_or(0);
    format!("{:02}m", seconds.div_ceil(60))
}

/// The weekdays, starting from the Unix epoch's own: 1970-01-01 was a
/// Thursday.
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const SECONDS_PER_DAY: i64 = 24 * 60 * 60;

/// A reset time in local time, as an English three-letter weekday and
/// 24-hour time: `Tue 03:00`. `None` for a time too far out to represent.
fn reset_time(at: i64, offset_seconds: i32) -> Option<String> {
    let local = at.checked_add(i64::from(offset_seconds))?;
    // `div_euclid` and `rem_euclid` round towards minus infinity, so times
    // before 1970 still land on the right day and a positive time of day.
    let day = local.div_euclid(SECONDS_PER_DAY);
    let second_of_day = local.rem_euclid(SECONDS_PER_DAY);
    let weekday = WEEKDAYS[day.rem_euclid(7) as usize];
    let hour = second_of_day / 3600;
    let minute = second_of_day % 3600 / 60;
    Some(format!("{weekday} {hour:02}:{minute:02}"))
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

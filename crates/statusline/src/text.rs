//! The text emitter: writes the two lines as terminal text, for any provider
//! that runs a command and shows what it prints (ADR 0020). It decides
//! nothing itself: each tone becomes a colour, and the drop ranks the rules
//! gave say what to leave out when a line is too wide.

use unicode_width::UnicodeWidthStr;

use crate::rules::{Group, Lines, Part, Tone};

/// Separates the groups of a line.
const GROUP_SEPARATOR: &str = " │ ";
/// Separates a quota from its reset time.
const RESET_TIME_SEPARATOR: &str = " · ";

/// ANSI yellow, ANSI red and the default foreground. The terminal's palette
/// decides the actual colours; no hex values are ever written.
const YELLOW: &str = "\u{1b}[33m";
const RED: &str = "\u{1b}[31m";
const DEFAULT_FOREGROUND: &str = "\u{1b}[39m";

/// Writes both lines, each ending in a newline. Only a value token is ever
/// coloured, in the terminal's own yellow or red. `width` is the terminal's
/// width in columns, if known: a line wider than that drops its parts in
/// rank order until it fits or nothing droppable is left. Nothing is cut
/// or wrapped. Without a width both lines are written in full.
pub fn emit(lines: &Lines, width: Option<usize>) -> String {
    let first_ranks = lines.first.iter().map(|segment| segment.drop_rank);
    let first = fit(width, highest(first_ranks), |dropped| {
        first_line(&lines.first, dropped)
    });
    let second_ranks = lines.second.iter().flat_map(|group| {
        [
            group.drop_rank,
            group.time_left.as_ref().and_then(|part| part.drop_rank),
            group.reset_time.as_ref().and_then(|part| part.drop_rank),
        ]
    });
    let second = fit(width, highest(second_ranks), |dropped| {
        second_line(&lines.second, dropped)
    });
    format!("{}\n{}\n", first.text, second.text)
}

/// One line as it will be written, and the columns it takes on screen.
#[derive(Default)]
struct Written {
    text: String,
    columns: usize,
}

impl Written {
    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        // The columns the terminal gives the text: a wide character, such
        // as one in a CJK or emoji name, takes two.
        self.columns += text.width();
    }

    /// A value token in its tone's colour, back to the default foreground
    /// after. The colour escapes take no columns.
    fn push_toned(&mut self, value: &str, tone: Tone) {
        let colour = match tone {
            Tone::Default => None,
            Tone::Warning => Some(YELLOW),
            Tone::Critical => Some(RED),
        };
        match colour {
            Some(colour) => {
                self.text.push_str(colour);
                self.push(value);
                self.text.push_str(DEFAULT_FOREGROUND);
            }
            None => self.push(value),
        }
    }
}

/// The highest drop rank among `ranks`, or 0 if nothing can be dropped.
fn highest(ranks: impl Iterator<Item = Option<u8>>) -> u8 {
    ranks.flatten().max().unwrap_or(0)
}

/// Whether a part of drop rank `rank` is still written once every rank up
/// to `dropped` has gone. `dropped` 0 keeps everything.
fn kept(rank: Option<u8>, dropped: u8) -> bool {
    rank.is_none_or(|rank| rank > dropped)
}

/// Writes a line with nothing dropped, then drops one rank more at a time
/// until it fits in `width` or every droppable part has gone.
fn fit(width: Option<usize>, highest_rank: u8, write: impl Fn(u8) -> Written) -> Written {
    let mut dropped = 0;
    loop {
        let line = write(dropped);
        let fits = width.is_none_or(|width| line.columns <= width);
        if fits || dropped >= highest_rank {
            return line;
        }
        dropped += 1;
    }
}

fn first_line(segments: &[Part], dropped: u8) -> Written {
    let mut line = Written::default();
    let kept_segments = segments
        .iter()
        .filter(|segment| kept(segment.drop_rank, dropped));
    for (index, segment) in kept_segments.enumerate() {
        if index > 0 {
            line.push(GROUP_SEPARATOR);
        }
        line.push(&segment.text);
    }
    line
}

fn second_line(groups: &[Group], dropped: u8) -> Written {
    let mut line = Written::default();
    let kept_groups = groups.iter().filter(|group| kept(group.drop_rank, dropped));
    for (index, group) in kept_groups.enumerate() {
        if index > 0 {
            line.push(GROUP_SEPARATOR);
        }
        if let Some(label) = group.label {
            line.push(label);
            line.push(" ");
        }
        line.push_toned(&group.value, group.tone);
        if let Some(time_left) = &group.time_left
            && kept(time_left.drop_rank, dropped)
        {
            line.push(" ");
            line.push(&time_left.text);
        }
        if let Some(reset_time) = &group.reset_time
            && kept(reset_time.drop_rank, dropped)
        {
            line.push(RESET_TIME_SEPARATOR);
            line.push(&reset_time.text);
        }
    }
    line
}

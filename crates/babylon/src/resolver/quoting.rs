//! Quotes and escapes as a shell reads them: where a quote closes, and what
//! a text is without them. Nothing is expanded: a variable or a substitution
//! stays as it is written.
//!
//! Every text has an answer, and is read once.

use std::borrow::Cow;

/// What ends a word outside quotes: a blank, or a character of an operator
/// (`;`, `&&`, `||`, `|`, `>`, `<`), of a subshell or of a substitution.
pub const SEPARATORS: [char; 12] = [
    ' ', '\t', '\n', '\r', ';', '&', '|', '<', '>', '(', ')', '`',
];

/// Takes the first word of `text`, without its quotes and with its escaped
/// characters as themselves, and leaves what follows it. A word ends at any
/// separator outside quotes, whatever the separator belongs to.
///
/// A quote that is never closed is left out, and what follows it is read as
/// if it were not there.
pub fn next_word<'a>(text: &mut &'a str) -> Option<Cow<'a, str>> {
    *text = text.trim_start_matches(SEPARATORS);
    (!text.is_empty()).then(|| take(text, &SEPARATORS))
}

/// All of `text` as one word, without its quotes.
pub fn unquoted(mut text: &str) -> Cow<'_, str> {
    take(&mut text, &[])
}

/// Where the first `quote` in `text` is that no backslash escapes.
pub fn closing(text: &str, quote: u8) -> Option<usize> {
    let mut escaped = false;
    text.bytes().position(|byte| {
        let closes = byte == quote && !escaped;
        escaped = byte == b'\\' && !escaped;
        closes
    })
}

/// Takes the word `text` starts with, which goes on to the first of
/// `separators` outside quotes, and leaves what follows it.
fn take<'a>(text: &mut &'a str, separators: &[char]) -> Cow<'a, str> {
    let mut word = Cow::Borrowed("");
    loop {
        let special = |c| separators.contains(&c) || matches!(c, '\'' | '"' | '\\');
        let plain = text.find(special).unwrap_or(text.len());
        let (start, rest) = text.split_at(plain);
        add(&mut word, start);
        // The character is one byte long, whichever it is.
        let (mark, after) = match rest.chars().next() {
            Some(mark @ ('\'' | '"' | '\\')) => (mark, &rest[1..]),
            _ => {
                *text = rest;
                return word;
            }
        };
        *text = match mark {
            '\\' => escaped(&mut word, after),
            // The search for a closing quote goes to the end of the text
            // in vain at most once for each kind: a later quote, met as
            // one that opens, would have closed the earlier.
            '\'' => match after.split_once('\'') {
                Some((quoted, after)) => {
                    add(&mut word, quoted);
                    after
                }
                None => after,
            },
            _ => match closing(after, b'"') {
                Some(end) => {
                    unescape(&mut word, &after[..end]);
                    &after[end + 1..]
                }
                None => after,
            },
        };
    }
}

/// Adds `text` to `word`, which stays a slice of the line while it is one.
fn add<'a>(word: &mut Cow<'a, str>, text: &'a str) {
    if word.is_empty() {
        *word = Cow::Borrowed(text);
    } else if !text.is_empty() {
        word.to_mut().push_str(text);
    }
}

/// Adds the character `after` a backslash starts with, and gives what
/// follows it. A line break there joins two lines and is no character.
fn escaped<'a>(word: &mut Cow<'a, str>, after: &'a str) -> &'a str {
    let length = after.chars().next().map_or(0, char::len_utf8);
    let (character, rest) = after.split_at(length);
    if character != "\n" {
        add(word, character);
    }
    rest
}

/// Adds `quoted`, the text between two double quotes, to `word`. A
/// backslash there escapes only `$`, a backtick, `"`, `\` and a line break.
fn unescape<'a>(word: &mut Cow<'a, str>, mut quoted: &'a str) {
    while let Some(at) = quoted.find('\\') {
        let (text, after) = (&quoted[..at], &quoted[at + 1..]);
        add(word, text);
        quoted = if after.starts_with(['$', '`', '"', '\\', '\n']) {
            escaped(word, after)
        } else {
            add(word, "\\");
            after
        };
    }
    add(word, quoted);
}

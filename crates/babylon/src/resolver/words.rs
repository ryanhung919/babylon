//! A command line split into words, as a shell splits it: at blanks and
//! operators, but not inside quotes. It knows nothing of what the words are
//! for, and nothing is expanded: a variable or a substitution stays as it
//! is written.
//!
//! It is total: every input has an answer, a command that is no valid shell
//! too, because a crash in an enforcement hook blocks the agent (ADR 0005).
//! It reads a line once, so its time grows with the line's length and no
//! faster.

use std::borrow::Cow;

/// What ends a word outside quotes: a blank, or a character of an operator
/// (`;`, `&&`, `||`, `|`, `>`, `<`), of a subshell or of a substitution.
const SEPARATORS: [char; 12] = [
    ' ', '\t', '\n', '\r', ';', '&', '|', '<', '>', '(', ')', '`',
];

/// The words of `line`, in order, each without its quotes and with its
/// escaped characters as themselves. Where a word ends at an operator the
/// operator is dropped.
///
/// A quote that is never closed is left out, and what follows it is read as
/// if it were not there: an apostrophe in a comment hides no word after it.
pub fn words(line: &str) -> Words<'_> {
    Words { rest: line }
}

/// The parts of `text` between separators and quotes, which may hold a
/// command of its own: a quoted word such as `'cd ../a && ls'`, or prose.
pub fn parts(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| SEPARATORS.contains(&c) || matches!(c, '\'' | '"'))
        .filter(|part| !part.is_empty())
}

pub struct Words<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Words<'a> {
    type Item = Cow<'a, str>;

    fn next(&mut self) -> Option<Cow<'a, str>> {
        self.rest = self.rest.trim_start_matches(SEPARATORS);
        if self.rest.is_empty() {
            return None;
        }
        let mut word = Cow::Borrowed("");
        loop {
            let special = |c| SEPARATORS.contains(&c) || matches!(c, '\'' | '"' | '\\');
            let plain = self.rest.find(special).unwrap_or(self.rest.len());
            let (text, rest) = self.rest.split_at(plain);
            add(&mut word, text);
            // The character is one byte long, whichever it is.
            let (mark, after) = match rest.chars().next() {
                Some(mark @ ('\'' | '"' | '\\')) => (mark, &rest[1..]),
                _ => {
                    self.rest = rest;
                    return Some(word);
                }
            };
            self.rest = match mark {
                '\\' => escaped(&mut word, after),
                // The search for a closing quote goes to the end of the line
                // in vain at most once for each kind: a later quote, met as
                // one that opens, would have closed the earlier.
                '\'' => match after.split_once('\'') {
                    Some((quoted, after)) => {
                        add(&mut word, quoted);
                        after
                    }
                    None => after,
                },
                _ => match closing(after) {
                    Some(end) => {
                        unescape(&mut word, &after[..end]);
                        &after[end + 1..]
                    }
                    None => after,
                },
            };
        }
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

/// Where the double quote that closes `text` is.
fn closing(text: &str) -> Option<usize> {
    let mut escaped = false;
    text.bytes().position(|byte| {
        let closes = byte == b'"' && !escaped;
        escaped = byte == b'\\' && !escaped;
        closes
    })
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn split(line: &str) -> Vec<String> {
        words(line).map(Cow::into_owned).collect()
    }

    /// Each line with its words, written by hand.
    #[test]
    fn a_line_is_split_as_a_shell_splits_it() {
        let cases: [(&str, &[&str]); 20] = [
            ("", &[]),
            (" \t\n;&|", &[]),
            (
                "git -C ../other status",
                &["git", "-C", "../other", "status"],
            ),
            ("cd ../a&&ls;pwd", &["cd", "../a", "ls", "pwd"]),
            ("a|b||c&d\ne\r\nf", &["a", "b", "c", "d", "e", "f"]),
            ("cat <in >>out 2>&1", &["cat", "in", "out", "2", "1"]),
            ("(cd a) $(b c) `d e`", &["cd", "a", "$", "b", "c", "d", "e"]),
            ("cat 'a b' \"c d\"", &["cat", "a b", "c d"]),
            ("a'b c'\"d;e\"f", &["ab cd;ef"]),
            ("'' \"\" x", &["", "", "x"]),
            (r"a\ b \'c \\ d\;e", &["a b", "'c", r"\", "d;e"]),
            (r"'a\b' 'c\'", &[r"a\b", r"c\"]),
            (r#""a\"b" "\$x\`\\" "c\d""#, &["a\"b", r"$x`\", r"c\d"]),
            ("a\\\nb \"c\\\nd\"", &["ab", "cd"]),
            ("$HOME/x ${A}/b ~/c", &["$HOME/x", "${A}/b", "~/c"]),
            ("# don't\ncd ../a", &["#", "dont", "cd", "../a"]),
            ("say \"hi 'a b'", &["say", "hi", "a b"]),
            ("\"a 'b", &["a", "b"]),
            ("a\\", &["a"]),
            (
                "caf\u{e9}\\\u{1f600}\u{a0}'\u{4e16} \u{754c}'",
                &["caf\u{e9}\u{1f600}\u{a0}\u{4e16} \u{754c}"],
            ),
        ];
        for (line, expected) in cases {
            assert_eq!(split(line), expected, "{line:?}");
        }
    }

    #[test]
    fn the_parts_of_a_quoted_command_or_of_prose_are_found() {
        let found = |text| parts(text).collect::<Vec<_>>();
        assert_eq!(found("cd ../a && ls"), ["cd", "../a", "ls"]);
        assert_eq!(
            found("I don't use `x`; \"it's\" "),
            ["I", "don", "t", "use", "x", "it", "s"]
        );
        assert_eq!(found(" \n'\""), [] as [&str; 0]);
    }

    /// Numbers that look random and are the same on every run
    /// (xorshift64).
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 % end as u64).expect("below end")
        }

        fn text(&mut self, alphabet: &[char], longest: usize) -> String {
            (0..self.below(longest + 1))
                .map(|_| alphabet[self.below(alphabet.len())])
                .collect()
        }
    }

    const ALPHABET: [char; 20] = [
        'a',
        'b',
        '/',
        '.',
        '~',
        '$',
        '=',
        '-',
        '\'',
        '"',
        '\\',
        ' ',
        '\n',
        ';',
        '&',
        '(',
        '`',
        '\0',
        '\u{e9}',
        '\u{1f600}',
    ];

    /// Whatever the line, there is an answer, and it is made of the line's
    /// own characters, in order, with only separators, quotes and
    /// backslashes left out.
    #[test]
    fn any_line_has_an_answer_made_of_its_own_characters() {
        let mut numbers = Numbers(0x2545_f491_4f6c_dd1d);
        let left_out = |c: char| SEPARATORS.contains(&c) || matches!(c, '\'' | '"' | '\\');
        for _ in 0..50_000 {
            let line = numbers.text(&ALPHABET, 24);
            let kept = |text: &str| text.chars().filter(|c| !left_out(*c)).collect::<String>();
            assert_eq!(kept(&split(&line).concat()), kept(&line), "{line:?}");
            assert_eq!(kept(&parts(&line).collect::<String>()), kept(&line));
        }
    }

    /// Any words, each quoted one of the ways a shell takes, come back as
    /// they were, whatever separates them.
    #[test]
    fn words_that_are_quoted_come_back_as_they_were() {
        let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
        for _ in 0..20_000 {
            let expected: Vec<String> = (0..numbers.below(5))
                .map(|_| numbers.text(&ALPHABET, 8))
                .collect();
            let mut line = String::new();
            for word in &expected {
                line.push_str(["  ", ";", " && ", "\n", " | "][numbers.below(5)]);
                match numbers.below(3) {
                    0 => line.push_str(&format!("'{}'", word.replace('\'', r"'\''"))),
                    1 => {
                        let word = word
                            .replace('\\', r"\\")
                            .replace('"', "\\\"")
                            .replace('$', r"\$")
                            .replace('`', r"\`");
                        line.push_str(&format!("\"{word}\""));
                    }
                    // A line break cannot be escaped outside quotes, and an
                    // empty word needs them.
                    _ => {
                        line.push_str("''");
                        for c in word.chars() {
                            match c {
                                '\n' => line.push_str("'\n'"),
                                c => line.extend(['\\', c]),
                            }
                        }
                    }
                }
            }
            assert_eq!(split(&line), expected, "{line:?}");
        }
    }

    /// Lines made to be searched again and again. Read once each,
    /// they take a few seconds in a debug build; time that grew with the
    /// square of the length would be minutes.
    #[test]
    fn a_very_long_line_takes_time_in_proportion_to_its_length() {
        let started = Instant::now();
        for piece in [
            "\"\\", "\\\"", "'", "\"", "\" '", "a\\ ", "\"a", "'\"", "\\", "ab ",
        ] {
            for start in ["", "\"", "'", "\"\\\""] {
                let line = format!("{start}{}", piece.repeat(200_000 / piece.len()));
                assert!(words(&line).count() <= line.len());
                assert!(parts(&line).count() <= line.len());
            }
        }
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}

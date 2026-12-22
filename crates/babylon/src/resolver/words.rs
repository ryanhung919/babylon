//! The words of a command line for target resolution, which is generous
//! (ADR 0010): a word counts wherever the scan of the line finds it, in a
//! comment, a here-document, a substitution or behind a quote that is never
//! closed too. They are bare: nothing says what a word is for.
//!
//! It is total, because a crash in an enforcement hook blocks the agent
//! (ADR 0005), and takes time in proportion to the line's length.

use std::borrow::Cow;

use super::command_scan::{Token, scan};
use super::quoting::{SEPARATORS, next_word};

/// The words of `line`, in order, each without its quotes and with its
/// escaped characters as themselves. Where a word ends at an operator the
/// operator is dropped, and a substitution is split into its own words.
///
/// A quote that is never closed is left out, and what follows it is read as
/// if it were not there.
pub fn words(line: &str) -> impl Iterator<Item = Cow<'_, str>> {
    let mut tokens = scan(line);
    // What is left of a token that is more than one plain word.
    let mut rest = "";
    std::iter::from_fn(move || {
        loop {
            if let Some(word) = next_word(&mut rest) {
                return Some(word);
            }
            match tokens.next()? {
                Token::Word(word) if !word.quoted && !word.expands => {
                    return Some(Cow::Borrowed(word.raw));
                }
                token => rest = token.text(),
            }
        }
    })
}

/// The parts of `text` between separators and quotes, which may hold a
/// command of its own: a quoted word such as `'cd ../a && ls'`, or prose.
pub fn parts(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c| SEPARATORS.contains(&c) || matches!(c, '\'' | '"'))
        .filter(|part| !part.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Numbers;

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

    /// What a quote in a comment or a here-document hides ends with it.
    #[test]
    fn a_quote_in_prose_hides_no_word_after_the_prose() {
        let cases: [(&str, &[&str]); 5] = [
            ("# don't\ncat 'a b'", &["#", "dont", "cat", "a b"]),
            (
                "cat <<X\nit's ../a\nX\ncat 'b c'",
                &["cat", "X", "its", "../a", "cat", "b c"],
            ),
            (
                "say \"$(cat <<'X'\nit's\nX\n)\" 'b c'",
                &["say", "$(cat <<'X'\nit's\nX\n)", "b c"],
            ),
            // Behind what the scan does not read too.
            ("f() { cat ../a; }", &["f", "{", "cat", "../a", "}"]),
            ("cat \"$(ls ../a", &["cat", "$", "ls", "../a"]),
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

    /// Lines made to be searched again and again. Time that grew with the
    /// square of their length would outlast nextest's limit on one test.
    #[test]
    fn a_very_long_line_takes_time_in_proportion_to_its_length() {
        for piece in [
            "\"\\", "\\\"", "'", "\"", "\" '", "a\\ ", "\"a", "'\"", "\\", "ab ",
        ] {
            for start in ["", "\"", "'", "\"\\\""] {
                let line = format!("{start}{}", piece.repeat(100_000 / piece.len()));
                assert!(words(&line).count() <= line.len());
                assert!(parts(&line).count() <= line.len());
            }
        }
    }
}

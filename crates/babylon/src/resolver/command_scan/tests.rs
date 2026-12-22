//! What the scan gives for a line, written by hand, and what holds for any
//! line.

use super::*;
use crate::testing::Numbers;

/// The steps of `line` as text: a command as its words in brackets, `'`
/// before a quoted one and `$` before one that expands; a reserved word
/// between colons; the unknown rest after a `?`.
fn shown(line: &str) -> String {
    let shown: Vec<String> = steps(line)
        .map(|step| match step {
            Step::Command(command) => {
                let words = command.words.iter().map(|word| {
                    let quoted = if word.quoted { "'" } else { "" };
                    let expands = if word.expands { "$" } else { "" };
                    format!("[{quoted}{expands}{}]", word.text())
                });
                words.collect()
            }
            Step::Operator(operator) => match operator {
                Operator::Then => ";",
                Operator::AndOr => "&&",
                Operator::Pipe => "|",
                Operator::Background => "&",
                Operator::Open => "(",
                Operator::Close => ")",
            }
            .to_string(),
            Step::Reserved(word) => format!(":{word}:"),
            Step::Unknown(rest) => format!("?{rest}"),
        })
        .collect();
    shown.join(" ")
}

/// Each line with its steps, written by hand.
fn check(cases: &[(&str, &str)]) {
    for (line, expected) in cases {
        assert_eq!(shown(line), *expected, "{line:?}");
    }
}

#[test]
fn a_line_is_split_into_its_simple_commands() {
    check(&[
        ("", ""),
        (" \t ", ""),
        ("echo hi; npm install", "[echo][hi] ; [npm][install]"),
        ("echo hi npm install", "[echo][hi][npm][install]"),
        ("a&&b||c", "[a] && [b] && [c]"),
        ("a|b|&c", "[a] | [b] | [c]"),
        ("a & b", "[a] & [b]"),
        ("a\nb\n", "[a] ; [b] ;"),
        // A line break after a joining operator ends nothing, and an
        // escaped one is a blank.
        ("a &&\n\n b |\nc", "[a] && [b] | [c]"),
        ("a \\\n  b \\\n&& c", "[a][b] && [c]"),
    ]);
}

#[test]
fn a_word_says_whether_it_is_quoted_and_whether_it_expands() {
    check(&[
        ("a 'b c' \"d\" e'f' \\g ''", "[a]['b c]['d]['ef]['g][']"),
        ("$a \"$b\" '$c' \\$d \"\\$e\"", "[$$a]['$$b]['$c]['$d]['$e]"),
        (
            "${a:-b c}/d \"${e:-\"f g\"}\"",
            "[$${a:-b c}/d]['$${e:-f g}]",
        ),
        ("a#b *.rs ~/c x=1", "[a#b][*.rs][~/c][x=1]"),
        // The quote in `$'…'` can be escaped.
        ("a $'b\\'; c' d", "[a]['$$b\\; c][d]"),
    ]);
}

#[test]
fn a_comment_holds_no_word_of_a_command() {
    check(&[
        ("# npm install", ""),
        ("a # npm; npm install\nb", "[a] ; [b]"),
        ("a;# it's \"\nb", "[a] ; ; [b]"),
        ("a |# npm\nb", "[a] | [b]"),
        ("a \\# b '# c' d# e", "[a]['#][b]['# c][d#][e]"),
    ]);
}

/// The command an unreadable part is in is unknown with it, and so is
/// everything after; the commands before it are not.
#[test]
fn what_cannot_be_read_confidently_is_unknown() {
    check(&[
        ("npm install don't", "?npm install don't"),
        ("a; b \"c; d", "[a] ; ?b \"c; d"),
        ("a; >x b $'c\\'", "[a] ; ?b $'c\\'"),
        ("a $(b; c", "?a $(b; c"),
        ("a `b; c", "?a `b; c"),
        ("a ${b; c", "?a ${b; c"),
        ("a <(b; c", "?a <(b; c"),
        ("a \\", "?a \\"),
        ("(a; b", "( [a] ; ?b"),
        ("(a;", "( [a] ; ?"),
        ("a) b", "?a) b"),
        ("npm|yarn) a", "[npm] | ?yarn) a"),
        // Forms with a grammar of their own.
        (
            "a; case $x in npm|yarn) b;; esac",
            "[a] ; ?case $x in npm|yarn) b;; esac",
        ),
        (
            "if case x in x) a;; esac; then b; fi",
            ":if: ?case x in x) a;; esac; then b; fi",
        ),
        ("a;; npm) b", "?a;; npm) b"),
        ("yarn() { npm install; }", "?yarn() { npm install; }"),
        ("yarn () { npm install; }", "?yarn () { npm install; }"),
        (
            "function yarn { npm install; }",
            "?function yarn { npm install; }",
        ),
        ("x=(npm install); a", "?x=(npm install); a"),
        ("[[ $x =~ (npm|yarn) ]]", "?[[ $x =~ (npm|yarn) ]]"),
        ("((npm > 1)); a", "?((npm > 1)); a"),
        ("ls !(npm|yarn)", "?ls !(npm|yarn)"),
        // Where a substitution or a here-document ends is not sure.
        (
            "a $(case x in x) b;; npm) c;; esac)",
            "?a $(case x in x) b;; npm) c;; esac)",
        ),
        ("a \"${b%'\"'}\"; c \"d\"", "?a \"${b%'\"'}\"; c \"d\""),
        ("a $((1 << 2)); b", "?a $((1 << 2)); b"),
        ("a $(b <<X)\nX\n", "?a $(b <<X)\nX\n"),
        ("a << ; b", "?a << ; b"),
        ("a <<$X\nb\n$X", "?a <<$X\nb\n$X"),
    ]);
}

#[test]
fn a_redirection_is_no_word_of_the_command() {
    check(&[
        (">log 2>&1 npm install", "[npm][install]"),
        ("a <in >>out 2>/dev/null b >&2", "[a][b]"),
        ("a &>log b &>>log >| c d <> e", "[a][b][d]"),
        ("a <<<'b c' d <<< e", "[a][d]"),
        ("a 2 >b 3>c x4>d", "[a][2][x4]"),
        ("a & >b c", "[a] & [c]"),
        ("a > ; b", "[a] ; [b]"),
    ]);
}

#[test]
fn a_substitution_stays_inside_its_word() {
    check(&[
        ("a $(npm install) b", "[a][$$(npm install)][b]"),
        (
            "$(npm bin)/x; `npm bin`/y",
            "[$$(npm bin)/x] ; [$`npm bin`/y]",
        ),
        ("diff <(npm ls) >(b; c)", "[diff][$<(npm ls)][$>(b; c)]"),
        // What would close it does not where it is quoted, nested, in a
        // comment or in a here-document.
        (
            "a $(b ')' \")\" \\) (c; (d))) e",
            "[a][$$(b ) ) ) (c; (d)))][e]",
        ),
        (
            "a \"$(b \"c d\" \"$(e \"f\")\")\" g",
            "[a]['$$(b c d $(e f))][g]",
        ),
        ("a $(b # )\n c) d", "[a][$$(b # )\n c)][d]"),
        ("a $(b <<X\n)\nX\n) d", "[a][$$(b <<X\n)\nX\n)][d]"),
        ("a $(( (1 + 2) * 3 )) d", "[a][$$(( (1 + 2) * 3 ))][d]"),
        ("a \"`b \\\"c`\" d", "[a]['$`b \"c`][d]"),
        ("a $(in this case\\) b) c", "?a $(in this case\\) b) c"),
    ]);
}

#[test]
fn a_here_document_holds_no_word_of_a_command() {
    check(&[
        ("a <<X b; c\nnpm install 'x\nX\nd", "[a][b] ; [c] ; [d]"),
        ("a <<'X Y' |\nnpm $(\nX Y\nb", "[a] | [b]"),
        ("a <<-X\n\tnpm\n\t\tX\nb", "[a] ; [b]"),
        ("a <<X <<\"Y\"\nX \n Y\nX\nnpm\nY\nb", "[a] ; [b]"),
        // An indented delimiter, one with more after it and one that a
        // backslash joins to the line before it end nothing.
        ("a <<X\n X\nXX\nX;\nb\\\nX\nnpm\nX\nc", "[a] ; [c]"),
        ("a <<\\X\nb\\\nX\nc", "[a] ; [c]"),
        // The body goes on to the end when nothing ends it.
        ("a <<X\nnpm install", "[a] ;"),
        ("a <<X", "[a]"),
        ("(a <<X)\nnpm\nX\nb", "( [a] ) ; [b]"),
    ]);
}

/// What a reader needs to follow a `cd`: which commands run in a shell
/// of their own.
#[test]
fn a_subshell_a_pipeline_and_a_background_list_differ_from_a_sequence() {
    check(&[
        ("cd a && b", "[cd][a] && [b]"),
        ("(cd a && b); c", "( [cd][a] && [b] ) ; [c]"),
        ("(cd a) | (b; (c))", "( [cd][a] ) | ( [b] ; ( [c] ) )"),
        ("cd a | b; c", "[cd][a] | [b] ; [c]"),
        ("cd a && b & c", "[cd][a] && [b] & [c]"),
        ("(cd a)\nb", "( [cd][a] ) ; [b]"),
    ]);
}

#[test]
fn a_command_starts_after_a_reserved_word_and_only_there() {
    check(&[
        (
            "if ! a; then b; else (c); fi",
            ":if: :!: [a] ; :then: [b] ; :else: ( [c] ) ; :fi:",
        ),
        ("{ cd a; b; } | c", ":{: [cd][a] ; [b] ; :}: | [c]"),
        // `for` starts a list of words, not a command.
        (
            "for npm in a b; do npm $npm; done >log",
            "[for][npm][in][a][b] ; :do: [npm][$$npm] ; :done:",
        ),
        (
            "echo if do case function { }",
            "[echo][if][do][case][function][{][}]",
        ),
        ("'if' a; x=1 do", "['if][a] ; [x=1][do]"),
    ]);
}

/// The raw text of an argument is there to be read as written, with the
/// here-document that sits in it.
#[test]
fn a_word_is_a_slice_of_the_line() {
    let message = "\"$(cat <<'EOF'\nfix: it's a \"b\" (c\n\nCo-Authored-By: D\nEOF\n)\"";
    let line = format!("cd a && git commit -m {message} && npm i");
    let found: Vec<Step> = steps(&line).collect();
    let Step::Command(commit) = &found[2] else {
        panic!("{found:?}");
    };
    let raw: Vec<&str> = commit.words.iter().map(|word| word.raw).collect();
    assert_eq!(raw, ["git", "commit", "-m", message]);
    assert!(line.as_bytes().as_ptr_range().contains(&raw[3].as_ptr()));
    assert_eq!(found.len(), 5, "{found:?}");
}

#[test]
fn the_script_given_to_a_shell_is_known_as_one() {
    let script = |line| match steps(line).next() {
        Some(Step::Command(command)) => command.script().map(|word| word.raw.to_string()),
        step => panic!("{step:?}"),
    };
    for (line, expected) in [
        ("sh -c 'npm install' x", Some("'npm install'")),
        ("/bin/bash -o pipefail -lc \"a; b\"", Some("\"a; b\"")),
        ("bash --norc -c a", Some("a")),
        ("bash -c", None),
        ("bash script.sh", None),
        ("ssh -c 'a'", None),
    ] {
        assert_eq!(script(line).as_deref(), expected, "{line:?}");
    }
}

/// Every part a generous reader looks inside is marked as what it is.
#[test]
fn a_token_says_what_it_is() {
    let line = "a <<X 2>b # c\nd\nX\nif e 'f";
    let found: Vec<(&str, &str)> = scan(line)
        .map(|token| {
            let kind = match &token {
                Token::Word(_) => "word",
                Token::Redirection(_) => "redirection",
                Token::Reserved(_) => "reserved",
                Token::Operator(_) => "operator",
                Token::Comment(_) => "comment",
                Token::HereDocument(_) => "here-document",
                Token::Unknown(_) => "unknown",
            };
            (kind, token.text())
        })
        .collect();
    assert_eq!(
        found,
        [
            ("word", "a"),
            ("redirection", "X"),
            ("redirection", "2"),
            ("redirection", "b"),
            ("comment", "# c"),
            ("operator", ""),
            ("here-document", "d\n"),
            ("reserved", "if"),
            ("word", "e"),
            ("unknown", "'f"),
        ]
    );
}

/// Pieces of a line that change how what follows them is read.
const PIECES: [&str; 36] = [
    "a",
    "b ",
    " ",
    "\n",
    "'",
    "\"",
    "\\",
    "`",
    "$",
    "$(",
    "${",
    "$'",
    "$((",
    "(",
    ")",
    "}",
    "{ ",
    "((",
    ";",
    ";;",
    "&",
    "|",
    "<",
    ">",
    "<(",
    "<<",
    "<<a",
    "<<-'b'",
    "\na\n",
    "#",
    " #",
    "case ",
    "do ",
    "2",
    "\0",
    "\u{1f600}",
];

/// Whatever the line, it has an answer, whose texts are slices of the
/// line in order, and nothing is left out between them but blanks and
/// the marks of operators, redirections and here-documents' ends.
#[test]
fn any_line_has_an_answer_that_leaves_out_no_word() {
    let mut numbers = Numbers(0x1f83_d9ab_fb41_bd6b);
    for _ in 0..50_000 {
        let line: String = (0..numbers.below(14))
            .map(|_| PIECES[numbers.below(PIECES.len())])
            .collect();
        let mut at = 0;
        let mut unknown = false;
        for token in scan(&line) {
            assert!(!unknown, "something follows the unknown rest: {line:?}");
            unknown = matches!(token, Token::Unknown(_));
            let text = token.text();
            if matches!(token, Token::Operator(_)) {
                continue;
            }
            let start = text.as_ptr() as usize - line.as_ptr() as usize;
            let between = line.get(at..start).expect("in order");
            let marks = " \n;&|<>()\\-ab";
            assert!(
                between.chars().all(|c| marks.contains(c)),
                "{line:?}: {between:?}"
            );
            at = start + text.len();
        }
        for step in steps(&line) {
            if let Step::Command(command) = step {
                assert!(!command.words.is_empty(), "{line:?}");
                command.script();
            }
        }
    }
}

/// Any words, each quoted, are the words of one command, whatever they
/// hold.
#[test]
fn words_that_are_quoted_are_one_command() {
    let mut numbers = Numbers(0x5be0_cd19_137e_2179);
    for _ in 0..20_000 {
        let expected: Vec<String> = (0..=numbers.below(4))
            .map(|_| {
                (0..numbers.below(6))
                    .map(|_| PIECES[numbers.below(PIECES.len())])
                    .collect()
            })
            .collect();
        let quoted: Vec<String> = expected
            .iter()
            .map(|word| match numbers.below(2) {
                0 => format!("'{}'", word.replace('\'', r"'\''")),
                _ => {
                    let word = word
                        .replace('\\', r"\\")
                        .replace('"', "\\\"")
                        .replace('$', r"\$")
                        .replace('`', r"\`");
                    format!("\"{word}\"")
                }
            })
            .collect();
        let line = format!("{}; b", quoted.join(" "));
        let found: Vec<Step> = steps(&line).collect();
        let [
            Step::Command(command),
            Step::Operator(Operator::Then),
            Step::Command(_),
        ] = &found[..]
        else {
            panic!("{line:?}: {found:?}");
        };
        let words: Vec<_> = command.words.iter().map(Word::text).collect();
        assert_eq!(words, expected, "{line:?}");
        assert!(
            command
                .words
                .iter()
                .all(|word| word.quoted && !word.expands)
        );
    }
}

/// Lines made to be searched again and again, or nested without end.
/// Time that grew with the square of their length would outlast
/// nextest's limit on one test, and recursion would overflow the stack.
#[test]
fn a_very_long_or_deep_line_takes_time_in_proportion_to_its_length() {
    for piece in [
        "\"$(", "$(", "${", "\"${", "$((", "<(", "( ", "`", "'", "$'", "<<a ", "<<a\n", "<<\"$(",
        "$(<<a\n", "$(<<a;", "a|", "do ", "\n", "#", ")", "\\\n",
    ] {
        for start in ["", "\"", "\"$("] {
            let line = format!("{start}{}", piece.repeat(400_000 / piece.len()));
            assert!(steps(&line).count() <= line.len());
        }
    }
    let depth = 100_000;
    let line = format!("a {}b{}; c", "\"$(".repeat(depth), ")\"".repeat(depth));
    assert_eq!(steps(&line).count(), 3);
}

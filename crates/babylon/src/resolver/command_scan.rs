//! The one scan of a shell command line, which every reader of commands
//! shares.
//!
//! [`scan`] splits a line into its tokens and says what each one is, so
//! that two readers with opposite biases can use it. Target resolution is
//! generous and takes the words of every token (`words.rs`). Command policy
//! is strict and takes the simple commands, from [`steps`], which leaves out
//! whatever is not surely a word of a command that runs.
//!
//! What the scan does not read:
//!
//! - It expands and evaluates nothing. A substitution stays inside its word,
//!   and the contents of a string given to `sh -c` inside its own
//!   ([`Command::script`]).
//! - It stops at the first thing it cannot read confidently, and gives the
//!   rest of the line as unknown: a quote, substitution or subshell that is
//!   never closed, a `case`, a function, an array, a pattern in parentheses
//!   outside `[[ … ]]`. Many of these are good shell, but one misread end
//!   would make text look like commands.
//!
//! It is total: every input has an answer, because a crash in an enforcement
//! hook blocks the agent (ADR 0005). Nesting is counted on a list, never by
//! recursion, so no depth is too much. It reads forward only and gives up
//! for good where it fails, so its time grows with the line's length and no
//! faster.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::mem;

use super::quoting::{closing, unquoted};

/// The words a shell takes as its own where a command may start, and after
/// which a command may start again.
const RESERVED: [&str; 12] = [
    "!", "{", "}", "if", "then", "elif", "else", "fi", "while", "until", "do", "done",
];

/// The word that times the pipeline after it. A shell takes it as its own
/// too, so what follows it may be a `{ … }` or a `[[ … ]]`.
const TIME: &str = "time";

/// The words that start a form with a grammar of its own, which the scan
/// does not read.
const UNREAD: [&str; 2] = ["case", "function"];

/// The shells whose `-c` argument is a command line itself.
const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];

/// The tokens of `line`, in order. Only blanks, line breaks that end no
/// command, and the marks of a redirection are left out.
pub fn scan(line: &str) -> Scan<'_> {
    Scan {
        line,
        at: 0,
        place: Place::Start,
        redirects: false,
        subshells: 0,
        here_documents: VecDeque::new(),
        bodies_next: false,
    }
}

/// The simple commands of `line`, in order, and what stands between them.
pub fn steps(line: &str) -> Steps<'_> {
    Steps {
        scan: scan(line),
        after: None,
        may_write: false,
    }
}

pub enum Token<'a> {
    /// A word of a simple command.
    Word(Word<'a>),
    /// A word of a `[[ … ]]` with characters that end a word anywhere else:
    /// a pattern such as `^(a|b)$`.
    Pattern(Word<'a>),
    /// A word of a redirection: the file, the delimiter of a here-document,
    /// or the number of what is redirected.
    Redirection(&'a str),
    Reserved(&'a str),
    Operator(Operator),
    /// From its `#` to the end of its line.
    Comment(&'a str),
    /// The body of a here-document, without the line that ends it.
    HereDocument(&'a str),
    /// The rest of the line, from the first thing that cannot be read
    /// confidently. Always the last token.
    Unknown(&'a str),
}

impl<'a> Token<'a> {
    /// The token as it is written; empty for an operator.
    pub fn text(&self) -> &'a str {
        match self {
            Token::Word(word) | Token::Pattern(word) => word.raw,
            Token::Operator(_) => "",
            Token::Redirection(text)
            | Token::Reserved(text)
            | Token::Comment(text)
            | Token::HereDocument(text)
            | Token::Unknown(text) => text,
        }
    }
}

/// One word, as a shell delimits it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Word<'a> {
    /// The word as it is written: a slice of the line, with its quotes, and
    /// with any substitution or here-document that sits in it.
    pub raw: &'a str,
    /// Whether any of it is in quotes or escaped.
    pub quoted: bool,
    /// Whether the shell replaces part of it: a variable or a substitution.
    /// Then [`Word::text`] is not what the command gets. A pattern (`*.rs`,
    /// `{a,b}`) and a leading `~` do not count.
    pub expands: bool,
}

impl<'a> Word<'a> {
    /// The word without its quotes, and with nothing expanded.
    pub fn text(&self) -> Cow<'a, str> {
        unquoted(self.raw)
    }
}

/// What stands between simple commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    /// `;`, or a line break that ends a command.
    Then,
    /// `&&`.
    And,
    /// `||`.
    Or,
    /// `|` or `|&`. Every command of a pipeline runs in a shell of its own,
    /// but zsh runs the last one in the current shell.
    Pipe,
    /// `&`. The list it ends runs in a shell of its own. A `{ … }`, `if` or
    /// loop is in that list whole: `{ cd a; } & b` moves nothing, though its
    /// last `Then` is inside the braces. Of a list joined by `&&` or `||`,
    /// zsh runs all but the last pipeline in the current shell.
    Background,
    /// `(`, which starts a subshell.
    Open,
    /// `)`, which ends the subshell of the last `Open`.
    Close,
}

/// A part of a line as [`steps`] gives it.
#[derive(Debug, PartialEq, Eq)]
pub enum Step<'a> {
    Command(Command<'a>),
    Operator(Operator),
    /// A word of the shell's own, such as `if`, `do` or `{`. What stands
    /// between two of them may run many times or not at all. `time` is one
    /// as well, and the `-p` after it.
    Reserved(&'a str),
    /// The rest of the line, from the first word of the command in which
    /// something cannot be read confidently. Always the last step.
    Unknown(&'a str),
}

/// A simple command: its words in order, at least one, without its
/// redirections. The first is the command word, unless it is an assignment.
///
/// A `[[ … ]]` is one command, whose words are `[[`, `]]` and every word
/// between them. The operators between them are left out.
#[derive(Debug, PartialEq, Eq)]
pub struct Command<'a> {
    pub words: Vec<Word<'a>>,
}

impl<'a> Command<'a> {
    /// The word that holds a command line of its own: the argument after
    /// `-c`, or after options that include it such as `-lc`, when the
    /// command is a shell.
    pub fn script(&self) -> Option<Word<'a>> {
        let (program, arguments) = self.words.split_first()?;
        let program = program.text();
        if !is_shell(&program) {
            return None;
        }
        let option = arguments
            .iter()
            .position(|word| announces_script(&word.text()))?;
        arguments.get(option + 1).copied()
    }
}

/// Whether the command word `program` is a shell.
pub fn is_shell(program: &str) -> bool {
    program
        .rsplit('/')
        .next()
        .is_some_and(|name| SHELLS.contains(&name))
}

/// Whether the argument after `argument`, an argument of a shell, is a
/// command line: `-c`, or options that include it such as `-lc`.
pub fn announces_script(argument: &str) -> bool {
    argument.starts_with('-') && !argument.starts_with("--") && argument.contains('c')
}

pub struct Steps<'a> {
    scan: Scan<'a>,
    /// The operator that ended the last command, not given yet.
    after: Option<Operator>,
    /// Whether a redirection was read that may write a file.
    may_write: bool,
}

impl Steps<'_> {
    /// Whether a redirection since the last time this was asked may write a
    /// file: its target is neither a descriptor (`2>&1`) nor `/dev/null`.
    pub fn may_have_written(&mut self) -> bool {
        mem::take(&mut self.may_write)
    }
}

impl<'a> Iterator for Steps<'a> {
    type Item = Step<'a>;

    fn next(&mut self) -> Option<Step<'a>> {
        if let Some(operator) = self.after.take() {
            return Some(Step::Operator(operator));
        }
        let mut words = Vec::new();
        let mut start = None;
        loop {
            match self.scan.next() {
                Some(Token::Word(word) | Token::Pattern(word)) => {
                    start.get_or_insert(self.scan.at - word.raw.len());
                    words.push(word);
                }
                Some(Token::Redirection(target)) => {
                    let is_descriptor = target.bytes().all(|b| b.is_ascii_digit() || b == b'-');
                    self.may_write |= !is_descriptor && target != "/dev/null";
                }
                Some(Token::Comment(_) | Token::HereDocument(_)) => {}
                Some(Token::Operator(operator)) if words.is_empty() => {
                    return Some(Step::Operator(operator));
                }
                Some(Token::Operator(operator)) => {
                    self.after = Some(operator);
                    return Some(Step::Command(Command { words }));
                }
                // Only where a command may start, so there are no words.
                Some(Token::Reserved(word)) => return Some(Step::Reserved(word)),
                Some(Token::Unknown(rest)) => {
                    let line = self.scan.line;
                    let start = start.unwrap_or(line.len() - rest.len());
                    return Some(Step::Unknown(&line[start..]));
                }
                None if words.is_empty() => return None,
                None => return Some(Step::Command(Command { words })),
            }
        }
    }
}

/// Where in a command the scan is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Where a command may start.
    Start,
    /// The same after `|`, `&&` or `||`, where a line break ends nothing.
    Joined,
    /// The same after `time`, where its `-p` may stand first.
    Timed,
    /// After the first word of a command.
    Arguments,
    /// Between `[[` and its `]]`.
    Test {
        /// How many parentheses that group conditions are open.
        groups: usize,
        /// Whether the last word compares with a pattern, so that a
        /// parenthesis starts one.
        compares: bool,
    },
}

pub struct Scan<'a> {
    line: &'a str,
    /// Always at the start of a character.
    at: usize,
    place: Place,
    /// Whether the next word belongs to a redirection.
    redirects: bool,
    /// How many subshells are open.
    subshells: usize,
    /// The here-documents whose bodies are still to come.
    here_documents: VecDeque<HereDocument<'a>>,
    /// Whether their bodies start here.
    bodies_next: bool,
}

/// The line cannot be read confidently from this position on.
struct Unreadable(usize);

impl<'a> Iterator for Scan<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        self.token().unwrap_or_else(|Unreadable(from)| {
            let line = self.line;
            *self = Scan {
                at: line.len(),
                ..scan(line)
            };
            Some(Token::Unknown(&line[from..]))
        })
    }
}

impl<'a> Scan<'a> {
    fn token(&mut self) -> Result<Option<Token<'a>>, Unreadable> {
        loop {
            if self.bodies_next {
                if let Some(here_document) = self.here_documents.pop_front() {
                    let start = self.at;
                    let (end, after) = here_document.body(self.line, start);
                    self.at = after;
                    return Ok(Some(Token::HereDocument(&self.line[start..end])));
                }
                self.bodies_next = false;
            }
            let start = self.at;
            let rest = &self.line.as_bytes()[start..];
            match rest {
                [] if self.subshells > 0 || matches!(self.place, Place::Test { .. }) => {
                    return Err(Unreadable(start));
                }
                [] => return Ok(None),
                [b' ' | b'\t' | b'\r', ..] => {
                    self.at += 1;
                    continue;
                }
                [b'\\', b'\n', ..] => {
                    self.at += 2;
                    continue;
                }
                [b'#', ..] => {
                    self.at = line_end(self.line, start);
                    return Ok(Some(Token::Comment(&self.line[start..self.at])));
                }
                _ => {}
            }
            if let Place::Test { groups, compares } = self.place {
                match self.test(groups, compares)? {
                    Some(word) => return Ok(Some(word)),
                    None => continue,
                }
            }
            let (length, operator) = match rest {
                [b'\n', ..] => {
                    self.bodies_next = true;
                    if self.place == Place::Joined {
                        self.at += 1;
                        continue;
                    }
                    (1, Operator::Then)
                }
                // The end of a branch of a `case`.
                [b';', b';' | b'&', ..] => return Err(Unreadable(start)),
                [b';', ..] => (1, Operator::Then),
                [b'&', b'&', ..] => (2, Operator::And),
                [b'|', b'|', ..] => (2, Operator::Or),
                [b'|', b'&', ..] => (2, Operator::Pipe),
                [b'|', ..] => (1, Operator::Pipe),
                [b'<' | b'>', b'(', ..] => return self.word().map(Some),
                [b'&', b'>', ..] | [b'<' | b'>', ..] => match self.redirection()? {
                    Some(delimiter) => return Ok(Some(delimiter)),
                    None => continue,
                },
                [b'&', ..] => (1, Operator::Background),
                // `((` starts arithmetic. After a word, `(` belongs to a
                // function, an array or a pattern.
                [b'(', b'(', ..] => return Err(Unreadable(start)),
                [b'(', ..] if self.place == Place::Arguments => return Err(Unreadable(start)),
                [b'(', ..] => (1, Operator::Open),
                // After a pattern of a `case`.
                [b')', ..] if self.subshells == 0 => return Err(Unreadable(start)),
                [b')', ..] => (1, Operator::Close),
                _ => return self.word().map(Some),
            };
            match operator {
                Operator::Open => self.subshells += 1,
                Operator::Close => self.subshells -= 1,
                _ => {}
            }
            self.at += length;
            self.redirects = false;
            self.place = match operator {
                Operator::And | Operator::Or | Operator::Pipe => Place::Joined,
                _ => Place::Start,
            };
            return Ok(Some(Token::Operator(operator)));
        }
    }

    /// The word that starts here.
    fn word(&mut self) -> Result<Token<'a>, Unreadable> {
        let start = self.at;
        let word = read_word(self.line, start).ok_or(Unreadable(start))?;
        self.at += word.raw.len();
        let raw = word.raw;
        let after = &self.line.as_bytes()[self.at..];
        let is_number =
            matches!(after, [b'<' | b'>', ..]) && raw.bytes().all(|b| b.is_ascii_digit());
        if mem::take(&mut self.redirects) || is_number {
            return Ok(Token::Redirection(raw));
        }
        if self.place != Place::Arguments {
            if UNREAD.contains(&raw) {
                return Err(Unreadable(start));
            }
            if raw == TIME || self.place == Place::Timed && raw == "-p" {
                self.place = match raw {
                    TIME => Place::Timed,
                    _ => Place::Start,
                };
                return Ok(Token::Reserved(raw));
            }
            if RESERVED.contains(&raw) {
                self.place = Place::Start;
                return Ok(Token::Reserved(raw));
            }
            if raw == "[[" {
                self.place = Place::Test {
                    groups: 0,
                    compares: false,
                };
                return Ok(Token::Word(word));
            }
        }
        self.place = Place::Arguments;
        Ok(Token::Word(word))
    }

    /// The word of a `[[ … ]]` that starts here, or a step over one
    /// character of an operator or a line break, which end no command there.
    fn test(&mut self, groups: usize, compares: bool) -> Result<Option<Token<'a>>, Unreadable> {
        let start = self.at;
        let groups = match &self.line.as_bytes()[start..] {
            [b'<' | b'>', b'(', ..] => return self.test_word(groups, compares).map(Some),
            [b'(', ..] if !compares => groups + 1,
            [b')', ..] => groups.checked_sub(1).ok_or(Unreadable(start))?,
            [b'\n', ..] => {
                self.bodies_next = true;
                groups
            }
            [b';' | b'&' | b'|' | b'<' | b'>', ..] => groups,
            _ => return self.test_word(groups, compares).map(Some),
        };
        self.at += 1;
        self.place = Place::Test { groups, compares };
        Ok(None)
    }

    fn test_word(&mut self, groups: usize, compares: bool) -> Result<Token<'a>, Unreadable> {
        let start = self.at;
        let word = read_word(self.line, start).ok_or(Unreadable(start))?;
        if word.raw == "]]" && groups == 0 && !compares {
            self.at += word.raw.len();
            self.place = Place::Arguments;
            return Ok(Token::Word(word));
        }
        let pattern = read_pattern(self.line, start).ok_or(Unreadable(start))?;
        self.at += pattern.raw.len();
        self.place = Place::Test {
            groups,
            compares: matches!(pattern.raw, "=~" | "==" | "=" | "!="),
        };
        Ok(match pattern == word {
            true => Token::Word(word),
            false => Token::Pattern(pattern),
        })
    }

    /// Steps over the mark of a redirection. Gives the delimiter of a
    /// here-document; any other redirection's word is the next one.
    fn redirection(&mut self) -> Result<Option<Token<'a>>, Unreadable> {
        let start = self.at;
        self.at += match &self.line.as_bytes()[start..] {
            [b'<', b'<', b'<', ..] | [b'&', b'>', b'>', ..] => 3,
            [b'<', b'<', ..] => {
                let (here_document, delimiter, end) =
                    HereDocument::read(self.line, start + 2).ok_or(Unreadable(start))?;
                self.here_documents.push_back(here_document);
                self.at = end;
                return Ok(Some(Token::Redirection(delimiter)));
            }
            [b'<' | b'>' | b'&', b'>' | b'&' | b'|', ..] => 2,
            _ => 1,
        };
        self.redirects = true;
        Ok(None)
    }
}

/// Where the line that `at` is in ends: at its line break, or at the end.
fn line_end(text: &str, at: usize) -> usize {
    text[at..]
        .find('\n')
        .map_or(text.len(), |length| at + length)
}

/// The word that starts at `start` of `line`, where no separator is but the
/// `<(` or `>(` of a substitution. `None` when a quote or a substitution in
/// it is not closed.
fn read_word(line: &str, start: usize) -> Option<Word<'_>> {
    let bytes = line.as_bytes();
    let (mut quoted, mut expands) = (false, false);
    // Between two steps it can be inside a character of several bytes, none
    // of which is a byte looked for here.
    let mut at = start;
    while let Some(&byte) = bytes.get(at) {
        at = match byte {
            b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' => break,
            b'<' | b'>' if bytes.get(at + 1) == Some(&b'(') => {
                expands = true;
                nested_end(line, at + 2, Inside::Commands)?.0
            }
            b'<' | b'>' => break,
            b'\\' => {
                quoted = true;
                bytes.get(at + 1)?;
                at + 2
            }
            b'\'' => {
                quoted = true;
                at + 2 + line[at + 1..].find('\'')?
            }
            b'"' => {
                quoted = true;
                let (end, holds_expansion) = nested_end(line, at + 1, Inside::Quotes)?;
                expands |= holds_expansion;
                end
            }
            b'$' | b'`' => {
                expands = true;
                quoted |= bytes.get(at + 1) == Some(&b'\'') && byte == b'$';
                match Expansion::read(line, at, false)? {
                    Expansion::Until(end) => end,
                    Expansion::Opens(inside, from) => nested_end(line, from, inside)?.0,
                }
            }
            _ => at + 1,
        };
    }
    Some(Word {
        raw: &line[start..at],
        quoted,
        expands,
    })
}

/// The word of a `[[ … ]]` that starts at `start` of `line`, where `|` and
/// parentheses are part of a word, and so is all that is in the parentheses.
/// `None` when something in it is not closed.
fn read_pattern(line: &str, start: usize) -> Option<Word<'_>> {
    let bytes = line.as_bytes();
    let (mut quoted, mut expands) = (false, false);
    let mut parentheses = 0_usize;
    let mut at = start;
    loop {
        let part = read_word(line, at)?;
        quoted |= part.quoted;
        expands |= part.expands;
        at += part.raw.len();
        match &bytes[at..] {
            [b'(', ..] => parentheses += 1,
            [b')', ..] if parentheses > 0 => parentheses -= 1,
            [] if parentheses > 0 => return None,
            [_, ..] if parentheses > 0 => {}
            [b'|', b'|', ..] => break,
            [b'|', ..] => {}
            _ => break,
        }
        at += 1;
    }
    Some(Word {
        raw: &line[start..at],
        quoted,
        expands,
    })
}

/// What the text at a position is inside of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    /// Double quotes.
    Quotes,
    /// `${…}`.
    Braces,
    /// `${…}` inside double quotes, where what a single quote means depends
    /// on the expansion.
    QuotedBraces,
    /// `$(…)`, `<(…)` or `>(…)`, or parentheses in one.
    Commands,
    /// `$((…))`, or parentheses in it.
    Arithmetic,
}

impl Inside {
    fn closer(self) -> u8 {
        match self {
            Inside::Quotes => b'"',
            Inside::Braces | Inside::QuotedBraces => b'}',
            Inside::Commands | Inside::Arithmetic => b')',
        }
    }

    fn in_quotes(self) -> bool {
        matches!(self, Inside::Quotes | Inside::QuotedBraces)
    }
}

/// What a `$` or a backtick starts.
enum Expansion {
    /// Something that ends just before this position.
    Until(usize),
    /// Something whose contents start at this position.
    Opens(Inside, usize),
}

impl Expansion {
    /// The expansion at `at` of `line`. `None` when it is not closed.
    fn read(line: &str, at: usize, in_quotes: bool) -> Option<Expansion> {
        let after = at + 1;
        Some(match &line.as_bytes()[at..] {
            // To the next backtick, whatever is quoted in between.
            [b'`', ..] => Expansion::Until(after + closing(&line[after..], b'`')? + 1),
            [_, b'(', b'(', ..] => Expansion::Opens(Inside::Arithmetic, after + 1),
            [_, b'(', ..] => Expansion::Opens(Inside::Commands, after + 1),
            [_, b'{', ..] if in_quotes => Expansion::Opens(Inside::QuotedBraces, after + 1),
            [_, b'{', ..] => Expansion::Opens(Inside::Braces, after + 1),
            [_, b'\'', ..] if !in_quotes => {
                let quoted = after + 1;
                Expansion::Until(quoted + closing(&line[quoted..], b'\'')? + 1)
            }
            _ => Expansion::Until(after),
        })
    }
}

/// The position just after what closes `inside`, whose contents start at
/// `at` of `line`, and whether an expansion is in it. `None` when it is not
/// closed, or when where it closes is not sure.
fn nested_end(line: &str, mut at: usize, mut inside: Inside) -> Option<(usize, bool)> {
    let bytes = line.as_bytes();
    let mut outer = Vec::new();
    let mut here_documents = Vec::new();
    let mut expands = false;
    // Whether a word may start here.
    let mut between_words = true;
    loop {
        let byte = *bytes.get(at)?;
        let starts_word = mem::take(&mut between_words);
        let commands = matches!(inside, Inside::Commands | Inside::Arithmetic);
        match byte {
            b'\\' => {
                between_words = starts_word && bytes.get(at + 1) == Some(&b'\n');
                at += 2;
            }
            b'$' | b'`' => {
                expands = true;
                at = match Expansion::read(line, at, inside.in_quotes())? {
                    Expansion::Until(end) => end,
                    Expansion::Opens(inner, from) => {
                        outer.push(mem::replace(&mut inside, inner));
                        between_words = true;
                        from
                    }
                };
            }
            b'"' if inside != Inside::Quotes => {
                outer.push(mem::replace(&mut inside, Inside::Quotes));
                at += 1;
            }
            b'\'' if inside == Inside::QuotedBraces => return None,
            b'\'' if inside != Inside::Quotes => at += 2 + line[at + 1..].find('\'')?,
            b'(' if commands => {
                outer.push(inside);
                between_words = true;
                at += 1;
            }
            b'#' if commands && starts_word => at = line_end(line, at),
            // The `)` after a pattern of a `case` would look like the end.
            b'c' if commands && starts_word && starts_case(&bytes[at..]) => return None,
            b'<' if commands && bytes[at..].starts_with(b"<<<") => at += 3,
            b'<' if commands && bytes[at..].starts_with(b"<<") => {
                // In arithmetic it shifts, unless this is no arithmetic.
                if inside == Inside::Arithmetic {
                    return None;
                }
                let (here_document, _, end) = HereDocument::read(line, at + 2)?;
                here_documents.push(here_document);
                at = end;
            }
            b'\n' if commands => {
                between_words = true;
                at += 1;
                for here_document in here_documents.drain(..) {
                    at = here_document.body(line, at).1;
                }
            }
            _ if byte == inside.closer() => {
                if commands && !here_documents.is_empty() {
                    return None;
                }
                at += 1;
                match outer.pop() {
                    Some(next) => inside = next,
                    None => return Some((at, expands)),
                }
            }
            _ => {
                between_words = matches!(
                    byte,
                    b' ' | b'\t' | b'\r' | b';' | b'&' | b'|' | b'<' | b'>'
                );
                at += 1;
            }
        }
    }
}

/// Whether `text` starts with the word `case`.
fn starts_case(text: &[u8]) -> bool {
    matches!(text, [b'c', b'a', b's', b'e', after, ..] if after.is_ascii_whitespace() || *after == b'\\')
}

/// A here-document whose body is still to come.
struct HereDocument<'a> {
    /// The line that ends the body.
    delimiter: Cow<'a, str>,
    /// Whether a backslash joins two lines of the body: when no part of the
    /// delimiter is quoted.
    joins_lines: bool,
    /// Whether the tabs that start a line do not count (`<<-`).
    skips_tabs: bool,
}

impl<'a> HereDocument<'a> {
    /// Reads the delimiter after the `<<` that ends at `at` of `line`. Gives
    /// it as it is written too, and the position after it. `None` when there
    /// is none, a quote in it is not closed, or an expansion is in it:
    /// reading one here could nest without end.
    fn read(line: &'a str, mut at: usize) -> Option<(HereDocument<'a>, &'a str, usize)> {
        let bytes = line.as_bytes();
        let skips_tabs = bytes.get(at) == Some(&b'-');
        at += usize::from(skips_tabs);
        while matches!(bytes.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        let start = at;
        let mut quoted = false;
        while let Some(&byte) = bytes.get(at) {
            at = match byte {
                b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')' => {
                    break;
                }
                b'$' | b'`' => return None,
                b'\\' => {
                    bytes.get(at + 1)?;
                    quoted = true;
                    at + 2
                }
                b'\'' => {
                    quoted = true;
                    at + 2 + line[at + 1..].find('\'')?
                }
                b'"' => {
                    quoted = true;
                    at + 2 + closing(&line[at + 1..], b'"')?
                }
                _ => at + 1,
            };
        }
        let raw = &line[start..at];
        let here_document = HereDocument {
            delimiter: unquoted(raw),
            joins_lines: !quoted,
            skips_tabs,
        };
        (!raw.is_empty()).then_some((here_document, raw, at))
    }

    /// Where the body that starts at `at` of `line` ends, and the position
    /// after the line that ends it. Without that line the body goes on to
    /// the end, as it does for a shell.
    fn body(&self, line: &str, mut at: usize) -> (usize, usize) {
        let mut joined = false;
        while at < line.len() {
            let end = line_end(line, at);
            let text = &line[at..end];
            let text = match self.skips_tabs {
                true => text.trim_start_matches('\t'),
                false => text,
            };
            let after = line.len().min(end + 1);
            if text == self.delimiter && !joined {
                return (at, after);
            }
            // Of two backslashes the first escapes the second.
            let backslashes = text.len() - text.trim_end_matches('\\').len();
            joined = self.joins_lines && backslashes % 2 == 1;
            at = after;
        }
        (at, at)
    }
}

#[cfg(test)]
mod tests;

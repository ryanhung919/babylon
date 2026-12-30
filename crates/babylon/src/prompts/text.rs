//! How `babylon prompts` reads a Markdown file: as the sentences an agent
//! takes as instructions, without what is quoted or in code.

use super::wording::AGAINST;

pub struct Word {
    pub line: usize,
    /// Empty where something quoted was left out, so that no phrase reaches
    /// across it.
    pub text: String,
}

pub struct Sentence {
    /// Its parts between commas, colons, dashes and brackets.
    pub clauses: Vec<Vec<Word>>,
    /// Whether its paragraph names Haiku.
    pub for_haiku: bool,
    /// Whether it is from the lines before the text, such as a description.
    pub is_front: bool,
    /// Whether it is an item of a list that opens with a denial: "Don't:".
    pub is_listed_against: bool,
}

/// A paragraph being read: its lines, each with its number.
type Paragraph<'a> = Vec<(usize, &'a str)>;

pub struct Text {
    pub sentences: Vec<Sentence>,
    pub headings: Vec<(usize, String)>,
    /// Whether it is an agent definition that names Haiku as its model.
    pub for_haiku: bool,
    is_agent: bool,
    /// Whether the list being read opened with a denial.
    in_denied_list: bool,
}

/// `line` without the mark of a list item, and whether it had one.
fn item(line: &str) -> (&str, bool) {
    let digits = line.trim_start_matches(|character: char| character.is_ascii_digit());
    let marks: &[&str] = match digits.len() < line.len() {
        true => &[". ", ") "],
        false => &["- ", "* ", "+ "],
    };
    let rest = marks.iter().find_map(|mark| digits.strip_prefix(mark));
    rest.map_or((line, false), |rest| (rest.trim_start(), true))
}

/// A code block's opening mark.
struct Fence {
    mark: char,
    length: usize,
}

/// The mark that `line` starts with, if it is one of a code block, and
/// whether nothing follows it, as in one that closes a block.
fn fence(line: &str) -> Option<(Fence, bool)> {
    let mark = line.chars().next().filter(|mark| "`~".contains(*mark))?;
    let length = line
        .chars()
        .take_while(|character| *character == mark)
        .count();
    let is_bare = line[length..].trim().is_empty();
    (length >= 3).then_some((Fence { mark, length }, is_bare))
}

impl Text {
    pub fn read(text: &str) -> Text {
        let mut read = Text {
            sentences: Vec::new(),
            headings: Vec::new(),
            for_haiku: false,
            is_agent: false,
            in_denied_list: false,
        };
        let lines: Vec<_> = text.lines().collect();
        let front = match lines.first() {
            Some(&"---") => lines
                .iter()
                .skip(1)
                .position(|line| line.trim_end() == "---"),
            _ => None,
        };
        // The two marks are left out with what is between them.
        let start = front.map_or(0, |length| length + 2);
        read.front(&lines[..start]);

        let mut open: Option<Fence> = None;
        let mut in_comment = false;
        let mut paragraph: Paragraph = Vec::new();
        for (at, line) in lines.iter().enumerate().skip(start) {
            let trimmed = line.trim_start();
            let (inner, is_item) = item(trimmed);
            // A block may open on the line of an item, but not close there.
            let mark = fence(if open.is_some() { trimmed } else { inner });
            if let Some(opening) = &open {
                if mark.is_some_and(|(closing, is_bare)| {
                    is_bare && closing.mark == opening.mark && closing.length >= opening.length
                }) {
                    open = None;
                }
            } else if in_comment || trimmed.starts_with("<!--") {
                read.take(&mut paragraph, false);
                in_comment = !trimmed.contains("-->");
            } else if let Some((opening, _)) = mark {
                read.take(&mut paragraph, false);
                open = Some(opening);
            } else if trimmed.is_empty() || trimmed.starts_with('>') {
                read.take(&mut paragraph, false);
            } else if trimmed.starts_with('#') {
                read.take(&mut paragraph, false);
                let heading = trimmed.trim_start_matches('#').trim();
                read.headings.push((at + 1, heading.to_string()));
                read.take(&mut vec![(at + 1, heading)], false);
            } else {
                // An item of a list is a paragraph of its own.
                if is_item || trimmed.starts_with('|') {
                    read.take(&mut paragraph, false);
                }
                paragraph.push((at + 1, line));
            }
        }
        read.take(&mut paragraph, false);
        read
    }

    /// Reads the YAML before the text: of an agent or a skill, the name, the
    /// model and the description, which may be quoted or go on for lines.
    fn front(&mut self, lines: &[&str]) {
        let mut description: Paragraph = Vec::new();
        let mut in_description = false;
        for (at, line) in lines.iter().enumerate().skip(1) {
            if line.starts_with([' ', '\t']) {
                if in_description {
                    description.push((at + 1, line.trim()));
                }
                continue;
            }
            let (key, value) = line.split_once(':').unwrap_or_default();
            let value = value.trim();
            in_description = key == "description";
            match key {
                "name" => self.is_agent = true,
                "model" => self.for_haiku = value.to_lowercase().contains("haiku"),
                "description" if !value.starts_with(['>', '|']) => {
                    description.push((at + 1, value));
                }
                _ => {}
            }
        }
        // Quotes around the whole of it are YAML's.
        if let Some(mark) = description
            .first()
            .and_then(|(_, first)| first.chars().next())
            && ['"', '\''].contains(&mark)
        {
            if let Some((_, first)) = description.first_mut() {
                *first = &first[1..];
            }
            if let Some((_, last)) = description.last_mut() {
                *last = last.strip_suffix(mark).unwrap_or(last);
            }
        }
        self.take(&mut description, true);
    }

    /// Whether the file defines an agent: it names one before its text.
    pub fn is_agent(&self) -> bool {
        self.is_agent
    }

    /// Splits `paragraph` into sentences and empties it.
    fn take(&mut self, paragraph: &mut Paragraph, is_front: bool) {
        let (Some((_, first)), Some((_, last))) = (paragraph.first(), paragraph.last()) else {
            return;
        };
        let is_item = item(first.trim_start()).1;
        let opens_list = last.trim_end().trim_end_matches(['*', '_']).ends_with(':');
        let mut characters: Vec<(usize, char)> = Vec::new();
        for (line, text) in paragraph.drain(..) {
            // One apostrophe for both ways to write it.
            let text = text
                .chars()
                .map(|one| if one == '\u{2019}' { '\'' } else { one });
            characters.extend(text.map(|character| (line, character)));
            characters.push((line, ' '));
        }
        let sentences = split(&characters);
        let for_haiku = sentences
            .iter()
            .flatten()
            .flatten()
            .any(|word| word.text.eq_ignore_ascii_case("haiku"));
        let is_listed_against = is_item && self.in_denied_list;
        if !is_item {
            self.in_denied_list = opens_list
                && sentences
                    .last()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|word| AGAINST.contains(&word.text.to_lowercase().as_str()));
        }
        self.sentences
            .extend(sentences.into_iter().map(|clauses| Sentence {
                clauses,
                for_haiku,
                is_front,
                is_listed_against,
            }));
    }
}

/// The sentences of a paragraph's `characters`, each as its clauses, without
/// what is quoted.
fn split(characters: &[(usize, char)]) -> Vec<Vec<Vec<Word>>> {
    let mut sentences = Vec::new();
    let mut clauses = Vec::new();
    let mut clause = Vec::new();
    let mut word = String::new();
    let mut at = 0;
    while let Some(&(line, character)) = characters.get(at) {
        at += 1;
        let is_part = character.is_alphanumeric()
            || character == '_'
            || character == '\'' && !word.is_empty();
        if is_part {
            word.push(character);
            continue;
        }
        if !word.is_empty() {
            let text = std::mem::take(&mut word);
            clause.push(Word { line, text });
        }
        if let Some(length) = quoted(character, &characters[at..]) {
            at += length;
            clause.push(Word {
                line,
                text: String::new(),
            });
        }
        let ends_sentence = matches!(character, '.' | '!' | '?' | ';' | '|');
        if ends_sentence || matches!(character, ',' | ':' | '(' | ')' | '\u{2013}' | '\u{2014}') {
            clauses.push(std::mem::take(&mut clause));
        }
        if ends_sentence {
            sentences.push(std::mem::take(&mut clauses));
        }
    }
    clauses.push(clause);
    sentences.push(clauses);
    sentences
}

/// How many characters of `rest` the quotation that `mark` opens takes, its
/// closing mark included. `None` when it opens none.
fn quoted(mark: char, rest: &[(usize, char)]) -> Option<usize> {
    let closing = match mark {
        '"' => mark,
        // As many marks close code as open it.
        '`' => {
            let run = |from: usize| rest[from..].iter().take_while(|one| one.1 == '`').count();
            let more = run(0);
            let mut at = more;
            while at < rest.len() {
                match run(at) {
                    0 => at += 1,
                    length if length == more + 1 => return Some(at + length),
                    length => at += length,
                }
            }
            return None;
        }
        '<' => {
            let text = |from: usize, one: &str| {
                rest.len() >= from + one.len()
                    && rest[from..]
                        .iter()
                        .map(|one| one.1)
                        .zip(one.chars())
                        .all(|(a, b)| a == b)
            };
            let is_comment = text(0, "!--");
            let end = (0..rest.len()).find(|&at| is_comment && text(at, "-->"));
            return end.map(|at| at + 3);
        }
        '\u{201c}' => '\u{201d}',
        // Both are apostrophes too: a closing one ends a word.
        '\'' | '\u{2018}' => {
            let is_end = |at: usize| {
                rest[at].1 == '\''
                    && rest
                        .get(at + 1)
                        .is_none_or(|next| !next.1.is_alphanumeric())
            };
            return (0..rest.len()).find(|&at| is_end(at)).map(|at| at + 1);
        }
        _ => return None,
    };
    let length = rest.iter().position(|(_, one)| *one == closing)?;
    Some(length + 1)
}

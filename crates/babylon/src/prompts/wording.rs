//! The wording `babylon prompts` looks for, and how it reads a file.
//!
//! Only what was measured, or what the model's maker advises, is listed, with
//! where that was published. A phrase that is quoted, in code or advised
//! against is a file talking about the wording, not using it.

use serde::Serialize;

/// Why some wording is not worth its tokens.
#[derive(Debug, PartialEq, Serialize)]
pub struct Advice {
    pub effect: &'static str,
    pub source: &'static str,
    pub instead: &'static str,
}

/// One support benchmark, so the sizes are a direction, not a forecast.
const ANTHROPIC: &str = "https://claude.dev/blog/unhobbling-agent-harnesses/";
/// Mostly open models on small tasks.
const REASONING: &str = "https://arxiv.org/html/2608.01347";
const OVERVIEWS: &str = "https://arxiv.org/html/2602.11988v3";
const BEST_PRACTICES: &str = "https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices";

const DOUBLE_CHECK: Advice = Advice {
    effect: "23% more cost, no better results",
    source: ANTHROPIC,
    instead: "name the command that must pass, or the behaviour to show",
};

/// Phrases, in lower case, with `*` for up to three words of any kind.
const PHRASES: [(&[&str], &Advice); 5] = [
    (&["double check", "double checking"], &DOUBLE_CHECK),
    (
        &["be extra careful", "be very careful", "be careful"],
        &Advice {
            effect: "11% more cost, no better results",
            source: ANTHROPIC,
            instead: "say what goes wrong and why, or set the effort level",
        },
    ),
    (
        &[
            "always delegate",
            "must delegate",
            "always use * specialist",
            "must use * specialist",
            "always use * subagent",
            "must use * subagent",
        ],
        &Advice {
            effect: "55% more cost, no better results",
            source: ANTHROPIC,
            instead: "say when handing work over is worthwhile",
        },
    ),
    (
        &[
            "review every step",
            "review each step",
            "reviewer on every",
            "reviewer after every",
            "reviewer after each",
            "review after every",
            "review after each",
        ],
        &Advice {
            effect: "89% more cost, no better results",
            source: ANTHROPIC,
            instead: "ask for one fresh review of the finished work",
        },
    ),
    (
        &[
            "compare several approaches",
            "compare multiple approaches",
            "consider several approaches",
            "consider multiple approaches",
            "explore several approaches",
            "explore multiple approaches",
        ],
        &Advice {
            effect: "2.4 to 7.4 times the reasoning, no more tasks solved",
            source: REASONING,
            instead: "ask for the smallest change that meets the criteria",
        },
    ),
];

const THINK_DEEPLY: Advice = Advice {
    effect: "1.6 to 2.2 times the reasoning, no better results",
    source: REASONING,
    instead: "set the effort level",
};

const CAPITALS: Advice = Advice {
    effect: "not measured; Anthropic advises plain wording for recent models",
    source: BEST_PRACTICES,
    instead: "write it as a plain sentence, with its reason",
};

pub const OVERVIEW: Advice = Advice {
    effect: "over 20% more cost, no general gain",
    source: OVERVIEWS,
    instead: "keep the pitfalls and exact commands; the agent can list the folders",
};

pub const NO_FINISH_LINE: Advice = Advice {
    effect: "the agent has to guess when it is done; asking it to check its work instead costs 23% more",
    source: ANTHROPIC,
    instead: "name the command that must pass or the facts to report",
};

/// Words that shout when they are all capitals. The last three are labels
/// after a colon, as in "Impact: CRITICAL".
const SHOUTED: [&str; 6] = [
    "MUST",
    "ALWAYS",
    "NEVER",
    "CRITICAL",
    "IMPORTANT",
    "MANDATORY",
];
const LABELS: &[&str] = SHOUTED.split_at(3).1;

/// A phrase after one of these in its sentence is advised against.
const AGAINST: [&str; 9] = [
    "not", "never", "without", "avoid", "don't", "no", "than", "instead", "nor",
];

/// How many words before a phrase one of [`AGAINST`] may be.
const NEAR: usize = 5;

const OVERVIEW_HEADINGS: [&str; 8] = [
    "project structure",
    "project overview",
    "repository structure",
    "repository overview",
    "codebase structure",
    "codebase overview",
    "directory structure",
    "folder structure",
];

/// What says when an agent is done, or what it has to bring back.
const FINISH_LINES: [&str; 7] = [
    "report",
    "reports",
    "return",
    "returns",
    "finish line",
    "done when",
    "must pass",
];

struct Word {
    line: usize,
    follows_colon: bool,
    text: String,
}

/// A Markdown file, as sentences of the words an agent takes as instructions.
pub struct Text {
    sentences: Vec<Vec<Word>>,
    headings: Vec<(usize, String)>,
    /// The `model` of an agent definition, when it names one.
    model: Option<String>,
    is_agent: bool,
}

impl Text {
    pub fn read(text: &str) -> Text {
        let mut read = Text {
            sentences: Vec::new(),
            headings: Vec::new(),
            model: None,
            is_agent: false,
        };
        let mut fence: Option<&str> = None;
        let mut paragraph: Vec<(usize, &str)> = Vec::new();
        let mut in_front = false;
        for (at, line) in text.lines().enumerate() {
            let trimmed = line.trim_start();
            let mark = ["```", "~~~"]
                .into_iter()
                .find(|mark| trimmed.starts_with(mark));
            if line.trim_end() == "---" && (at == 0 || in_front) {
                in_front = at == 0;
                read.take(&mut paragraph);
            } else if fence.is_some() || mark.is_some() {
                read.take(&mut paragraph);
                fence = match (fence, mark) {
                    (Some(open), Some(mark)) if open == mark => None,
                    (Some(open), _) => Some(open),
                    (None, mark) => mark,
                };
            } else if in_front {
                match trimmed.split_once(':') {
                    Some(("name", _)) => read.is_agent = true,
                    Some(("model", model)) => read.model = Some(model.trim().to_lowercase()),
                    Some(("description", said)) => read.take(&mut vec![(at + 1, said.trim())]),
                    _ => {}
                }
            } else if trimmed.is_empty() || trimmed.starts_with('>') {
                read.take(&mut paragraph);
            } else if trimmed.starts_with('#') {
                read.take(&mut paragraph);
                let heading = trimmed.trim_start_matches('#').trim();
                read.headings.push((at + 1, heading.to_string()));
            } else {
                // An item of a list is a paragraph of its own.
                if ["- ", "* ", "+ ", "|"]
                    .iter()
                    .any(|start| trimmed.starts_with(start))
                {
                    read.take(&mut paragraph);
                }
                paragraph.push((at + 1, line));
            }
        }
        read.take(&mut paragraph);
        read
    }

    /// Splits `paragraph` into sentences of words, leaves out what is quoted
    /// or in code, and empties it.
    fn take(&mut self, paragraph: &mut Vec<(usize, &str)>) {
        let mut characters: Vec<(usize, char)> = Vec::new();
        for (line, text) in paragraph.drain(..) {
            characters.extend(text.chars().map(|character| (line, character)));
            characters.push((line, ' '));
        }
        let mut sentence = Vec::new();
        let mut word = String::new();
        let mut follows_colon = false;
        let mut at = 0;
        while let Some(&(line, character)) = characters.get(at) {
            at += 1;
            let is_part = character.is_alphanumeric() || character == '\'' && !word.is_empty();
            if is_part {
                word.push(character);
                continue;
            }
            if !word.is_empty() {
                sentence.push(Word {
                    line,
                    follows_colon: std::mem::take(&mut follows_colon),
                    text: std::mem::take(&mut word),
                });
            }
            follows_colon |= character == ':';
            let closing = match character {
                '`' | '"' => Some(character),
                '\u{201c}' => Some('\u{201d}'),
                _ => None,
            };
            let rest = characters.get(at..).unwrap_or_default();
            if let Some(closing) = closing
                && let Some(length) = rest.iter().position(|(_, one)| *one == closing)
            {
                at += length + 1;
                // A word of its own, so that no phrase reaches across it.
                sentence.push(Word {
                    line,
                    follows_colon: std::mem::take(&mut follows_colon),
                    text: String::new(),
                });
            }
            if matches!(character, '.' | '!' | '?' | ';' | '|') {
                self.sentences.push(std::mem::take(&mut sentence));
            }
        }
        self.sentences.push(sentence);
    }

    /// Each use of wording that costs without helping, by line.
    pub fn costly_wording(&self) -> Vec<(usize, String, &'static Advice)> {
        let mut found = Vec::new();
        for sentence in &self.sentences {
            let words: Vec<_> = sentence
                .iter()
                .map(|word| word.text.to_lowercase())
                .collect();
            // Telling Haiku to run a real check did improve its results.
            let for_haiku = words.iter().any(|word| word == "haiku")
                || self
                    .model
                    .as_ref()
                    .is_some_and(|model| model.contains("haiku"));
            for at in 0..words.len() {
                let near = &words[at.saturating_sub(NEAR)..at];
                if near.iter().any(|word| AGAINST.contains(&word.as_str())) {
                    continue;
                }
                let costly = PHRASES
                    .iter()
                    .map(|(phrases, advice)| (*phrases, *advice))
                    .chain([(&["think deeply", "think very deeply"][..], &THINK_DEEPLY)]);
                for (phrases, advice) in costly {
                    let length = phrases
                        .iter()
                        .filter_map(|phrase| matched(phrase, &words[at..]))
                        .max();
                    if let Some(length) = length
                        && !(for_haiku && advice == &DOUBLE_CHECK)
                    {
                        found.push((sentence[at].line, said(&sentence[at..at + length]), advice));
                    }
                }
            }
            if let Some(word) = shouted(sentence) {
                found.push((word.line, word.text.clone(), &CAPITALS));
            }
        }
        found.sort_by_key(|(line, ..)| *line);
        found
    }

    /// The headings that announce a tour of the repository.
    pub fn overviews(&self) -> Vec<(usize, String)> {
        self.headings
            .iter()
            .filter(|(_, heading)| OVERVIEW_HEADINGS.contains(&heading.to_lowercase().as_str()))
            .cloned()
            .collect()
    }

    /// Whether the file defines an agent: it names one before its text.
    pub fn is_agent(&self) -> bool {
        self.is_agent
    }

    pub fn has_finish_line(&self) -> bool {
        self.sentences.iter().any(|sentence| {
            let words: Vec<_> = sentence
                .iter()
                .map(|word| word.text.to_lowercase())
                .collect();
            (0..words.len()).any(|at| {
                FINISH_LINES
                    .iter()
                    .any(|phrase| matched(phrase, &words[at..]).is_some())
            })
        })
    }
}

/// The first word of `sentence` that shouts at the reader. A sentence all in
/// capitals is a title.
fn shouted(sentence: &[Word]) -> Option<&Word> {
    let has_plain = sentence
        .iter()
        .any(|word| word.text.chars().any(char::is_lowercase));
    sentence.iter().find(|word| {
        let text = word.text.as_str();
        let is_label = word.follows_colon && LABELS.contains(&text);
        has_plain && SHOUTED.contains(&text) && !is_label
    })
}

/// How many of `words` the `phrase` takes from their start, if it is there.
fn matched(phrase: &str, words: &[String]) -> Option<usize> {
    let Some((first, rest)) = phrase.split_once(' ') else {
        return words.first().filter(|word| *word == phrase).map(|_| 1);
    };
    if first == "*" {
        return (0..=3).find_map(|skipped| Some(skipped + matched(rest, words.get(skipped..)?)?));
    }
    let after = words.split_first().filter(|(word, _)| *word == first)?.1;
    Some(1 + matched(rest, after)?)
}

fn said(words: &[Word]) -> String {
    let words: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
    words.join(" ")
}

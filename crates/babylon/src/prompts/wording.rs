//! The wording `babylon prompts` looks for.
//!
//! Only what was measured, or what the model's maker advises, is listed, with
//! where that was published. A phrase that is quoted, in code or advised
//! against is a file talking about the wording, not using it.

use serde::Serialize;

pub use super::text::Text;
use super::text::{Sentence, Word};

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

const CARE: Advice = Advice {
    effect: "11% more cost",
    source: ANTHROPIC,
    instead: "say what goes wrong and why, or set the effort level",
};

/// Phrases, in lower case, with `|` between words that serve alike and `*` for
/// up to three words of any kind.
const PHRASES: [(&[&str], &Advice); 6] = [
    (&["double check|checking"], &DOUBLE_CHECK),
    (&["be careful", "be extra|very careful"], &CARE),
    (
        &[
            "always|must delegate",
            "always|must use * specialist|subagent",
        ],
        &Advice {
            effect: "55% more cost",
            source: ANTHROPIC,
            instead: "say when handing work over is worthwhile",
        },
    ),
    (
        // The cost was measured for a review of each call, not of each task.
        &[
            "review every|each step|edit|change|call|action",
            "review|reviewer after|on every|each step|edit|change|call|action",
            "review|reviewer after|on every|each tool call",
        ],
        &Advice {
            effect: "89% more cost, no better results",
            source: ANTHROPIC,
            instead: "ask for one fresh review of the finished work",
        },
    ),
    (
        &["compare|consider|develop|explore several|multiple * approaches"],
        &Advice {
            effect: "2.4 to 7.4 times the reasoning, no more tasks solved",
            source: REASONING,
            instead: "ask for the smallest change that meets the criteria",
        },
    ),
    (
        &["think deeply", "think very deeply"],
        &Advice {
            effect: "1.6 to 2.2 times the reasoning, no better results",
            source: REASONING,
            instead: "set the effort level",
        },
    ),
];

const CAPITALS: Advice = Advice {
    effect: "not measured; Anthropic advises plain wording for recent models",
    source: BEST_PRACTICES,
    instead: "write it as a plain sentence, with its reason",
};

/// The study measured context files as a whole, and says of overviews only
/// that they did not help.
pub const OVERVIEW: Advice = Advice {
    effect: "no help in finding files; such context files cost over 20% more as a whole",
    source: OVERVIEWS,
    instead: "keep the pitfalls and exact commands; the agent can list the folders",
};

pub const NO_FINISH_LINE: Advice = Advice {
    effect: "not measured; Anthropic advises completion criteria",
    source: ANTHROPIC,
    instead: "name the command that must pass or the facts to report",
};

/// Orders that shout when they are all capitals.
const SHOUTED: [&str; 3] = ["MUST", "ALWAYS", "NEVER"];

/// Labels that shout when they open a sentence that gives an order. Elsewhere
/// they grade something, as in "Report CRITICAL issues first".
const LABELS: [&str; 3] = ["IMPORTANT", "CRITICAL", "MANDATORY"];

/// What shows that a sentence gives an order.
const ORDERING: [&str; 7] = ["you", "must", "always", "never", "do", "don't", "not"];

/// After a label, these say how much something matters: "CRITICAL: must fix".
const GRADING: [&str; 4] = ["must", "should", "may", "could"];

/// After one of these the rest of a sentence may advise against the wording.
/// Where it does not, a finding is missed, which costs less than a wrong one.
pub const AGAINST: [&str; 21] = [
    "not",
    "never",
    "without",
    "avoid",
    "don't",
    "no",
    "than",
    "instead",
    "nor",
    "neither",
    "cannot",
    "can't",
    "doesn't",
    "isn't",
    "needn't",
    "shouldn't",
    "won't",
    "unnecessary",
    "needless",
    "skip",
    "stop",
];

/// A sentence with one of these is about the wording, "asking for it costs",
/// or about what someone wants: "when the user asks to double-check".
const ABOUT: [&str; 13] = [
    "asks", "asked", "asking", "wants", "telling", "word", "words", "wording", "phrase", "phrases",
    "capitals", "tokens", "such",
];

/// The same for words in capitals, which are shouted whoever asks.
const ABOUT_CAPITALS: [&str; 6] = ["capitals", "caps", "words", "wording", "phrase", "phrases"];

/// Right before a word in capitals, these mention it.
const MENTIONING: [&str; 6] = ["write", "writing", "say", "saying", "word", "using"];

const OVERVIEW_HEADINGS: [&str; 12] = [
    "project structure",
    "project overview",
    "project layout",
    "repository structure",
    "repository overview",
    "repository layout",
    "codebase structure",
    "codebase overview",
    "codebase layout",
    "directory structure",
    "directory layout",
    "folder structure",
];

/// What says when an agent is done, or what it has to bring back.
const FINISH_LINES: [&str; 13] = [
    "finish line",
    "verdict",
    "done|complete|finished|stop when|once",
    "until * pass|passes",
    "must pass",
    "final report|output|answer",
    "your report|output|answer|reply|response",
    "your * report|output|answer|reply|response should|must",
    "report back|the|a|an|each|every|any|all|only|whether|what|which",
    "return the|a|an|each|every|all|only|its|your",
    "respond|reply|answer|end|finish with|only",
    "to|then|and|always|must|should|only|please report|return|respond|reply|output",
    "provide * report|summary|list|answer|output",
];

/// The same, when a clause starts with it.
const FINISH_OPENINGS: &str = "report|return|output|respond|reply|answer|deliver";

/// The same, anywhere in a heading.
const FINISH_HEADINGS: &str =
    "report|reporting|return|output|response|answer|deliverable|deliverables";

impl Text {
    /// Each use of wording that costs without helping, by line.
    pub fn costly_wording(&self) -> Vec<(usize, String, &'static Advice)> {
        let mut found = Vec::new();
        for sentence in &self.sentences {
            for (clause, at, length, advice) in phrases(sentence) {
                // Telling Haiku to run a real check did improve its results
                // (`docs/prompts.md`).
                let helps = sentence.for_haiku || self.for_haiku;
                if !(helps && advice == &DOUBLE_CHECK) {
                    found.push((clause[at].line, said(&clause[at..at + length]), advice));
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
            .filter(|(_, heading)| {
                let heading = heading.to_lowercase();
                OVERVIEW_HEADINGS
                    .iter()
                    .any(|known| heading.starts_with(known))
            })
            .cloned()
            .collect()
    }

    /// Whether the text itself says when the agent is done or what it has to
    /// bring back. The description is for whoever starts it.
    pub fn has_finish_line(&self) -> bool {
        let in_heading = self.headings.iter().any(|(_, heading)| {
            heading
                .to_lowercase()
                .split(|character: char| !character.is_alphanumeric())
                .any(|word| is_one_of(FINISH_HEADINGS, word))
        });
        let own = self.sentences.iter().filter(|sentence| !sentence.is_front);
        in_heading
            || own.flat_map(|sentence| &sentence.clauses).any(|clause| {
                let words = lower(clause);
                let opens = words
                    .iter()
                    .find(|word| !word.is_empty())
                    .is_some_and(|word| is_one_of(FINISH_OPENINGS, word));
                opens
                    || (0..words.len()).any(|at| {
                        FINISH_LINES
                            .iter()
                            .any(|phrase| matched(phrase, &words[at..]).is_some())
                    })
            })
    }
}

/// The costly phrases that `sentence` tells its reader to follow: each one's
/// clause, where it starts there, its length and the advice.
fn phrases(sentence: &Sentence) -> Vec<(&[Word], usize, usize, &'static Advice)> {
    let has = |clause: &[Word], known: &[&str]| {
        let mut words = lower(clause).into_iter();
        words.any(|word| known.contains(&word.as_str()))
    };
    let mut found = Vec::new();
    if sentence.is_listed_against || sentence.clauses.iter().any(|clause| has(clause, &ABOUT)) {
        return found;
    }
    for (nth, clause) in sentence.clauses.iter().enumerate() {
        let words = lower(clause);
        for at in 0..words.len() {
            for (known, advice) in PHRASES {
                let lengths = known
                    .iter()
                    .filter_map(|phrase| matched(phrase, &words[at..]));
                let Some(length) = lengths.max() else {
                    continue;
                };
                // "Be careful not to …" and "be careful: …" say with what.
                let rest = &words[at + length..];
                let is_followed = sentence.clauses[nth + 1..]
                    .iter()
                    .any(|next| !next.is_empty());
                let is_specific = match rest.first() {
                    Some(next) => next == "not",
                    None => is_followed,
                };
                if !(advice == &CARE && is_specific) {
                    found.push((clause.as_slice(), at, length, advice));
                }
            }
            if AGAINST.contains(&words[at].as_str()) {
                return found;
            }
        }
    }
    found
}

/// The first word of `sentence` that shouts at the reader.
fn shouted(sentence: &Sentence) -> Option<&Word> {
    let words: Vec<_> = sentence.clauses.iter().flatten().collect();
    let low: Vec<_> = words.iter().map(|word| word.text.to_lowercase()).collect();
    let is_about = low
        .iter()
        .any(|word| ABOUT_CAPITALS.contains(&word.as_str()));
    if words.len() < 2 || is_about {
        return None;
    }
    let is_grade = GRADING.contains(&low[1].as_str());
    let first = words.first().filter(|word| {
        let orders = || low.iter().any(|word| ORDERING.contains(&word.as_str()));
        LABELS.contains(&word.text.as_str()) && !is_grade && (word.text == LABELS[0] || orders())
    });
    first.copied().or_else(|| {
        let at = words
            .iter()
            .position(|word| SHOUTED.contains(&word.text.as_str()))?;
        let is_mention = at > 0 && MENTIONING.contains(&low[at - 1].as_str());
        (!is_mention).then_some(words[at])
    })
}

fn lower(words: &[Word]) -> Vec<String> {
    words.iter().map(|word| word.text.to_lowercase()).collect()
}

/// Whether `word` is among those that `|` separates in `known`.
fn is_one_of(known: &str, word: &str) -> bool {
    known.split('|').any(|one| one == word)
}

/// How many of `words` the `phrase` takes from their start, if it is there.
fn matched(phrase: &str, words: &[String]) -> Option<usize> {
    let Some((first, rest)) = phrase.split_once(' ') else {
        return words
            .first()
            .filter(|word| is_one_of(phrase, word))
            .map(|_| 1);
    };
    if first == "*" {
        return (0..=3).find_map(|skipped| Some(skipped + matched(rest, words.get(skipped..)?)?));
    }
    let after = words
        .split_first()
        .filter(|(word, _)| is_one_of(first, word))?
        .1;
    Some(1 + matched(rest, after)?)
}

fn said(words: &[Word]) -> String {
    let words = words.iter().map(|word| word.text.as_str());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join(" ")
}

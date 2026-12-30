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

/// Phrases, in lower case, with `*` for up to three words of any kind.
const PHRASES: [(&[&str], &Advice); 6] = [
    (&["double check", "double checking"], &DOUBLE_CHECK),
    (
        &["be extra careful", "be very careful", "be careful"],
        &Advice {
            effect: "11% more cost",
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
            effect: "55% more cost",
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
            "compare several * approaches",
            "compare multiple * approaches",
            "consider several * approaches",
            "consider multiple * approaches",
            "develop several * approaches",
            "develop multiple * approaches",
            "explore several * approaches",
            "explore multiple * approaches",
        ],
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

/// A phrase after one of these in its clause is advised against.
const AGAINST: [&str; 9] = [
    "not", "never", "without", "avoid", "don't", "no", "than", "instead", "nor",
];

/// A clause with one of these is about the wording: "asking for it costs".
const ABOUT: [&str; 6] = ["asking", "telling", "wording", "capitals", "tokens", "such"];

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
const FINISH_LINES: [&str; 22] = [
    "finish line",
    "done when",
    "done once",
    "complete when",
    "finished when",
    "must pass",
    "final report",
    "your report",
    "report back",
    "report the",
    "report a",
    "report each",
    "report every",
    "report any",
    "report only",
    "report whether",
    "report what",
    "report which",
    "return the",
    "return only",
    "respond with",
    "reply with",
];

/// The same, when a sentence or a heading starts with it.
const FINISH_OPENINGS: [&str; 5] = ["report", "return", "output", "respond", "deliver"];

impl Text {
    /// Each use of wording that costs without helping, by line.
    pub fn costly_wording(&self) -> Vec<(usize, String, &'static Advice)> {
        let mut found = Vec::new();
        for sentence in &self.sentences {
            for clause in &sentence.clauses {
                let words = lower(clause);
                if words.iter().any(|word| ABOUT.contains(&word.as_str())) {
                    continue;
                }
                for at in 0..words.len() {
                    if is_against(&words, at) {
                        continue;
                    }
                    for (phrases, advice) in PHRASES {
                        let length = phrases
                            .iter()
                            .filter_map(|phrase| matched(phrase, &words[at..]))
                            .max();
                        // Telling Haiku to run a real check did improve its
                        // results (`docs/prompts.md`).
                        let helps = sentence.for_haiku || self.for_haiku;
                        if let Some(length) = length
                            && !(helps && advice == &DOUBLE_CHECK)
                        {
                            found.push((clause[at].line, said(&clause[at..at + length]), advice));
                        }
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
        let own = self.sentences.iter().filter(|sentence| !sentence.is_front);
        own.flat_map(|sentence| sentence.clauses.iter().enumerate())
            .any(|(nth, clause)| {
                let words = lower(clause);
                let opens = nth == 0
                    && words
                        .iter()
                        .find(|word| !word.chars().all(char::is_numeric))
                        .is_some_and(|word| FINISH_OPENINGS.contains(&word.as_str()));
                opens
                    || (0..words.len()).any(|at| {
                        FINISH_LINES
                            .iter()
                            .any(|phrase| matched(phrase, &words[at..]).is_some())
                    })
            })
    }
}

/// Whether the words before `at` in their clause turn it into its opposite.
/// An order of its own, "never skip it and always …", is only turned by the
/// word right before it.
fn is_against(words: &[String], at: usize) -> bool {
    let is_order = ["always", "must"].contains(&words[at].as_str());
    let from = if is_order { at.saturating_sub(1) } else { 0 };
    words[from..at]
        .iter()
        .any(|word| AGAINST.contains(&word.as_str()))
}

/// The first word of `sentence` that shouts at the reader.
fn shouted(sentence: &Sentence) -> Option<&Word> {
    let words: Vec<_> = sentence.clauses.iter().flatten().collect();
    let low: Vec<_> = words.iter().map(|word| word.text.to_lowercase()).collect();
    if words.len() < 2 || low.iter().any(|word| word == "capitals") {
        return None;
    }
    let first = words.first().filter(|word| {
        let orders = || low.iter().any(|word| ORDERING.contains(&word.as_str()));
        LABELS.contains(&word.text.as_str()) && (word.text == LABELS[0] || orders())
    });
    first.copied().or_else(|| {
        let mut words = words.iter();
        words
            .find(|word| SHOUTED.contains(&word.text.as_str()))
            .copied()
    })
}

fn lower(words: &[Word]) -> Vec<String> {
    words.iter().map(|word| word.text.to_lowercase()).collect()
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
    let words = words.iter().map(|word| word.text.as_str());
    let words: Vec<_> = words.filter(|word| !word.is_empty()).collect();
    words.join(" ")
}

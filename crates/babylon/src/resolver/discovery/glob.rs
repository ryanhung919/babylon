//! Glob patterns over paths with `/` between folders, for exclusion patterns
//! and the paths a rule names
//! ([`Exclusion::Patterns`](crate::resolver::Exclusion::Patterns)).
//!
//! `**` as a whole folder name matches any number of folders, none
//! included; `*` matches any characters within one folder's name and `?`
//! one; `[...]` matches one character of a set (`[!...]` or `[^...]` one
//! outside it, `a-z` a range); `{a,b}` matches either, and nests. A name
//! starting with `.` is matched like any other.
//!
//! The patterns come from repository content, so their cost is bounded:
//! braces expand to at most [`MOST_EXPANDED`] patterns, and each is matched
//! without backtracking, in steps at most the number of its folders times
//! the path's, each a folder name matched in steps at most the name
//! pattern's length times the name's.

/// How many patterns one pattern's braces may expand to. Past it the rest
/// are left out, so a pattern built to explode costs a bounded amount.
const MOST_EXPANDED: usize = 1_000;

/// Whether `path` matches `pattern`.
pub fn matches(pattern: &str, path: &str) -> bool {
    expand(pattern).iter().any(|one| {
        let pattern: Vec<&str> = one.split('/').collect();
        let path: Vec<&str> = path.split('/').collect();
        folders(&pattern, &path)
    })
}

/// `pattern` with every `{a,b}` expanded, at most [`MOST_EXPANDED`].
fn expand(pattern: &str) -> Vec<String> {
    let mut done = Vec::new();
    let mut pending = vec![pattern.to_string()];
    while let Some(one) = pending.pop() {
        if done.len() + pending.len() >= MOST_EXPANDED {
            break;
        }
        match braces(&one) {
            None => done.push(one),
            Some((open, close)) => {
                // Reversed onto the stack, so the first choice is expanded
                // first.
                let choices = split_outside_braces(&one[open + 1..close]);
                for choice in choices.into_iter().rev() {
                    pending.push(format!("{}{choice}{}", &one[..open], &one[close + 1..]));
                }
            }
        }
    }
    done
}

/// The first outermost `{...}` holding a comma, by byte offsets of its
/// braces.
fn braces(pattern: &str) -> Option<(usize, usize)> {
    let bytes = pattern.as_bytes();
    let mut start = 0;
    while let Some(found) = pattern[start..].find('{') {
        let open = start + found;
        let mut depth = 0;
        let mut comma = false;
        for (at, &byte) in bytes.iter().enumerate().skip(open) {
            match byte {
                b'{' => depth += 1,
                b',' if depth == 1 => comma = true,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        if comma {
                            return Some((open, at));
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
        start = open + 1;
    }
    None
}

/// The parts of `text` between its commas. A comma inside braces is part of
/// a pattern, not a separator.
pub fn split_outside_braces(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            // A `}` that closes nothing leaves the depth at none.
            b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&text[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Whether the folder names `path` match the pattern's `pattern`, filling
/// a table over pairs of pattern and path folders once each, so `**` never
/// backtracks.
fn folders(pattern: &[&str], path: &[&str]) -> bool {
    // `reached[at]`: whether the pattern's folders so far match `path[..at]`.
    let mut reached = vec![false; path.len() + 1];
    reached[0] = true;
    for &part in pattern {
        let mut next = vec![false; path.len() + 1];
        if part == "**" {
            // Any number of folders, none included, after a match so far.
            let mut any = false;
            for (at, &was) in reached.iter().enumerate() {
                any |= was;
                next[at] = any;
            }
        } else {
            for (at, name) in path.iter().enumerate() {
                next[at + 1] = reached[at] && name_matches(part.as_bytes(), name.as_bytes());
            }
        }
        reached = next;
    }
    reached[path.len()]
}

/// One step of a folder's name pattern.
enum Token<'p> {
    /// `*`: any characters.
    Star,
    /// `?`: one character.
    One,
    /// `[...]`: one character of the set, or outside it when negated.
    Set(Members<'p>, bool),
    /// A character that stands for itself.
    Byte(u8),
}

impl Token<'_> {
    /// Whether this one-character step takes `byte`.
    fn takes(&self, byte: u8) -> bool {
        match self {
            Token::Star => false,
            Token::One => true,
            Token::Set(members, negated) => members.contains(byte) != *negated,
            Token::Byte(own) => *own == byte,
        }
    }
}

/// The steps of a folder's name pattern.
fn tokens(pattern: &[u8]) -> Vec<Token<'_>> {
    let mut found = Vec::new();
    let mut rest = pattern;
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        found.push(match byte {
            b'*' => Token::Star,
            b'?' => Token::One,
            b'[' => match set(after) {
                Some((members, negated, past)) => {
                    rest = past;
                    Token::Set(members, negated)
                }
                // A `[` that closes nothing is itself.
                None => Token::Byte(b'['),
            },
            byte => Token::Byte(byte),
        });
    }
    found
}

/// Whether one folder's `name` matches `pattern`. Every other step takes
/// one character, so on a mismatch only the last `*` takes one more: at
/// most the pattern's length times the name's length steps.
fn name_matches(pattern: &[u8], name: &[u8]) -> bool {
    let tokens = tokens(pattern);
    let (mut step, mut at) = (0, 0);
    // The last `*` passed, and where in `name` what follows it starts.
    let mut star: Option<(usize, usize)> = None;
    while at < name.len() {
        match tokens.get(step) {
            Some(Token::Star) => {
                star = Some((step, at));
                step += 1;
            }
            Some(token) if token.takes(name[at]) => {
                step += 1;
                at += 1;
            }
            _ => match star {
                Some((star_step, from)) => {
                    star = Some((star_step, from + 1));
                    step = star_step + 1;
                    at = from + 1;
                }
                None => return false,
            },
        }
    }
    tokens[step..]
        .iter()
        .all(|token| matches!(token, Token::Star))
}

/// The members of a set.
struct Members<'p>(&'p [u8]);

impl Members<'_> {
    fn contains(&self, byte: u8) -> bool {
        let mut at = 0;
        while at < self.0.len() {
            if at + 2 < self.0.len() && self.0[at + 1] == b'-' {
                if (self.0[at]..=self.0[at + 2]).contains(&byte) {
                    return true;
                }
                at += 3;
            } else {
                if self.0[at] == byte {
                    return true;
                }
                at += 1;
            }
        }
        false
    }
}

/// The set that `pattern`, just past its `[`, opens: its members, whether
/// it is negated, and the pattern after its `]`.
fn set(pattern: &[u8]) -> Option<(Members<'_>, bool, &[u8])> {
    let (negated, body) = match pattern.first() {
        Some(b'!' | b'^') => (true, &pattern[1..]),
        _ => (false, pattern),
    };
    // A `]` first is a member, not the end.
    let close = body.iter().skip(1).position(|&byte| byte == b']')? + 1;
    Some((Members(&body[..close]), negated, &body[close + 1..]))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::matches;

    #[test]
    fn a_double_star_matches_any_number_of_folders_none_included() {
        assert!(matches(
            "**/monorepo/RULES.md",
            "/home/me/monorepo/RULES.md"
        ));
        assert!(matches("/a/**/b.md", "/a/b.md"));
        assert!(matches("/a/**/b.md", "/a/x/y/b.md"));
        assert!(matches(
            "**/packages/web/**",
            "/r/packages/web/src/RULES.md"
        ));
        assert!(!matches(
            "**/packages/web/**",
            "/r/packages/webapp/RULES.md"
        ));
        // A relative-style pattern never matches an absolute path.
        assert!(!matches("packages/RULES.md", "/r/packages/RULES.md"));
    }

    #[test]
    fn a_star_and_a_question_mark_stay_within_one_folders_name() {
        assert!(matches("src/*.ts", "src/main.ts"));
        assert!(!matches("src/*.ts", "src/deep/main.ts"));
        assert!(matches("src/?.ts", "src/a.ts"));
        assert!(!matches("src/?.ts", "src/ab.ts"));
        assert!(matches("*", ".hidden"));
    }

    #[test]
    fn braces_offer_choices_and_nest() {
        assert!(matches("src/**/*.{ts,tsx}", "src/a/b.tsx"));
        assert!(!matches("src/**/*.{ts,tsx}", "src/a/b.js"));
        assert!(matches("{a,b/{c,d}}/x", "b/d/x"));
        // A brace with no comma is itself.
        assert!(matches("{a}/x", "{a}/x"));
    }

    #[test]
    fn a_set_matches_one_character_of_it_or_outside_it() {
        assert!(matches("v[0-9].md", "v7.md"));
        assert!(!matches("v[!0-9].md", "v7.md"));
        assert!(matches("v[^0-9].md", "vx.md"));
        assert!(matches("[]x].md", "].md"));
        // A `[` that closes nothing is itself.
        assert!(matches("a[b.md", "a[b.md"));
    }

    #[test]
    fn braces_that_would_explode_are_cut_at_a_bound() {
        let pattern = "{a,b}".repeat(20);
        assert!(matches(&pattern, &"a".repeat(20)));
    }

    /// Runs `check` and fails when it takes longer than [`GENEROUS`]: each
    /// pattern below takes microseconds matched in polynomial time, and
    /// minutes matched by backtracking.
    fn quickly(check: impl FnOnce()) {
        const GENEROUS: Duration = Duration::from_secs(5);
        let started = Instant::now();
        check();
        assert!(started.elapsed() < GENEROUS, "took {:?}", started.elapsed());
    }

    #[test]
    fn many_double_stars_against_a_deep_path_take_no_time() {
        let pattern = format!("{}x.none", "**/".repeat(14));
        let deep: String = (0..20).map(|n| format!("/f{n}")).collect();
        quickly(|| {
            assert!(!matches(&pattern, &format!("{deep}/RULES.md")));
            assert!(matches(&pattern, &format!("{deep}/x.none")));
        });
    }

    #[test]
    fn many_stars_against_a_long_name_take_no_time() {
        let pattern = format!("{}b", "*a".repeat(10));
        let name = "a".repeat(40);
        quickly(|| {
            assert!(!matches(&pattern, &name));
            assert!(matches(&pattern, &format!("{name}b")));
            assert!(matches("*[!b]?*a", "xyzba"));
        });
    }
}

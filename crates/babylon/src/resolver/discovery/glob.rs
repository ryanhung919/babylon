//! Glob patterns over paths with `/` between folders, for exclusion patterns
//! and the paths a rule names
//! ([`Exclusion::Patterns`](crate::resolver::Exclusion::Patterns)).
//!
//! `**` as a whole folder name matches any number of folders, none
//! included; `*` matches any characters within one folder's name and `?`
//! one; `[...]` matches one character of a set (`[!...]` or `[^...]` one
//! outside it, `a-z` a range); `{a,b}` matches either, and nests. A name
//! starting with `.` is matched like any other.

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
                for choice in choices(&one[open + 1..close]).into_iter().rev() {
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

/// The comma-separated choices inside a brace, split at its own depth.
fn choices(inside: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (at, byte) in inside.bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b',' if depth == 0 => {
                found.push(&inside[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    found.push(&inside[start..]);
    found
}

/// Whether the folder names `path` match the pattern's `pattern`.
fn folders(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| folders(rest, &path[skip..])),
        Some((first, rest)) => match path.split_first() {
            Some((name, path)) => {
                name_matches(first.as_bytes(), name.as_bytes()) && folders(rest, path)
            }
            None => false,
        },
    }
}

/// Whether one folder's `name` matches `pattern`.
fn name_matches(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|skip| name_matches(rest, &name[skip..])),
        Some((b'?', rest)) => !name.is_empty() && name_matches(rest, &name[1..]),
        Some((b'[', rest)) => match (set(rest), name.split_first()) {
            (Some((members, negated, after)), Some((&byte, name))) => {
                (members.contains(byte) != negated) && name_matches(after, name)
            }
            // A `[` that closes nothing is itself.
            (None, Some((&b'[', name))) => name_matches(rest, name),
            _ => false,
        },
        Some((&byte, rest)) => name.first() == Some(&byte) && name_matches(rest, &name[1..]),
    }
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
}

//! Reading `@path` imports out of the text of an instruction version's file
//! ([`Imports::At`](crate::resolver::Imports::At)).

/// The paths `text` imports, in order, as spelt: each `@` at the start of a
/// line or after whitespace starts one, which runs to the next whitespace
/// or backtick. Code spans and fenced code blocks import nothing, so a
/// path can be mentioned there without being imported.
pub fn spelled(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    // The fence that opened the code block the line is in.
    let mut fence: Option<&str> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = ["```", "~~~"]
            .into_iter()
            .find(|open| trimmed.starts_with(open))
        {
            fence = Some(open);
            continue;
        }
        in_line(line, &mut found);
    }
    found
}

/// Adds the imports of one line outside a code block to `found`.
fn in_line<'t>(line: &'t str, found: &mut Vec<&'t str>) {
    let mut in_code = false;
    let mut after_space = true;
    let mut chars = line.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == '`' {
            in_code = !in_code;
            after_space = false;
            continue;
        }
        if c == '@' && after_space && !in_code {
            let rest = &line[at + 1..];
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '`')
                .unwrap_or(rest.len());
            if end > 0 {
                found.push(&rest[..end]);
            }
            // Skip the path; what ends it is read next.
            let mut skipped = 0;
            while skipped < end {
                let Some((_, c)) = chars.next() else { break };
                skipped += c.len_utf8();
            }
            after_space = false;
            continue;
        }
        after_space = c.is_whitespace();
    }
}

#[cfg(test)]
mod tests {
    use super::spelled;

    #[test]
    fn an_import_starts_a_line_or_follows_whitespace() {
        assert_eq!(
            spelled("@RULES.md\nSee @docs/a.md and\t@../b.md.\n"),
            ["RULES.md", "docs/a.md", "../b.md."]
        );
    }

    #[test]
    fn an_at_sign_inside_a_word_is_no_import() {
        assert_eq!(spelled("mail me@example.com or @ alone\n"), [] as [&str; 0]);
    }

    #[test]
    fn code_spans_and_fenced_blocks_import_nothing() {
        let text = "Write `@kept.md` literally, but @taken.md counts.\n\
                    ```\n@fenced.md\n```\n\
                    ~~~text\n@tilde.md\n~~~\n\
                    @after.md\n";
        assert_eq!(spelled(text), ["taken.md", "after.md"]);
    }

    #[test]
    fn a_path_ends_at_a_backtick_and_the_span_after_it_is_code() {
        assert_eq!(spelled("@a.md`@b.md` @c.md\n"), ["a.md", "c.md"]);
    }

    #[test]
    fn a_path_with_letters_beyond_ascii_is_kept_whole() {
        assert_eq!(spelled("@règles.md @naïve.md\n"), ["règles.md", "naïve.md"]);
    }
}

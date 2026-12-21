//! Reading `@path` imports out of the text of an instruction version's file
//! ([`Imports::At`](crate::resolver::Imports::At)).
//! Code spans and fenced code blocks follow CommonMark: a code span can run
//! on to the next line of its paragraph, and a fence is opened by a line
//! indented at most three spaces.

use std::borrow::Cow;

/// The paths `text` imports, in order: each `@` at the start of a line or
/// after whitespace starts one, which runs to the next whitespace or
/// backtick. A backslash before a space keeps the space in the path, and
/// is dropped. A path that starts with a quote is no import, with or
/// without backslashes. Code spans and fenced code blocks import nothing,
/// so a path can be mentioned there without being imported.
pub fn spelled(text: &str) -> Vec<Cow<'_, str>> {
    let mut found = Vec::new();
    // The fence that opened the code block the line is in.
    let mut fence: Option<Fence> = None;
    // The paragraph read so far, by byte offsets into `text`: a code span
    // can cross its lines, never its end.
    let mut paragraph: Option<(usize, usize)> = None;
    let mut end = 0;
    for whole in text.split_inclusive('\n') {
        let start = end;
        end += whole.len();
        let line = whole.trim_end_matches(['\n', '\r']);
        if let Some(open) = &fence {
            if open.closed_by(line) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = Fence::opened_by(line) {
            flush(text, &mut paragraph, &mut found);
            fence = Some(open);
            continue;
        }
        if line.trim().is_empty() {
            flush(text, &mut paragraph, &mut found);
            continue;
        }
        match block_start(line) {
            Some(Block::Heading) => {
                flush(text, &mut paragraph, &mut found);
                in_text(&text[start..end], &mut found);
                continue;
            }
            Some(Block::Item) => flush(text, &mut paragraph, &mut found),
            None => {}
        }
        paragraph = Some((paragraph.map_or(start, |(open, _)| open), end));
    }
    flush(text, &mut paragraph, &mut found);
    found
}

/// Adds the imports of the paragraph read so far, if any, to `found`, and
/// ends it.
fn flush<'t>(text: &'t str, paragraph: &mut Option<(usize, usize)>, found: &mut Vec<Cow<'t, str>>) {
    if let Some((start, end)) = paragraph.take() {
        in_text(&text[start..end], found);
    }
}

/// A line that starts a block of its own, which ends the paragraph before
/// it.
enum Block {
    /// A heading: one line, a paragraph of its own.
    Heading,
    /// A list item or a quotation, whose next lines can continue it.
    Item,
}

/// The block `line` starts, if any, by CommonMark: indented at most three
/// spaces, a heading is one to six `#` then a space or the line's end; a
/// list item is `-`, `*` or `+`, or digits then `.` or `)`, then a space; a
/// quotation is `>`.
fn block_start(line: &str) -> Option<Block> {
    let rest = unindented(line)?;
    let hashes = run(rest, b'#');
    if (1..=6).contains(&hashes)
        && rest[hashes..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    {
        return Some(Block::Heading);
    }
    if rest.starts_with('>') {
        return Some(Block::Item);
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let marker = match rest.as_bytes().first()? {
        b'-' | b'*' | b'+' => 1,
        _ if (1..=9).contains(&digits)
            && matches!(rest.as_bytes().get(digits), Some(b'.' | b')')) =>
        {
            digits + 1
        }
        _ => return None,
    };
    rest[marker..]
        .starts_with([' ', '\t'])
        .then_some(Block::Item)
}

/// `line` past an indentation of at most three spaces; `None` when it is
/// indented more, or by a tab, which counts as four.
fn unindented(line: &str) -> Option<&str> {
    let spaces = run(line, b' ');
    (spaces <= 3 && !line[spaces..].starts_with('\t')).then(|| &line[spaces..])
}

/// The run of backticks or tildes that opened a fenced code block.
struct Fence {
    mark: u8,
    length: usize,
}

impl Fence {
    /// The fence `line` opens: indented at most three spaces, three or
    /// more backticks or tildes, and for backticks no backtick after them,
    /// which would make a code span.
    fn opened_by(line: &str) -> Option<Fence> {
        let trimmed = unindented(line)?;
        let mark = *trimmed.as_bytes().first()?;
        if mark != b'`' && mark != b'~' {
            return None;
        }
        let length = run(trimmed, mark);
        let after = &trimmed[length..];
        if length < 3 || (mark == b'`' && after.contains('`')) {
            return None;
        }
        Some(Fence { mark, length })
    }

    /// Whether `line` closes this fence: indented at most three spaces, a
    /// run of its own mark at least as long as the one that opened it,
    /// with nothing after it but spaces.
    fn closed_by(&self, line: &str) -> bool {
        let Some(trimmed) = unindented(line) else {
            return false;
        };
        let length = run(trimmed, self.mark);
        length >= self.length && trimmed[length..].trim().is_empty()
    }
}

/// How many times `mark` repeats at the start of `text`.
fn run(text: &str, mark: u8) -> usize {
    text.bytes().take_while(|&byte| byte == mark).count()
}

/// Adds the imports of one paragraph or heading, outside a code block, to
/// `found`.
fn in_text<'t>(line: &'t str, found: &mut Vec<Cow<'t, str>>) {
    let mut after_space = true;
    let mut at = 0;
    while let Some(c) = line[at..].chars().next() {
        match c {
            '`' => {
                // A code span runs to the next run of exactly as many
                // backticks; a run with none is plain text.
                let length = run(&line[at..], b'`');
                at += length;
                at += span_end(&line[at..], length).unwrap_or(0);
                after_space = false;
            }
            '\\' if line[at + 1..].starts_with('`') => {
                // An escaped backtick opens no span.
                at += 2;
                after_space = false;
            }
            '@' if after_space && line[at + 1..].starts_with(['"', '\'']) => {
                // A path wrapped in quotes is no import.
                at += 1;
                after_space = false;
            }
            '@' if after_space => {
                let (path, length) = path(&line[at + 1..]);
                if !path.is_empty() {
                    found.push(path);
                }
                // What ends the path is read next.
                at += 1 + length;
                after_space = false;
            }
            _ => {
                after_space = c.is_whitespace();
                at += c.len_utf8();
            }
        }
    }
}

/// Where in `text` a code span opened by `length` backticks ends: just
/// past the first run of exactly `length` backticks.
fn span_end(text: &str, length: usize) -> Option<usize> {
    let mut at = 0;
    while let Some(start) = text[at..].find('`') {
        let start = at + start;
        let found = run(&text[start..], b'`');
        if found == length {
            return Some(start + found);
        }
        at = start + found;
    }
    None
}

/// The import path at the start of `text`, with each backslash before a
/// space dropped, and how many bytes of `text` it was spelt with.
fn path(text: &str) -> (Cow<'_, str>, usize) {
    let mut end = 0;
    let mut escaped = false;
    loop {
        let rest = &text[end..];
        if rest.starts_with("\\ ") {
            end += 2;
            escaped = true;
            continue;
        }
        match rest.chars().next() {
            Some(c) if !c.is_whitespace() && c != '`' => end += c.len_utf8(),
            _ => break,
        }
    }
    let spelt = &text[..end];
    let path = if escaped {
        Cow::Owned(spelt.replace("\\ ", " "))
    } else {
        Cow::Borrowed(spelt)
    };
    (path, end)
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
    fn a_fence_closes_only_on_its_own_character_at_least_as_long_and_alone() {
        let text = "````\n```\n@in-backticks.md\n```\n````\n\
                    ~~~\n```\n@in-tildes.md\n~~~~\n\
                    ```\n@in-info.md\n```not a close\n@still-in.md\n```\n\
                    @after.md\n";
        assert_eq!(spelled(text), ["after.md"]);
    }

    #[test]
    fn a_backtick_line_with_a_backtick_after_the_run_opens_no_fence() {
        assert_eq!(spelled("``` `x` ```\n@taken.md\n"), ["taken.md"]);
    }

    #[test]
    fn a_code_span_closes_only_on_a_run_as_long_as_the_one_that_opened_it() {
        assert_eq!(spelled("``a ` @inside.md`` @out.md\n"), ["out.md"]);
        // An unmatched run is plain text.
        assert_eq!(
            spelled("Press the ` key, then see @docs/keys.md\n"),
            ["docs/keys.md"]
        );
        assert_eq!(spelled("`` @a.md ` @b.md\n"), ["a.md", "b.md"]);
        // An escaped backtick opens nothing either.
        assert_eq!(spelled("Type \\` then @x.md \\`\n"), ["x.md"]);
    }

    #[test]
    fn a_backslash_before_a_space_keeps_the_space_in_the_path() {
        assert_eq!(
            spelled("- API conventions @Design\\ Docs/api-conventions.md and @b.md\n"),
            ["Design Docs/api-conventions.md", "b.md"]
        );
        assert_eq!(spelled("@a\\ b\\ c.md\n"), ["a b c.md"]);
        // Without the backslash the path ends at the space.
        assert_eq!(spelled("@Design Docs/api.md\n"), ["Design"]);
    }

    #[test]
    fn a_path_wrapped_in_quotes_is_no_import_with_or_without_backslashes() {
        assert_eq!(
            spelled("@\"Design Docs/api.md\" @'b.md' @\"Design\\ Docs/c.md\" @d.md\n"),
            ["d.md"]
        );
    }

    #[test]
    fn a_code_span_runs_on_to_the_next_line_of_its_paragraph() {
        assert_eq!(
            spelled("Write `the import\n@kept.md` literally, then @taken.md\n"),
            ["taken.md"]
        );
    }

    #[test]
    fn a_code_span_ends_with_its_paragraph() {
        // A blank line, a heading and a list item each end a paragraph, so
        // the lone backtick before them opens no span across them.
        assert_eq!(spelled("A ` here\n\n@a.md and ` there\n"), ["a.md"]);
        assert_eq!(spelled("A ` here\n# @b.md `\n"), ["b.md"]);
        assert_eq!(spelled("- one `\n- @c.md `\n"), ["c.md"]);
        assert_eq!(spelled("> one `\n2. @d.md `\n"), ["d.md"]);
    }

    #[test]
    fn a_fence_indented_more_than_three_spaces_opens_nothing() {
        assert_eq!(
            spelled("   ```\n@in-fence.md\n   ```\n    ```\n@taken.md\n\n\t```\n@also.md\n"),
            ["taken.md", "also.md"]
        );
        // A closer indented four spaces closes nothing either.
        assert_eq!(
            spelled("```\n    ```\n@inside.md\n```\n@out.md\n"),
            ["out.md"]
        );
    }

    #[test]
    fn a_path_with_letters_beyond_ascii_is_kept_whole() {
        assert_eq!(spelled("@règles.md @naïve.md\n"), ["règles.md", "naïve.md"]);
    }
}

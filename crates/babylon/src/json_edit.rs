//! Editing JSON as text, so that everything an edit does not touch stays
//! byte for byte as it was: key order, indentation, number spellings, even
//! odd spacing.
//!
//! Parsing a file into values and writing it back would reformat all of it.
//! Instead the functions here find where things are in the text (a `Span`
//! is a range of byte positions) and the edits splice text in or out at
//! those positions.
//!
//! The text must already be known to be valid JSON (the caller checks with
//! `serde_json`). The scanner below relies on that to stay small. Given
//! anything else it returns `None`; it never panics and never loops.

use std::ops::Range;

/// A range of byte positions in the text.
pub type Span = Range<usize>;

/// One `"key": value` of an object.
pub struct Member {
    /// The key, decoded.
    pub key: String,
    /// From the key's opening quote to the end of the value.
    pub span: Span,
    /// The value alone.
    pub value: Span,
}

/// The position of the first byte at or after `at` that is not JSON
/// whitespace.
fn skip_whitespace(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    while matches!(bytes.get(at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        at += 1;
    }
    at
}

/// The position just after the string whose opening quote is at `at`.
fn string_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(at) != Some(&b'"') {
        return None;
    }
    let mut at = at + 1;
    loop {
        match bytes.get(at)? {
            b'"' => return Some(at + 1),
            // A backslash escapes the next byte, which may be a quote.
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
}

/// The position just after the value that starts at `at`.
fn value_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    match bytes.get(at)? {
        b'"' => string_end(text, at),
        b'{' | b'[' => {
            // Count brackets until the one at `at` is closed, stepping
            // over strings, which may hold brackets of their own.
            let mut depth = 0usize;
            let mut at = at;
            loop {
                match bytes.get(at)? {
                    b'"' => {
                        at = string_end(text, at)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(at + 1);
                        }
                    }
                    _ => {}
                }
                at += 1;
            }
        }
        // A number, `true`, `false` or `null` runs to the next delimiter.
        _ => {
            let mut end = at;
            while !matches!(
                bytes.get(end),
                None | Some(b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
            ) {
                end += 1;
            }
            (end > at).then_some(end)
        }
    }
}

/// The span of the one value the text holds, without the whitespace around
/// it.
pub fn root(text: &str) -> Option<Span> {
    let start = skip_whitespace(text, 0);
    Some(start..value_end(text, start)?)
}

/// The first byte of the value at `span`: `{` for an object, `[` for an
/// array, and so on.
pub fn kind(text: &str, span: &Span) -> Option<u8> {
    text.as_bytes().get(span.start).copied()
}

/// The members of the object at `object`, in the order written.
pub fn members(text: &str, object: &Span) -> Option<Vec<Member>> {
    if kind(text, object) != Some(b'{') {
        return None;
    }
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = skip_whitespace(text, object.start + 1);
    if bytes.get(at) == Some(&b'}') {
        return Some(found);
    }
    loop {
        let key_end = string_end(text, at)?;
        let key: String = serde_json::from_str(text.get(at..key_end)?).ok()?;
        let colon = skip_whitespace(text, key_end);
        if bytes.get(colon) != Some(&b':') {
            return None;
        }
        let value_start = skip_whitespace(text, colon + 1);
        let value = value_start..value_end(text, value_start)?;
        let next = skip_whitespace(text, value.end);
        found.push(Member {
            key,
            span: at..value.end,
            value,
        });
        match bytes.get(next)? {
            b',' => at = skip_whitespace(text, next + 1),
            b'}' => return Some(found),
            _ => return None,
        }
    }
}

/// What looking for a key in an object found.
pub enum Lookup {
    /// The member with the key.
    Found(Member),
    /// The object has no member with the key.
    Absent,
}

/// The member of the object at `object` with the key `key`. When a key is
/// written twice the last one counts, as it does for Claude Code and every
/// other JSON reader.
pub fn member(text: &str, object: &Span, key: &str) -> Option<Lookup> {
    let found = members(text, object)?
        .into_iter()
        .rev()
        .find(|member| member.key == key);
    Some(found.map_or(Lookup::Absent, Lookup::Found))
}

/// The spans of the items of the array at `array`, in order.
pub fn items(text: &str, array: &Span) -> Option<Vec<Span>> {
    if kind(text, array) != Some(b'[') {
        return None;
    }
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = skip_whitespace(text, array.start + 1);
    if bytes.get(at) == Some(&b']') {
        return Some(found);
    }
    loop {
        let item = at..value_end(text, at)?;
        let next = skip_whitespace(text, item.end);
        found.push(item);
        match bytes.get(next)? {
            b',' => at = skip_whitespace(text, next + 1),
            b']' => return Some(found),
            _ => return None,
        }
    }
}

/// The text with `span` replaced by `with`.
pub fn replace(text: &str, span: &Span, with: &str) -> Option<String> {
    Some(format!(
        "{}{with}{}",
        text.get(..span.start)?,
        text.get(span.end..)?
    ))
}

/// The text without entry number `index` of a container (an object or an
/// array), where `entries` are the spans of all its entries in order: for
/// an object each member's `span`, for an array each item. The comma that
/// went with the entry goes too, and a container left with nothing becomes
/// `{}` or `[]`.
pub fn remove(text: &str, container: &Span, entries: &[Span], index: usize) -> Option<String> {
    let entry = entries.get(index)?;
    let cut = if entries.len() == 1 {
        // Everything between the brackets.
        container.start + 1..container.end.checked_sub(1)?
    } else if index + 1 == entries.len() {
        // The last entry: from the end of the one before, which takes the
        // comma between them.
        entries.get(index - 1)?.end..entry.end
    } else {
        // Up to the start of the next entry, which takes the comma after.
        entry.start..entries.get(index + 1)?.start
    };
    replace(text, &cut, "")
}

/// The whitespace `at`'s line starts with: the indentation of whatever
/// begins there.
pub fn indentation(text: &str, at: usize) -> &str {
    let line_start = text[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let line = &text[line_start..at];
    let width = line
        .bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    &line[..width]
}

/// One level of indentation as this document writes it: what its first
/// member is indented by, or two spaces when that cannot be told.
pub fn indent_unit(text: &str) -> String {
    let unit = root(text)
        .and_then(|root| members(text, &root))
        .and_then(|members| members.first().map(|member| member.span.start))
        .filter(|start| text[..*start].ends_with([' ', '\t']))
        .map(|start| indentation(text, start).to_string())
        .unwrap_or_default();
    if unit.is_empty() {
        "  ".to_string()
    } else {
        unit
    }
}

/// The text with one more entry at the end of a container. `entries` are
/// the spans of its present entries, as for [`remove`]. `render` is given
/// the indentation the new entry's first line gets and returns the entry
/// as text, its later lines indented to match.
///
/// A container written on one line gets the entry on that line. Otherwise
/// the entry goes on a line of its own, indented like its neighbours.
pub fn append(
    text: &str,
    container: &Span,
    entries: &[Span],
    unit: &str,
    render: impl Fn(&str) -> String,
) -> Option<String> {
    let close = container.end.checked_sub(1)?;
    match entries.last() {
        Some(last) => {
            let first = entries.first()?;
            let on_own_lines = text.get(container.start..first.start)?.contains('\n');
            let addition = if on_own_lines {
                let indent = indentation(text, first.start);
                format!(",\n{indent}{}", render(indent))
            } else {
                format!(", {}", render(indentation(text, container.start)))
            };
            replace(text, &(last.end..last.end), &addition)
        }
        None => {
            let outer = indentation(text, container.start);
            let inner = format!("{outer}{unit}");
            let addition = format!("\n{inner}{}\n{outer}", render(&inner));
            replace(text, &(container.start + 1..close), &addition)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_step_over_strings_that_hold_brackets_quotes_and_commas() {
        let text = r#"{ "a": "x\"}],", "b": [1, {"c": "]"}, "\\"], "a": null }"#;
        let root = root(text).expect("root");
        let members = members(text, &root).expect("members");
        let found: Vec<(&str, &str)> = members
            .iter()
            .map(|member| (member.key.as_str(), &text[member.value.clone()]))
            .collect();
        assert_eq!(
            found,
            [
                ("a", r#""x\"}],""#),
                ("b", r#"[1, {"c": "]"}, "\\"]"#),
                ("a", "null")
            ]
        );
        // The later of two equal keys counts.
        let Lookup::Found(a) = member(text, &root, "a").expect("scans") else {
            panic!("no member `a`");
        };
        assert_eq!(&text[a.value], "null");
        let items = items(text, &members[1].value).expect("items");
        let found: Vec<&str> = items.iter().map(|item| &text[item.clone()]).collect();
        assert_eq!(found, ["1", r#"{"c": "]"}"#, r#""\\""#]);
    }

    #[test]
    fn removing_an_entry_takes_its_comma_and_leaves_the_rest_untouched() {
        let text = "[\n  1,\n  2,\n  3\n]";
        let array = root(text).expect("root");
        let entries = items(text, &array).expect("items");
        assert_eq!(
            remove(text, &array, &entries, 0).as_deref(),
            Some("[\n  2,\n  3\n]")
        );
        assert_eq!(
            remove(text, &array, &entries, 1).as_deref(),
            Some("[\n  1,\n  3\n]")
        );
        assert_eq!(
            remove(text, &array, &entries, 2).as_deref(),
            Some("[\n  1,\n  2\n]")
        );
        let one = "{ \"a\": [ 7 ] }";
        let object = root(one).expect("root");
        let entries: Vec<Span> = members(one, &object)
            .expect("members")
            .into_iter()
            .map(|member| member.span)
            .collect();
        assert_eq!(remove(one, &object, &entries, 0).as_deref(), Some("{}"));
    }

    #[test]
    fn appending_follows_the_layout_already_there() {
        let render = |indent: &str| format!("{{\n{indent}  \"n\": 1\n{indent}}}");
        let spread = "{\n    \"list\": [\n        0\n    ]\n}";
        let Lookup::Found(list) =
            member(spread, &root(spread).expect("root"), "list").expect("scans")
        else {
            panic!("no member `list`");
        };
        let array = list.value;
        let entries = items(spread, &array).expect("items");
        assert_eq!(
            append(spread, &array, &entries, "    ", render).as_deref(),
            Some(
                "{\n    \"list\": [\n        0,\n        {\n          \"n\": 1\n        }\n    ]\n}"
            )
        );

        let empty = "{\n    \"list\": []\n}";
        let Lookup::Found(list) =
            member(empty, &root(empty).expect("root"), "list").expect("scans")
        else {
            panic!("no member `list`");
        };
        let array = list.value;
        assert_eq!(
            append(empty, &array, &[], "    ", |_| "0".to_string()).as_deref(),
            Some("{\n    \"list\": [\n        0\n    ]\n}")
        );

        let inline = "[1, 2]";
        let array = root(inline).expect("root");
        let entries = items(inline, &array).expect("items");
        assert_eq!(
            append(inline, &array, &entries, "  ", |_| "3".to_string()).as_deref(),
            Some("[1, 2, 3]")
        );
        assert_eq!(indent_unit(spread), "    ");
        assert_eq!(indent_unit(inline), "  ");
    }

    /// Text that is not JSON gets `None`, not a panic or an endless loop.
    #[test]
    fn broken_text_is_refused_without_a_panic() {
        for text in [
            "",
            "{",
            "[",
            "{\"a\"",
            "{\"a\":",
            "{\"a\":1",
            "[1,",
            "\"abc",
            "\"a\\",
            "{]",
            "[}",
            "{\"a\" 1}",
            "[1 2]",
            "}",
            "]",
            "{\"a\":}",
            "{,}",
        ] {
            let scanned = root(text).and_then(|root| match kind(text, &root) {
                Some(b'{') => members(text, &root).map(|_| ()),
                Some(b'[') => items(text, &root).map(|_| ()),
                _ => Some(()),
            });
            assert!(scanned.is_none(), "{text:?} was accepted");
        }
    }
}

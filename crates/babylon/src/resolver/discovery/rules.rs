//! The paths a rule names ([`Rules`](crate::resolver::Rules)): a `paths:`
//! field in front matter between `---` lines at the top of the file, as a
//! YAML list (a line per item, or `[a, b]`) or as a comma-separated string.
//! Only that field is read.

use super::glob::split_outside_braces;

/// The glob patterns the rule `text` names, or `None` when it names none
/// and so applies everywhere.
pub fn named_paths(text: &str) -> Option<Vec<String>> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let front: Vec<&str> = lines.take_while(|line| line.trim_end() != "---").collect();
    let at = front.iter().position(|line| field(line).is_some())?;
    let value = field(front[at])?.trim();
    let patterns: Vec<String> = if value.is_empty() {
        // A list, an item per line, until a line that is not one.
        front[at + 1..]
            .iter()
            .map(|line| line.trim_start())
            .take_while(|line| line.starts_with('-'))
            .map(|line| unquoted(line[1..].trim()).to_string())
            .collect()
    } else if let Some(inside) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        split(inside)
    } else {
        split(unquoted(value))
    };
    let patterns: Vec<String> = patterns.into_iter().filter(|p| !p.is_empty()).collect();
    (!patterns.is_empty()).then_some(patterns)
}

/// The value of a `paths:` line at the top level of the front matter.
fn field(line: &str) -> Option<&str> {
    line.strip_prefix("paths")?.trim_start().strip_prefix(':')
}

/// The items of a comma-separated list, each unquoted.
fn split(list: &str) -> Vec<String> {
    split_outside_braces(list)
        .into_iter()
        .map(|item| unquoted(item.trim()).to_string())
        .collect()
}

/// `value` without the quotes around it, if it has a pair.
fn unquoted(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inside) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inside;
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::named_paths;

    #[test]
    fn a_rule_without_front_matter_or_paths_names_none() {
        assert_eq!(named_paths("# Style\n\nUse tabs.\n"), None);
        assert_eq!(named_paths("---\ntitle: x\n---\nBody.\n"), None);
        assert_eq!(named_paths("---\npaths: []\n---\n"), None);
    }

    #[test]
    fn paths_are_read_as_a_list_a_line_each() {
        assert_eq!(
            named_paths(
                "---\npaths:\n  - \"src/api/**/*.ts\"\n  - 'lib/*.ts'\n  - tests/**\nother: 1\n---\nBody.\n"
            ),
            Some(vec![
                "src/api/**/*.ts".to_string(),
                "lib/*.ts".to_string(),
                "tests/**".to_string()
            ])
        );
    }

    #[test]
    fn paths_are_read_as_a_bracketed_list_or_a_comma_separated_string() {
        let expected = Some(vec!["src/*.{ts,tsx}".to_string(), "lib/*.ts".to_string()]);
        assert_eq!(
            named_paths("---\npaths: [\"src/*.{ts,tsx}\", lib/*.ts]\n---\n"),
            expected
        );
        assert_eq!(
            named_paths("---\npaths: \"src/*.{ts,tsx}, lib/*.ts\"\n---\n"),
            expected
        );
        assert_eq!(
            named_paths("---\npaths: src/*.{ts,tsx},lib/*.ts\n---\n"),
            expected
        );
    }
}

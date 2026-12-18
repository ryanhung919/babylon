//! Turning a TOML parse error into one line a reader can act on.

/// Describes `error`, found while parsing `text`, as `line N: problem`.
///
/// The `toml` crate's own message spans several lines with a drawing of the
/// offending text; one line suits a terminal message and a JSON field better.
pub fn describe(text: &str, error: &toml::de::Error) -> String {
    let message = error.message().trim_end();
    match error.span() {
        Some(span) => {
            // Line numbers count from 1: one more than the newlines before
            // the error.
            let line = text[..span.start.min(text.len())].matches('\n').count() + 1;
            format!("line {line}: {message}")
        }
        None => message.to_string(),
    }
}

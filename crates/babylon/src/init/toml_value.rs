//! Looks up one key in TOML that a tool or the owner wrote.

use toml::{Table, Value};

/// The value at `keys` in the TOML `text`, or `None` where it has none there.
/// `source` is what an error says cannot be read.
pub fn at(text: &[u8], keys: &[&str], source: &str) -> Result<Option<Value>, String> {
    let table = std::str::from_utf8(text)
        .map_err(|error| error.to_string())
        .and_then(|text| text.parse::<Table>().map_err(|error| error.to_string()))
        .map_err(|error| format!("cannot read {source}: {error}"))?;
    let table = Value::Table(table);
    let found = keys.iter().try_fold(&table, |value, key| value.get(key));
    Ok(found.cloned())
}

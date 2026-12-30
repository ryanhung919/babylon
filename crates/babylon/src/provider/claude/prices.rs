//! What Claude's models charge, from
//! <https://platform.claude.com/docs/en/about-claude/pricing> as it read on
//! 30 December 2026.

use crate::spend::Price;

/// Dollars for a million tokens of input, of what is read from the prompt
/// cache, and of output. Writing to the cache is priced from the input.
type Row = (&'static str, f64, f64, f64);

const PRICES: [Row; 19] = [
    ("claude-fable-5-2", 8.0, 0.2, 40.0),
    ("claude-mythos-5-2", 8.0, 0.2, 40.0),
    ("claude-fable-5-1", 10.0, 0.25, 50.0),
    ("claude-mythos-5-1", 10.0, 0.25, 50.0),
    ("claude-fable-5", 10.0, 1.0, 50.0),
    ("claude-mythos-5", 10.0, 1.0, 50.0),
    ("claude-opus-5-6", 4.0, 0.2, 20.0),
    ("claude-opus-5-5", 4.0, 0.2, 20.0),
    ("claude-opus-5", 5.0, 0.5, 25.0),
    ("claude-opus-4-8", 5.0, 0.5, 25.0),
    ("claude-opus-4-7", 5.0, 0.5, 25.0),
    ("claude-opus-4-6", 5.0, 0.5, 25.0),
    ("claude-opus-4-5", 5.0, 0.5, 25.0),
    ("claude-sonnet-5-6", 2.0, 0.1, 10.0),
    ("claude-sonnet-5-5", 2.0, 0.1, 10.0),
    ("claude-sonnet-5", 2.0, 0.2, 10.0),
    ("claude-sonnet-4-6", 3.0, 0.3, 15.0),
    ("claude-sonnet-4-5", 3.0, 0.3, 15.0),
    ("claude-haiku-4-5", 1.0, 0.1, 5.0),
];

/// Haiku 5.5 charges by the length of the prompt.
const HAIKU_5_5: &str = "claude-haiku-5-5";
const HAIKU_5_5_LONG_PROMPT: u64 = 100_000;

/// The models with a fast mode, which doubles every price.
const FAST: [&str; 5] = [
    "claude-fable-5-2",
    "claude-mythos-5-2",
    "claude-opus-5-6",
    "claude-opus-5-5",
    "claude-opus-5",
];

/// The price of a request to `model` whose prompt is `prompt` tokens long,
/// in fast mode or not, and kept in the United States or not. `None` for a
/// model, or a mode of it, that is not in the tables.
pub fn price(model: &str, prompt: u64, is_fast: bool, is_us_only: bool) -> Option<Price> {
    let model = undated(model);
    let (input, cache_read, output) = if model == HAIKU_5_5 {
        match prompt > HAIKU_5_5_LONG_PROMPT {
            true => (0.5, 0.05, 2.5),
            false => (0.1, 0.01, 0.5),
        }
    } else {
        let &(_, input, cache_read, output) = PRICES.iter().find(|row| row.0 == model)?;
        (input, cache_read, output)
    };
    if is_fast && !FAST.contains(&model) {
        return None;
    }
    let times = if is_fast { 2.0 } else { 1.0 } * if is_us_only { 1.1 } else { 1.0 };
    Some(Price {
        input: input * times,
        cache_write_5m: input * 1.25 * times,
        cache_write_1h: input * 2.0 * times,
        cache_read: cache_read * times,
        output: output * times,
    })
}

/// A model's name without what may follow it: the context size Claude Code
/// adds, as in `claude-opus-5-6[1m]`, and the date of its release.
fn undated(model: &str) -> &str {
    let name = model.split('[').next().unwrap_or(model);
    match name.rsplit_once('-') {
        Some((name, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rates(price: Option<Price>) -> Option<[f64; 5]> {
        price.map(|p| {
            [
                p.input,
                p.cache_write_5m,
                p.cache_write_1h,
                p.cache_read,
                p.output,
            ]
        })
    }

    /// Each row copied by hand from the page's own table.
    #[test]
    fn a_model_has_the_five_prices_of_the_published_table() {
        let opus = Some([4.0, 5.0, 8.0, 0.2, 20.0]);
        assert_eq!(rates(price("claude-opus-5-6", 9, false, false)), opus);
        assert_eq!(rates(price("claude-opus-5-6[1m]", 9, false, false)), opus);
        assert_eq!(
            rates(price("claude-haiku-4-5-20251001", 9, false, false)),
            Some([1.0, 1.25, 2.0, 0.1, 5.0])
        );
        assert_eq!(
            rates(price("claude-opus-5-6", 9, true, false)),
            Some([8.0, 10.0, 16.0, 0.4, 40.0])
        );
    }

    #[test]
    fn haiku_5_5_costs_five_times_as_much_over_100_000_tokens() {
        assert_eq!(
            rates(price("claude-haiku-5-5", 100_000, false, false)),
            Some([0.1, 0.125, 0.2, 0.01, 0.5])
        );
        assert_eq!(
            rates(price("claude-haiku-5-5", 100_001, false, false)),
            Some([0.5, 0.625, 1.0, 0.05, 2.5])
        );
    }

    #[test]
    fn a_model_or_a_mode_that_is_not_published_has_no_price() {
        assert_eq!(price("claude-opus-9", 9, false, false), None);
        assert_eq!(price("claude-sonnet-5-6", 9, true, false), None);
    }
}

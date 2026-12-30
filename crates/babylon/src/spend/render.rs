//! The text and the JSON of a [`Report`].

use std::time::Duration;

use serde::Serialize;

use super::{Groups, Report, StartingPrompt};

/// Renders the report as the complete text to write to standard output.
pub fn render(report: &Report, json: bool) -> Result<String, String> {
    if json {
        render_json(report)
    } else {
        Ok(render_text(report))
    }
}

fn render_text(report: &Report) -> String {
    let mut out = format!(
        "last {} at API prices: {} for {} in {}\n",
        counted(u64::from(report.days), "day"),
        dollars(report.total.cost),
        counted(report.total.responses, "response"),
        counted(report.conversations as u64, "conversation")
    );
    let kinds = [
        ("project", &report.by_project),
        ("agent", &report.by_agent),
        ("model", &report.by_model),
        ("step", &report.by_step),
    ];
    for (kind, groups) in kinds {
        table(&mut out, kind, groups, report.total.cost);
    }
    let expiries = &report.expiries;
    out.push_str(&format!(
        "\nexpired prompt caches: {}, costing {}",
        expiries.count,
        dollars(expiries.cost)
    ));
    if expiries.count > 0 {
        out.push_str(&format!(
            ", after a median wait of {}",
            waited(expiries.median_wait)
        ));
    }
    out.push_str("\nstarting prompt, median:");
    out.push_str(&format!(
        " {} for a main session, {} for a subagent\n",
        started(&report.main_start),
        started(&report.subagent_start)
    ));
    if !report.unpriced.is_empty() {
        let models: Vec<_> = report
            .unpriced
            .iter()
            .map(|(model, responses)| format!("{model} ({})", counted(*responses, "response")))
            .collect();
        out.push_str(&format!(
            "no known price, so not in the cost: {}\n",
            models.join(", ")
        ));
    }
    if report.skipped_lines > 0 {
        out.push_str(&format!(
            "log lines that could not be read: {}\n",
            report.skipped_lines
        ));
    }
    out
}

/// The groups of one kind, each with its cost, its share and how many
/// responses it has.
fn table(out: &mut String, kind: &str, groups: &Groups, total: f64) {
    let names = groups.iter().map(|(name, _)| name.chars().count());
    let width = names.chain([kind.len()]).max().unwrap_or_default();
    out.push_str(&format!(
        "\n{kind:<width$}  {:>10}  {:>5}  {:>9}\n",
        "cost", "share", "responses"
    ));
    for (name, share) in groups {
        let percent = if total > 0.0 {
            100.0 * share.cost / total
        } else {
            0.0
        };
        out.push_str(&format!(
            "{name:<width$}  {:>10}  {percent:>4.0}%  {:>9}\n",
            dollars(share.cost),
            share.responses
        ));
    }
}

/// `1 response`, `2 responses`.
fn counted(count: u64, thing: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {thing}{plural}")
}

fn dollars(amount: f64) -> String {
    format!("${amount:.2}")
}

fn waited(wait: Duration) -> String {
    let minutes = wait.as_secs() / 60;
    match minutes / 60 {
        0 => format!("{minutes} min"),
        hours => format!("{hours} h {} min", minutes % 60),
    }
}

fn started(prompt: &StartingPrompt) -> String {
    match prompt.conversations {
        0 => "none".to_string(),
        _ => format!("{} tokens", prompt.median_tokens),
    }
}

#[derive(Serialize)]
struct JsonReport<'a> {
    days: u32,
    cost_usd: f64,
    responses: u64,
    conversations: usize,
    tokens: JsonTokens,
    by_project: Vec<JsonGroup<'a>>,
    by_agent: Vec<JsonGroup<'a>>,
    by_model: Vec<JsonGroup<'a>>,
    by_step: Vec<JsonGroup<'a>>,
    cache_expiries: JsonExpiries,
    starting_prompt: JsonStarts,
    unpriced_models: Vec<JsonUnpriced<'a>>,
    skipped_lines: u64,
    unread_files: usize,
}

#[derive(Serialize)]
struct JsonTokens {
    input: u64,
    cache_write_5m: u64,
    cache_write_1h: u64,
    cache_read: u64,
    output: u64,
}

#[derive(Serialize)]
struct JsonGroup<'a> {
    name: &'a str,
    cost_usd: f64,
    responses: u64,
}

#[derive(Serialize)]
struct JsonExpiries {
    count: usize,
    median_wait_seconds: u64,
    cost_usd: f64,
}

#[derive(Serialize)]
struct JsonStarts {
    main_session: JsonStart,
    subagent: JsonStart,
}

#[derive(Serialize)]
struct JsonStart {
    conversations: usize,
    median_tokens: u64,
}

#[derive(Serialize)]
struct JsonUnpriced<'a> {
    model: &'a str,
    responses: u64,
}

fn render_json(report: &Report) -> Result<String, String> {
    let start = |prompt: &StartingPrompt| JsonStart {
        conversations: prompt.conversations,
        median_tokens: prompt.median_tokens,
    };
    let unpriced = report.unpriced.iter();
    let listing = JsonReport {
        days: report.days,
        cost_usd: cents(report.total.cost),
        responses: report.total.responses,
        conversations: report.conversations,
        tokens: JsonTokens {
            input: report.tokens.input,
            cache_write_5m: report.tokens.cache_write_5m,
            cache_write_1h: report.tokens.cache_write_1h,
            cache_read: report.tokens.cache_read,
            output: report.tokens.output,
        },
        by_project: json_groups(&report.by_project),
        by_agent: json_groups(&report.by_agent),
        by_model: json_groups(&report.by_model),
        by_step: json_groups(&report.by_step),
        cache_expiries: JsonExpiries {
            count: report.expiries.count,
            median_wait_seconds: report.expiries.median_wait.as_secs(),
            cost_usd: cents(report.expiries.cost),
        },
        starting_prompt: JsonStarts {
            main_session: start(&report.main_start),
            subagent: start(&report.subagent_start),
        },
        unpriced_models: unpriced
            .map(|(model, responses)| JsonUnpriced {
                model,
                responses: *responses,
            })
            .collect(),
        skipped_lines: report.skipped_lines,
        unread_files: report.unread.len(),
    };
    let mut out = serde_json::to_string(&listing)
        .map_err(|error| format!("cannot write the report as JSON: {error}"))?;
    out.push('\n');
    Ok(out)
}

fn json_groups(groups: &Groups) -> Vec<JsonGroup<'_>> {
    let groups = groups.iter();
    groups
        .map(|(name, share)| JsonGroup {
            name,
            cost_usd: cents(share.cost),
            responses: share.responses,
        })
        .collect()
}

/// `amount` to a hundredth of a cent, without the noise of binary fractions.
fn cents(amount: f64) -> f64 {
    (amount * 1e4).round() / 1e4
}

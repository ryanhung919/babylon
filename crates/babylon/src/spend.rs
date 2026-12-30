//! `babylon spend`: where the usage of the owner's coding agents goes.
//!
//! A provider reads its own session logs into [`Conversation`]s
//! ([`Provider::session_logs`]); this module adds them up by project, agent
//! type, model and kind of step ([`step`]), and [`render`] writes the
//! result. It only reads: nothing is written to disk or sent anywhere.
//!
//! Amounts are what the provider's API would charge for the tokens. A
//! subscription is not billed that way, so there they compare one use with
//! another.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::projects::Resolver;
use crate::provider::Provider;

mod render;
mod step;

pub use render::render;
pub use step::{Step, of_shell};

/// The period `babylon spend` covers when none is given.
const FIVE_MINUTES: Duration = Duration::from_secs(5 * 60);

pub const DEFAULT_DAYS: u32 = 30;

/// The group of what was done outside every project.
const NO_PROJECT: &str = "(no project)";

/// The group of the sessions the owner talks to, beside the agent types.
const MAIN_SESSION: &str = "main session";

/// The tokens of one model response, by how each is charged. The first four
/// make up its prompt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    /// Written to the prompt cache, to be kept for five minutes.
    pub cache_write_5m: u64,
    /// Written to the prompt cache, to be kept for an hour.
    pub cache_write_1h: u64,
    pub cache_read: u64,
    pub output: u64,
}

impl Tokens {
    pub fn prompt(&self) -> u64 {
        self.input + self.cache_written() + self.cache_read
    }

    fn cache_written(&self) -> u64 {
        self.cache_write_5m + self.cache_write_1h
    }

    /// How long what this wrote to the cache is kept, when it wrote any.
    fn cache_kept(&self) -> Option<Duration> {
        match (self.cache_write_1h, self.cache_write_5m) {
            (0, 0) => None,
            (0, _) => Some(FIVE_MINUTES),
            _ => Some(Duration::from_secs(60 * 60)),
        }
    }

    fn add(&mut self, other: &Tokens) {
        self.input += other.input;
        self.cache_write_5m += other.cache_write_5m;
        self.cache_write_1h += other.cache_write_1h;
        self.cache_read += other.cache_read;
        self.output += other.output;
    }
}

/// What a model charges, in US dollars for a million tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Price {
    pub input: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    pub cache_read: f64,
    pub output: f64,
}

impl Price {
    fn of(&self, tokens: &Tokens) -> f64 {
        let charged = [
            (tokens.input, self.input),
            (tokens.cache_write_5m, self.cache_write_5m),
            (tokens.cache_write_1h, self.cache_write_1h),
            (tokens.cache_read, self.cache_read),
            (tokens.output, self.output),
        ];
        charged.iter().map(|&(count, each)| cost(count, each)).sum()
    }
}

/// What `count` tokens cost at `each` dollars for a million.
#[expect(
    clippy::cast_precision_loss,
    reason = "a count of tokens is far below 2^52"
)]
fn cost(count: u64, each: f64) -> f64 {
    count as f64 * each / 1e6
}

/// One response of a model, however many lines the log gives it.
pub struct Response {
    /// The provider's identifier. A resumed or forked session's log repeats
    /// the responses before it under the same one.
    pub id: String,
    pub model: String,
    /// `None` when Babylon knows no price for the model.
    pub price: Option<Price>,
    pub tokens: Tokens,
    pub step: Step,
    /// The working directory of the agent at the time.
    pub cwd: PathBuf,
    /// When its first part was logged, and its last.
    pub started: SystemTime,
    pub ended: SystemTime,
}

/// One agent's responses, in order.
pub struct Conversation {
    /// The session it belongs to; a subagent's is that of the session that
    /// started it.
    pub session: String,
    /// The type of a subagent; `None` for the session itself.
    pub subagent: Option<String>,
    pub responses: Vec<Response>,
}

/// What a provider's session logs hold.
#[derive(Default)]
pub struct SessionLogs {
    pub conversations: Vec<Conversation>,
    /// Lines that could not be read, such as one still being written.
    pub skipped_lines: u64,
    /// Files that could not be read, each with the reason.
    pub unread: Vec<String>,
}

/// One group's share.
#[derive(Default)]
pub struct Share {
    pub cost: f64,
    pub responses: u64,
}

/// The groups of one kind, from the highest cost down.
pub type Groups = Vec<(String, Share)>;

/// Prompt caches that ran out while an agent waited, so that its next
/// request paid to write again what it could have read.
#[derive(Default)]
pub struct Expiries {
    pub count: usize,
    pub median_wait: Duration,
    /// What writing cost above reading.
    pub cost: f64,
}

/// The prompt of the first request of each conversation: what an agent
/// starts with before it has done anything.
#[derive(Default)]
pub struct StartingPrompt {
    pub conversations: usize,
    pub median_tokens: u64,
}

pub struct Report {
    pub days: u32,
    pub conversations: usize,
    pub total: Share,
    pub tokens: Tokens,
    pub by_project: Groups,
    pub by_agent: Groups,
    pub by_model: Groups,
    pub by_step: Groups,
    pub expiries: Expiries,
    pub main_start: StartingPrompt,
    pub subagent_start: StartingPrompt,
    /// Models without a known price, with how many responses each gave.
    /// The report counts those responses and leaves out their cost.
    pub unpriced: Vec<(String, u64)>,
    pub skipped_lines: u64,
    pub unread: Vec<String>,
}

/// Reads the session logs of every provider that has any Babylon can read
/// and reports the last `days` days before `now`.
pub fn spend(
    home: &Path,
    resolver: &Resolver,
    days: u32,
    now: SystemTime,
) -> Result<Report, String> {
    let period = Duration::from_secs(u64::from(days) * 24 * 60 * 60);
    let since = now.checked_sub(period).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut logs = SessionLogs::default();
    for provider in Provider::ALL {
        if let Some(read) = provider.session_logs(home, since)? {
            logs.conversations.extend(read.conversations);
            logs.skipped_lines += read.skipped_lines;
            logs.unread.extend(read.unread);
        }
    }
    let mut projects = ProjectNames::new(resolver, &logs.conversations);
    let name = |conversation: &Conversation, cwd: &Path| projects.name(conversation, cwd);
    Ok(report(logs, days, since, name))
}

/// Adds up `logs` from `since` on. `project` names the project of a working
/// directory in a conversation.
fn report(
    mut logs: SessionLogs,
    days: u32,
    since: SystemTime,
    mut project: impl FnMut(&Conversation, &Path) -> String,
) -> Report {
    // The conversation that gave a response comes before one that repeats it.
    // A full copy starts at the same time: then the first in `logs` gave it,
    // which the provider keeps in one order.
    logs.conversations
        .sort_by_key(|conversation| conversation.responses.first().map(|first| first.started));
    let mut seen = HashSet::new();
    let mut sums = Sums::default();
    let (mut waits, mut lost) = (Vec::new(), 0.0);
    let (mut main_starts, mut subagent_starts) = (Vec::new(), Vec::new());
    let mut conversations = 0;
    for conversation in &logs.conversations {
        let agent = conversation.subagent.as_deref().unwrap_or(MAIN_SESSION);
        let mut previous: Option<&Response> = None;
        let mut kept = FIVE_MINUTES;
        let mut has_counted = false;
        for response in &conversation.responses {
            let before = previous.replace(response);
            let kept_before = kept;
            kept = response.tokens.cache_kept().unwrap_or(kept);
            if !seen.insert(response.id.as_str()) || response.started < since {
                continue;
            }
            has_counted = true;
            sums.add(response, agent, project(conversation, &response.cwd));
            match before {
                Some(before) => {
                    if let Some((wait, cost)) = expiry(before, kept_before, response) {
                        waits.push(wait);
                        lost += cost;
                    }
                }
                None if conversation.subagent.is_some() => {
                    subagent_starts.push(response.tokens.prompt());
                }
                None => main_starts.push(response.tokens.prompt()),
            }
        }
        conversations += usize::from(has_counted);
    }
    Report {
        days,
        conversations,
        total: sums.total,
        tokens: sums.tokens,
        by_project: ranked(sums.by_project),
        by_agent: ranked(sums.by_agent),
        by_model: ranked(sums.by_model),
        by_step: ranked(sums.by_step),
        expiries: Expiries {
            count: waits.len(),
            median_wait: median(waits).unwrap_or_default(),
            cost: lost,
        },
        main_start: starting_prompt(main_starts),
        subagent_start: starting_prompt(subagent_starts),
        unpriced: sums.unpriced.into_iter().collect(),
        skipped_lines: logs.skipped_lines,
        unread: logs.unread,
    }
}

type Shares = BTreeMap<String, Share>;

#[derive(Default)]
struct Sums {
    total: Share,
    tokens: Tokens,
    by_project: Shares,
    by_agent: Shares,
    by_model: Shares,
    by_step: Shares,
    unpriced: BTreeMap<String, u64>,
}

impl Sums {
    fn add(&mut self, response: &Response, agent: &str, project: String) {
        let cost = match &response.price {
            Some(price) => price.of(&response.tokens),
            None => {
                *self.unpriced.entry(response.model.clone()).or_default() += 1;
                0.0
            }
        };
        self.tokens.add(&response.tokens);
        let shares = [
            &mut self.total,
            self.by_project.entry(project).or_default(),
            self.by_agent.entry(agent.to_string()).or_default(),
            self.by_model.entry(response.model.clone()).or_default(),
            self.by_step
                .entry(response.step.name().to_string())
                .or_default(),
        ];
        for share in shares {
            share.cost += cost;
            share.responses += 1;
        }
    }
}

/// How long the agent waited before `response` and what that cost, when the
/// prompt cache `before` left ran out in the meantime: the wait is at least
/// as long as the cache is `kept`, and most of the prompt was written again.
/// Without a known price it is counted at no cost.
/// Another model has a cache of its own, so a change of model is none.
fn expiry(before: &Response, kept: Duration, response: &Response) -> Option<(Duration, f64)> {
    if before.model != response.model {
        return None;
    }
    let wait = response.started.duration_since(before.ended).ok()?;
    let had = before.tokens.prompt();
    let missing = had.saturating_sub(response.tokens.cache_read);
    let rewritten = missing.min(response.tokens.cache_written());
    if wait < kept || rewritten * 2 < had || rewritten == 0 {
        return None;
    }
    let Some(price) = response.price else {
        return Some((wait, 0.0));
    };
    let write = match response.tokens.cache_write_1h {
        0 => price.cache_write_5m,
        _ => price.cache_write_1h,
    };
    Some((wait, cost(rewritten, write - price.cache_read)))
}

fn ranked(shares: Shares) -> Groups {
    let mut groups: Groups = shares.into_iter().collect();
    // Stable, so equal ones stay in the order of their names.
    groups.sort_by(|(_, a), (_, b)| {
        b.cost
            .total_cmp(&a.cost)
            .then(b.responses.cmp(&a.responses))
    });
    groups
}

fn starting_prompt(prompts: Vec<u64>) -> StartingPrompt {
    StartingPrompt {
        conversations: prompts.len(),
        median_tokens: median(prompts).unwrap_or_default(),
    }
}

/// The middle value; of an even number of them, the lower of the two.
fn median<T: Ord>(mut values: Vec<T>) -> Option<T> {
    values.sort_unstable();
    let middle = values.len().saturating_sub(1) / 2;
    values.into_iter().nth(middle)
}

/// The project of each working directory, looked up once.
struct ProjectNames<'a> {
    resolver: &'a Resolver,
    /// Where each session started.
    started_in: HashMap<String, PathBuf>,
    known: HashMap<PathBuf, Option<String>>,
}

impl ProjectNames<'_> {
    fn new<'a>(resolver: &'a Resolver, conversations: &[Conversation]) -> ProjectNames<'a> {
        let sessions = conversations.iter().filter(|c| c.subagent.is_none());
        let started_in = sessions
            .filter_map(|c| Some((c.session.clone(), c.responses.first()?.cwd.clone())))
            .collect();
        ProjectNames {
            resolver,
            started_in,
            known: HashMap::new(),
        }
    }

    /// The project `cwd` is in or, for a folder that belongs to none, such as
    /// a worktree removed since, the one the session started in.
    fn name(&mut self, conversation: &Conversation, cwd: &Path) -> String {
        let started_in = self.started_in.get(&conversation.session).cloned();
        self.project(cwd)
            .or_else(|| self.project(&started_in?))
            .unwrap_or_else(|| NO_PROJECT.to_string())
    }

    fn project(&mut self, folder: &Path) -> Option<String> {
        if let Some(known) = self.known.get(folder) {
            return known.clone();
        }
        let found = self.resolver.resolve(folder).project.map(|found| found.id);
        self.known.insert(folder.to_path_buf(), found.clone());
        found
    }
}

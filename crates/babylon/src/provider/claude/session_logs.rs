//! Reads Claude Code's session logs for `babylon spend`.
//!
//! Claude Code keeps one file of JSON lines for each session,
//! `~/.claude/projects/<folder>/<session>.jsonl`, and one for each subagent
//! of it, `<session>/subagents/agent-<id>.jsonl`, whose type is in the
//! `.meta.json` beside it. A response has one line for each part of it (its
//! text, each tool call), all under the same message `id`. Each line gives
//! the usage known when it was written, so the last one counts.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::value::RawValue;

use super::prices::price;
use super::tool;
use crate::resolver::Tool;
use crate::spend::{Conversation, Response, SessionLogs, Step, Tokens, of_shell};

/// The most files read at once: enough to keep a fast disk busy, and fewer
/// than the processors of any supported machine.
const READERS: usize = 4;

/// What Claude Code names as the model of a message it wrote itself, such as
/// one that says a request failed.
const NO_MODEL: &str = "<synthetic>";

/// Reads every log that changed after `since`, each as a whole.
pub fn read(home: &Path, since: SystemTime) -> Result<SessionLogs, String> {
    let folder = home.join(".claude/projects");
    let mut logs = SessionLogs::default();
    let mut files = Vec::new();
    match fs::read_dir(&folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(logs),
        Err(error) => return Err(format!("cannot read {}: {error}", folder.display())),
        Ok(_) => find(&folder, since, &mut files, &mut logs.unread),
    }
    files.sort();
    let results = in_order(&files, |path| {
        read_file(path).map_err(|error| cannot_read(path, &error))
    });
    for result in results {
        match result {
            Ok((conversation, skipped)) => {
                logs.conversations.push(conversation);
                logs.skipped_lines += skipped;
            }
            Err(problem) => logs.unread.push(problem),
        }
    }
    Ok(logs)
}

/// What `work` gives for each of `items`, in their order, from [`READERS`]
/// threads. The order of the logs decides which of two copies counts, so it
/// must not depend on which thread was first.
fn in_order<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let work_on_some = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return done;
            };
            done.push((at, work(item)));
        }
    };
    let mut results: Vec<_> = thread::scope(|scope| {
        let readers: Vec<_> = (0..READERS).map(|_| scope.spawn(work_on_some)).collect();
        readers
            .into_iter()
            .flat_map(|reader| reader.join().expect("a reader of session logs panicked"))
            .collect()
    });
    results.sort_by_key(|(at, _)| *at);
    results.into_iter().map(|(_, result)| result).collect()
}

fn cannot_read(path: &Path, error: &io::Error) -> String {
    format!("cannot read {}: {error}", path.display())
}

/// Adds the logs below `folder` that changed after `since` to `files`. It
/// follows no symlink, so it always ends.
fn find(folder: &Path, since: SystemTime, files: &mut Vec<PathBuf>, unread: &mut Vec<String>) {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return unread.push(cannot_read(folder, &error)),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // A session that ends meanwhile may take its files with it.
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            find(&path, since, files, unread);
        } else if metadata.is_file()
            && is_log(&path)
            && path
                .extension()
                .is_some_and(|extension| extension == "jsonl")
            && metadata.modified().is_ok_and(|changed| changed >= since)
        {
            files.push(path);
        }
    }
}

/// Whether `path` is where a log is: directly in the folder of its sessions,
/// or below a session's `subagents`. A session keeps other files too, such
/// as long results of its tools.
fn is_log(path: &Path) -> bool {
    let mut folders = path.ancestors().skip(1);
    let is_session = folders
        .nth(1)
        .is_some_and(|folder| folder.ends_with(".claude/projects"));
    is_session || subagents_folder(path).is_some()
}

/// The `subagents` folder that `path` is below.
fn subagents_folder(path: &Path) -> Option<&Path> {
    path.ancestors()
        .find(|folder| folder.file_name().is_some_and(|name| name == "subagents"))
}

/// A line of a log, of which only an `assistant` one is read further.
#[derive(Deserialize)]
struct Line<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
    timestamp: Option<Cow<'a, str>>,
    cwd: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct Message<'a> {
    id: String,
    #[serde(borrow)]
    model: Cow<'a, str>,
    usage: Usage<'a>,
    #[serde(borrow, default)]
    content: Vec<Block<'a>>,
}

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    name: Option<String>,
    #[serde(borrow)]
    input: Option<&'a RawValue>,
}

/// A count too large for any request makes the line unreadable.
#[derive(Deserialize)]
struct Usage<'a> {
    #[serde(default)]
    input_tokens: u32,
    #[serde(default)]
    output_tokens: u32,
    cache_read_input_tokens: Option<u32>,
    cache_creation_input_tokens: Option<u32>,
    /// The same tokens by how long they are kept.
    cache_creation: Option<CacheCreation>,
    #[serde(borrow)]
    speed: Option<Cow<'a, str>>,
    #[serde(borrow)]
    inference_geo: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct CacheCreation {
    #[serde(default)]
    ephemeral_5m_input_tokens: u32,
    #[serde(default)]
    ephemeral_1h_input_tokens: u32,
}

impl Usage<'_> {
    fn tokens(&self) -> Tokens {
        let written = self.cache_creation_input_tokens.unwrap_or_default();
        let kept_an_hour = self
            .cache_creation
            .as_ref()
            .map_or(0, |by_time| by_time.ephemeral_1h_input_tokens);
        let kept_five_minutes = self.cache_creation.as_ref().map_or(written, |by_time| {
            by_time
                .ephemeral_5m_input_tokens
                .max(written.saturating_sub(kept_an_hour))
        });
        Tokens {
            input: self.input_tokens.into(),
            cache_write_5m: kept_five_minutes.into(),
            cache_write_1h: kept_an_hour.into(),
            cache_read: self.cache_read_input_tokens.unwrap_or_default().into(),
            output: self.output_tokens.into(),
        }
    }
}

/// The conversation in the log at `path`, and how many of its lines could
/// not be read.
fn read_file(path: &Path) -> io::Result<(Conversation, u64)> {
    let mut lines = BufReader::with_capacity(1 << 18, File::open(path)?);
    let mut responses: Vec<Response> = Vec::new();
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut skipped = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        if lines.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        match response(&line) {
            Ok(None) => {}
            Ok(Some(part)) => match places.get(&part.id) {
                Some(&at) => add_part(&mut responses[at], part),
                None => {
                    places.insert(part.id.clone(), responses.len());
                    responses.push(part);
                }
            },
            Err(Unreadable) => skipped += 1,
        }
    }
    let (session, subagent) = whose(path);
    let conversation = Conversation {
        session,
        subagent,
        responses,
    };
    Ok((conversation, skipped))
}

/// A later line of the same response: what it adds, and the usage by then.
fn add_part(response: &mut Response, part: Response) {
    response.step = response.step.max(part.step);
    response.started = response.started.min(part.started);
    response.ended = response.ended.max(part.ended);
    response.tokens = part.tokens;
    response.price = part.price;
}

struct Unreadable;

/// The response `line` is a part of, `None` when it is about something else.
fn response(line: &[u8]) -> Result<Option<Response>, Unreadable> {
    if line.trim_ascii().is_empty() {
        return Ok(None);
    }
    let line: Line = serde_json::from_slice(line).map_err(|_| Unreadable)?;
    if line.kind.as_deref() != Some("assistant") {
        return Ok(None);
    }
    let message = line.message.ok_or(Unreadable)?;
    let message: Message = serde_json::from_str(message.get()).map_err(|_| Unreadable)?;
    if message.model == NO_MODEL {
        return Ok(None);
    }
    let at = line
        .timestamp
        .and_then(|text| time(&text))
        .ok_or(Unreadable)?;
    let tokens = message.usage.tokens();
    let is_fast = message.usage.speed.as_deref() == Some("fast");
    let is_us_only = message.usage.inference_geo.as_deref() == Some("us");
    Ok(Some(Response {
        price: price(&message.model, tokens.prompt(), is_fast, is_us_only),
        id: message.id,
        model: message.model.into_owned(),
        tokens,
        step: message
            .content
            .into_iter()
            .map(step)
            .max()
            .unwrap_or(Step::Reply),
        cwd: PathBuf::from(line.cwd.as_deref().unwrap_or_default()),
        started: at,
        ended: at,
    }))
}

/// The step that a part of a response is.
fn step(block: Block) -> Step {
    let (Some(name), "tool_use") = (block.name, &*block.kind) else {
        return Step::Reply;
    };
    match name.as_str() {
        "Agent" | "Task" | "SendMessage" => Step::Delegate,
        "WebFetch" | "WebSearch" | "ToolSearch" => Step::Look,
        "Monitor" => Step::Wait,
        _ => match tool(name, block.input) {
            Ok(Tool::Read { .. } | Tool::Search { .. }) => Step::Look,
            Ok(Tool::Write { .. }) => Step::Edit,
            Ok(Tool::Shell { command }) => of_shell(&command),
            Ok(Tool::Mcp { .. } | Tool::Other { .. }) | Err(_) => Step::Other,
        },
    }
}

/// The session the log at `path` belongs to and, for a subagent's, its type.
fn whose(path: &Path) -> (String, Option<String>) {
    let name = |path: &Path| {
        path.file_stem()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let Some(session) = subagents_folder(path).and_then(Path::parent) else {
        return (name(path), None);
    };
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Meta {
        agent_type: String,
    }
    let meta = fs::read(path.with_extension("meta.json")).unwrap_or_default();
    let agent_type = serde_json::from_slice(&meta).map_or_else(
        |_| "(unknown type)".to_string(),
        |meta: Meta| meta.agent_type,
    );
    (name(session), Some(agent_type))
}

/// The time `text` gives, as Claude Code writes one:
/// `2026-12-26T06:16:17.440Z`. `None` for any other form.
fn time(text: &str) -> Option<SystemTime> {
    let (date, clock) = text.strip_suffix('Z')?.split_once('T')?;
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    let [year, month, day] = numbers(date, '-')?;
    let [hour, minute, second] = numbers(clock, ':')?;
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let millis = format!("{fraction:0<3}").get(..3)?.parse::<u64>().ok()?;
    // Days since 1 January 1970, counting each year from 1 March, so that a
    // leap day is the last of its year.
    let (year, month) = match month {
        1 | 2 => (year - 1, month + 9),
        _ => (year, month - 3),
    };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 1;
    let days = days.checked_sub(719_468)?;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(seconds * 1_000 + millis))
}

/// The three numbers of `text`, which `between` separates.
fn numbers(text: &str, between: char) -> Option<[u64; 3]> {
    let mut parts = text.split(between).map(|part| {
        let is_number = part.len() <= 4 && part.bytes().all(|b| b.is_ascii_digit());
        is_number.then(|| part.parse().ok()).flatten()
    });
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::*;

    /// Every thread holds one item before any goes on, and the one with the
    /// first item then does the last: no order of the threads is that of the
    /// items.
    #[test]
    fn results_are_in_the_order_of_their_items_whichever_thread_did_them() {
        let (all_hold_one, last_is_taken) = (Barrier::new(READERS), Barrier::new(READERS));
        let items: Vec<_> = (0..=READERS).collect();
        let results = in_order(&items, |&item| {
            if item < READERS {
                all_hold_one.wait();
            }
            if item > 0 {
                last_is_taken.wait();
            }
            item
        });
        assert_eq!(results, items);
    }

    /// The seconds are what `date -u -j -f %FT%T <time> +%s` prints.
    #[test]
    fn a_time_is_read_to_the_millisecond() {
        let cases = [
            ("1970-01-01T00:00:00Z", 0),
            ("2026-12-26T06:16:17.440Z", 1_798_265_777_440),
            ("2028-02-29T23:59:59.5Z", 1_835_481_599_500),
            ("2100-03-01T00:00:00.000Z", 4_107_542_400_000),
        ];
        for (text, millis) in cases {
            let read = time(text).and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
            assert_eq!(read, Some(Duration::from_millis(millis)), "{text}");
        }
    }

    #[test]
    fn what_is_no_such_time_is_none() {
        let cases = [
            "",
            "2026-12-26",
            "2026-12-26T06:16:17+08:00",
            "2026-13-01T00:00:00Z",
            "2026-1é-01T00:00:00Z",
            "2026-12-26T06:16:17.é1Z",
            "99999999999999999999-01-01T00:00:00Z",
        ];
        for text in cases {
            assert_eq!(time(text), None, "{text}");
        }
    }
}

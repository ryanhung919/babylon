//! Babylon's managed hook entries in Claude Code's settings (ADR 0008).
//!
//! Claude Code keeps hooks in a settings file as
//! `hooks -> <event name> -> [group] -> hooks -> [handler]`: each event has
//! a list of groups, a group has an optional `matcher` and a list of
//! handlers, and a handler says what to run. Babylon registers one handler
//! per row of the hook table, in a group of its own.
//!
//! A handler is Babylon's only if its `command` is exactly the managed
//! command string. Nothing else marks it, so nothing else is ever added,
//! changed or removed here.
//!
//! The file is edited as text ([`crate::json_edit`]), one small splice at a
//! time, so every byte outside Babylon's entries stays as it was. Before
//! anything is written the result is checked a second, independent way: it
//! is parsed, and with Babylon's entries taken out of both it must equal
//! the original. If the text surgery ever misjudged a file, the file is
//! left alone.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use super::{HOOKS, Hook};
use crate::files::{self, Updated};
use crate::hook::HookKind;
use crate::json_edit::{self, Lookup, Span};

/// The user-level settings file's path inside the home directory.
const USER_SETTINGS: &str = ".claude/settings.json";

/// The settings files Claude Code also reads in a project folder.
const PROJECT_SETTINGS: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];

/// More splices than any real file needs; reaching it means the planner is
/// going round in circles, and the file is left alone.
const STEP_LIMIT: usize = 200;

/// How long Babylon keeps re-reading a settings file that is not whole
/// before it refuses to touch it. A program that writes the file in place
/// leaves it empty, or cut off, for a few milliseconds.
const SETTLE_WAIT: Duration = Duration::from_secs(1);

/// The pause between two of those reads.
const SETTLE_RETRY: Duration = Duration::from_millis(25);

/// The user-level settings file.
pub fn user_settings(home: &Path) -> PathBuf {
    home.join(USER_SETTINGS)
}

/// The managed command string: the one command every managed hook entry
/// runs, through the stable symlink. It is the same text on every machine.
///
/// Claude Code hands a hook command to a shell (`sh -c`), and a shell reads
/// a leading `~` as the home directory. The home directory's own path is
/// therefore never written into the settings: they stay right when the
/// home directory is renamed or the file is copied to another machine, and
/// a space in that path cannot split the command, because the shell keeps
/// what it puts in place of `~` as one word.
pub const MANAGED_COMMAND: &str = "~/.local/bin/babylon hook";

/// A handler as Claude Code's settings spell it. Fields are written in this
/// order; one that is `None` is left out.
#[derive(Serialize)]
struct Handler<'a> {
    r#type: &'static str,
    command: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout: Option<u32>,
    /// `"block"` makes Claude Code block the operation when the hook
    /// crashes, times out, is missing or answers with invalid output (ADR
    /// 0005). Needs Claude Code 2.1.295 or later.
    #[serde(rename = "onFailure", skip_serializing_if = "Option::is_none")]
    on_failure: Option<&'static str>,
}

/// A group holding one handler.
#[derive(Serialize)]
struct Group<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    matcher: Option<&'static str>,
    hooks: [Handler<'a>; 1],
}

/// The managed hook entry for one row of the hook table.
fn wanted_group<'a>(hook: &Hook, command: &'a str) -> Group<'a> {
    Group {
        matcher: hook.matcher,
        hooks: [Handler {
            r#type: "command",
            command,
            timeout: hook.timeout_seconds,
            on_failure: match hook.kind {
                HookKind::Enforcement => Some("block"),
                HookKind::Lifecycle => None,
            },
        }],
    }
}

/// `value` as indented JSON, `unit` per level, with every line after the
/// first starting with `indent`.
fn render<T: Serialize>(value: &T, unit: &str, indent: &str) -> String {
    let mut out = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(unit.as_bytes());
    let mut serializer = serde_json::Serializer::with_formatter(&mut out, formatter);
    // Writing these plain structs into memory cannot fail.
    if value.serialize(&mut serializer).is_err() {
        return String::new();
    }
    // JSON escapes a line break inside a string, so every line break in
    // the output is one the formatter made.
    String::from_utf8_lossy(&out).replace('\n', &format!("\n{indent}"))
}

fn as_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Whether a handler is a managed hook entry's: an object whose `command`
/// is exactly the managed command string.
fn is_managed(handler: &Value, command: &str) -> bool {
    handler.get("command").and_then(Value::as_str) == Some(command)
}

/// One group of an event, as found in the text.
struct GroupView {
    /// The group as a value.
    value: Value,
    /// Its `hooks` array.
    hooks: Span,
    /// Every item of that array.
    handlers: Vec<Span>,
    /// The positions in `handlers` of managed handlers.
    managed: Vec<usize>,
}

/// One event under `hooks`, as found in the text.
struct EventView {
    name: String,
    /// Its position among the members of `hooks`.
    member: usize,
    /// Its value, when that is an array.
    array: Option<Span>,
    /// Every item of the array.
    items: Vec<Span>,
    /// For each item, what it is as a group; `None` for an item that is
    /// not shaped like one, which is left alone.
    groups: Vec<Option<GroupView>>,
}

/// Where everything is in one settings text.
struct Document<'a> {
    text: &'a str,
    root: Span,
    /// Every member of the root object.
    root_members: Vec<Span>,
    hooks: Option<HooksView>,
}

struct HooksView {
    /// Its position among the root's members.
    member: usize,
    object: Span,
    /// Every member of `hooks`.
    members: Vec<Span>,
    events: Vec<EventView>,
}

/// A managed handler's place: positions in `events`, `items` and
/// `handlers`.
#[derive(Clone, Copy)]
struct Place {
    event: usize,
    group: usize,
    handler: usize,
}

/// What the scanner says when it loses its way in text `serde_json`
/// accepted. It should never happen.
const LOST: &str = "Babylon could not follow its structure";

impl<'a> Document<'a> {
    fn read(text: &'a str, command: &str) -> Result<Document<'a>, String> {
        let root = json_edit::root(text).ok_or(LOST)?;
        if json_edit::kind(text, &root) != Some(b'{') {
            return Err("it does not hold a JSON object".to_string());
        }
        let members = json_edit::members(text, &root).ok_or(LOST)?;
        let root_members = members.iter().map(|member| member.span.clone()).collect();
        // The last `hooks` counts when there are two.
        let hooks = match members.iter().rposition(|member| member.key == "hooks") {
            None => None,
            Some(index) => {
                let object = members[index].value.clone();
                if json_edit::kind(text, &object) != Some(b'{') {
                    return Err("its `hooks` is not an object".to_string());
                }
                Some(HooksView::read(text, index, object, command)?)
            }
        };
        Ok(Document {
            text,
            root,
            root_members,
            hooks,
        })
    }

    fn events(&self) -> &[EventView] {
        self.hooks.as_ref().map_or(&[], |hooks| &hooks.events)
    }

    /// Every managed handler, in the order written.
    fn places(&self) -> Vec<Place> {
        let mut places = Vec::new();
        for (event, view) in self.events().iter().enumerate() {
            for (group, view) in view.groups.iter().enumerate() {
                for &handler in view.iter().flat_map(|view| &view.managed) {
                    places.push(Place {
                        event,
                        group,
                        handler,
                    });
                }
            }
        }
        places
    }

    fn group(&self, place: Place) -> Option<&GroupView> {
        self.events()
            .get(place.event)?
            .groups
            .get(place.group)?
            .as_ref()
    }

    /// The text without the managed handler at `place`. A group left with
    /// no handler goes with it, then an event left with no group, then a
    /// `hooks` left with no event: the file is as if Babylon had never
    /// been there.
    fn without(&self, place: Place) -> Option<String> {
        let hooks = self.hooks.as_ref()?;
        let event = hooks.events.get(place.event)?;
        let group = self.group(place)?;
        if group.handlers.len() > 1 {
            json_edit::remove(self.text, &group.hooks, &group.handlers, place.handler)
        } else if event.items.len() > 1 {
            json_edit::remove(self.text, event.array.as_ref()?, &event.items, place.group)
        } else if hooks.members.len() > 1 {
            json_edit::remove(self.text, &hooks.object, &hooks.members, event.member)
        } else {
            json_edit::remove(self.text, &self.root, &self.root_members, hooks.member)
        }
    }
}

impl HooksView {
    fn read(text: &str, member: usize, object: Span, command: &str) -> Result<HooksView, String> {
        let members = json_edit::members(text, &object).ok_or(LOST)?;
        let mut events = Vec::new();
        for (index, event) in members.iter().enumerate() {
            // An event written twice: only the last one counts.
            if members[index + 1..]
                .iter()
                .any(|later| later.key == event.key)
            {
                continue;
            }
            let mut view = EventView {
                name: event.key.clone(),
                member: index,
                array: None,
                items: Vec::new(),
                groups: Vec::new(),
            };
            if json_edit::kind(text, &event.value) == Some(b'[') {
                view.items = json_edit::items(text, &event.value).ok_or(LOST)?;
                view.array = Some(event.value.clone());
                for item in &view.items {
                    view.groups.push(GroupView::read(text, item, command)?);
                }
            }
            events.push(view);
        }
        Ok(HooksView {
            member,
            object,
            members: members.into_iter().map(|member| member.span).collect(),
            events,
        })
    }
}

impl GroupView {
    /// `None` for an item that is not an object with a `hooks` array.
    fn read(text: &str, item: &Span, command: &str) -> Result<Option<GroupView>, String> {
        if json_edit::kind(text, item) != Some(b'{') {
            return Ok(None);
        }
        let Lookup::Found(hooks) = json_edit::member(text, item, "hooks").ok_or(LOST)? else {
            return Ok(None);
        };
        if json_edit::kind(text, &hooks.value) != Some(b'[') {
            return Ok(None);
        }
        let handlers = json_edit::items(text, &hooks.value).ok_or(LOST)?;
        let mut managed = Vec::new();
        for (index, handler) in handlers.iter().enumerate() {
            let value: Value = text
                .get(handler.clone())
                .and_then(|text| serde_json::from_str(text).ok())
                .ok_or(LOST)?;
            if is_managed(&value, command) {
                managed.push(index);
            }
        }
        let value = text
            .get(item.clone())
            .and_then(|text| serde_json::from_str(text).ok())
            .ok_or(LOST)?;
        Ok(Some(GroupView {
            value,
            hooks: hooks.value,
            handlers,
            managed,
        }))
    }
}

/// What a planned edit comes to.
struct Plan {
    /// The text the file should hold.
    text: String,
    /// How many surplus copies of a managed hook entry were taken out.
    duplicates: usize,
}

/// The text a missing settings file is treated as.
const EMPTY: &str = "{}\n";

/// Checks that what was read from a settings file is a whole JSON text, and
/// returns the text to start from. `None` is no file at all, which starts
/// as `{}`.
///
/// A file that exists and is empty, blank or not JSON is never taken for
/// "no settings": a program that writes the file in place empties it first,
/// so that is how the file looks for a moment while the owner's settings
/// are on their way back into it. The error says what was found;
/// [`when_whole`] decides how long to wait for better.
fn whole(bytes: Option<&[u8]>) -> Result<&str, String> {
    let Some(bytes) = bytes else {
        return Ok(EMPTY);
    };
    // A write cut off in the middle of a character is not UTF-8.
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_string())?;
    if text.trim().is_empty() {
        return Err("it is empty (if it is meant to be, put `{}` in it)".to_string());
    }
    serde_json::from_str::<Value>(text)
        .map_err(|error| format!("it is not valid JSON ({error})"))?;
    Ok(text)
}

/// Filled in by an attempt of [`when_whole`] that found the settings file
/// not whole.
#[derive(Default)]
struct NotWhole {
    /// What the file held.
    seen: Option<Vec<u8>>,
}

impl NotWhole {
    /// Records that the file held `bytes` and was not whole.
    fn saw(&mut self, bytes: Option<&[u8]>) {
        self.seen = Some(bytes.unwrap_or_default().to_vec());
    }
}

/// Runs `attempt`, and runs it again for as long as it reports that the
/// settings file it read was not whole, up to [`SETTLE_WAIT`]. `attempt`
/// reports that by calling [`NotWhole::saw`] before it returns its error.
///
/// When the wait runs out, the error says which it was. A file that
/// changed meanwhile, or is empty as a program writing in place leaves
/// it, may be another program's write in progress. A file that held the
/// same text all along is damaged: no write is going to finish it.
fn when_whole<T>(mut attempt: impl FnMut(&mut NotWhole) -> Result<T, String>) -> Result<T, String> {
    let started = Instant::now();
    let mut first: Option<Vec<u8>> = None;
    let mut changed = false;
    loop {
        let mut not_whole = NotWhole::default();
        let result = attempt(&mut not_whole);
        let Err(problem) = result else {
            return result;
        };
        let Some(seen) = not_whole.seen else {
            return Err(problem);
        };
        let first = first.get_or_insert_with(|| seen.clone());
        changed |= *first != seen;
        if started.elapsed() >= SETTLE_WAIT {
            let blank = std::str::from_utf8(&seen).is_ok_and(|text| text.trim().is_empty());
            return Err(if changed || blank {
                format!(
                    "{problem}; a file looks like that while another program is writing it, \
                     and it was still not whole a second later, so it was left as it is"
                )
            } else {
                format!(
                    "{problem}; it was still the same a second later, so it is not a write in \
                     progress but a damaged file, and it was left as it is"
                )
            });
        }
        thread::sleep(SETTLE_RETRY);
    }
}

/// Plans the text in which every row of the hook table has exactly one
/// managed hook entry, as the table says, and no other managed hook entry
/// exists.
fn plan_register(original: &str, command: &str) -> Result<Plan, String> {
    let mut text = original.to_string();
    let unit = json_edit::indent_unit(&text);
    let mut duplicates = 0;
    for _ in 0..STEP_LIMIT {
        let document = Document::read(&text, command)?;
        let Some(next) = register_step(&document, command, &unit, &mut duplicates)? else {
            check(original, &text, command, true)?;
            return Ok(Plan { text, duplicates });
        };
        text = next.ok_or(LOST)?;
    }
    Err(LOST.to_string())
}

/// The next splice towards the registered state, or `None` when the text
/// is there. The inner `Option` is `None` if the splice could not be made.
fn register_step(
    document: &Document,
    command: &str,
    unit: &str,
    duplicates: &mut usize,
) -> Result<Option<Option<String>>, String> {
    let text = document.text;
    let Some(hooks) = &document.hooks else {
        return Ok(Some(json_edit::append(
            text,
            &document.root,
            &document.root_members,
            unit,
            |_| "\"hooks\": {}".to_string(),
        )));
    };
    let places = document.places();
    // A managed hook entry under an event the table no longer has.
    let stale = places.iter().find(|place| {
        let name = &hooks.events[place.event].name;
        HOOKS.iter().all(|hook| hook.event != name)
    });
    if let Some(place) = stale {
        return Ok(Some(document.without(*place)));
    }
    for hook in HOOKS {
        let Some(index) = hooks
            .events
            .iter()
            .position(|event| event.name == hook.event)
        else {
            return Ok(Some(json_edit::append(
                text,
                &hooks.object,
                &hooks.members,
                unit,
                |_| format!("{}: []", Value::from(hook.event)),
            )));
        };
        let event = &hooks.events[index];
        let Some(array) = &event.array else {
            return Err(format!("its `hooks.{}` is not an array", hook.event));
        };
        let here: Vec<Place> = places
            .iter()
            .copied()
            .filter(|place| place.event == index)
            .collect();
        let wanted = wanted_group(hook, command);
        let Some(first) = here.first().copied() else {
            return Ok(Some(json_edit::append(
                text,
                array,
                &event.items,
                unit,
                |indent| render(&wanted, unit, indent),
            )));
        };
        // More than one: the first stays, the last goes, until one is left.
        if let Some(surplus) = here.last().filter(|_| here.len() > 1) {
            *duplicates += 1;
            return Ok(Some(document.without(*surplus)));
        }
        let group = document.group(first).ok_or(LOST)?;
        let group_span = &event.items[first.group];
        if group.handlers.len() == 1 {
            // The group is Babylon's alone: it must be exactly as wanted.
            if group.value != as_value(&wanted) {
                let indent = json_edit::indentation(text, group_span.start);
                let entry = render(&wanted, unit, indent);
                return Ok(Some(json_edit::replace(text, group_span, &entry)));
            }
        } else if group.value.get("matcher") != as_value(&wanted).get("matcher") {
            // The group is shared with someone else's handlers and has the
            // wrong matcher, which is theirs too. Leave the group to them;
            // the next step adds a group of Babylon's own.
            return Ok(Some(document.without(first)));
        } else {
            let handler_span = &group.handlers[first.handler];
            let handler = text
                .get(handler_span.clone())
                .and_then(|text| serde_json::from_str::<Value>(text).ok())
                .ok_or(LOST)?;
            if handler != as_value(&wanted.hooks[0]) {
                let indent = json_edit::indentation(text, handler_span.start);
                let entry = render(&wanted.hooks[0], unit, indent);
                return Ok(Some(json_edit::replace(text, handler_span, &entry)));
            }
        }
    }
    Ok(None)
}

/// Plans the text with every managed hook entry taken out.
fn plan_unregister(original: &str, command: &str) -> Result<Plan, String> {
    let mut text = original.to_string();
    for _ in 0..STEP_LIMIT {
        let document = Document::read(&text, command)?;
        let Some(place) = document.places().first().copied() else {
            check(original, &text, command, false)?;
            return Ok(Plan {
                text,
                duplicates: 0,
            });
        };
        text = document.without(place).ok_or(LOST)?;
    }
    Err(LOST.to_string())
}

/// A handler that has a command, found in parsed settings, with the event
/// and group it stands in.
struct FoundHandler<'a> {
    event: &'a str,
    group: &'a Value,
    handler: &'a Value,
    command: &'a str,
}

impl FoundHandler<'_> {
    /// Whether this handler is written as `wanted`, a managed hook entry's
    /// group, says: the same matcher and the same handler, and, alone in
    /// its group, the whole group is Babylon's and must equal `wanted`.
    fn is_written_as(&self, wanted: &Value) -> bool {
        let alone = self
            .group
            .get("hooks")
            .and_then(Value::as_array)
            .is_some_and(|handlers| handlers.len() == 1);
        self.group.get("matcher") == wanted.get("matcher")
            && Some(self.handler) == wanted.get("hooks").and_then(|hooks| hooks.get(0))
            && (!alone || self.group == wanted)
    }
}

/// Every handler in parsed settings that has a command, in the order
/// written.
fn handlers(settings: &Value) -> Vec<FoundHandler<'_>> {
    let mut found = Vec::new();
    let events = settings.get("hooks").and_then(Value::as_object);
    for (event, groups) in events.into_iter().flatten() {
        for group in groups.as_array().into_iter().flatten() {
            let handlers = group.get("hooks").and_then(Value::as_array);
            for handler in handlers.into_iter().flatten() {
                if let Some(command) = handler.get("command").and_then(Value::as_str) {
                    found.push(FoundHandler {
                        event,
                        group,
                        handler,
                        command,
                    });
                }
            }
        }
    }
    found
}

/// Every managed handler in parsed settings, in the order written.
fn managed_in<'a>(settings: &'a Value, command: &str) -> Vec<FoundHandler<'a>> {
    handlers(settings)
        .into_iter()
        .filter(|found| found.command == command)
        .collect()
}

/// Parsed settings with every managed handler taken out, and with them
/// every group, event and `hooks` left empty.
fn stripped(mut settings: Value, command: &str) -> Value {
    let Some(root) = settings.as_object_mut() else {
        return settings;
    };
    if let Some(events) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for groups in events.values_mut().filter_map(Value::as_array_mut) {
            for group in groups.iter_mut() {
                if let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                    handlers.retain(|handler| !is_managed(handler, command));
                }
            }
            groups.retain(|group| {
                group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .is_none_or(|handlers| !handlers.is_empty())
            });
        }
        events.retain(|_, groups| groups.as_array().is_none_or(|groups| !groups.is_empty()));
        if events.is_empty() {
            root.remove("hooks");
        }
    }
    settings
}

/// The second opinion on a planned edit, by parsing instead of by position:
/// apart from managed hook entries, `planned` must say exactly what
/// `original` says, and its managed hook entries must be exactly the hook
/// table's (`registered`) or none.
fn check(original: &str, planned: &str, command: &str, registered: bool) -> Result<(), String> {
    const UNSAFE: &str = "Babylon's edit of it did not pass its own check, so it was not changed";
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|_| UNSAFE.to_string());
    let before = parse(original)?;
    let after = parse(planned)?;
    let found = managed_in(&after, command);
    let as_wanted = if registered {
        found.len() == HOOKS.len()
            && HOOKS.iter().all(|hook| {
                let wanted = as_value(&wanted_group(hook, command));
                found
                    .iter()
                    .any(|found| found.event == hook.event && found.is_written_as(&wanted))
            })
    } else {
        found.is_empty()
    };
    if as_wanted && stripped(before, command) == stripped(after, command) {
        Ok(())
    } else {
        Err(UNSAFE.to_string())
    }
}

/// What registering or unregistering did.
pub struct Outcome {
    /// Whether the settings file was rewritten.
    pub rewritten: bool,
    /// How many surplus copies of a managed hook entry were taken out of
    /// the file.
    pub duplicates: usize,
}

/// Says which file a problem is about.
fn about(path: &Path, problem: String) -> String {
    format!(
        "cannot change the Claude Code settings {}: {problem}",
        path.display()
    )
}

/// Checks, without changing anything, that [`register`] would be able to
/// edit the user-level settings.
pub fn check_registrable(home: &Path) -> Result<(), String> {
    let path = user_settings(home);
    when_whole(|not_whole| {
        let target = files::follow_symlinks(&path)?;
        let seen = files::read(&target)?;
        let original = whole(seen.as_deref()).inspect_err(|_| not_whole.saw(seen.as_deref()))?;
        let plan = plan_register(original, MANAGED_COMMAND)?;
        if seen
            .as_deref()
            .is_some_and(|bytes| bytes != plan.text.as_bytes())
        {
            files::check_writable(&target)?;
        }
        Ok(())
    })
    .map_err(|problem| about(&path, problem))
}

/// Merges the managed hook entries into the user-level settings. `backup`
/// receives the settings as they were, if they are rewritten. The caller
/// holds Babylon's lock.
pub fn register(home: &Path, backup: &Path) -> Result<Outcome, String> {
    let path = user_settings(home);
    // A first install on a machine where Claude Code has never run.
    if let Some(folder) = path.parent()
        && fs::symlink_metadata(&path).is_err()
    {
        files::create_folder(folder, 0o755)?;
    }
    edit(&path, backup, plan_register)
}

/// Removes every managed hook entry from the user-level settings.
pub fn unregister(home: &Path, backup: &Path) -> Result<Outcome, String> {
    edit(&user_settings(home), backup, plan_unregister)
}

/// Removes every managed hook entry from the settings file at `path`, one
/// that [`removable_elsewhere`] found, with the same edit and the same
/// check as [`unregister`]. `backup` receives the file as it was. The
/// caller holds Babylon's lock.
pub fn unregister_at(path: &Path, backup: &Path) -> Result<Outcome, String> {
    edit(path, backup, plan_unregister)
}

/// Checks, without changing anything, that [`unregister`] would be able to
/// edit the user-level settings.
pub fn check_unregistrable(home: &Path) -> Result<(), String> {
    removable_at(&user_settings(home)).map(drop)
}

/// Checks, without changing anything, that every managed hook entry could
/// be taken out of the settings file at `path`, and returns the events
/// that have one: none when there is no file, or nothing of Babylon's in
/// it.
///
/// A file that is not whole JSON is waited for, as an edit would, and then
/// refused: it may be on its way to holding an entry, so it is never taken
/// for a file without one.
fn removable_at(path: &Path) -> Result<Vec<String>, String> {
    when_whole(|not_whole| {
        let target = files::follow_symlinks(path)?;
        let seen = files::read(&target)?;
        let original = whole(seen.as_deref()).inspect_err(|_| not_whole.saw(seen.as_deref()))?;
        let plan = plan_unregister(original, MANAGED_COMMAND)?;
        if seen
            .as_deref()
            .is_some_and(|bytes| bytes != plan.text.as_bytes())
        {
            files::check_writable(&target)?;
        }
        // `whole` has parsed this text once already.
        let settings = serde_json::from_str::<Value>(original).unwrap_or(Value::Null);
        Ok(events_in(&settings))
    })
    .map_err(|problem| about(path, problem))
}

fn edit(
    path: &Path,
    backup: &Path,
    plan: fn(&str, &str) -> Result<Plan, String>,
) -> Result<Outcome, String> {
    let mut duplicates = 0;
    let updated = when_whole(|not_whole| {
        files::update(path, backup, |bytes| {
            // An error here stops `update` before it writes anything, so a
            // file that is not whole never reaches the backup.
            let original = whole(bytes).inspect_err(|_| not_whole.saw(bytes))?;
            let planned = plan(original, MANAGED_COMMAND)?;
            duplicates = planned.duplicates;
            // A missing file is not created just to hold `{}`.
            let unchanged = bytes.is_none() && planned.text == EMPTY;
            Ok((!unchanged).then_some(planned.text))
        })
    })
    .map_err(|problem| about(path, problem))?;
    Ok(Outcome {
        rewritten: updated == Updated::Rewritten,
        duplicates,
    })
}

/// The events that have a managed hook entry in the settings file at
/// `path`, in the order written. Empty when the file is missing or cannot
/// be read as settings: that is someone else's problem to report.
pub fn registered_events(path: &Path) -> Vec<String> {
    let Ok(Some(bytes)) = files::read(path) else {
        return Vec::new();
    };
    let Ok(settings) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    events_in(&settings)
}

/// The events that have a managed hook entry in parsed settings, each
/// once, in the order written.
fn events_in(settings: &Value) -> Vec<String> {
    let mut events: Vec<String> = Vec::new();
    for found in managed_in(settings, MANAGED_COMMAND) {
        if !events.iter().any(|known| known == found.event) {
            events.push(found.event.to_string());
        }
    }
    events
}

/// A settings file other than the user-level one that holds a managed hook
/// entry.
pub struct Elsewhere {
    pub path: PathBuf,
    pub events: Vec<String>,
}

/// Looks for managed hook entries in the settings files Claude Code reads
/// from each of `folders` (a project's shared and local settings). Claude
/// Code merges those with the user-level file, so an entry there is a
/// second registration of the same hook.
pub fn registered_elsewhere(home: &Path, folders: &[PathBuf]) -> Vec<Elsewhere> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let events = registered_events(&path);
        if !events.is_empty() {
            found.push(Elsewhere { path, events });
        }
    }
    found
}

/// The project settings files in `folders` that hold a managed hook entry,
/// for `babylon uninstall`, which takes the entries out: a handler whose
/// command is exactly the managed one is Babylon's wherever it stands
/// (ADR 0008).
///
/// Unlike [`registered_elsewhere`] this never guesses. A file that cannot
/// be read as settings, or could not be edited safely, is an error naming
/// it, and the caller changes nothing.
pub fn removable_elsewhere(home: &Path, folders: &[PathBuf]) -> Result<Vec<Elsewhere>, String> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let events = removable_at(&path)?;
        if !events.is_empty() {
            found.push(Elsewhere { path, events });
        }
    }
    Ok(found)
}

/// Every project settings file in `folders` that exists, each once, leaving
/// out the user-level file: a session started in the home directory reads
/// that as its project file too, which is one registration, not two.
fn project_files(home: &Path, folders: &[PathBuf]) -> Vec<PathBuf> {
    let user = fs::canonicalize(user_settings(home)).ok();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut found = Vec::new();
    for folder in folders {
        for name in PROJECT_SETTINGS {
            let path = folder.join(name);
            let Ok(real) = fs::canonicalize(&path) else {
                continue;
            };
            if Some(&real) == user.as_ref() || seen.contains(&real) {
                continue;
            }
            seen.push(real);
            found.push(path);
        }
    }
    found
}

/// The names of the programs that run `babylon hook`: the stable symlink
/// and the previous release's, and a release's own binary.
const HOOK_PROGRAMS: [&str; 2] = ["babylon", "babylon-previous"];

/// The shells whose `-c` argument is itself a command to look into.
const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];

/// How many `<shell> -c` wrappers deep a command is looked into.
const SHELL_DEPTH: usize = 3;

/// Something wrong with the managed hook entries in a settings file, for
/// `babylon doctor` and the session-start notice.
pub enum Finding {
    /// The hook table's event has no managed hook entry.
    Missing { event: &'static str },
    /// The hook table's event has `count` managed hook entries, not one.
    Repeated { event: &'static str, count: usize },
    /// The event's managed hook entry is not written as the hook table
    /// says: another matcher, timeout or failure rule.
    Misshapen { event: &'static str },
    /// A managed hook entry under an event the hook table does not have.
    Stale { event: String },
    /// A handler that runs `babylon hook` under another spelling of the
    /// command, which no install, update or uninstall recognises as
    /// Babylon's.
    OtherForm { event: String, command: String },
    /// A managed hook entry in a project's settings: a second registration
    /// beside the user-level one.
    Elsewhere { event: String, command: String },
}

/// Whether `command` runs `babylon hook` under a spelling other than the
/// managed command string: `babylon hook` found on `PATH`, an absolute
/// path, extra spaces, a redirection after it, `babylon-previous hook`, a
/// release's own binary, or any of these inside `bash -c "..."`.
fn is_other_form(command: &str, home: &Path) -> bool {
    command != MANAGED_COMMAND && runs_hook(command, home, 0)
}

/// Whether one of the simple commands in `command` has a program word that
/// is Babylon's and `hook` as its next word. Words are split as a shell
/// splits them, quotes removed, and a leading `~` or `$HOME` is expanded.
fn runs_hook(command: &str, home: &Path, depth: usize) -> bool {
    let releases = home.join(".local/share/babylon/releases");
    shell_commands(command).iter().any(|words| {
        let Some(program) = words.first() else {
            return false;
        };
        let program = expand_home(program, home);
        let name = program.rsplit('/').next().unwrap_or_default();
        if SHELLS.contains(&name) {
            // `-c`, or options that include it such as `-lc`.
            let script = words.iter().position(|word| {
                word.starts_with('-') && !word.starts_with("--") && word.contains('c')
            });
            return depth < SHELL_DEPTH
                && script
                    .and_then(|at| words.get(at + 1))
                    .is_some_and(|script| runs_hook(script, home, depth + 1));
        }
        let babylon = HOOK_PROGRAMS.contains(&name) || Path::new(&program).starts_with(&releases);
        babylon && words.get(1).is_some_and(|word| word == "hook")
    })
}

/// `word` with a leading `~/`, `$HOME` or `${HOME}` replaced by the home
/// directory.
fn expand_home(word: &str, home: &Path) -> String {
    let home = home.display().to_string();
    for prefix in ["~", "$HOME", "${HOME}"] {
        if let Some(rest) = word.strip_prefix(prefix)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("{home}{rest}");
        }
    }
    word.to_string()
}

/// The simple commands in a shell command line, each as its words: quotes
/// removed, and split at an unquoted `;`, `&` or `|`. A redirection such as
/// `2>/dev/null` is a word of its own. Enough of the shell's rules to find
/// the program and its first argument, not to run anything.
fn shell_commands(line: &str) -> Vec<Vec<String>> {
    let mut commands = vec![Vec::new()];
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    let end_word = |commands: &mut Vec<Vec<String>>, word: &mut String, in_word: &mut bool| {
        if *in_word {
            if let Some(words) = commands.last_mut() {
                words.push(std::mem::take(word));
            }
            *in_word = false;
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                word.extend(chars.by_ref().take_while(|&c| c != '\''));
            }
            '"' => {
                in_word = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => word.extend(chars.next()),
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                word.extend(chars.next());
            }
            ';' | '&' | '|' | '\n' => {
                end_word(&mut commands, &mut word, &mut in_word);
                if commands.last().is_some_and(|words| !words.is_empty()) {
                    commands.push(Vec::new());
                }
            }
            c if c.is_whitespace() => end_word(&mut commands, &mut word, &mut in_word),
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    end_word(&mut commands, &mut word, &mut in_word);
    commands
}

/// Reads a settings file as JSON: `None` when it does not exist.
fn read_settings(path: &Path) -> Result<Option<Value>, String> {
    let Some(bytes) = files::read(path)? else {
        return Ok(None);
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))
}

/// What is wrong with the managed hook entries in the user-level settings:
/// every row of the hook table must have exactly one managed hook entry,
/// written as the table says, and nothing else may run `babylon hook`. The
/// error says why the file cannot be read.
pub fn inspect_user(home: &Path) -> Result<Vec<Finding>, String> {
    let settings = read_settings(&user_settings(home))?.unwrap_or(Value::Null);
    let all = handlers(&settings);
    let mut findings = Vec::new();
    for hook in HOOKS {
        let mine: Vec<_> = all
            .iter()
            .filter(|found| found.event == hook.event && found.command == MANAGED_COMMAND)
            .collect();
        let wanted = as_value(&wanted_group(hook, MANAGED_COMMAND));
        match mine.as_slice() {
            [] => findings.push(Finding::Missing { event: hook.event }),
            [found] => {
                if !found.is_written_as(&wanted) {
                    findings.push(Finding::Misshapen { event: hook.event });
                }
            }
            more => findings.push(Finding::Repeated {
                event: hook.event,
                count: more.len(),
            }),
        }
    }
    for found in &all {
        if found.command == MANAGED_COMMAND && HOOKS.iter().all(|hook| hook.event != found.event) {
            findings.push(Finding::Stale {
                event: found.event.to_string(),
            });
        } else if is_other_form(found.command, home) {
            findings.push(Finding::OtherForm {
                event: found.event.to_string(),
                command: found.command.to_string(),
            });
        }
    }
    Ok(findings)
}

/// A handler that runs `babylon hook` under another spelling of the
/// managed command, in the settings file `path`.
pub struct OtherForm {
    pub path: PathBuf,
    pub event: String,
    pub command: String,
}

/// The handlers in the user-level settings, then in the project settings
/// files in `folders`, that run `babylon hook` under another spelling of
/// the managed command. Such a handler is not a managed hook entry (ADR
/// 0008), so uninstall leaves it, and it names a program that is gone once
/// Babylon is. A file that cannot be read as JSON is left out.
pub fn other_forms(home: &Path, folders: &[PathBuf]) -> Vec<OtherForm> {
    let user = user_settings(home);
    let paths = std::iter::once(user).chain(project_files(home, folders));
    let mut found = Vec::new();
    for path in paths {
        let Ok(Some(settings)) = read_settings(&path) else {
            continue;
        };
        for handler in handlers(&settings) {
            if is_other_form(handler.command, home) {
                found.push(OtherForm {
                    path: path.clone(),
                    event: handler.event.to_string(),
                    command: handler.command.to_string(),
                });
            }
        }
    }
    found
}

/// The project settings files in `folders` that run `babylon hook` in any
/// spelling, with what each holds. A file that cannot be read as JSON is
/// left out: what Claude Code makes of it is not Babylon's to report.
pub fn inspect_elsewhere(home: &Path, folders: &[PathBuf]) -> Vec<(PathBuf, Vec<Finding>)> {
    let mut found = Vec::new();
    for path in project_files(home, folders) {
        let Ok(Some(settings)) = read_settings(&path) else {
            continue;
        };
        let findings: Vec<Finding> = handlers(&settings)
            .into_iter()
            .filter_map(|found| {
                let (event, command) = (found.event.to_string(), found.command.to_string());
                if command == MANAGED_COMMAND {
                    Some(Finding::Elsewhere { event, command })
                } else if is_other_form(&command, home) {
                    Some(Finding::OtherForm { event, command })
                } else {
                    None
                }
            })
            .collect();
        if !findings.is_empty() {
            found.push((path, findings));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that is not whole and changes while Babylon waits may be
    /// another program's write in progress, so the refusal says so.
    #[test]
    fn a_file_that_keeps_changing_but_never_becomes_whole_may_be_a_write_in_progress() {
        let mut writes = 0;
        let result: Result<(), String> = when_whole(|not_whole| {
            writes += 1;
            let text = format!("{{\"half\": {writes}");
            whole(Some(text.as_bytes()))
                .inspect_err(|_| not_whole.saw(Some(text.as_bytes())))
                .map(drop)
        });
        let problem = result.expect_err("never whole");
        assert!(
            problem.ends_with(
                "; a file looks like that while another program is writing it, and it was \
                 still not whole a second later, so it was left as it is"
            ),
            "{problem}"
        );
    }
}

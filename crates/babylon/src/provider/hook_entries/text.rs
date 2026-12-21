//! The text of a file that holds a `hooks` object, as Babylon edits it:
//! the hooks structure located in it, and the planned splices that register
//! or unregister Babylon's hook entries.

use serde::Serialize;
use serde_json::Value;

use super::{Entries, Owned, STEP_LIMIT, check};
use crate::hook::HookKind;
use crate::json_edit::{self, Lookup, Span};
use crate::provider::Hook;

/// A handler as Claude Code's settings and Codex's hooks file both spell
/// it. Fields are written in this order; one that is `None` is left out.
#[derive(Serialize)]
struct Handler<'a> {
    r#type: &'static str,
    command: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeout: Option<u32>,
    /// `"block"` makes the provider block the operation when the hook
    /// crashes, times out, is missing or answers with invalid output (ADR
    /// 0005). Claude Code needs 2.1.295 or later for it.
    #[serde(rename = "onFailure", skip_serializing_if = "Option::is_none")]
    on_failure: Option<&'static str>,
}

/// A group holding one handler.
#[derive(Serialize)]
pub struct Group<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    matcher: Option<&'static str>,
    hooks: [Handler<'a>; 1],
}

/// The managed hook entry for one row of the hook table.
pub fn wanted_group<'a>(hook: &Hook, command: &'a str) -> Group<'a> {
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
pub fn render<T: Serialize>(value: &T, unit: &str, indent: &str) -> String {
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

pub fn as_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// One group of an event, as found in the text.
struct GroupView {
    /// The group as a value.
    value: Value,
    /// Its `hooks` array.
    hooks: Span,
    /// Every item of that array.
    handlers: Vec<Span>,
    /// The positions in `handlers` of Babylon's handlers, whichever of
    /// its command strings each runs.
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
pub const LOST: &str = "Babylon could not follow its structure";

impl<'a> Document<'a> {
    fn read(text: &'a str, owned: &Owned) -> Result<Document<'a>, String> {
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
                Some(HooksView::read(text, index, object, owned)?)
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
    fn read(text: &str, member: usize, object: Span, owned: &Owned) -> Result<HooksView, String> {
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
                    view.groups.push(GroupView::read(text, item, owned)?);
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
    fn read(text: &str, item: &Span, owned: &Owned) -> Result<Option<GroupView>, String> {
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
            if owned.owns_handler(&value) {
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
pub struct Plan {
    /// The text the file should hold.
    pub text: String,
    /// How many surplus copies of a managed hook entry were taken out.
    pub duplicates: usize,
}

/// Plans the text in which every row of the hook table has exactly one
/// managed hook entry, as the table says, and no other handler of
/// Babylon's exists.
///
/// A handler that runs a former command is Babylon's, and not as the table
/// says: it is rewritten where it stands, like one with another timeout.
pub fn plan_register(original: &str, entries: &Entries) -> Result<Plan, String> {
    let mut text = original.to_string();
    let unit = json_edit::indent_unit(&text);
    let mut duplicates = 0;
    for _ in 0..STEP_LIMIT {
        let document = Document::read(&text, &entries.owned)?;
        let Some(next) = register_step(&document, entries, &unit, &mut duplicates)? else {
            check(original, &text, entries, true)?;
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
    entries: &Entries,
    unit: &str,
    duplicates: &mut usize,
) -> Result<Option<Option<String>>, String> {
    let text = document.text;
    let table = entries.hooks;
    let command = entries.owned.command;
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
        table.iter().all(|hook| hook.event != name)
    });
    if let Some(place) = stale {
        return Ok(Some(document.without(*place)));
    }
    for hook in table {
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

/// Plans the text with every handler of Babylon's taken out, whichever of
/// its command strings it runs.
pub fn plan_unregister(original: &str, entries: &Entries) -> Result<Plan, String> {
    let mut text = original.to_string();
    for _ in 0..STEP_LIMIT {
        let document = Document::read(&text, &entries.owned)?;
        let Some(place) = document.places().first().copied() else {
            check(original, &text, entries, false)?;
            return Ok(Plan {
                text,
                duplicates: 0,
            });
        };
        text = document.without(place).ok_or(LOST)?;
    }
    Err(LOST.to_string())
}

//! Babylon's two entries in the text of Codex's `config.toml`, and the
//! edits install and uninstall make to them (ADR 0008, ADR 0020).
//!
//! ```toml
//! [tui]
//! status_line_provider = { server = "babylon-statusline", tool = "statusline" }
//!
//! [mcp_servers.babylon-statusline]
//! command = "/Users/me/.local/bin/statusline"
//! args = ["codex"]
//! ```
//!
//! The *server entry* tells Codex how to start the statusline. Codex
//! starts the command itself, without a shell, so no `~` is read as the
//! home directory: the entry holds the home directory's own path. It is
//! Babylon's only when its `command` and `args` are exactly these. Any
//! other option, such as an approval of its tool, is the owner's: install
//! keeps it, and it goes when the entry does.
//!
//! The *selection*, `tui.status_line_provider`, is Codex's statusline
//! slot. It is Babylon's when its `server` is `babylon-statusline`, unless
//! the server entry of that name is not Babylon's: an owner who keeps a
//! server of their own under that name, and selects it, owns both. With no
//! entry of that name, as after `codex mcp remove`, the selection selects
//! nothing and is still Babylon's: install adds the entry back, and
//! uninstall takes the selection out. What install and uninstall may do
//! with the slot is decided in [`crate::statusline_slot`], as for Claude
//! Code.
//!
//! The file is edited as text, one splice at a time, so every other byte
//! stays as it was. The `toml` crate says where each key and value is;
//! nothing here reads TOML syntax itself. Each planned text is then
//! checked a second way, by parsing it: apart from Babylon's two entries
//! it must say exactly what the original says. A file that spells these
//! tables in a way the splices do not handle fails that check and is left
//! alone.
//!
//! A file whose last line has no newline keeps that ending through every
//! splice (see [`ends_mid_line`]). Install followed by uninstall therefore
//! gives back the file it started from, byte for byte.

use std::ops::Range;

use babylon_shared::codex::{STATUSLINE_SERVER, STATUSLINE_TOOL};
use toml::de::{DeTable, DeValue};
use toml::{Table, Value};

use crate::statusline_slot::{OnInstall, OnUninstall, Planned, Slot, on_install, on_uninstall};

/// The MCP server entry's name, which is also what the selection names.
pub const SERVER: &str = STATUSLINE_SERVER;

const MCP_SERVERS: &str = "mcp_servers";
const TUI: &str = "tui";
const SELECTION: &str = "status_line_provider";

/// Babylon's selection, as install writes it into a `[tui]` table. The
/// two names hold only letters and hyphens, so they need no escaping.
fn selection_inline() -> String {
    format!(r#"{{ server = "{SERVER}", tool = "{STATUSLINE_TOOL}" }}"#)
}

/// Babylon's selection as a table of its own, where the file has no
/// `[tui]` table to put it in. This form is all Babylon's, so uninstall
/// takes it out whole and leaves no empty `[tui]` behind.
fn selection_block() -> String {
    format!("[{TUI}.{SELECTION}]\nserver = \"{SERVER}\"\ntool = \"{STATUSLINE_TOOL}\"\n")
}

const UNSAFE: &str = "Babylon's edit of its entries did not pass its own check, so the file was \
    not changed; it may spell `tui` or `mcp_servers` as an inline table or with dotted keys, \
    which Babylon does not edit: write them as `[tui]` and `[mcp_servers.<name>]` tables and \
    run the command again";

/// The server entry Babylon wants, for one home directory.
pub(super) struct Wanted {
    /// The stable symlink of the statusline, as an absolute path.
    program: String,
}

impl Wanted {
    pub(super) fn running(program: String) -> Wanted {
        Wanted { program }
    }

    fn entry(&self) -> Value {
        let mut entry = Table::new();
        entry.insert("command".to_string(), Value::String(self.program.clone()));
        entry.insert(
            "args".to_string(),
            Value::Array(vec![Value::String("codex".to_string())]),
        );
        Value::Table(entry)
    }

    /// Whether `found`, a server entry, is Babylon's: it runs what the
    /// entry install writes runs.
    fn is_entry(&self, found: &Value) -> bool {
        let wanted = self.entry();
        ["command", "args"]
            .iter()
            .all(|key| found.get(key).is_some() && found.get(key) == wanted.get(key))
    }

    /// The entry as install appends it. JSON's string syntax is also valid
    /// TOML basic string syntax, so `serde_json` does the escaping.
    fn block(&self) -> String {
        format!(
            "[{MCP_SERVERS}.{SERVER}]\ncommand = {}\nargs = [\"codex\"]\n",
            serde_json::Value::from(self.program.as_str())
        )
    }
}

fn wanted_selection() -> Value {
    let mut selection = Table::new();
    selection.insert("server".to_string(), Value::String(SERVER.to_string()));
    selection.insert(
        "tool".to_string(),
        Value::String(STATUSLINE_TOOL.to_string()),
    );
    Value::Table(selection)
}

pub(super) fn parse(text: &str) -> Result<Table, String> {
    text.parse::<Table>().map_err(|error| {
        format!(
            "it is not valid TOML ({})",
            crate::toml_problem::describe(text, &error)
        )
    })
}

/// Checks that `text` is a whole TOML document.
pub(super) fn check_whole(text: &str) -> Result<(), String> {
    parse(text).map(drop)
}

fn member<'a>(doc: &'a Table, table: &str, key: &str) -> Option<&'a Value> {
    doc.get(table)?.as_table()?.get(key)
}

/// How the file spells one key of a top-level table.
enum Spelled {
    /// `key = value`: where the key and the value are.
    Pair {
        key: Range<usize>,
        value: Range<usize>,
    },
    /// A table of its own, `[table.key]`: its lines, from the header to
    /// its last key.
    Block(Range<usize>),
    /// The same with tables inside it that are not inline: the lines of
    /// each one that has a header, in the order they stand in the file.
    Blocks(Vec<Range<usize>>),
    /// Some other way, such as dotted keys. It is not edited.
    Unhandled,
}

/// Where the start of the line holding `at` is, and where the line ends,
/// after its newline.
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |newline| newline + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..]
        .find('\n')
        .map_or(text.len(), |newline| at + newline + 1)
}

/// Whether `value`, a table, is written as `[header]` (`b'['`) or inline
/// (`b'{'`). Anything else is a table that dotted keys or a longer header
/// made.
fn opens_with(text: &str, span: &Range<usize>) -> Option<u8> {
    text.as_bytes().get(span.start).copied()
}

/// The lines of the table `own`, whose header is at `header`, up to its
/// last key. The lines of each table inside it that has a header of its
/// own are added to `inner`. `None` when it holds an array of tables,
/// `[[header]]`, whose lines this does not find.
fn block(
    text: &str,
    header: &Range<usize>,
    own: &DeTable,
    inner: &mut Vec<Range<usize>>,
) -> Option<Range<usize>> {
    let mut end = header.end;
    let mut tables = vec![own];
    while let Some(table) = tables.pop() {
        for (_, entry) in table.iter() {
            let span = entry.span();
            match entry.get_ref() {
                DeValue::Table(table) if opens_with(text, &span) == Some(b'[') => {
                    let lines = block(text, &span, table, inner)?;
                    inner.push(lines);
                }
                // Dotted keys, or a longer header, made this table: its
                // keys stand among `own`'s, or under headers of their own.
                DeValue::Table(table) if opens_with(text, &span) != Some(b'{') => {
                    tables.push(table);
                }
                DeValue::Array(items)
                    if items.iter().any(|item| {
                        matches!(item.get_ref(), DeValue::Table(_))
                            && opens_with(text, &item.span()) == Some(b'[')
                    }) =>
                {
                    return None;
                }
                _ => end = end.max(span.end),
            }
        }
    }
    Some(line_start(text, header.start)..line_end(text, end))
}

/// The positions the `toml` crate reports for `text`.
struct Located<'a> {
    text: &'a str,
    root: DeTable<'a>,
}

impl<'a> Located<'a> {
    fn read(text: &'a str) -> Result<Located<'a>, String> {
        let root = DeTable::parse(text).map_err(|_| UNSAFE.to_string())?;
        Ok(Located {
            text,
            root: root.into_inner(),
        })
    }

    fn table(&self, name: &str) -> Option<(Range<usize>, &DeTable<'a>)> {
        let (_, value) = self.root.iter().find(|(key, _)| key.get_ref() == name)?;
        match value.get_ref() {
            DeValue::Table(table) => Some((value.span(), table)),
            _ => None,
        }
    }

    /// Where the `[name]` header's line ends, when `name` has a header.
    fn after_header(&self, name: &str) -> Option<usize> {
        let (span, _) = self.table(name)?;
        (opens_with(self.text, &span) == Some(b'[')).then(|| line_end(self.text, span.end))
    }

    fn spelled(&self, table: &str, name: &str) -> Option<Spelled> {
        let text = self.text;
        let (_, parent) = self.table(table)?;
        let (key, value) = parent.iter().find(|(key, _)| key.get_ref() == name)?;
        let span = value.span();
        let DeValue::Table(own) = value.get_ref() else {
            return Some(Spelled::Pair {
                key: key.span(),
                value: span,
            });
        };
        Some(match opens_with(text, &span) {
            Some(b'{') => Spelled::Pair {
                key: key.span(),
                value: span,
            },
            Some(b'[') => {
                let holds_tables = own.iter().any(|(_, entry)| {
                    matches!(entry.get_ref(), DeValue::Table(_))
                        && opens_with(text, &entry.span()) != Some(b'{')
                });
                let mut blocks = Vec::new();
                let Some(block) = block(text, &span, own, &mut blocks) else {
                    return Some(Spelled::Unhandled);
                };
                if holds_tables {
                    blocks.push(block);
                    blocks.sort_by_key(|lines| lines.start);
                    Spelled::Blocks(blocks)
                } else {
                    Spelled::Block(block)
                }
            }
            _ => Spelled::Unhandled,
        })
    }

    /// The selection as one value's text, for the saved original.
    fn selection_text(&self) -> Result<String, String> {
        let unhandled = || {
            format!(
                "its `{TUI}.{SELECTION}` is written in a way Babylon does not rewrite; write it \
                 on one line under `[{TUI}]`, as `{SELECTION} = {{ server = \"…\", tool = \"…\" }}`, \
                 and run the command again"
            )
        };
        match self.spelled(TUI, SELECTION) {
            Some(Spelled::Pair { value, .. }) => Ok(self.text[value].to_string()),
            Some(Spelled::Block(_)) => {
                let (_, tui) = self.table(TUI).ok_or_else(unhandled)?;
                let own = tui.iter().find(|(key, _)| key.get_ref() == SELECTION);
                let Some(DeValue::Table(own)) = own.map(|(_, value)| value.get_ref()) else {
                    return Err(unhandled());
                };
                let mut pairs: Vec<(usize, String)> = own
                    .iter()
                    .map(|(key, value)| {
                        let pair =
                            format!("{} = {}", &self.text[key.span()], &self.text[value.span()]);
                        (key.span().start, pair)
                    })
                    .collect();
                pairs.sort();
                let pairs: Vec<String> = pairs.into_iter().map(|(_, pair)| pair).collect();
                if pairs.iter().any(|pair| pair.contains('\n')) {
                    return Err(unhandled());
                }
                Ok(format!("{{ {} }}", pairs.join(", ")))
            }
            _ => Err(unhandled()),
        }
    }
}

fn splice(text: &str, range: Range<usize>, with: &str) -> String {
    format!("{}{with}{}", &text[..range.start], &text[range.end..])
}

/// Whether `text` ends in the middle of a line: its last line has no
/// newline. Lines written at the end of such a text get no final newline
/// either, and taking lines out of its end takes the newline before them
/// along. The text then ends as it did before, which is how uninstall
/// gives back exactly the file install found.
fn ends_mid_line(text: &str) -> bool {
    !text.is_empty() && !text.ends_with('\n')
}

/// `block`, whole lines, as it is written at `at` in `text`: without its
/// final newline at the end of a text that [`ends_mid_line`].
fn ending_as<'b>(text: &str, at: usize, block: &'b str) -> &'b str {
    if at == text.len() && ends_mid_line(text) {
        block.strip_suffix('\n').unwrap_or(block)
    } else {
        block
    }
}

/// `text` with `block`, whole lines, at its end after one blank line.
fn append(text: &str, block: &str) -> String {
    if text.is_empty() {
        return block.to_string();
    }
    let block = ending_as(text, text.len(), block);
    if ends_mid_line(text) {
        format!("{text}\n\n{block}")
    } else {
        format!("{text}\n{block}")
    }
}

/// `text` without the whole lines `lines`.
fn cut_lines(text: &str, lines: Range<usize>) -> String {
    let mut start = lines.start;
    if lines.end == text.len() && ends_mid_line(text) {
        // The newline that ended the line before them.
        start = start.saturating_sub(1);
    }
    splice(text, start..lines.end, "")
}

/// `text` without the lines `lines`, and without one blank line beside
/// them, so that taking out a table install appended leaves no gap.
fn cut_block(text: &str, lines: Range<usize>) -> String {
    let blank = |range: Range<usize>| !range.is_empty() && text[range].trim().is_empty();
    let before = line_start(text, lines.start.saturating_sub(1))..lines.start;
    let after = lines.end..line_end(text, lines.end);
    let blank_before = lines.start > 0 && blank(before.clone());
    let (mut start, mut end) = (lines.start, lines.end);
    if blank(after.clone()) && (blank_before || start == 0) {
        end = after.end;
    } else if blank_before && end == text.len() {
        start = before.start;
    }
    cut_lines(text, start..end)
}

/// `text` without one of Babylon's entries, spelled as `spelled`.
fn without(text: &str, spelled: Spelled) -> Result<String, String> {
    match spelled {
        Spelled::Pair { key, value } => Ok(cut_lines(
            text,
            line_start(text, key.start)..line_end(text, value.end),
        )),
        Spelled::Block(lines) => Ok(cut_block(text, lines)),
        // From the last one, so that the earlier ones stay where they are.
        // Cutting one at the end of a text that [`ends_mid_line`] takes the
        // newline before it too, which may be the last of the block before.
        Spelled::Blocks(blocks) => {
            Ok(blocks
                .into_iter()
                .rev()
                .fold(text.to_string(), |text, lines| {
                    let end = lines.end.min(text.len());
                    cut_block(&text, lines.start..end)
                }))
        }
        Spelled::Unhandled => Err(UNSAFE.to_string()),
    }
}

/// `text` without the server entry named `babylon-statusline`, which the
/// caller found to be Babylon's.
fn without_server_entry(text: &str) -> Result<String, String> {
    let spelled = Located::read(text)?.spelled(MCP_SERVERS, SERVER);
    without(text, spelled.ok_or(UNSAFE)?)
}

/// `text` with the selection `value`, which is the text of one TOML value,
/// where there is no selection yet. `block` is used instead when the file
/// has no `[tui]` header.
fn with_new_selection(text: &str, value: &str, block: Option<&str>) -> Result<String, String> {
    let located = Located::read(text)?;
    Ok(match (located.after_header(TUI), block) {
        (Some(at), _) => {
            let line = format!("{SELECTION} = {value}\n");
            // A header that is the file's last line has no newline to go
            // after.
            let newline = match at == text.len() && ends_mid_line(text) {
                true => "\n",
                false => "",
            };
            let line = format!("{newline}{}", ending_as(text, at, &line));
            splice(text, at..at, &line)
        }
        (None, Some(block)) => append(text, block),
        (None, None) => append(text, &format!("[{TUI}]\n{SELECTION} = {value}\n")),
    })
}

/// `text` with Babylon's selection in the slot.
fn with_babylons_selection(text: &str) -> Result<String, String> {
    match Located::read(text)?.spelled(TUI, SELECTION) {
        Some(Spelled::Pair { value, .. }) => Ok(splice(text, value, &selection_inline())),
        Some(Spelled::Block(lines)) => {
            let block = selection_block();
            let block = ending_as(text, lines.end, &block);
            Ok(splice(text, lines, block))
        }
        Some(Spelled::Blocks(_) | Spelled::Unhandled) => Err(UNSAFE.to_string()),
        None => with_new_selection(text, &selection_inline(), Some(&selection_block())),
    }
}

/// `text` with `value`, the saved original, in place of the selection.
fn with_restored_selection(text: &str, value: &str) -> Result<String, String> {
    match Located::read(text)?.spelled(TUI, SELECTION) {
        Some(Spelled::Pair { value: span, .. }) => Ok(splice(text, span, value)),
        Some(Spelled::Block(lines)) => with_new_selection(&cut_block(text, lines), value, None),
        _ => Err(UNSAFE.to_string()),
    }
}

/// The value the text of a saved original spells, or what is wrong with
/// it. It must be exactly one TOML value.
pub(super) fn saved_value(text: &str) -> Result<Value, String> {
    let mut doc = format!("v = {text}\n")
        .parse::<Table>()
        .map_err(|error| format!("is not one TOML value ({})", error.message()))?;
    match (doc.remove("v"), doc.is_empty()) {
        (Some(value), true) => Ok(value),
        _ => Err("is not one TOML value".to_string()),
    }
}

/// `doc` without Babylon's two entries, which are returned, and without a
/// `tui` or `mcp_servers` table left empty.
fn taken_apart(mut doc: Table) -> (Table, Option<Value>, Option<Value>) {
    let mut take = |table: &str, key: &str| {
        let parent = doc.get_mut(table)?.as_table_mut()?;
        let taken = parent.remove(key);
        if parent.is_empty() {
            doc.remove(table);
        }
        taken
    };
    let entry = take(MCP_SERVERS, SERVER);
    let selection = take(TUI, SELECTION);
    (doc, entry, selection)
}

/// The second opinion on a planned edit, by parsing instead of by
/// position: `planned` must hold `entry` and `selection` (`None`: no such
/// key), and apart from those two say exactly what `original` says.
fn check(
    original: &str,
    planned: &str,
    entry: Option<&Value>,
    selection: Option<&Value>,
) -> Result<(), String> {
    let parse = |text: &str| text.parse::<Table>().map_err(|_| UNSAFE.to_string());
    let (before, ..) = taken_apart(parse(original)?);
    let (after, found_entry, found_selection) = taken_apart(parse(planned)?);
    if before == after && found_entry.as_ref() == entry && found_selection.as_ref() == selection {
        Ok(())
    } else {
        Err(UNSAFE.to_string())
    }
}

/// What uninstall plans for a configuration.
pub(super) struct PlannedUninstall {
    pub(super) planned: Planned<OnUninstall>,
    /// A `babylon-statusline` entry that is not Babylon's was left in
    /// place.
    pub(super) foreign_entry: bool,
}

/// What the slot holds. A selection is Babylon's when it names Babylon's
/// server, unless the server entry of that name is someone else's: one
/// that does not run what `wanted` runs (ADR 0020). The text of a
/// selection that is not Babylon's is worked out only when it is to be
/// replaced.
fn slot(doc: &Table, wanted: &Wanted) -> Slot {
    let entry_is_someone_elses =
        member(doc, MCP_SERVERS, SERVER).is_some_and(|found| !wanted.is_entry(found));
    match member(doc, TUI, SELECTION) {
        None => Slot::Empty,
        Some(value)
            if !entry_is_someone_elses
                && value.get("server").and_then(Value::as_str) == Some(SERVER) =>
        {
            Slot::Babylons {
                as_wanted: *value == wanted_selection(),
            }
        }
        Some(_) => Slot::Other(String::new()),
    }
}

/// Whether `text` holds anything of Babylon's, which uninstall would take
/// out: its server entry, or its selection.
pub(super) fn is_registered(text: &str, wanted: &Wanted) -> bool {
    text.parse::<Table>().is_ok_and(|doc| {
        member(&doc, MCP_SERVERS, SERVER).is_some_and(|found| wanted.is_entry(found))
            || matches!(slot(&doc, wanted), Slot::Babylons { .. })
    })
}

/// What `text` holds of Babylon's entries, as install sees them: an error
/// is why install could not register them.
pub(super) fn found(text: &str, wanted: &Wanted) -> Result<super::Found, String> {
    let selection = plan_install(text, wanted, false)?.step;
    let doc = parse(text)?;
    let entry = member(&doc, MCP_SERVERS, SERVER).filter(|found| wanted.is_entry(found));
    let enabled = entry.and_then(|entry| entry.get("enabled"));
    Ok(super::Found {
        entry: entry.is_some(),
        turned_off: enabled.and_then(Value::as_bool) == Some(false),
        selection,
    })
}

/// Whether `bytes` have Babylon's server name anywhere in them. Asked of
/// a file that cannot be read as TOML: one without the name holds nothing
/// of Babylon's, whatever else is wrong with it.
pub(super) fn names_server(bytes: &[u8]) -> bool {
    bytes
        .windows(SERVER.len())
        .any(|window| window == SERVER.as_bytes())
}

/// Plans the configuration after install: the server entry added and
/// Babylon's selection in the slot. Where the slot holds a selection that
/// is not Babylon's and `replace` does not allow replacing it, nothing is
/// added at all, and a server entry an earlier install added is taken
/// out: Codex starts every server entry in every session, and this one
/// would run for a statusline that is not shown.
pub(super) fn plan_install(
    original: &str,
    wanted: &Wanted,
    replace: bool,
) -> Result<Planned<OnInstall>, String> {
    let doc = parse(original)?;
    let found = member(&doc, MCP_SERVERS, SERVER);
    if found.is_some_and(|found| !wanted.is_entry(found)) {
        return Err(format!(
            "it already has an MCP server named `{SERVER}` that is not the one Babylon \
             registers, so nothing was changed; remove that `[{MCP_SERVERS}.{SERVER}]` entry \
             or give it another name, and run the command again"
        ));
    }
    let entry = found.cloned().unwrap_or_else(|| wanted.entry());
    // The entry is Babylon's, or is about to be: a selection naming it is
    // Babylon's too.
    let slot = match slot(&doc, wanted) {
        Slot::Other(_) if replace => Slot::Other(Located::read(original)?.selection_text()?),
        slot => slot,
    };
    let step = on_install(slot, replace);
    let selected = member(&doc, TUI, SELECTION);
    let with_entry = || match found {
        None => append(original, &wanted.block()),
        Some(_) => original.to_string(),
    };
    let (text, entry, selection) = match &step {
        OnInstall::Keep => {
            let text = match found {
                Some(_) => without_server_entry(original)?,
                None => original.to_string(),
            };
            (text, None, selected.cloned())
        }
        OnInstall::Leave => (with_entry(), Some(entry), selected.cloned()),
        OnInstall::Rewrite | OnInstall::Take { .. } => (
            with_babylons_selection(&with_entry())?,
            Some(entry),
            Some(wanted_selection()),
        ),
    };
    check(original, &text, entry.as_ref(), selection.as_ref())?;
    Ok(Planned { text, step })
}

/// Plans the configuration after uninstall. `saved` is the saved original,
/// which [`saved_value`] has passed. Babylon's selection gives way to it,
/// or is taken out when nothing is saved; one that is not Babylon's stays.
/// Babylon's server entry is taken out. A server entry of that name that
/// is not Babylon's stays, and so does a selection that names it. A
/// selection that names Babylon's server where no entry of that name is
/// left is Babylon's.
pub(super) fn plan_uninstall(
    original: &str,
    wanted: &Wanted,
    saved: Option<&str>,
) -> Result<PlannedUninstall, String> {
    let doc = parse(original)?;
    let found = member(&doc, MCP_SERVERS, SERVER);
    let ours = found.is_some_and(|found| wanted.is_entry(found));
    let step = on_uninstall(&slot(&doc, wanted), saved);
    let mut text = original.to_string();
    let selection = match &step {
        OnUninstall::Leave => member(&doc, TUI, SELECTION).cloned(),
        OnUninstall::Restore(value) => {
            text = with_restored_selection(&text, value)?;
            Some(saved_value(value).map_err(|_| UNSAFE.to_string())?)
        }
        OnUninstall::Remove => {
            let spelled = Located::read(&text)?.spelled(TUI, SELECTION);
            text = without(&text, spelled.ok_or(UNSAFE)?)?;
            None
        }
    };
    if ours {
        text = without_server_entry(&text)?;
    }
    let entry = found.filter(|_| !ours);
    check(original, &text, entry, selection.as_ref())?;
    Ok(PlannedUninstall {
        planned: Planned { text, step },
        foreign_entry: entry.is_some(),
    })
}

#[cfg(test)]
mod tests;

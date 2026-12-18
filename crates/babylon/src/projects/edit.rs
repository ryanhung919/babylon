//! Editing the registry for `babylon add` and `babylon rm` (ADR 0018).
//!
//! The registry is a text file the owner and agents also read, with comments
//! worth keeping. So an edit changes only the lines it must: `add` appends
//! one `[[project]]` block and `rm` cuts one. Writing the whole file back
//! from parsed data would lose every comment.
//!
//! Five rules keep an edit safe:
//!
//! 1. One Babylon edit runs at a time. Each takes an exclusive lock on the
//!    folder the registry is really in first. It waits a few seconds for another edit to
//!    finish and then fails, so a stuck command cannot make every later one
//!    wait for ever. While it holds the lock an edit opens no file but the
//!    registry: it asks the filesystem which folders are repositories, and
//!    reads nothing inside them.
//! 2. The current registry must already be valid. A malformed registry is
//!    reported and left alone, so the agent that broke it can repair it.
//! 3. The edited text is validated by the same rules `ls` applies before
//!    anything is written, and must hold exactly the projects expected. If
//!    the text surgery misjudged the file, nothing is written.
//! 4. The file is replaced atomically: the new text goes to a temporary file
//!    beside it, which is then renamed over it. A reader sees the old
//!    registry or the new one, never half of one. A run killed before the
//!    rename leaves only its temporary file, which the next edit deletes.
//! 5. The replacement is compare-and-replace. Just before the rename the
//!    registry is read again; if another edit changed it since this one was
//!    planned, this one is planned again from the new text, a bounded
//!    number of times, and then fails rather than drop anyone's change.
//!    This guards against writers that do not take Babylon's lock, such as
//!    an editor. A change landing in the instant between the last read and
//!    the rename is the one case left unseen.
//!
//! Cutting lines out of TOML needs to know which lines are text inside a
//! multi-line string, since such a line can look like a header or a
//! comment. [`open_string_after`] tracks that.

use std::fs::{self, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use super::registry::{self, Registry};
use super::{Manifests, Projects, is_git_repository, location, read_regular_file};

/// How many times an edit is planned again after another edit changed the
/// registry underneath it. Each retry follows another command's successful
/// write, so a handful of commands started together cannot exhaust it.
const ATTEMPTS: usize = 10;

/// How long an edit waits for another edit to release the lock on the
/// registry's folder before it gives up. An edit holds the lock for a few
/// milliseconds, so a wait this long means the holder is stuck.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// How long a waiting edit sleeps between two tries at the lock.
const LOCK_RETRY: Duration = Duration::from_millis(20);

/// What `add` listed.
pub struct Added {
    pub id: String,
    pub path: PathBuf,
}

/// Lists the repository at `path` in the registry of `checkout`.
///
/// `id` defaults to the repository's folder name. A path already under the
/// projects root gets an override entry, which needs an ID or a description
/// that differs from what location gives.
pub fn add(
    checkout: &Path,
    home: &Path,
    path: &Path,
    id: Option<&str>,
    description: Option<&str>,
) -> Result<Added, String> {
    // The real folder: symlinks followed, so two spellings of one folder
    // are one entry. A path that does not exist ends here.
    let path = fs::canonicalize(path)
        .map_err(|error| format!("cannot add {}: {error}", path.display()))?;
    if !is_git_repository(&path) {
        return Err(format!("{} is not a git repository", path.display()));
    }
    // A linked worktree has a `.git` file where a repository has a folder.
    // It is covered by the project of the repository it was made from.
    if path.join(".git").is_file() {
        return Err(format!(
            "{} is a linked worktree, so it belongs to the project of the repository it \
             was made from; add that repository instead",
            path.display()
        ));
    }
    let explicit_id = id.is_some();
    let id = match id {
        Some(id) => id.to_string(),
        None => path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .ok_or_else(|| {
                format!(
                    "{} has no folder name to use as its ID; pass --id",
                    path.display()
                )
            })?,
    };
    registry::check_id(&id)?;
    if let Some(description) = description {
        check_description(description)?;
    }
    let place = location(&path);
    let written_path = registry_path(&path, home)?;

    edit_registry(checkout, home, |file| {
        if let Some(listed) = file
            .registry
            .entries
            .iter()
            .find(|entry| place.is_some() && location(&entry.path) == place)
        {
            return Err(format!(
                "{} is already listed as the project `{}`",
                path.display(),
                listed.id
            ));
        }
        // Every listed entry, even one whose folder is gone, takes its ID.
        if let Some(taken) = file.registry.entries.iter().find(|entry| entry.id == id) {
            return Err(format!(
                "the ID `{id}` is already used by the project at {}",
                taken.path.display()
            ));
        }
        // And every project found by location. Their manifests are not
        // read: only IDs and paths matter here.
        let projects = Projects::find(&file.registry, Manifests::Skip);
        for project in projects.projects.iter().filter(|project| project.id == id) {
            if location(&project.path) != place {
                return Err(format!(
                    "the ID `{id}` is already used by the project at {}",
                    project.path.display()
                ));
            }
            // The same folder under the same ID: an override only if it
            // adds a description.
            if description.is_none() {
                let hint = if explicit_id {
                    "pass --description or a different --id"
                } else {
                    "pass --id or --description"
                };
                return Err(format!(
                    "{} is already the project `{id}`, found by location; {hint} to override it",
                    path.display()
                ));
            }
        }
        // A path at the same location under another ID is an override that
        // renames: allowed, and the listed entry replaces the discovered
        // one.

        let eol = file.line_ending();
        let mut block = format!(
            "[[project]]{eol}id = {}{eol}path = {}{eol}",
            quote(&id)?,
            quote(&written_path)?
        );
        if let Some(description) = description {
            block.push_str(&format!(
                "description = {}{eol}",
                quote(description.trim())?
            ));
        }
        let mut text = file.text.clone();
        if !text.ends_with('\n') {
            text.push_str(eol);
        }
        // One blank line sets the new block apart, unless the file already
        // ends with one.
        if text
            .lines()
            .last()
            .is_some_and(|line| !line.trim().is_empty())
        {
            text.push_str(eol);
        }
        text.push_str(&block);

        let mut expected_ids: Vec<String> =
            file.registry.entries.iter().map(|e| e.id.clone()).collect();
        expected_ids.push(id.clone());
        Ok(Plan {
            text,
            expected_ids,
            by_hand: "Check the ID and description for characters TOML cannot hold, or add \
                      the entry by hand"
                .to_string(),
        })
    })?;
    Ok(Added { id, path })
}

/// Drops the listed project `id` from the registry of `checkout`.
pub fn remove(checkout: &Path, home: &Path, id: &str) -> Result<(), String> {
    edit_registry(checkout, home, |file| {
        let Some(index) = file
            .registry
            .entries
            .iter()
            .position(|entry| entry.id == id)
        else {
            return Err(not_listed(&file.registry, id));
        };

        let lines = file.lines();
        let headers = file.project_headers(&lines)?;
        let (start, end) = block_range(&lines, headers[index]);
        let mut text = String::with_capacity(file.text.len());
        for line in lines[..start].iter().chain(&lines[end..]) {
            text.push_str(line.text);
        }

        let expected_ids = file
            .registry
            .entries
            .iter()
            .filter(|entry| entry.id != id)
            .map(|entry| entry.id.clone())
            .collect();
        Ok(Plan {
            text,
            expected_ids,
            by_hand: format!("Remove the `[[project]]` entry for `{id}` by hand"),
        })
    })
}

/// A planned edit.
struct Plan {
    /// The registry text to write.
    text: String,
    /// The IDs that text must list, in order.
    expected_ids: Vec<String>,
    /// What to tell the agent to do instead if the text turns out not to
    /// be a registry that lists them. One sentence, without a full stop.
    by_hand: String,
}

/// Reads the registry, asks `plan` for the edit, checks it and writes it,
/// planning again if another command changed the registry meanwhile.
fn edit_registry(
    checkout: &Path,
    home: &Path,
    mut plan: impl FnMut(&RegistryFile) -> Result<Plan, String>,
) -> Result<(), String> {
    // Held until this function returns.
    let lock = RegistryLock::take(checkout, home)?;

    for _ in 0..ATTEMPTS {
        let file = RegistryFile::read(checkout, home)?;
        // The lock covers one folder. A registry that is a symlink could
        // have been pointed somewhere else since the lock was taken.
        if file.target.parent() != Some(lock.folder.as_path()) {
            return Err(format!(
                "the registry {} was moved while this edit was starting, so nothing was \
                 written; run the command again",
                file.display_path.display()
            ));
        }
        let planned = plan(&file)?;
        file.check_edit(&planned, home)?;
        let replaced =
            write_atomically(&file.target, &file.text, &planned.text).map_err(|error| {
                format!(
                    "cannot write the registry {}: {error}",
                    file.target.display()
                )
            })?;
        if replaced {
            return Ok(());
        }
    }
    Err(format!(
        "the registry {} kept changing while this edit was made, so nothing was written; \
         run the command again",
        checkout.join(registry::PATH).display()
    ))
}

/// The exclusive lock that lets one Babylon edit run at a time. It is on
/// the folder the registry is really in: when the registry is a symlink,
/// the folder of the file it leads to. That is where the temporary file is
/// written, and two checkouts that share one registry through a symlink
/// take the same lock.
///
/// The lock is held for as long as this value lives. The operating system
/// drops it when the process dies, so it can never be left stale, and it
/// creates no file in the checkout.
struct RegistryLock {
    /// The open folder. Closing it, which dropping this value does,
    /// releases the lock.
    _handle: fs::File,
    /// The locked folder, with symlinks followed.
    folder: PathBuf,
}

impl RegistryLock {
    /// Takes the lock, waiting for another edit to finish if one holds it.
    ///
    /// The wait is bounded: after [`LOCK_WAIT`] the edit fails instead of
    /// leaving the agent that ran it waiting on a command that may never
    /// end.
    fn take(checkout: &Path, home: &Path) -> Result<RegistryLock, String> {
        let registry = checkout.join(registry::PATH);
        // Following the symlinks opens nothing, so it cannot wait on a
        // named pipe standing where the registry or its folder should be.
        // The folder of a path that exists is a real folder.
        let folder = match fs::canonicalize(&registry) {
            Ok(target) => target.parent().map(Path::to_path_buf),
            Err(_) => None,
        };
        let Some(folder) = folder.filter(|folder| folder.is_dir()) else {
            // There is no registry to edit. Say why in the words `ls` uses.
            registry::read(checkout, home)?;
            return Err(format!(
                "cannot edit the registry {}: the folder it is in cannot be found",
                registry.display()
            ));
        };
        let handle = fs::File::open(&folder).map_err(|error| {
            format!(
                "cannot edit the registry {}: its folder {} cannot be opened to lock it: {error}",
                registry.display(),
                folder.display()
            )
        })?;
        let started = Instant::now();
        loop {
            // `try_lock` returns at once: with the lock, or with
            // `WouldBlock` when another handle holds it.
            match handle.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if started.elapsed() < LOCK_WAIT => {
                    thread::sleep(LOCK_RETRY);
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(format!(
                        "cannot edit the registry {}: another process still holds the lock \
                         on {} after {} seconds, so nothing was written; if it is another \
                         `babylon add` or `babylon rm`, wait for it to finish or stop it if \
                         it is stuck, then run this command again",
                        registry.display(),
                        folder.display(),
                        LOCK_WAIT.as_secs()
                    ));
                }
                Err(TryLockError::Error(error)) => {
                    return Err(format!(
                        "cannot edit the registry {}: its folder {} cannot be locked: {error}",
                        registry.display(),
                        folder.display()
                    ));
                }
            }
        }
        Ok(RegistryLock {
            _handle: handle,
            folder,
        })
    }
}

/// The message for an ID that is not a listed project.
fn not_listed(registry: &Registry, id: &str) -> String {
    // A project found by location is a project, but not one to remove.
    let projects = Projects::find(registry, Manifests::Skip);
    if projects.projects.iter().any(|project| project.id == id) {
        return format!(
            "`{id}` is a project because it is under the projects root, not because the \
             registry lists it, so there is nothing to remove"
        );
    }
    let mut listed: Vec<&str> = registry.entries.iter().map(|e| e.id.as_str()).collect();
    listed.sort_unstable();
    let listed = if listed.is_empty() {
        "no projects are listed".to_string()
    } else {
        format!("listed: {}", listed.join(", "))
    };
    format!("no project with the ID `{id}` is listed in the registry; {listed}")
}

/// The registry file as read: its text and the validated result of parsing
/// it.
struct RegistryFile {
    /// Where the registry is, as the checkout names it. Used in messages.
    display_path: PathBuf,
    /// The file to write: `display_path` with any symlink followed, so a
    /// registry that is itself a symlink stays one.
    target: PathBuf,
    text: String,
    registry: Registry,
}

impl RegistryFile {
    fn read(checkout: &Path, home: &Path) -> Result<RegistryFile, String> {
        let display_path = checkout.join(registry::PATH);
        let text = registry::read_text(&display_path)?;
        let registry = registry::check(&display_path, &text, home)?;
        let target = fs::canonicalize(&display_path).map_err(|error| {
            format!(
                "cannot resolve the registry {}: {error}",
                display_path.display()
            )
        })?;
        Ok(RegistryFile {
            display_path,
            target,
            text,
            registry,
        })
    }

    /// The registry's text as lines, each marked with whether it starts
    /// inside a multi-line string.
    fn lines(&self) -> Vec<Line<'_>> {
        // The quote character of the multi-line string that is open at the
        // start of the line, if one is.
        let mut open = None;
        self.text
            .split_inclusive('\n')
            .map(|text| {
                let in_string = open.is_some();
                open = open_string_after(text, open);
                Line { text, in_string }
            })
            .collect()
    }

    /// The line number of each `[[project]]` header, in file order.
    ///
    /// Text surgery assumes one header per entry. A registry written
    /// another way (an inline array, say) is valid TOML but not something
    /// to cut lines from, so it is refused here rather than guessed at.
    fn project_headers(&self, lines: &[Line]) -> Result<Vec<usize>, String> {
        let headers: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.is_project_header())
            .map(|(number, _)| number)
            .collect();
        if headers.len() != self.registry.entries.len() {
            return Err(self.cannot_edit(
                "its projects are not all written as `[[project]]` headers \
                 (an inline array, for instance); edit it by hand",
            ));
        }
        Ok(headers)
    }

    /// The registry's line ending: CRLF if it uses one, otherwise LF.
    fn line_ending(&self) -> &'static str {
        if self.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    /// Checks that the planned text is a valid registry listing exactly the
    /// projects expected, in order.
    ///
    /// A failure here means the text surgery misjudged the file, not that
    /// the file is wrong. The message says so: any line number is one in
    /// text that was never written, and the way out is to edit by hand.
    fn check_edit(&self, plan: &Plan, home: &Path) -> Result<(), String> {
        self.project_headers(&self.lines())?;
        let edited = registry::validate(&plan.text, home).map_err(|problem| {
            self.cannot_edit(&format!(
                "the edit would make the registry invalid: {problem} (line numbers count \
                 the lines as they would be after the edit, not as they are now); nothing \
                 was written. {}",
                plan.by_hand
            ))
        })?;
        let ids: Vec<&str> = edited.entries.iter().map(|e| e.id.as_str()).collect();
        if ids != plan.expected_ids {
            return Err(self.cannot_edit(&format!(
                "the edit would not give the expected projects; nothing was written. {}",
                plan.by_hand
            )));
        }
        Ok(())
    }

    fn cannot_edit(&self, problem: &str) -> String {
        format!("cannot edit {}: {problem}", self.display_path.display())
    }
}

/// One line of the registry's text, with its line ending.
struct Line<'a> {
    text: &'a str,
    /// Whether the line starts inside a multi-line string (`"""` or
    /// `'''`). Such a line is part of a value, whatever it looks like:
    /// never blank, a comment or a header.
    in_string: bool,
}

impl Line<'_> {
    fn is_blank(&self) -> bool {
        !self.in_string && self.text.trim().is_empty()
    }

    fn is_comment(&self) -> bool {
        !self.in_string && self.text.trim_start().starts_with('#')
    }

    /// Whether the line opens any table: the end of the entry above it.
    fn is_table_header(&self) -> bool {
        !self.in_string && self.text.trim_start().starts_with('[')
    }

    /// Whether the line opens a `[[project]]` table. TOML allows spaces
    /// inside the brackets, so `[[ project ]]` counts.
    fn is_project_header(&self) -> bool {
        !self.in_string
            && self
                .text
                .trim_start()
                .strip_prefix("[[")
                .and_then(|rest| rest.trim_start().strip_prefix("project"))
                .is_some_and(|rest| rest.trim_start().starts_with("]]"))
    }
}

/// Reads one line of valid TOML and returns the quote character (`"` or
/// `'`) of the multi-line string still open at its end, or `None`.
/// `open` is the same for the start of the line.
///
/// A multi-line string opens with three quotes and runs, across lines, to
/// the next three of the same kind. Three quotes inside a one-line string
/// or a comment open nothing, so those are stepped over. The line is read
/// as bytes: every character that matters here is one byte, and no byte of
/// a longer character can be mistaken for one.
fn open_string_after(line: &str, mut open: Option<u8>) -> Option<u8> {
    let line = line.as_bytes();
    let mut at = 0;
    while at < line.len() {
        let byte = line[at];
        match open {
            // Inside a `"""` string a backslash escapes the next character,
            // so an escaped quote ends nothing. A `'''` string has no
            // escapes.
            Some(b'"') if byte == b'\\' => at += 2,
            Some(quote) if line[at..].starts_with(&[quote; 3]) => {
                at += 3;
                // A string may end in one or two quotes of its own, which
                // sit directly before the closing three.
                while line.get(at) == Some(&quote) {
                    at += 1;
                }
                open = None;
            }
            Some(_) => at += 1,
            // A comment runs to the end of the line.
            None if byte == b'#' => break,
            None if byte == b'"' || byte == b'\'' => {
                if line[at..].starts_with(&[byte; 3]) {
                    open = Some(byte);
                    at += 3;
                } else {
                    // A one-line string: step past its closing quote.
                    at += 1;
                    while at < line.len() && line[at] != byte {
                        if byte == b'"' && line[at] == b'\\' {
                            at += 1;
                        }
                        at += 1;
                    }
                    at += 1;
                }
            }
            None => at += 1,
        }
    }
    open
}

/// The lines `[start, end)` to cut to remove the entry whose header is at
/// line `header`: its own comment lines directly above it, the header and
/// its keys, and one neighbouring blank line so no double gap is left.
fn block_range(lines: &[Line], header: usize) -> (usize, usize) {
    // The comment lines directly above the header belong to the entry only
    // when set apart from what is above them by a blank line or the start
    // of the file. A comment hard up against the previous lines is a
    // section heading or a commented-out entry, not this entry's.
    let mut start = header;
    while start > 0 && lines[start - 1].is_comment() {
        start -= 1;
    }
    if start > 0 && !lines[start - 1].is_blank() {
        start = header;
    }
    // The entry runs to the next table header or the end of the file, less
    // any blank and comment lines at its end, which belong to what follows.
    let mut end = header + 1;
    while end < lines.len() && !lines[end].is_table_header() {
        end += 1;
    }
    while end > header + 1 && (lines[end - 1].is_blank() || lines[end - 1].is_comment()) {
        end -= 1;
    }

    let blank_before = start > 0 && lines[start - 1].is_blank();
    let blank_after = end < lines.len() && lines[end].is_blank();
    if blank_after && (blank_before || start == 0) {
        end += 1;
    } else if blank_before && end == lines.len() {
        start -= 1;
    }
    (start, end)
}

/// Replaces `target`, whose text is `expected`, with `text`, so a reader
/// sees the old file or the new one. The new file keeps the old one's
/// permissions.
///
/// `target` must have its symlinks followed already, and the caller must
/// hold the lock on its folder.
///
/// Returns `false`, having written nothing, when `target` no longer holds
/// `expected`: another command changed it first.
fn write_atomically(target: &Path, expected: &str, text: &str) -> std::io::Result<bool> {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Beside the registry, so the rename stays on one filesystem. Named
    // after this process, so two running commands never share one.
    let temporary = target.with_file_name(temporary_name(&name, std::process::id()));

    // A run killed between creating its temporary file and renaming it
    // leaves the file behind. The lock on this folder means no other edit
    // is running, so every temporary file in it is such a leftover.
    if let Some(folder) = target.parent() {
        clear_leftovers(folder, &name);
    }

    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.set_permissions(fs::metadata(target)?.permissions())?;
        file.write_all(text.as_bytes())?;
        // Reach the disk before the rename makes the file the registry.
        file.sync_all()?;
        // Compare, then replace: as late as possible, so the window in
        // which another command's write could go unseen is as short as it
        // can be.
        if read_regular_file(target)? != expected {
            return Ok(false);
        }
        fs::rename(&temporary, target).map(|()| true)
    })();
    if !matches!(result, Ok(true)) {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// The name of the temporary file process `pid` writes for the file `name`.
fn temporary_name(name: &str, pid: u32) -> String {
    format!(".{name}.{pid}.tmp")
}

/// Deletes every temporary file for the file `name` that a killed run left
/// in `folder`: those named as [`temporary_name`] names them, whatever the
/// process ID. Best effort: one that cannot be deleted is left.
fn clear_leftovers(folder: &Path, name: &str) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let prefix = format!(".{name}.");
    for entry in entries.flatten() {
        let is_leftover = entry
            .file_name()
            .to_str()
            .and_then(|file| file.strip_prefix(&prefix))
            .and_then(|file| file.strip_suffix(".tmp"))
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()));
        if is_leftover {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// How the registry spells `path`: `~/...` inside the home directory,
/// absolute elsewhere.
fn registry_path(path: &Path, home: &Path) -> Result<String, String> {
    let home = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let spelled = match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", utf8(rest)?),
        Err(_) => utf8(path)?.to_string(),
    };
    Ok(spelled)
}

fn utf8(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| {
        format!(
            "{} is not valid UTF-8, which the registry needs",
            path.display()
        )
    })
}

/// Refuses a description that is blank or spans lines: the registry holds
/// one-line descriptions.
fn check_description(description: &str) -> Result<(), String> {
    if description.trim().is_empty() {
        return Err("the description is empty".to_string());
    }
    if description.contains(['\n', '\r']) {
        return Err("the description must be one line; this one has a line break".to_string());
    }
    // A tab is allowed: the listing turns it into a space.
    if description.chars().any(|c| c.is_control() && c != '\t') {
        return Err("the description must not contain control characters".to_string());
    }
    Ok(())
}

/// `text` as a TOML string. JSON's string syntax is also valid TOML basic
/// string syntax, so `serde_json` does the escaping.
fn quote(text: &str) -> Result<String, String> {
    serde_json::to_string(text).map_err(|error| format!("cannot write `{text}`: {error}"))
}

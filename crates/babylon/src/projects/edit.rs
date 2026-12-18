//! Editing the registry for `babylon add` and `babylon rm` (ADR 0018).
//!
//! The registry is a text file the owner and agents also read, with comments
//! worth keeping. So an edit changes only the lines it must: `add` appends
//! one `[[project]]` block and `rm` cuts one. Writing the whole file back
//! from parsed data would lose every comment.
//!
//! Three rules keep an edit safe:
//!
//! 1. The current registry must already be valid. A malformed registry is
//!    reported and left alone, so the agent that broke it can repair it.
//! 2. The edited text is validated by the same rules `ls` applies before
//!    anything is written, and must hold exactly the projects expected. If
//!    the text surgery misjudged the file, nothing is written.
//! 3. The file is replaced atomically: the new text goes to a temporary file
//!    beside it, which is then renamed over it. A reader sees the old
//!    registry or the new one, never half of one.
//! 4. The replacement is compare-and-replace. Just before the rename the
//!    registry is read again; if another edit changed it since this one was
//!    planned, this one is planned again from the new text, a bounded
//!    number of times, and then fails rather than drop anyone's change.
//!    This guards against writers that do not take Babylon's lock, such as
//!    an editor; Babylon's own commands also hold an exclusive lock on the
//!    registry's folder, so they take turns and never meet this case. A
//!    change landing in the instant between the last read and the rename
//!    is the one case left unseen.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::registry::{self, Registry};
use super::{Projects, is_git_repository, location};

/// How many times an edit is planned again after another edit changed the
/// registry underneath it. Each retry follows another command's successful
/// write, so a handful of commands started together cannot exhaust it.
const ATTEMPTS: usize = 10;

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
        // And every project found by location.
        let projects = Projects::load(checkout, home)?;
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
        Ok(Plan { text, expected_ids })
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
            return Err(not_listed(checkout, home, &file.registry, id)?);
        };

        let lines: Vec<&str> = file.text.split_inclusive('\n').collect();
        let headers = file.project_headers()?;
        let (start, end) = block_range(&lines, headers[index]);
        let mut text = String::with_capacity(file.text.len());
        for line in lines[..start].iter().chain(&lines[end..]) {
            text.push_str(line);
        }

        let expected_ids = file
            .registry
            .entries
            .iter()
            .filter(|entry| entry.id != id)
            .map(|entry| entry.id.clone())
            .collect();
        Ok(Plan { text, expected_ids })
    })
}

/// A planned edit: the registry text to write, and the IDs it must list.
struct Plan {
    text: String,
    expected_ids: Vec<String>,
}

/// Reads the registry, asks `plan` for the edit, checks it and writes it,
/// planning again if another command changed the registry meanwhile.
fn edit_registry(
    checkout: &Path,
    home: &Path,
    mut plan: impl FnMut(&RegistryFile) -> Result<Plan, String>,
) -> Result<(), String> {
    // One Babylon edit at a time: an exclusive lock on the registry's
    // folder, held until this function returns. The operating system drops
    // it if the process dies, so it can never be left stale, and it creates
    // no file in the checkout.
    let folder = checkout.join(registry::PATH);
    let folder = folder.parent().unwrap_or(checkout);
    let _lock = fs::File::open(folder)
        .and_then(|handle| handle.lock().map(|()| handle))
        .map_err(|error| format!("cannot lock {}: {error}", folder.display()))?;

    for _ in 0..ATTEMPTS {
        let file = RegistryFile::read(checkout, home)?;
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

/// The message for an ID that is not a listed project.
fn not_listed(
    checkout: &Path,
    home: &Path,
    registry: &Registry,
    id: &str,
) -> Result<String, String> {
    // A project found by location is a project, but not one to remove.
    let projects = Projects::load(checkout, home)?;
    if projects.projects.iter().any(|project| project.id == id) {
        return Ok(format!(
            "`{id}` is a project because it is under the projects root, not because the \
             registry lists it, so there is nothing to remove"
        ));
    }
    let mut listed: Vec<&str> = registry.entries.iter().map(|e| e.id.as_str()).collect();
    listed.sort_unstable();
    let listed = if listed.is_empty() {
        "no projects are listed".to_string()
    } else {
        format!("listed: {}", listed.join(", "))
    };
    Ok(format!(
        "no project with the ID `{id}` is listed in the registry; {listed}"
    ))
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
        let text = fs::read_to_string(&display_path).map_err(|error| {
            format!(
                "cannot read the registry {}: {error}",
                display_path.display()
            )
        })?;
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

    /// The line number of each `[[project]]` header, in file order.
    ///
    /// Text surgery assumes one header per entry. A registry written
    /// another way (an inline array, say) is valid TOML but not something
    /// to cut lines from, so it is refused here rather than guessed at.
    fn project_headers(&self) -> Result<Vec<usize>, String> {
        let headers: Vec<usize> = self
            .text
            .lines()
            .enumerate()
            .filter(|(_, line)| is_project_header(line))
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
    fn check_edit(&self, plan: &Plan, home: &Path) -> Result<(), String> {
        self.project_headers()?;
        let edited = registry::validate(&plan.text, home).map_err(|problem| {
            self.cannot_edit(&format!(
                "the edit would make the registry invalid: {problem}"
            ))
        })?;
        let ids: Vec<&str> = edited.entries.iter().map(|e| e.id.as_str()).collect();
        if ids != plan.expected_ids {
            return Err(self.cannot_edit("the edit would not give the expected projects"));
        }
        Ok(())
    }

    fn cannot_edit(&self, problem: &str) -> String {
        format!("cannot edit {}: {problem}", self.display_path.display())
    }
}

/// Whether `line` opens a `[[project]]` table. TOML allows spaces inside
/// the brackets, so `[[ project ]]` counts.
fn is_project_header(line: &str) -> bool {
    line.trim_start()
        .strip_prefix("[[")
        .and_then(|rest| rest.trim_start().strip_prefix("project"))
        .is_some_and(|rest| rest.trim_start().starts_with("]]"))
}

/// The lines `[start, end)` to cut to remove the entry whose header is at
/// line `header`: its own comment lines directly above it, the header and
/// its keys, and one neighbouring blank line so no double gap is left.
fn block_range(lines: &[&str], header: usize) -> (usize, usize) {
    let is_comment = |line: &str| line.trim_start().starts_with('#');
    let is_blank = |line: &str| line.trim().is_empty();

    // The comment lines directly above the header belong to the entry only
    // when set apart from what is above them by a blank line or the start
    // of the file. A comment hard up against the previous lines is a
    // section heading or a commented-out entry, not this entry's.
    let mut start = header;
    while start > 0 && is_comment(lines[start - 1]) {
        start -= 1;
    }
    if start > 0 && !is_blank(lines[start - 1]) {
        start = header;
    }
    // The entry runs to the next table header or the end of the file, less
    // any blank and comment lines at its end, which belong to what follows.
    let mut end = header + 1;
    while end < lines.len() && !lines[end].trim_start().starts_with('[') {
        end += 1;
    }
    while end > header + 1 && (is_blank(lines[end - 1]) || is_comment(lines[end - 1])) {
        end -= 1;
    }

    let blank_before = start > 0 && is_blank(lines[start - 1]);
    let blank_after = end < lines.len() && is_blank(lines[end]);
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
/// Returns `false`, having written nothing, when `target` no longer holds
/// `expected`: another command changed it first.
fn write_atomically(target: &Path, expected: &str, text: &str) -> std::io::Result<bool> {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Beside the registry, so the rename stays on one filesystem.
    let temporary = target.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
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
        if fs::read_to_string(target)? != expected {
            return Ok(false);
        }
        fs::rename(&temporary, target).map(|()| true)
    })();
    if !matches!(result, Ok(true)) {
        let _ = fs::remove_file(&temporary);
    }
    result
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

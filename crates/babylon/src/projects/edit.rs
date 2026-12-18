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

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::registry::{self, Registry};
use super::{Projects, is_git_repository, location};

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

    let file = RegistryFile::read(checkout, home)?;
    let place = location(&path);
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
    // Every project, listed or found by location, so an ID cannot be taken
    // twice.
    let projects = Projects::load(checkout, home)?;
    for project in &projects.projects {
        if project.id == id && location(&project.path) != place {
            return Err(format!(
                "the ID `{id}` is already used by the project at {}",
                project.path.display()
            ));
        }
        if project.id == id && location(&project.path) == place && description.is_none() {
            return Err(format!(
                "{} is already the project `{id}`, found by location; \
                 pass --id or --description to override it",
                path.display()
            ));
        }
    }
    // A path at the same location under another ID is an override that
    // renames: allowed, and the listed entry replaces the discovered one.

    let written_path = registry_path(&path, home)?;
    let mut block = format!(
        "[[project]]\nid = {}\npath = {}\n",
        quote(&id)?,
        quote(&written_path)?
    );
    if let Some(description) = description {
        block.push_str(&format!("description = {}\n", quote(description.trim())?));
    }
    let mut text = file.text.clone();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push('\n');
    text.push_str(&block);

    let mut expected: Vec<&str> = file
        .registry
        .entries
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    expected.push(&id);
    file.replace_with(text, &expected, home)?;
    Ok(Added { id, path })
}

/// Drops the listed project `id` from the registry of `checkout`.
pub fn remove(checkout: &Path, home: &Path, id: &str) -> Result<(), String> {
    let file = RegistryFile::read(checkout, home)?;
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

    let expected: Vec<&str> = file
        .registry
        .entries
        .iter()
        .filter(|entry| entry.id != id)
        .map(|entry| entry.id.as_str())
        .collect();
    file.replace_with(text, &expected, home)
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
            .filter(|(_, line)| line.trim_start().starts_with("[[project]]"))
            .map(|(number, _)| number)
            .collect();
        if headers.len() != self.registry.entries.len() {
            return Err(self.cannot_edit(
                "its projects are not written as `[[project]]` tables; edit it by hand",
            ));
        }
        Ok(headers)
    }

    /// Checks that `new_text` is a valid registry listing exactly the
    /// projects `expected_ids`, in order, then writes it over the registry.
    fn replace_with(
        &self,
        new_text: String,
        expected_ids: &[&str],
        home: &Path,
    ) -> Result<(), String> {
        self.project_headers()?;
        let edited = registry::check(&self.display_path, &new_text, home)
            .map_err(|problem| self.cannot_edit(&problem))?;
        let ids: Vec<&str> = edited.entries.iter().map(|e| e.id.as_str()).collect();
        if ids != expected_ids {
            return Err(self.cannot_edit("the edit would not give the expected projects"));
        }
        write_atomically(&self.target, &new_text).map_err(|error| {
            format!(
                "cannot write the registry {}: {error}",
                self.target.display()
            )
        })
    }

    fn cannot_edit(&self, problem: &str) -> String {
        format!(
            "cannot edit {} in place: {problem}",
            self.display_path.display()
        )
    }
}

/// The lines `[start, end)` to cut to remove the entry whose header is at
/// line `header`: the comment lines directly above it, the header and its
/// keys, and one neighbouring blank line so no double gap is left.
fn block_range(lines: &[&str], header: usize) -> (usize, usize) {
    let is_comment = |line: &str| line.trim_start().starts_with('#');
    let is_blank = |line: &str| line.trim().is_empty();

    let mut start = header;
    while start > 0 && is_comment(lines[start - 1]) {
        start -= 1;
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

/// Writes `text` over `target` so a reader sees the old file or the new one.
/// The new file keeps the old one's permissions.
fn write_atomically(target: &Path, text: &str) -> std::io::Result<()> {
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
        fs::rename(&temporary, target)
    })();
    if result.is_err() {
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
    Ok(())
}

/// `text` as a TOML string. JSON's string syntax is also valid TOML basic
/// string syntax, so `serde_json` does the escaping.
fn quote(text: &str) -> Result<String, String> {
    serde_json::to_string(text).map_err(|error| format!("cannot write `{text}`: {error}"))
}

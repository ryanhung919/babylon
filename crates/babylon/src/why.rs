//! `babylon why <path>`: say which project and worktree a path belongs to,
//! and whether it is in a greenfield directory.
//!
//! Plain output is one `key: value` line per fact, so later answers (the
//! instruction chain, delivery state) can be added as more lines:
//!
//! ```text
//! path: <the path, absolute, symlinks resolved>
//! project: <project ID> | none
//! worktree: <the worktree's top folder>               (only with a project)
//! worktree kind: main checkout | linked worktree      (only with a project)
//! greenfield directory: <folder> | none
//! ```
//!
//! `--json` prints the same on one line:
//! `{"path", "project": {"id", "worktree", "worktree_kind": "main" |
//! "linked"} | null, "greenfield_directory": <folder> | null}`.

use std::path::Path;

use serde::Serialize;

use crate::projects::{Resolution, WorktreeKind};

/// Renders the answer as the complete text to write to standard output.
pub fn render(resolution: &Resolution, json: bool) -> Result<String, String> {
    if json {
        render_json(resolution)
    } else {
        Ok(render_text(resolution))
    }
}

fn render_text(resolution: &Resolution) -> String {
    let mut out = format!("path: {}\n", resolution.path.display());
    match &resolution.project {
        Some(project) => {
            let kind = match project.kind {
                WorktreeKind::Main => "main checkout",
                WorktreeKind::Linked => "linked worktree",
            };
            out.push_str(&format!(
                "project: {}\nworktree: {}\nworktree kind: {kind}\n",
                project.id,
                project.worktree.display()
            ));
        }
        None => out.push_str("project: none\n"),
    }
    let greenfield = resolution
        .greenfield
        .as_deref()
        .map_or_else(|| "none".into(), Path::to_string_lossy);
    out.push_str(&format!("greenfield directory: {greenfield}\n"));
    out
}

#[derive(Serialize)]
struct JsonAnswer<'a> {
    path: String,
    project: Option<JsonProject<'a>>,
    greenfield_directory: Option<String>,
}

#[derive(Serialize)]
struct JsonProject<'a> {
    id: &'a str,
    worktree: String,
    worktree_kind: &'static str,
}

fn render_json(resolution: &Resolution) -> Result<String, String> {
    let answer = JsonAnswer {
        path: text(&resolution.path),
        project: resolution.project.as_ref().map(|project| JsonProject {
            id: &project.id,
            worktree: text(&project.worktree),
            worktree_kind: match project.kind {
                WorktreeKind::Main => "main",
                WorktreeKind::Linked => "linked",
            },
        }),
        greenfield_directory: resolution.greenfield.as_deref().map(text),
    };
    let mut out = serde_json::to_string(&answer)
        .map_err(|error| format!("cannot write the answer as JSON: {error}"))?;
    out.push('\n');
    Ok(out)
}

/// A path as text. A path that is not valid UTF-8 has the invalid bytes
/// replaced, since JSON strings must be UTF-8.
fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

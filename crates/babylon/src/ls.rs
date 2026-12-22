//! `babylon ls`: print the projects.
//!
//! Plain output is one line per project, fields separated by a tab:
//! `ID<TAB>path`, then `<TAB>description` when there is one. `--json` prints
//! `{"projects": [{"id", "path", "description"}]}` on one line, with
//! `description` left out when absent.

use serde::Serialize;

use crate::projects::{Project, Projects};

/// Renders the listing as the complete text to write to standard output.
pub fn render(projects: &Projects, json: bool) -> Result<String, String> {
    if json {
        render_json(projects)
    } else {
        Ok(render_text(projects))
    }
}

fn render_text(projects: &Projects) -> String {
    let mut out = String::new();
    for project in &projects.projects {
        out.push_str(&line(project, project.description.as_deref()));
        out.push('\n');
    }
    out
}

/// One project as `ls` and the project index give it, with `description`
/// in place of its own, and without the newline.
pub fn line(project: &Project, description: Option<&str>) -> String {
    let mut line = format!("{}\t{}", project.id, project.path.display());
    if let Some(description) = description {
        line.push('\t');
        line.push_str(description);
    }
    line
}

#[derive(Serialize)]
struct JsonListing<'a> {
    projects: Vec<JsonProject<'a>>,
}

#[derive(Serialize)]
struct JsonProject<'a> {
    id: &'a str,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
}

fn render_json(projects: &Projects) -> Result<String, String> {
    let listing = JsonListing {
        projects: projects
            .projects
            .iter()
            .map(|project| JsonProject {
                id: &project.id,
                path: project.path.to_string_lossy().into_owned(),
                description: project.description.as_deref(),
            })
            .collect(),
    };
    let mut out = serde_json::to_string(&listing)
        .map_err(|error| format!("cannot write the listing as JSON: {error}"))?;
    out.push('\n');
    Ok(out)
}

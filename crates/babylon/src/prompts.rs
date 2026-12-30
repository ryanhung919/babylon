//! `babylon prompts`: finds wording in the files agents are given that was
//! shown to cost tokens without better results, and names what to write
//! instead. It is advice: nothing is refused, and nothing changed.

mod wording;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::provider::Provider;
use wording::{Advice, Text};

/// One place to look at.
#[derive(Serialize)]
pub struct Finding {
    pub file: PathBuf,
    pub line: usize,
    /// The words found, or what is missing.
    pub found: String,
    #[serde(flatten)]
    pub advice: &'static Advice,
}

#[derive(Serialize)]
pub struct Report {
    pub files: usize,
    pub findings: Vec<Finding>,
    /// What could not be read, and why.
    pub unread: Vec<String>,
}

/// Checks the Markdown files at and below `paths`; without any, those the
/// providers read from `home` and from the repository at `worktree`, except
/// what the owner does not write: hidden and downloaded folders.
pub fn check(home: &Path, worktree: Option<&Path>, paths: &[PathBuf]) -> Result<Report, String> {
    let mut files = BTreeSet::new();
    let mut unread = Vec::new();
    for path in paths {
        if !path.exists() {
            return Err(format!("there is no {}", path.display()));
        }
        find(path, |_| true, &mut files, &mut unread);
    }
    if paths.is_empty() {
        for place in Provider::ALL
            .into_iter()
            .flat_map(|provider| provider.prompt_places(home, worktree))
        {
            if place.exists() {
                find(&place, is_the_owners, &mut files, &mut unread);
            }
        }
    }
    let mut findings = Vec::new();
    for file in &files {
        match fs::read(file) {
            Ok(bytes) => check_file(file, &String::from_utf8_lossy(&bytes), &mut findings),
            Err(error) => unread.push(format!("cannot read {}: {error}", file.display())),
        }
    }
    Ok(Report {
        files: files.len(),
        findings,
        unread,
    })
}

fn is_the_owners(name: &OsStr) -> bool {
    !name.as_encoded_bytes().starts_with(b".") && !Provider::is_downloaded_skills(name)
}

/// Adds the Markdown files at or below `path` to `files`, each once by its
/// real path: the owner's folders hold symlinks to one another. Below it,
/// only what `wanted` accepts by name is looked at.
fn find(
    path: &Path,
    wanted: impl Fn(&OsStr) -> bool,
    files: &mut BTreeSet<PathBuf>,
    unread: &mut Vec<String>,
) {
    let mut seen = BTreeSet::new();
    let mut left = vec![path.to_path_buf()];
    while let Some(path) = left.pop() {
        let real = match path.canonicalize() {
            Ok(real) => real,
            Err(error) => {
                unread.push(format!("cannot read {}: {error}", path.display()));
                continue;
            }
        };
        if !real.is_dir() {
            if real.extension().is_some_and(|extension| extension == "md") {
                files.insert(real);
            }
        } else if seen.insert(real.clone()) {
            match fs::read_dir(&real) {
                Ok(entries) => left.extend(
                    entries
                        .flatten()
                        .filter(|entry| wanted(&entry.file_name()))
                        .map(|entry| entry.path()),
                ),
                Err(error) => unread.push(format!("cannot read {}: {error}", real.display())),
            }
        }
    }
}

fn check_file(file: &Path, text: &str, findings: &mut Vec<Finding>) {
    let in_folder = |name: &str| {
        file.parent()
            .and_then(Path::file_name)
            .is_some_and(|folder| folder == name)
    };
    let is_always_given = file
        .file_name()
        .is_some_and(|name| name == "CLAUDE.md" || name == "AGENTS.md");
    let text = Text::read(text);
    let mut add = |line, found: String, advice| {
        findings.push(Finding {
            file: file.to_path_buf(),
            line,
            found,
            advice,
        });
    };
    for (line, found, advice) in text.costly_wording() {
        add(line, found, advice);
    }
    if is_always_given {
        for (line, heading) in text.overviews() {
            add(line, heading, &wording::OVERVIEW);
        }
    }
    if in_folder("agents") && text.is_agent() && !text.has_finish_line() {
        add(1, "no finish line".to_string(), &wording::NO_FINISH_LINE);
    }
}

/// Renders the report as the complete text to write to standard output.
pub fn render(report: &Report, json: bool) -> Result<String, String> {
    if json {
        return serde_json::to_string_pretty(report)
            .map(|text| text + "\n")
            .map_err(|error| format!("cannot write the report as JSON: {error}"));
    }
    let mut out = String::new();
    for finding in &report.findings {
        out.push_str(&format!(
            "{}:{}: {}\n  effect: {} ({})\n  instead: {}\n",
            finding.file.display(),
            finding.line,
            finding.found,
            finding.advice.effect,
            finding.advice.source,
            finding.advice.instead
        ));
    }
    let count = |count: usize, one: &str| match count {
        1 => format!("1 {one}"),
        _ => format!("{count} {one}s"),
    };
    out.push_str(&format!(
        "{} in {}\n",
        count(report.findings.len(), "finding"),
        count(report.files, "file")
    ));
    Ok(out)
}

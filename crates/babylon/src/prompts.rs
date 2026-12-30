//! `babylon prompts`: finds wording in the files agents are given that was
//! shown to cost tokens without better results, and names what to write
//! instead. It is advice: nothing is refused, and nothing changed.

mod text;
mod wording;

use std::collections::{BTreeMap, BTreeSet};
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

/// The Markdown files to check, each once by its real path: the owner's
/// folders hold symlinks to one another.
#[derive(Default)]
struct Files {
    found: BTreeMap<PathBuf, Kind>,
    unread: Vec<String>,
}

/// What a file is to the agents that get it. One file may be both, under two
/// names.
#[derive(Clone, Copy, Default)]
struct Kind {
    /// Every session starts with it.
    is_always_given: bool,
    is_agent: bool,
}

/// Checks the Markdown files at and below `paths`; without any, those the
/// providers read from `home` and from the repository at `worktree`, except
/// what the owner does not write: hidden and downloaded folders.
pub fn check(home: &Path, worktree: Option<&Path>, paths: &[PathBuf]) -> Result<Report, String> {
    let mut files = Files::default();
    for path in paths {
        if !path.exists() {
            return Err(format!("there is no {}", path.display()));
        }
        if !path.is_dir() && !is_markdown(path) {
            return Err(format!("{} is not a Markdown file", path.display()));
        }
        files.find(path, |_| true);
    }
    if paths.is_empty() {
        let is_the_owners = |path: &Path| {
            let is_hidden = path
                .file_name()
                .is_some_and(|name| name.as_encoded_bytes().starts_with(b"."));
            !is_hidden && !Provider::downloads_skills_to(home, path)
        };
        for place in Provider::ALL
            .into_iter()
            .flat_map(|provider| provider.prompt_places(home, worktree))
        {
            if place.exists() {
                files.find(&place, is_the_owners);
            }
        }
    }
    let Files { found, mut unread } = files;
    let mut findings = Vec::new();
    for (file, kind) in &found {
        match fs::read(file) {
            Ok(bytes) => check_file(file, *kind, &String::from_utf8_lossy(&bytes), &mut findings),
            Err(error) => unread.push(format!("cannot read {}: {error}", file.display())),
        }
    }
    Ok(Report {
        files: found.len(),
        findings,
        unread,
    })
}

fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "md")
}

impl Files {
    /// Adds the Markdown files at or below `path`. Below it, only what
    /// `wanted` accepts is looked at.
    fn find(&mut self, path: &Path, wanted: impl Fn(&Path) -> bool) {
        let mut seen = BTreeSet::new();
        let mut left = vec![path.to_path_buf()];
        while let Some(path) = left.pop() {
            let real = match path.canonicalize() {
                Ok(real) => real,
                Err(error) => {
                    self.unread
                        .push(format!("cannot read {}: {error}", path.display()));
                    continue;
                }
            };
            if !real.is_dir() {
                if is_markdown(&real) {
                    // The name it is given by, not that of the file a
                    // symlink leads to, says what it is.
                    let kind = self.found.entry(real).or_default();
                    kind.is_always_given |= path
                        .file_name()
                        .is_some_and(|name| ALWAYS_GIVEN.iter().any(|given| name == *given));
                    kind.is_agent |= is_among_agents(&path);
                }
            } else if seen.insert(real) {
                match fs::read_dir(&path) {
                    Ok(entries) => left.extend(
                        entries
                            .flatten()
                            .map(|entry| entry.path())
                            .filter(|path| wanted(path)),
                    ),
                    Err(error) => self
                        .unread
                        .push(format!("cannot read {}: {error}", path.display())),
                }
            }
        }
    }
}

const ALWAYS_GIVEN: [&str; 4] = [
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "AGENTS.override.md",
];

/// Whether `path` is where a provider looks for agent definitions: in an
/// `agents` folder, or anywhere below one in a provider's own folder.
fn is_among_agents(path: &Path) -> bool {
    // Without following links: the name it is given by counts.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let folders: Vec<_> = path
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    folders.last().is_some_and(|folder| folder == "agents")
        || folders
            .windows(2)
            .any(|pair| pair[0].starts_with('.') && pair[1] == "agents")
}

fn check_file(file: &Path, kind: Kind, text: &str, findings: &mut Vec<Finding>) {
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
    if kind.is_always_given {
        for (line, heading) in text.overviews() {
            add(line, heading, &wording::OVERVIEW);
        }
    }
    if kind.is_agent && text.is_agent() && !text.has_finish_line() {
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

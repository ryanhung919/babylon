//! The `rule-links` check: every link `core/agents.toml` names in the home of
//! an installed agent, such as Codex's global `AGENTS.md`, leads to the rules built for that agent. An
//! agent whose place is empty starts without them and says nothing.
//!
//! At session start too: it reads one small file, lists one folder where a
//! home has a `*`, and looks at a few symlinks.
//!
//! The rules are the owner's own, so on a machine that links none of them
//! there is nothing to report.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Context, Problem, problem, shell_word};

/// The folder of the checkout that holds the rules.
const CORE: &str = "core";

/// What this check reads of an agent's table.
#[derive(Deserialize)]
struct Agent {
    /// The folders the agent may have as its home.
    #[serde(default)]
    homes: Vec<String>,
    /// The file under `core/` that each place in a home leads to.
    #[serde(default)]
    links: BTreeMap<String, PathBuf>,
}

pub(super) fn rule_links(context: &Context) -> Vec<Problem> {
    let Some(checkout) = &context.checkout else {
        return Vec::new();
    };
    let core = checkout.join(CORE);
    let file = core.join("agents.toml");
    let Ok(text) = fs::read_to_string(&file) else {
        return Vec::new();
    };
    let agents: BTreeMap<String, Agent> = match toml::from_str(&text) {
        Ok(agents) => agents,
        Err(error) => {
            return vec![problem(
                format!("{} is unusable: {}", file.display(), error.message()),
                format!("repair {}", file.display()),
            )];
        }
    };
    let mut in_use = false;
    let mut problems = Vec::new();
    for agent in agents.values() {
        let homes = agent
            .homes
            .iter()
            .flat_map(|home| installed(&context.home, home));
        for (place, target) in homes.flat_map(|home| {
            let links = agent.links.iter();
            links.map(move |(place, target)| (home.join(place), target))
        }) {
            let built = core.join(target);
            let leads_there = leads_to(&place, &built);
            in_use |= leads_there || ours(&place, &core, target);
            if !leads_there {
                problems.push(problem(
                    format!(
                        "{} does not lead to {}, so an agent starts without the owner's rules",
                        place.display(),
                        built.display()
                    ),
                    format!("run `cd {} && just link-rules`", shell_word(checkout)),
                ));
            }
        }
    }
    if in_use { problems } else { Vec::new() }
}

/// The homes `pattern` names that exist, its `*` standing for any one folder.
/// `scripts/build_rules.py`, which makes the links, reads it the same way.
fn installed(home: &Path, pattern: &str) -> Vec<PathBuf> {
    let pattern = pattern.strip_prefix("~/").unwrap_or(pattern);
    let mut found: Vec<PathBuf> = match pattern.split_once("*") {
        None => vec![home.join(pattern)],
        Some((before, after)) => fs::read_dir(home.join(before))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path().join(after.trim_start_matches('/')))
            .collect(),
    };
    found.retain(|home| home.is_dir());
    found.sort();
    found
}

fn leads_to(place: &Path, built: &Path) -> bool {
    matches!((place.canonicalize(), built.canonicalize()), (Ok(place), Ok(built)) if place == built)
}

/// Whether `place` is a symlink the owner made to these rules, though not to
/// the right file: into this checkout's `core/`, or where the checkout was.
fn ours(place: &Path, core: &Path, target: &Path) -> bool {
    let (Ok(link), Some(folder)) = (fs::read_link(place), place.parent()) else {
        return false;
    };
    let link = folder.join(link);
    let real = link.parent().and_then(|parent| parent.canonicalize().ok());
    let real = real.zip(link.file_name()).map(|(at, name)| at.join(name));
    let link = real.unwrap_or(link);
    link.starts_with(core.canonicalize().as_deref().unwrap_or(core))
        || link.ends_with(Path::new(CORE).join(target))
}

//! The `rule-links` check: every place `core/agents.toml` names, such as an
//! agent's global `AGENTS.md`, leads to the rules built for that agent. An
//! agent whose place is empty starts without them and says nothing.
//!
//! At session start too: it reads one small file, lists one folder where a
//! place has a `*`, and looks at a few symlinks.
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
    /// The file under `core/` each place leads to.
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
    for (pattern, target) in agents.values().flat_map(|agent| &agent.links) {
        let built = core.join(target);
        for place in places(&context.home, pattern) {
            let leads_there = leads_to(&place, &built);
            in_use |= leads_there || names(&place, target);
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

/// The paths `pattern` names in folders that exist, its `*` standing for any
/// one folder. An agent that is not installed has no folder.
fn places(home: &Path, pattern: &str) -> Vec<PathBuf> {
    let pattern = pattern.strip_prefix("~/").unwrap_or(pattern);
    let found = match pattern.split_once("*/") {
        None => vec![home.join(pattern)],
        Some((before, after)) => {
            let mut found: Vec<PathBuf> = fs::read_dir(home.join(before))
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path().join(after))
                .collect();
            found.sort();
            found
        }
    };
    found
        .into_iter()
        .filter(|place| place.parent().is_some_and(Path::is_dir))
        .collect()
}

fn leads_to(place: &Path, built: &Path) -> bool {
    matches!((place.canonicalize(), built.canonicalize()), (Ok(place), Ok(built)) if place == built)
}

/// Whether `place` is a symlink to these rules in some checkout, there or not:
/// the owner linked it, and the checkout has moved or lost the file.
fn names(place: &Path, target: &Path) -> bool {
    fs::read_link(place).is_ok_and(|link| link.ends_with(Path::new(CORE).join(target)))
}

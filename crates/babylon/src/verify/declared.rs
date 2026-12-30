//! The check a repository declares: its task named `check`.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::projects::{Ecosystem, Resolver};

const JUSTFILES: [&str; 3] = ["justfile", "Justfile", ".justfile"];
const MAKEFILES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

/// The command that runs the check of the repository at `root`. A task runner
/// goes before a package manager, whose script it may call.
pub fn check(root: &Path, resolver: &Resolver) -> Result<Vec<String>, String> {
    let has_task = |names: &[&str]| {
        names
            .iter()
            .filter_map(|name| fs::read_to_string(root.join(name)).ok())
            .any(|text| text.lines().any(is_check))
    };
    let command = |words: &[&str]| words.iter().map(|word| word.to_string()).collect();
    if has_task(&JUSTFILES) {
        return Ok(command(&["just", "check"]));
    }
    if has_task(&MAKEFILES) {
        return Ok(command(&["make", "check"]));
    }
    let manifest = fs::read(root.join("package.json")).unwrap_or_default();
    let manifest: Value = serde_json::from_slice(&manifest).unwrap_or_default();
    if manifest["scripts"]["check"].is_string() {
        let resolution = resolver.resolve(root);
        let declared = resolver.declared(&resolution, Ecosystem::JavaScript);
        let manager = declared.map_or("npm", |declared| declared.manager.name());
        return Ok(command(&[manager, "run", "check"]));
    }
    Err(format!(
        "{} declares no task named `check` in a justfile, a Makefile or package.json; name the \
         check: babylon verify -- <command>",
        root.display()
    ))
}

/// Whether `line` starts a recipe or a rule named `check`: the name, perhaps
/// parameters, and a colon that assigns nothing.
fn is_check(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('@').unwrap_or(line).strip_prefix("check") else {
        return false;
    };
    let is_whole = rest.starts_with([' ', '\t', ':']);
    let colon = rest.find(':');
    is_whole && colon.is_some_and(|at| !rest[at..].starts_with(":=") && !rest[..at].contains('='))
}

#[cfg(test)]
mod tests {
    use super::is_check;

    #[test]
    fn a_task_named_check_is_told_from_a_variable_and_another_name() {
        for line in [
            "check:",
            "@check:",
            "check: lint test",
            "check filter:",
            "check :",
        ] {
            assert!(is_check(line), "{line}");
        }
        for line in [
            "check := 'x'",
            "check = a:b",
            "check-all:",
            "checked:",
            "  check:",
            "# check:",
            "check",
        ] {
            assert!(!is_check(line), "{line}");
        }
    }
}

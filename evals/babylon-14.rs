//! What ticket #14 asks for, `babylon add` and `rm`. Written from
//! the ticket alone: it checks no wording and no choice that the ticket leaves
//! open.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use support::{Home, Outcome};

const REGISTRY: &str = r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
"#;

fn home() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    for project in ["SMU/x-men", "Work/argus", "Projects/Base"] {
        home.git_repo(project);
    }
    (home, checkout)
}

fn run(home: &Home, checkout: &Path, args: &[&str]) -> Outcome {
    home.babylon(args).dev_override(checkout).run()
}

#[track_caller]
fn runs(home: &Home, checkout: &Path, args: &[&str]) -> String {
    let out = run(home, checkout, args);
    assert_eq!(out.code, Some(0), "{args:?}: {}", out.stderr);
    out.stdout
}

fn registry(checkout: &Path) -> String {
    fs::read_to_string(checkout.join(support::REGISTRY)).expect("the registry")
}

/// It fails, says why, and leaves the registry as it was.
#[track_caller]
fn refused(home: &Home, checkout: &Path, args: &[&str]) -> String {
    let before = registry(checkout);
    let out = run(home, checkout, args);
    assert_eq!(out.code, Some(1), "{args:?}");
    assert_ne!(out.stderr, "", "{args:?}");
    assert_eq!(registry(checkout), before, "{args:?}");
    out.stderr
}

/// The line of `ls` that names the project `id`.
fn listed(home: &Home, checkout: &Path, id: &str) -> Option<String> {
    let all = runs(home, checkout, &["ls"]);
    let mut lines = all.lines();
    lines
        .find(|line| line.split_whitespace().next() == Some(id))
        .map(str::to_string)
}

#[test]
fn an_added_repository_is_a_project_at_once_and_a_removed_one_is_not() {
    let (home, checkout) = home();
    let argus = home.join("Work/argus");
    let argus = argus.to_str().expect("UTF-8");
    let args = ["add", argus, "--id", "eyes", "--description", "Sees all"];
    runs(&home, &checkout, &args);
    let line = listed(&home, &checkout, "eyes").expect("it is listed");
    assert!(line.contains(argus) && line.contains("Sees all"), "{line}");
    assert!(runs(&home, &checkout, &["why", argus]).contains("eyes"));
    assert!(listed(&home, &checkout, "nodal").is_some());

    runs(&home, &checkout, &["rm", "eyes"]);
    assert_eq!(listed(&home, &checkout, "eyes"), None);
    assert!(!runs(&home, &checkout, &["why", argus]).contains("eyes"));
    assert!(listed(&home, &checkout, "nodal").is_some());
}

#[test]
fn adding_a_folder_of_the_projects_root_overrides_its_id() {
    let (home, checkout) = home();
    assert!(listed(&home, &checkout, "Base").is_some());
    let base = home.join("Projects/Base");
    let base = base.to_str().expect("UTF-8");
    runs(&home, &checkout, &["add", base, "--id", "omnis"]);
    assert!(listed(&home, &checkout, "omnis").is_some());
    assert_eq!(listed(&home, &checkout, "Base"), None);
}

#[test]
fn a_duplicate_a_plain_folder_and_an_unknown_id_are_refused() {
    let (home, checkout) = home();
    let path = |name: &str| home.join(name).to_str().expect("UTF-8").to_string();
    home.folder("Work/plain");
    refused(
        &home,
        &checkout,
        &["add", &path("Work/argus"), "--id", "nodal"],
    );
    refused(
        &home,
        &checkout,
        &["add", &path("SMU/x-men"), "--id", "again"],
    );
    refused(&home, &checkout, &["add", &path("Work/plain")]);
    let said = refused(&home, &checkout, &["rm", "nobody"]);
    assert!(said.contains("nobody"), "{said}");
}

#[test]
fn a_malformed_registry_is_never_written() {
    let (home, checkout) = home();
    home.registry(&checkout, "projects_root = [not toml\n");
    let argus = home.join("Work/argus");
    refused(&home, &checkout, &["add", argus.to_str().expect("UTF-8")]);
    refused(&home, &checkout, &["rm", "nodal"]);
}

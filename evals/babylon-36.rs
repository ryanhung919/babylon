//! What ticket #36 asks for, the declared managers in `babylon why`. Written from
//! the ticket alone: it checks no wording and no choice that the ticket leaves
//! open.

mod support;

use std::path::PathBuf;

use support::Home;

fn home(more: &str) -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(
        &checkout,
        &format!("projects_root = \"~/Projects\"\n{more}"),
    );
    home.git_repo("Projects/app");
    home.write("Projects/app/README.md", "App\n");
    (home, checkout)
}

/// What `babylon why` says of `folder` once `files` are there, without the
/// paths' common start.
#[track_caller]
fn said(more: &str, files: &[(&str, &str)], folder: &str) -> String {
    let (home, checkout) = home(more);
    for (file, text) in files {
        home.write(&format!("Projects/app/{file}"), text);
    }
    home.folder(folder);
    let path = home.join(folder);
    let path = path.to_str().expect("UTF-8");
    let out = home.babylon(["why", path]).dev_override(&checkout).run();
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    out.stdout
        .replace(home.path().to_str().expect("UTF-8"), "~")
}

#[track_caller]
fn has(said: &str, texts: &[&str]) {
    for text in texts {
        assert!(said.contains(text), "{text}: {said}");
    }
}

const PACKAGE: (&str, &str) = ("package.json", "{\"name\": \"app\"}\n");

#[test]
fn a_lockfile_declares_its_manager_and_is_named_as_the_evidence() {
    let app = "Projects/app";
    has(
        &said("", &[PACKAGE, ("pnpm-lock.yaml", "")], app),
        &["pnpm", "pnpm-lock.yaml"],
    );
    has(
        &said("", &[PACKAGE, ("yarn.lock", "")], app),
        &["yarn", "yarn.lock"],
    );
    has(
        &said("", &[PACKAGE, ("package-lock.json", "{}")], app),
        &["npm", "package-lock.json"],
    );
    has(&said("", &[("uv.lock", "")], app), &["uv", "uv.lock"]);
    has(
        &said("", &[("poetry.lock", "")], app),
        &["poetry", "poetry.lock"],
    );
    has(
        &said("", &[("requirements.txt", "")], app),
        &["pip", "requirements.txt"],
    );
    has(&said("", &[("justfile", "")], app), &["just", "justfile"]);
}

#[test]
fn a_declaration_beats_the_lockfile_and_uv_beats_requirements() {
    let package = ("package.json", "{\"packageManager\": \"yarn@4.1.0\"}\n");
    let found = said("", &[package, ("pnpm-lock.yaml", "")], "Projects/app");
    has(&found, &["yarn", "package.json"]);
    let found = said(
        "",
        &[("uv.lock", ""), ("requirements.txt", "")],
        "Projects/app",
    );
    has(&found, &["uv", "uv.lock"]);
}

#[test]
fn the_nearest_evidence_counts_and_each_ecosystem_is_judged_by_itself() {
    let files = [
        PACKAGE,
        ("pnpm-lock.yaml", ""),
        ("uv.lock", ""),
        ("tools/package.json", "{}\n"),
        ("tools/yarn.lock", ""),
    ];
    let top = said("", &files, "Projects/app/src");
    has(&top, &["app/pnpm-lock.yaml", "app/uv.lock"]);
    assert!(!top.contains("yarn"), "{top}");
    has(
        &said("", &files, "Projects/app/tools"),
        &["app/tools/yarn.lock", "app/uv.lock"],
    );
}

#[test]
fn an_override_in_the_registry_replaces_the_evidence() {
    let listed = "[[project]]\nid = \"app\"\npath = \"~/Projects/app\"\n\
                  package_manager = \"yarn\"\n";
    let found = said(listed, &[PACKAGE, ("pnpm-lock.yaml", "")], "Projects/app");
    has(&found, &["yarn"]);
}

#[test]
fn a_new_folder_has_the_defaults() {
    has(&said("", &[], "Projects/idea"), &["pnpm", "uv", "just"]);
}

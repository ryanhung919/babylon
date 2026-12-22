//! `babylon add` and `babylon rm`: editing the registry (ADR 0018).
//!
//! Every test runs the built binary against a temporary home, as `ls.rs`
//! does, and checks what the command prints, how it exits and what it
//! leaves on disk. Expected registry text is written out by hand.
//!
//! This file holds the shared helpers and the tests that span both
//! commands; the modules below hold the rest, grouped by concern.

// The shared harness lives beside this folder, in tests/support/.
#[path = "../support/mod.rs"]
mod support;

mod add;
mod files;
mod layout;
mod locking;
mod rm;
mod usage;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use support::Home;

/// A home with a Babylon checkout at `~/Projects/babylon` whose registry is
/// `registry`. Returns the home and the checkout's path.
fn home_with_registry(registry: &str) -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, registry);
    (home, checkout)
}

const ROOT_ONLY: &str = "projects_root = \"~/Projects\"\n";

/// The registry file's current text.
fn registry_text(checkout: &Path) -> String {
    fs::read_to_string(checkout.join(support::REGISTRY)).expect("read the registry")
}

/// A registry with comments, an ignore list and three listed projects, as
/// the committed one has, to show an edit leaves the rest alone.
const COMMENTED: &str = "\
# Babylon's registry.
projects_root = \"~/Projects\"

ignore = [
    \"archive\",
]

# Nodal is outside the root.
[[project]]
id = \"nodal\"
path = \"~/SMU/x-men\"
description = \"Task manager\"

# Argus is outside the root too.
[[project]]
id = \"argus\"
path = \"~/Work/argus\"

# Base lives in the root; this gives it the ID omnis.
[[project]]
id = \"omnis\"
path = \"~/Projects/Base\"
";

fn commented_home() -> (Home, PathBuf) {
    let (home, checkout) = home_with_registry(COMMENTED);
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");
    home.git_repo("Projects/Base");
    (home, checkout)
}

/// Far longer than any command here should take. A command that outlasts
/// it has hung, and `run_within` fails the test instead of waiting on it.
const NO_HANG: Duration = Duration::from_secs(30);

/// Runs `babylon <args>` against `registry` after `prepare` has made the
/// folders it needs, checks the command failed with status 1, left every
/// file untouched and printed nothing on standard output, and returns
/// what it printed on standard error.
fn refused(registry: &str, prepare: impl FnOnce(&Home), args: &[&str]) -> String {
    let (home, checkout) = home_with_registry(registry);
    prepare(&home);
    let before = home.files();

    let out = home.babylon(args).dev_override(&checkout).run();

    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1), "{}", out.stderr);
    assert_eq!(home.files(), before, "a refused command wrote a file");
    out.stderr
        .replace(&home.path().display().to_string(), "<home>")
}

// both

#[test]
fn add_then_rm_restores_the_registry_exactly() {
    let (home, checkout) = commented_home();
    home.git_repo("Code/atlas");
    let before = registry_text(&checkout);

    let added = home
        .babylon(["add", "Code/atlas", "--description", "Maps"])
        .dev_override(&checkout)
        .run();
    let removed = home.babylon(["rm", "atlas"]).dev_override(&checkout).run();

    assert_eq!(added.code, Some(0));
    assert_eq!(removed.code, Some(0));
    assert_eq!(registry_text(&checkout), before);
}

// `ls` and `why` reflect an edit immediately

#[test]
fn ls_and_why_reflect_an_added_project_at_once() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("SMU/x-men");
    let run = |args: &[&str]| home.babylon(args).dev_override(&checkout).run();
    let h = home.path().display();

    let ls_before = run(&["ls"]);
    let why_before = run(&["why", "SMU/x-men/src/main.rs"]);
    let added = run(&["add", "SMU/x-men", "--id", "nodal"]);
    let ls_after = run(&["ls"]);
    let why_after = run(&["why", "SMU/x-men/src/main.rs"]);

    assert_eq!(ls_before.stdout, format!("babylon\t{h}/Projects/babylon\n"));
    assert_eq!(
        why_before.stdout,
        format!(
            "path: {h}/SMU/x-men/src/main.rs\n\
             project: none\n\
             greenfield directory: none\n\
             package managers: none\n"
        )
    );
    assert_eq!(added.code, Some(0), "{}", added.stderr);
    assert_eq!(ls_after.stderr, "");
    assert_eq!(
        ls_after.stdout,
        format!("babylon\t{h}/Projects/babylon\nnodal\t{h}/SMU/x-men\n")
    );
    assert_eq!(why_after.stderr, "");
    assert_eq!(
        why_after.stdout,
        format!(
            "path: {h}/SMU/x-men/src/main.rs\n\
             project: nodal\n\
             worktree: {h}/SMU/x-men\n\
             worktree kind: main checkout\n\
             repository: {h}/SMU/x-men/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("nodal")
        )
    );
}

#[test]
fn ls_and_why_reflect_a_removed_project_at_once() {
    let (home, checkout) = commented_home();
    let run = |args: &[&str]| home.babylon(args).dev_override(&checkout).run();
    let h = home.path().display();
    let in_project = |path: &str, id: &str, worktree: &str| {
        format!(
            "path: {h}/{path}\n\
             project: {id}\n\
             worktree: {h}/{worktree}\n\
             worktree kind: main checkout\n\
             repository: {h}/{worktree}/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines(id)
        )
    };

    let ls_before = run(&["ls"]);
    let argus_before = run(&["why", "Work/argus/notes.md"]);
    let base_before = run(&["why", "Projects/Base"]);
    // Argus is listed from outside the projects root; `omnis` is an
    // override for Base, which is inside it.
    let removed_argus = run(&["rm", "argus"]);
    let removed_omnis = run(&["rm", "omnis"]);
    let ls_after = run(&["ls"]);
    let argus_after = run(&["why", "Work/argus/notes.md"]);
    let base_after = run(&["why", "Projects/Base"]);

    assert_eq!(
        ls_before.stdout,
        format!(
            "argus\t{h}/Work/argus\n\
             babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\tTask manager\n\
             omnis\t{h}/Projects/Base\n"
        )
    );
    assert_eq!(
        argus_before.stdout,
        in_project("Work/argus/notes.md", "argus", "Work/argus")
    );
    assert_eq!(
        base_before.stdout,
        in_project("Projects/Base", "omnis", "Projects/Base")
    );
    assert_eq!(removed_argus.code, Some(0), "{}", removed_argus.stderr);
    assert_eq!(removed_omnis.code, Some(0), "{}", removed_omnis.stderr);
    // Argus is no project now; Base is one again by location, under its
    // folder name.
    assert_eq!(ls_after.stderr, "");
    assert_eq!(
        ls_after.stdout,
        format!(
            "Base\t{h}/Projects/Base\n\
             babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\tTask manager\n"
        )
    );
    assert_eq!(argus_after.stderr, "");
    assert_eq!(
        argus_after.stdout,
        format!(
            "path: {h}/Work/argus/notes.md\n\
             project: none\n\
             greenfield directory: none\n\
             package managers: none\n"
        )
    );
    // No longer listed and with no manifest, Base is a greenfield directory
    // as well, as any fresh repository under the projects root is.
    assert_eq!(
        base_after.stdout,
        format!(
            "path: {h}/Projects/Base\n\
             project: Base\n\
             worktree: {h}/Projects/Base\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/Base/.git\n\
             {}\
             claude chain: none\n",
            support::greenfield_lines(&format!("{h}/Projects/Base"))
        )
    );
}

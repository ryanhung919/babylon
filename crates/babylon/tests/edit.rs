//! `babylon add` and `babylon rm`: editing the registry (ADR 0018).
//!
//! Every test runs the built binary against a temporary home, as `ls.rs`
//! does, and checks what the command prints, how it exits and what it
//! leaves on disk. Expected registry text is written out by hand.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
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

// add

#[test]
fn add_lists_a_repository_outside_the_projects_root() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let nodal = home.git_repo("SMU/x-men");

    let out = home
        .babylon(["add", nodal.to_str().unwrap(), "--id", "nodal"])
        .dev_override(&checkout)
        .run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, format!("added nodal\t{h}/SMU/x-men\n"));
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n"
    );
}

#[test]
fn ls_reflects_an_added_project_at_once() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let nodal = home.git_repo("SMU/x-men");

    let added = home
        .babylon([
            "add",
            nodal.to_str().unwrap(),
            "--id",
            "nodal",
            "--description",
            "Task manager",
        ])
        .dev_override(&checkout)
        .run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(added.code, Some(0));
    assert_eq!(listed.stderr, "");
    assert_eq!(
        listed.stdout,
        format!("babylon\t{h}/Projects/babylon\nnodal\t{h}/SMU/x-men\tTask manager\n")
    );
}

#[test]
fn the_id_defaults_to_the_folder_name_and_a_relative_path_is_taken_from_the_current_folder() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");

    // The harness runs the binary with the home as its current folder.
    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, format!("added argus\t{h}/Work/argus\n"));
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

#[test]
fn a_path_outside_the_home_is_written_absolute() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let elsewhere = Home::new();
    let repo = elsewhere.git_repo("code/argus");

    let out = home
        .babylon(["add", repo.to_str().unwrap()])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        format!(
            "projects_root = \"~/Projects\"\n\n\
             [[project]]\nid = \"argus\"\npath = \"{}\"\n",
            repo.display()
        )
    );
}

#[test]
fn a_path_through_a_symlink_is_written_as_the_real_folder_and_named_after_it() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let argus = home.git_repo("Work/argus");
    home.folder("links");
    std::os::unix::fs::symlink(&argus, home.join("links/argus-link")).expect("symlink");

    let out = home
        .babylon(["add", "links/argus-link"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

#[test]
fn adding_a_path_under_the_projects_root_creates_an_override() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Projects/Base");

    let added = home
        .babylon(["add", "Projects/Base", "--id", "omnis"])
        .dev_override(&checkout)
        .run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(added.stderr, "");
    assert_eq!(added.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"omnis\"\npath = \"~/Projects/Base\"\n"
    );
    // The override replaces the project found by location: no `base`.
    assert_eq!(listed.stderr, "");
    assert_eq!(
        listed.stdout,
        format!("babylon\t{h}/Projects/babylon\nomnis\t{h}/Projects/Base\n")
    );
}

#[test]
fn adding_a_path_under_the_root_with_only_a_description_overrides_the_description() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Projects/dragunov");

    let added = home
        .babylon([
            "add",
            "Projects/dragunov",
            "--description",
            "Quant research",
        ])
        .dev_override(&checkout)
        .run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(added.code, Some(0));
    assert_eq!(
        listed.stdout,
        format!(
            "babylon\t{h}/Projects/babylon\n\
             dragunov\t{h}/Projects/dragunov\tQuant research\n"
        )
    );
}

#[test]
fn adding_leaves_the_rest_of_the_registry_byte_for_byte() {
    let (home, checkout) = commented_home();
    home.git_repo("Code/atlas");

    let out = home
        .babylon(["add", "Code/atlas", "--description", "Maps"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        format!(
            "{COMMENTED}\n[[project]]\nid = \"atlas\"\npath = \"~/Code/atlas\"\n\
             description = \"Maps\"\n"
        )
    );
}

#[test]
fn adding_to_a_registry_with_no_final_newline_still_gives_valid_toml() {
    let (home, checkout) = home_with_registry("projects_root = \"~/Projects\"");
    home.git_repo("Work/argus");

    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&checkout)
        .run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    assert_eq!(out.code, Some(0));
    assert_eq!(listed.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

#[test]
fn a_description_with_quotes_and_backslashes_is_written_as_valid_toml() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");

    let out = home
        .babylon(["add", "Work/argus", "--description", r#"The "FYP" \ app"#])
        .dev_override(&checkout)
        .run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        listed.stdout,
        format!(
            "argus\t{h}/Work/argus\tThe \"FYP\" \\ app\n\
             babylon\t{h}/Projects/babylon\n"
        )
    );
}

#[test]
fn add_keeps_the_registrys_file_mode_and_leaves_no_temporary_file() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let registry = checkout.join(support::REGISTRY);
    fs::set_permissions(&registry, fs::Permissions::from_mode(0o640)).expect("set mode");
    let before = home.files();

    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.code, Some(0));
    let mode = fs::metadata(&registry)
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o640);
    // Only the registry changed: no temporary file is left beside it.
    let after = home.files();
    assert_eq!(
        support::changes(&before, &after),
        ["changed Projects/babylon/config/projects.toml"]
    );
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
}

#[test]
fn add_says_it_cannot_write_the_registry_when_its_folder_is_read_only() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let folder = checkout.join("config");
    let before = home.files();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).expect("set mode");

    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).expect("restore mode");
    let stderr = out
        .stderr
        .replace(&home.path().display().to_string(), "<home>");
    // The temporary file's name carries the process ID, so only the start
    // and the end of the message are fixed.
    assert!(
        stderr.starts_with(
            "babylon: cannot write the registry \
             <home>/Projects/babylon/config/projects.toml: "
        ),
        "{stderr}"
    );
    assert!(
        stderr.ends_with(": Permission denied (os error 13)\n"),
        "{stderr}"
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
    assert_eq!(home.files(), before, "a failed write changed a file");
}

#[test]
fn add_works_through_the_install_record_without_the_development_override() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.install_record(&checkout);
    home.git_repo("Work/argus");

    let out = home.babylon(["add", "Work/argus"]).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert!(registry_text(&checkout).contains("id = \"argus\""));
}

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

#[test]
fn add_refuses_a_folder_that_is_not_a_git_repository() {
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            home.folder("Documents/notes");
        },
        &["add", "Documents/notes"],
    );

    assert_eq!(
        stderr,
        "babylon: <home>/Documents/notes is not a git repository\n"
    );
}

#[test]
fn add_refuses_a_path_that_does_not_exist() {
    let stderr = refused(ROOT_ONLY, |_| {}, &["add", "Work/gone"]);

    assert!(
        stderr.starts_with("babylon: cannot add Work/gone: "),
        "{stderr}"
    );
}

#[test]
fn add_refuses_an_id_a_listed_project_already_has() {
    let stderr = refused(
        COMMENTED,
        |home| {
            home.git_repo("SMU/x-men");
            home.git_repo("Work/argus");
            home.git_repo("Projects/Base");
            home.git_repo("Code/other");
        },
        &["add", "Code/other", "--id", "argus"],
    );

    assert_eq!(
        stderr,
        "babylon: the ID `argus` is already used by the project at <home>/Work/argus\n"
    );
}

#[test]
fn add_refuses_an_id_a_project_found_by_location_already_has() {
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Projects/dragunov");
            home.git_repo("Work/other");
        },
        &["add", "Work/other", "--id", "dragunov"],
    );

    assert_eq!(
        stderr,
        "babylon: the ID `dragunov` is already used by the project at <home>/Projects/dragunov\n"
    );
}

#[test]
fn add_refuses_a_folder_that_is_already_listed_even_through_a_symlink() {
    let stderr = refused(
        COMMENTED,
        |home| {
            home.git_repo("SMU/x-men");
            let argus = home.git_repo("Work/argus");
            home.git_repo("Projects/Base");
            home.folder("links");
            std::os::unix::fs::symlink(&argus, home.join("links/argus")).expect("symlink");
        },
        &["add", "links/argus", "--id", "argus-again"],
    );

    assert_eq!(
        stderr,
        "babylon: <home>/Work/argus is already listed as the project `argus`\n"
    );
}

#[test]
fn add_refuses_a_project_found_by_location_when_it_would_change_nothing() {
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Projects/dragunov");
        },
        &["add", "Projects/dragunov"],
    );

    assert_eq!(
        stderr,
        "babylon: <home>/Projects/dragunov is already the project `dragunov`, found by \
         location; pass --id or --description to override it\n"
    );
}

#[test]
fn add_refuses_an_invalid_id() {
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Work/argus");
        },
        &["add", "Work/argus", "--id", "my project"],
    );

    assert_eq!(
        stderr,
        "babylon: project ID `my project` is not valid; an ID is a non-empty name without \
         spaces or slashes\n"
    );
}

#[test]
fn add_refuses_a_description_that_is_blank_or_spans_lines() {
    let blank = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Work/argus");
        },
        &["add", "Work/argus", "--description", "  "],
    );
    let two_lines = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Work/argus");
        },
        &["add", "Work/argus", "--description", "One.\nTwo."],
    );

    assert_eq!(blank, "babylon: the description is empty\n");
    assert_eq!(
        two_lines,
        "babylon: the description must be one line; this one has a line break\n"
    );
}

#[test]
fn add_never_overwrites_a_malformed_registry() {
    let stderr = refused(
        "projects_root = \n",
        |home| {
            home.git_repo("Work/argus");
        },
        &["add", "Work/argus"],
    );

    assert!(
        stderr.starts_with(
            "babylon: the registry <home>/Projects/babylon/config/projects.toml is invalid: line 1:"
        ),
        "{stderr}"
    );
}

#[test]
fn add_refuses_a_registry_that_breaks_a_validation_rule() {
    // A duplicate ID is a rule `ls` enforces; `add` enforces it too.
    let stderr = refused(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"a\"\npath = \"~/x\"\n\n\
         [[project]]\nid = \"a\"\npath = \"~/y\"\n",
        |home| {
            home.git_repo("Work/argus");
        },
        &["add", "Work/argus"],
    );

    assert_eq!(
        stderr,
        "babylon: the registry <home>/Projects/babylon/config/projects.toml is invalid: \
         two projects have the ID `a`\n"
    );
}

// rm

#[test]
fn rm_removes_a_listed_project() {
    let (home, checkout) = commented_home();

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, "removed argus\n");
    assert_eq!(out.code, Some(0));
    // Argus's own comment goes with it; everything else stays as written.
    assert_eq!(
        registry_text(&checkout),
        "\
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

# Base lives in the root; this gives it the ID omnis.
[[project]]
id = \"omnis\"
path = \"~/Projects/Base\"
"
    );
    assert_eq!(
        listed.stdout,
        format!(
            "babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\tTask manager\n\
             omnis\t{h}/Projects/Base\n"
        )
    );
}

#[test]
fn rm_removes_the_first_and_the_last_entry() {
    let (home, checkout) = commented_home();

    let first = home.babylon(["rm", "nodal"]).dev_override(&checkout).run();
    let last = home.babylon(["rm", "omnis"]).dev_override(&checkout).run();

    assert_eq!(first.code, Some(0));
    assert_eq!(last.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "\
# Babylon's registry.
projects_root = \"~/Projects\"

ignore = [
    \"archive\",
]

# Argus is outside the root too.
[[project]]
id = \"argus\"
path = \"~/Work/argus\"
"
    );
}

#[test]
fn rm_removing_every_entry_leaves_the_rest_of_the_registry() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.code, Some(0));
    assert_eq!(registry_text(&checkout), "projects_root = \"~/Projects\"\n");
}

#[test]
fn rm_finds_an_entry_whose_id_is_its_folder_name() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n\n\
         [[project]]\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.stdout, "removed argus\n");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n"
    );
}

#[test]
fn removing_an_override_returns_the_project_to_discovery_by_location() {
    let (home, checkout) = commented_home();

    let out = home.babylon(["rm", "omnis"]).dev_override(&checkout).run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(out.code, Some(0));
    assert_eq!(
        listed.stdout,
        format!(
            "Base\t{h}/Projects/Base\n\
             argus\t{h}/Work/argus\n\
             babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\tTask manager\n"
        )
    );
}

#[test]
fn rm_keeps_the_registrys_file_mode_and_leaves_no_temporary_file() {
    let (home, checkout) = commented_home();
    let registry = checkout.join(support::REGISTRY);
    fs::set_permissions(&registry, fs::Permissions::from_mode(0o600)).expect("set mode");
    let before = home.files();

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.code, Some(0));
    let mode = fs::metadata(&registry)
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        home.files().keys().collect::<Vec<_>>()
    );
}

#[test]
fn rm_refuses_an_id_that_is_not_listed() {
    let stderr = refused(
        COMMENTED,
        |home| {
            home.git_repo("SMU/x-men");
            home.git_repo("Work/argus");
            home.git_repo("Projects/Base");
        },
        &["rm", "atlas"],
    );

    assert_eq!(
        stderr,
        "babylon: no project with the ID `atlas` is listed in the registry; \
         listed: argus, nodal, omnis\n"
    );
}

#[test]
fn rm_refuses_when_nothing_is_listed() {
    let stderr = refused(ROOT_ONLY, |_| {}, &["rm", "atlas"]);

    assert_eq!(
        stderr,
        "babylon: no project with the ID `atlas` is listed in the registry; \
         no projects are listed\n"
    );
}

#[test]
fn rm_refuses_a_project_that_exists_only_by_location() {
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Projects/dragunov");
        },
        &["rm", "dragunov"],
    );

    assert_eq!(
        stderr,
        "babylon: `dragunov` is a project because it is under the projects root, not \
         because the registry lists it, so there is nothing to remove\n"
    );
}

#[test]
fn rm_never_overwrites_a_malformed_registry() {
    let stderr = refused("projects_root = [\n", |_| {}, &["rm", "argus"]);

    assert!(
        stderr.starts_with(
            "babylon: the registry <home>/Projects/babylon/config/projects.toml is invalid: line "
        ),
        "{stderr}"
    );
}

#[test]
fn rm_cannot_edit_a_registry_that_lists_projects_in_an_inline_array() {
    // Valid TOML that `add` and `rm` do not edit in place. The command
    // refuses and writes nothing, rather than guess.
    let stderr = refused(
        "projects_root = \"~/Projects\"\nproject = [{ id = \"argus\", path = \"~/Work/argus\" }]\n",
        |_| {},
        &["rm", "argus"],
    );

    assert_eq!(
        stderr,
        "babylon: cannot edit <home>/Projects/babylon/config/projects.toml: its projects \
         are not all written as `[[project]]` headers (an inline array, for instance); \
         edit it by hand\n"
    );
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
             greenfield directory: none\n"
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
             greenfield directory: none\n"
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
             greenfield directory: none\n"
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
             greenfield directory: none\n"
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
             greenfield directory: {h}/Projects/Base\n"
        )
    );
}

// usage

/// Runs `babylon <args>`, checks it is a usage error that names `problem`
/// and prints the usage, and that nothing changed.
fn usage_error(args: &[&str], problem: &str) {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let before = home.files();

    let out = home.babylon(args).dev_override(&checkout).run();

    assert!(
        out.stderr
            .starts_with(&format!("babylon: {problem}\nusage: babylon <command>\n")),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(2));
    assert_eq!(home.files(), before);
}

#[test]
fn add_without_a_path_is_a_usage_error() {
    usage_error(&["add"], "add needs the path of a repository");
}

#[test]
fn add_with_two_paths_is_a_usage_error() {
    usage_error(
        &["add", "Work/argus", "Work/other"],
        "unexpected argument `Work/other` for add",
    );
}

#[test]
fn add_with_an_unknown_flag_is_a_usage_error() {
    usage_error(
        &["add", "Work/argus", "--name", "x"],
        "unexpected argument `--name` for add",
    );
}

#[test]
fn add_with_a_flag_missing_its_value_is_a_usage_error() {
    usage_error(&["add", "Work/argus", "--id"], "--id needs a value");
}

#[test]
fn add_with_a_repeated_flag_is_a_usage_error() {
    usage_error(
        &["add", "Work/argus", "--id", "a", "--id", "b"],
        "--id given twice",
    );
}

#[test]
fn rm_without_an_id_is_a_usage_error() {
    usage_error(&["rm"], "rm needs the ID of a listed project");
}

#[test]
fn rm_with_two_ids_is_a_usage_error() {
    usage_error(&["rm", "a", "b"], "unexpected argument `b` for rm");
}

#[test]
fn add_and_rm_without_an_install_record_or_override_fail() {
    let (home, _checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");

    let add = home.babylon(["add", "Work/argus"]).run();
    let rm = home.babylon(["rm", "argus"]).run();

    for out in [add, rm] {
        assert!(
            out.stderr
                .starts_with("babylon: Babylon is not installed: "),
            "{}",
            out.stderr
        );
        assert_eq!(out.stdout, "");
        assert_eq!(out.code, Some(1));
    }
}

// concurrent edits

#[test]
fn concurrent_adds_all_land() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let names: Vec<String> = (0..8).map(|n| format!("r{n}")).collect();
    for name in &names {
        home.git_repo(&format!("Work/{name}"));
    }

    // Started together, each reads the registry before any has written.
    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = names
            .iter()
            .map(|name| {
                let (home, checkout) = (&home, &checkout);
                scope.spawn(move || {
                    home.babylon(["add", &format!("Work/{name}")])
                        .dev_override(checkout)
                        .run()
                })
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("run"))
            .collect()
    });

    for out in &outcomes {
        assert_eq!(out.stderr, "");
        assert_eq!(out.code, Some(0));
    }
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();
    let h = home.path().display();
    let mut expected = format!("babylon\t{h}/Projects/babylon\n");
    for name in &names {
        expected.push_str(&format!("{name}\t{h}/Work/{name}\n"));
    }
    assert_eq!(listed.stdout, expected);
}

#[test]
fn concurrent_removals_all_land() {
    let mut registry = String::from(ROOT_ONLY);
    for name in ["a", "b", "c", "d", "e", "f"] {
        registry.push_str(&format!(
            "\n[[project]]\nid = \"{name}\"\npath = \"~/Work/{name}\"\n"
        ));
    }
    let (home, checkout) = home_with_registry(&registry);

    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = ["a", "b", "c", "d", "e"]
            .into_iter()
            .map(|name| {
                let (home, checkout) = (&home, &checkout);
                scope.spawn(move || home.babylon(["rm", name]).dev_override(checkout).run())
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("run"))
            .collect()
    });

    for out in &outcomes {
        assert_eq!(out.stderr, "");
        assert_eq!(out.code, Some(0));
    }
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"f\"\npath = \"~/Work/f\"\n"
    );
}

// comments belong to an entry only when set apart

#[test]
fn rm_leaves_a_section_comment_directly_under_the_ignore_list() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\nignore = [\n    \"archive\",\n]\n\
         # Listed projects follow.\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\nignore = [\n    \"archive\",\n]\n\
         # Listed projects follow.\n"
    );
}

#[test]
fn rm_leaves_a_commented_out_entry_directly_under_the_previous_entrys_keys() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n\
         # [[project]]\n# id = \"retired\"\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n\
         # [[project]]\n# id = \"retired\"\n"
    );
}

// a linked worktree is not a project

#[test]
fn add_refuses_a_linked_worktree() {
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            let argus = home.git_repo("Work/argus");
            home.worktree(&argus, "scratch/argus-spike");
        },
        &["add", "scratch/argus-spike"],
    );

    assert_eq!(
        stderr,
        "babylon: <home>/scratch/argus-spike is a linked worktree, so it belongs to the \
         project of the repository it was made from; add that repository instead\n"
    );
}

// refusals say what is wrong with the request

#[test]
fn add_refuses_an_id_a_listed_project_has_even_when_its_folder_is_gone() {
    let stderr = refused(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/gone\"\n",
        |home| {
            home.git_repo("Work/other");
        },
        &["add", "Work/other", "--id", "argus"],
    );

    assert_eq!(
        stderr,
        "babylon: the ID `argus` is already used by the project at <home>/Work/gone\n"
    );
}

#[test]
fn add_refuses_control_characters_in_a_description() {
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Work/argus");
        },
        &["add", "Work/argus", "--description", "Bad\u{7f}text"],
    );

    assert_eq!(
        stderr,
        "babylon: the description must not contain control characters\n"
    );
}

#[test]
fn an_edit_that_would_invalidate_the_registry_is_refused_without_calling_the_file_invalid() {
    // A control character in an ID gets past the ID check but cannot be
    // written as TOML.
    let stderr = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Work/argus");
        },
        &["add", "Work/argus", "--id", "a\u{7f}b"],
    );

    assert!(
        stderr.starts_with(
            "babylon: cannot edit <home>/Projects/babylon/config/projects.toml: \
             the edit would make the registry invalid: "
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("registry <home>"), "{stderr}");
    // The problem is in text that was never written, so the message says
    // where its line numbers point, that nothing changed, and what to do.
    assert!(
        stderr.ends_with(
            " (line numbers count the lines as they would be after the edit, not as they \
             are now); nothing was written. Check the ID and description for characters \
             TOML cannot hold, or add the entry by hand\n"
        ),
        "{stderr}"
    );
}

#[test]
fn the_hint_for_an_override_that_changes_nothing_fits_what_was_passed() {
    let given_id = refused(
        ROOT_ONLY,
        |home| {
            home.git_repo("Projects/dragunov");
        },
        &["add", "Projects/dragunov", "--id", "dragunov"],
    );

    assert_eq!(
        given_id,
        "babylon: <home>/Projects/dragunov is already the project `dragunov`, found by \
         location; pass --description or a different --id to override it\n"
    );
}

// the registry's own layout is respected

#[test]
fn add_to_a_registry_with_windows_line_endings_writes_them() {
    let (home, checkout) = home_with_registry("projects_root = \"~/Projects\"\r\n");
    home.git_repo("Work/argus");

    let out = home
        .babylon(["add", "Work/argus", "--description", "FYP"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\r\n\r\n[[project]]\r\nid = \"argus\"\r\n\
         path = \"~/Work/argus\"\r\ndescription = \"FYP\"\r\n"
    );
}

#[test]
fn add_to_a_registry_ending_in_blank_lines_adds_no_further_gap() {
    let (home, checkout) = home_with_registry("projects_root = \"~/Projects\"\n\n\n");
    home.git_repo("Work/argus");

    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

#[test]
fn a_header_written_with_inner_spaces_is_edited_like_any_other() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[ project ]]\nid = \"argus\"\npath = \"~/Work/argus\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n",
    );

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n"
    );
}

// the lock on the registry's folder

/// Far longer than any command here should take. A command that outlasts
/// it has hung, and `run_within` fails the test instead of waiting on it.
const NO_HANG: Duration = Duration::from_secs(30);

/// Takes the exclusive lock a running `babylon add` or `rm` holds on the
/// registry's folder. Dropping the returned handle releases it.
fn hold_registry_lock(checkout: &Path) -> fs::File {
    let folder = fs::File::open(checkout.join("config")).expect("open the registry's folder");
    folder.lock().expect("lock the registry's folder");
    folder
}

#[test]
fn an_edit_gives_up_when_another_holds_the_lock_and_writes_nothing() {
    let (home, checkout) = commented_home();
    home.git_repo("Code/atlas");
    let before = home.files();
    let held = hold_registry_lock(&checkout);

    // Both wait out the lock at the same time, to keep the test short.
    let (add, rm) = std::thread::scope(|scope| {
        let add = scope.spawn(|| {
            home.babylon(["add", "Code/atlas"])
                .dev_override(&checkout)
                .run_within(NO_HANG)
        });
        let rm = scope.spawn(|| {
            home.babylon(["rm", "argus"])
                .dev_override(&checkout)
                .run_within(NO_HANG)
        });
        (add.join().expect("add"), rm.join().expect("rm"))
    });
    drop(held);

    for out in [add, rm] {
        assert_eq!(
            out.stderr
                .replace(&home.path().display().to_string(), "<home>"),
            "babylon: cannot edit the registry <home>/Projects/babylon/config/projects.toml: \
             another process still holds the lock on <home>/Projects/babylon/config \
             after 5 seconds, so nothing was written; if it is another `babylon add` or \
             `babylon rm`, wait for it to finish or stop it if it is stuck, then run this \
             command again\n"
        );
        assert_eq!(out.stdout, "");
        assert_eq!(out.code, Some(1));
    }
    assert_eq!(home.files(), before, "a command that gave up wrote a file");
}

#[test]
fn an_edit_waits_for_a_lock_that_is_released_in_time() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let held = hold_registry_lock(&checkout);

    let out = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(600));
            drop(held);
        });
        home.babylon(["add", "Work/argus"])
            .dev_override(&checkout)
            .run_within(NO_HANG)
    });

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

// a registry that cannot be read

/// Runs `add` and `rm` against a checkout whose registry cannot be read,
/// and checks each fails with `problem`, in the words `ls` uses, having
/// written nothing.
fn cannot_read_the_registry(home: &Home, checkout: &Path, problem: &str) {
    for args in [&["add", "Work/argus"][..], &["rm", "argus"][..]] {
        let out = home
            .babylon(args)
            .dev_override(checkout)
            .run_within(NO_HANG);

        assert_eq!(
            out.stderr
                .replace(&home.path().display().to_string(), "<home>"),
            format!(
                "babylon: cannot read the registry \
                 <home>/Projects/babylon/config/projects.toml: {problem}\n"
            )
        );
        assert_eq!(out.stdout, "");
        assert_eq!(out.code, Some(1));
    }
}

#[test]
fn an_edit_in_a_checkout_with_no_config_folder_says_the_registry_cannot_be_read() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    let before = home.files();

    cannot_read_the_registry(&home, &checkout, "No such file or directory (os error 2)");

    assert_eq!(home.files(), before);
}

#[test]
fn an_edit_with_no_registry_in_the_config_folder_says_the_registry_cannot_be_read() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.folder("Projects/babylon/config");
    home.git_repo("Work/argus");
    let before = home.files();

    cannot_read_the_registry(&home, &checkout, "No such file or directory (os error 2)");

    assert_eq!(home.files(), before);
}

#[test]
fn an_edit_with_an_unreadable_config_folder_says_the_registry_cannot_be_read() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let config = checkout.join("config");
    fs::set_permissions(&config, fs::Permissions::from_mode(0o000)).expect("set mode");
    // The superuser can open any folder, so this case cannot be set up.
    if fs::File::open(&config).is_ok() {
        return;
    }

    cannot_read_the_registry(&home, &checkout, "Permission denied (os error 13)");

    // Make the folder usable again so the temporary home can be deleted.
    fs::set_permissions(&config, fs::Permissions::from_mode(0o755)).expect("restore mode");
    assert_eq!(registry_text(&checkout), ROOT_ONLY);
}

#[test]
fn a_registry_that_is_a_pipe_is_refused_without_waiting_on_it() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    // Opening a named pipe to read it waits until something writes to it.
    home.fifo("Projects/babylon/config/projects.toml");

    cannot_read_the_registry(&home, &checkout, "it is not a regular file");
}

// nothing an edit reads can make it wait

#[test]
fn an_edit_never_waits_on_a_manifest_that_is_a_pipe() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n",
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");
    // Two projects whose manifests are named pipes: one found by location,
    // one listed. Reading either manifest would wait for ever.
    home.git_repo("Projects/stuck");
    home.fifo("Projects/stuck/Cargo.toml");
    home.fifo("SMU/x-men/package.json");
    let run = |args: &[&str]| {
        home.babylon(args)
            .dev_override(&checkout)
            .run_within(NO_HANG)
    };

    let added = run(&["add", "Work/argus"]);
    let not_listed = run(&["rm", "stuck"]);
    let unknown = run(&["rm", "atlas"]);
    let removed = run(&["rm", "nodal"]);

    assert_eq!(added.stderr, "");
    assert_eq!(added.code, Some(0));
    assert_eq!(
        not_listed.stderr,
        "babylon: `stuck` is a project because it is under the projects root, not because \
         the registry lists it, so there is nothing to remove\n"
    );
    assert_eq!(not_listed.code, Some(1));
    assert_eq!(
        unknown.stderr,
        "babylon: no project with the ID `atlas` is listed in the registry; \
         listed: argus, nodal\n"
    );
    assert_eq!(unknown.code, Some(1));
    assert_eq!(removed.stderr, "");
    assert_eq!(removed.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

// multi-line strings: a line inside one is text, whatever it looks like

/// Nodal's description is a multi-line string holding a line that looks
/// like a table header, and an escaped quote before two more that does not
/// end it.
const MULTI_LINE: &str = r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = """
Task manager \""" still the description
[beta]
"""

[[project]]
id = "argus"
path = "~/Work/argus"
"#;

#[test]
fn rm_removes_an_entry_whose_multi_line_description_has_a_line_like_a_table_header() {
    let (home, checkout) = home_with_registry(MULTI_LINE);
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "nodal"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, "removed nodal\n");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        r#"projects_root = "~/Projects"

[[project]]
id = "argus"
path = "~/Work/argus"
"#
    );
}

#[test]
fn rm_leaves_a_neighbouring_multi_line_description_whole() {
    let (home, checkout) = home_with_registry(MULTI_LINE);
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = """
Task manager \""" still the description
[beta]
"""
"#
    );
    let h = home.path().display();
    assert_eq!(
        listed.stdout,
        format!(
            "babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\tTask manager \"\"\" still the description\n"
        )
    );
}

/// Nodal's description is a literal multi-line string holding a blank
/// line, a line that looks like a comment, one that looks like a project
/// header, and a last line that looks like a comment.
const LITERAL_MULTI_LINE: &str = r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = '''
Task manager

# not a comment
[[project]]
# the end'''

# Argus is outside the root too.
[[project]]
id = "argus"
path = "~/Work/argus"
"#;

#[test]
fn text_inside_a_multi_line_string_is_never_taken_for_a_header_or_a_comment() {
    let after_removing_nodal = r#"projects_root = "~/Projects"

# Argus is outside the root too.
[[project]]
id = "argus"
path = "~/Work/argus"
"#;
    let after_removing_argus = r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = '''
Task manager

# not a comment
[[project]]
# the end'''
"#;
    let after_adding_atlas =
        format!("{LITERAL_MULTI_LINE}\n[[project]]\nid = \"atlas\"\npath = \"~/Code/atlas\"\n");
    for (args, expected) in [
        (&["rm", "nodal"][..], after_removing_nodal),
        (&["rm", "argus"][..], after_removing_argus),
        (&["add", "Code/atlas"][..], after_adding_atlas.as_str()),
    ] {
        let (home, checkout) = home_with_registry(LITERAL_MULTI_LINE);
        home.git_repo("SMU/x-men");
        home.git_repo("Work/argus");
        home.git_repo("Code/atlas");

        let out = home.babylon(args).dev_override(&checkout).run();

        assert_eq!(out.stderr, "", "{args:?}");
        assert_eq!(out.code, Some(0), "{args:?}");
        assert_eq!(registry_text(&checkout), expected, "{args:?}");
    }
}

#[test]
fn three_quotes_inside_a_one_line_string_or_a_comment_open_nothing() {
    let (home, checkout) = home_with_registry(
        r#"projects_root = "~/Projects"

# Not a string: """
[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = 'three """ quotes'

[[project]]
id = "argus"
path = "~/Work/argus"
description = "escaped \"\"\" quotes" # and ''' here

[[project]]
id = "omnis"
path = "~/Projects/Base"
"#,
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");
    home.git_repo("Projects/Base");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        r#"projects_root = "~/Projects"

# Not a string: """
[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = 'three """ quotes'

[[project]]
id = "omnis"
path = "~/Projects/Base"
"#
    );
}

// a run killed mid-write leaves its temporary file behind

#[test]
fn an_edit_clears_temporary_files_left_by_killed_runs() {
    for args in [&["add", "Code/atlas"][..], &["rm", "argus"][..]] {
        let (home, checkout) = commented_home();
        home.git_repo("Code/atlas");
        // What two killed runs left: half a registry each, one of them
        // read-only as a registry kept read-only would leave it.
        let left = home.write(
            "Projects/babylon/config/.projects.toml.babylon-4242.tmp",
            "projects_ro",
        );
        let left_read_only = home.write("Projects/babylon/config/.projects.toml.babylon-7.tmp", "");
        fs::set_permissions(&left_read_only, fs::Permissions::from_mode(0o444)).expect("set mode");
        // Not Babylon's temporary files, whatever they are.
        let unrelated = [
            home.write("Projects/babylon/config/.projects.toml.swp", "an editor's"),
            home.write(
                "Projects/babylon/config/.projects.toml.old.tmp",
                "someone's",
            ),
            home.write(
                "Projects/babylon/config/.hooks.toml.babylon-4242.tmp",
                "another file's",
            ),
        ];

        let out = home.babylon(args).dev_override(&checkout).run();

        assert_eq!(out.stderr, "", "{args:?}");
        assert_eq!(out.code, Some(0), "{args:?}");
        assert!(
            !left.exists(),
            "{args:?} left a killed run's temporary file"
        );
        assert!(
            !left_read_only.exists(),
            "{args:?} left a killed run's temporary file"
        );
        for file in &unrelated {
            assert!(file.exists(), "{args:?} deleted {}", file.display());
        }
        // The half-written text went nowhere near the registry.
        let listed = home.babylon(["ls"]).dev_override(&checkout).run();
        assert_eq!(listed.stderr, "", "{args:?}");
        assert_eq!(listed.code, Some(0), "{args:?}");
    }
}

#[test]
fn an_edit_clears_temporary_files_named_as_every_other_babylon_write_names_them() {
    // Babylon names the temporary file of every file it replaces the same
    // way, the registry's included.
    for args in [&["add", "Code/atlas"][..], &["rm", "argus"][..]] {
        let (home, checkout) = commented_home();
        home.git_repo("Code/atlas");
        let left = home.write(
            "Projects/babylon/config/.projects.toml.babylon-4242.tmp",
            "projects_ro",
        );
        let unrelated = home.write(
            "Projects/babylon/config/.projects.toml.babylon-old.tmp",
            "someone's",
        );

        let out = home.babylon(args).dev_override(&checkout).run();

        assert_eq!(out.stderr, "", "{args:?}");
        assert_eq!(out.code, Some(0), "{args:?}");
        assert!(
            !left.exists(),
            "{args:?} left a killed run's temporary file"
        );
        assert!(unrelated.exists(), "{args:?} deleted someone's file");
    }
}

#[test]
fn an_edit_replaces_a_temporary_file_a_killed_run_left_under_its_own_process_id() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    // The shell writes the file a killed run would have left under its
    // process ID, then becomes babylon under that same ID.
    let leave_a_temporary_file =
        "printf 'projects_ro' > \"$HOME/Projects/babylon/config/.projects.toml.babylon-$$.tmp\"";
    let before: Vec<PathBuf> = home.files().into_keys().collect();

    let out = home
        .babylon_after(leave_a_temporary_file, ["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
    let after: Vec<PathBuf> = home.files().into_keys().collect();
    assert_eq!(after, before, "a temporary file is left");
}

#[test]
fn beside_a_symlinked_registry_an_edit_clears_leftover_temporary_files_too() {
    // The registry is a symlink into another folder. That folder is where
    // the temporary file is written, so it is the one locked and swept.
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    let real = home.write("dotfiles/projects.toml", ROOT_ONLY);
    let link = home.symlink(&real, "Projects/babylon/config/projects.toml");
    let another_runs = home.write("dotfiles/.projects.toml.babylon-4242.tmp", "projects_ro");
    let leave_a_temporary_file =
        "printf 'projects_ro' > \"$HOME/dotfiles/.projects.toml.babylon-$$.tmp\"";

    let out = home
        .babylon_after(leave_a_temporary_file, ["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        fs::read_to_string(&real).expect("read the registry"),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
    assert_eq!(fs::read_link(&link).expect("still a symlink"), real);
    let in_dotfiles: Vec<PathBuf> = home
        .files()
        .into_iter()
        .filter(|(_, entry)| !entry.is_directory())
        .map(|(path, _)| path)
        .filter(|path| path.starts_with("dotfiles"))
        .collect();
    assert_eq!(in_dotfiles, [PathBuf::from("dotfiles/projects.toml")]);
    assert!(!another_runs.exists());
}

// a registry shared by two checkouts through a symlink

/// A second checkout at `~/Other/babylon` whose registry is a symlink to
/// the registry of `checkout`.
fn checkout_sharing_the_registry_of(home: &Home, checkout: &Path) -> PathBuf {
    let other = home.git_repo("Other/babylon");
    home.symlink(
        &checkout.join(support::REGISTRY),
        "Other/babylon/config/projects.toml",
    );
    other
}

#[test]
fn the_lock_is_on_the_folder_the_registry_is_really_in() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let other = checkout_sharing_the_registry_of(&home, &checkout);
    let before = home.files();
    // An edit through the first checkout is running.
    let held = hold_registry_lock(&checkout);

    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&other)
        .run_within(NO_HANG);
    drop(held);

    assert_eq!(
        out.stderr
            .replace(&home.path().display().to_string(), "<home>"),
        "babylon: cannot edit the registry <home>/Other/babylon/config/projects.toml: \
         another process still holds the lock on <home>/Projects/babylon/config \
         after 5 seconds, so nothing was written; if it is another `babylon add` or \
         `babylon rm`, wait for it to finish or stop it if it is stuck, then run this \
         command again\n"
    );
    assert_eq!(out.code, Some(1));
    assert_eq!(home.files(), before);
}

#[test]
fn concurrent_adds_through_two_checkouts_sharing_a_registry_all_land() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let other = checkout_sharing_the_registry_of(&home, &checkout);
    let names: Vec<String> = (0..12).map(|n| format!("r{n:02}")).collect();
    for name in &names {
        home.git_repo(&format!("Work/{name}"));
    }

    // Half the adds go through each checkout, all started together.
    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(n, name)| {
                let through = if n % 2 == 0 { &checkout } else { &other };
                let home = &home;
                scope.spawn(move || {
                    home.babylon(["add", &format!("Work/{name}")])
                        .dev_override(through)
                        .run_within(NO_HANG)
                })
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("run"))
            .collect()
    });

    for out in &outcomes {
        assert_eq!(out.stderr, "");
        assert_eq!(out.code, Some(0));
    }
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();
    let h = home.path().display();
    let mut expected = format!("babylon\t{h}/Projects/babylon\n");
    for name in &names {
        expected.push_str(&format!("{name}\t{h}/Work/{name}\n"));
    }
    assert_eq!(listed.stdout, expected);
    // No temporary file is left beside the registry.
    let in_config: Vec<PathBuf> = home
        .files()
        .into_iter()
        .filter(|(_, entry)| !entry.is_directory())
        .map(|(path, _)| path)
        .filter(|path| path.starts_with("Projects/babylon/config"))
        .collect();
    assert_eq!(
        in_config,
        [PathBuf::from("Projects/babylon/config/projects.toml")]
    );
}

// a config folder that is not a folder

#[test]
fn a_config_folder_that_is_a_pipe_is_refused_without_waiting_on_it() {
    // Opening a named pipe waits until something writes to it, so the
    // folder must be known to be one before it is opened to lock it.
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    home.fifo("Projects/babylon/config");

    cannot_read_the_registry(&home, &checkout, "Not a directory (os error 20)");
}

#[test]
fn a_config_folder_that_is_a_symlink_to_a_pipe_is_refused_without_waiting_on_it() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    let pipe = home.fifo("elsewhere/pipe");
    home.symlink(&pipe, "Projects/babylon/config");

    cannot_read_the_registry(&home, &checkout, "Not a directory (os error 20)");
}

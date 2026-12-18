//! `babylon add` and `babylon rm`: editing the registry (ADR 0018).
//!
//! Every test runs the built binary against a temporary home, as `ls.rs`
//! does, and checks what the command prints, how it exits and what it
//! leaves on disk. Expected registry text is written out by hand.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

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
    let changed: Vec<_> = after
        .iter()
        .filter(|(path, contents)| before.get(*path) != Some(*contents))
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(
        changed,
        [PathBuf::from("Projects/babylon/config/projects.toml")]
    );
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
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

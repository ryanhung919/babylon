//! `babylon rm`: removing a listed project or an override, and its refusals.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::{COMMENTED, ROOT_ONLY, commented_home, home_with_registry, refused, registry_text};
use crate::support;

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

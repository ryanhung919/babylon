//! `babylon add`: adding a project or an override, and every refusal.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use super::{COMMENTED, ROOT_ONLY, commented_home, home_with_registry, refused, registry_text};
use crate::support::{self, Home};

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

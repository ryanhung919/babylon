//! `babylon ls`: which projects exist, found by location and from the
//! registry (ADR 0018).

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::json;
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

#[test]
fn lists_git_repositories_directly_under_the_projects_root() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Projects/dragunov");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let p = home.join("Projects");
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "babylon\t{p}/babylon\ndragunov\t{p}/dragunov\n",
            p = p.display()
        )
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn ignored_folders_and_folders_that_are_not_repositories_are_absent() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\nignore = [\"dragunov-archive\", \"dragunov-worktrees\"]\n",
    );
    let dragunov = home.git_repo("Projects/dragunov");
    home.git_repo("Projects/dragunov-archive");
    home.worktree(&dragunov, "Projects/dragunov-worktrees/feature");
    home.write("Projects/notes/README.md", "# Notes\n");
    home.write("Projects/loose-file.txt", "not a folder\n");
    // A git repository one level deeper is not directly under the root.
    home.git_repo("Projects/notes/nested");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let p = home.join("Projects");
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "babylon\t{p}/babylon\ndragunov\t{p}/dragunov\n",
            p = p.display()
        )
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_linked_worktree_is_not_a_project_of_its_own() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let dragunov = home.git_repo("Projects/dragunov");
    // One worktree directly under the projects root, one elsewhere on disk.
    home.worktree(&dragunov, "Projects/dragunov-feature");
    home.worktree(&dragunov, "scratch/dragunov-spike");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let p = home.join("Projects");
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "babylon\t{p}/babylon\ndragunov\t{p}/dragunov\n",
            p = p.display()
        )
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn listed_projects_outside_the_root_are_listed_and_an_override_renames() {
    let (home, checkout) = home_with_registry(
        r#"
projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"

[[project]]
path = "~/Work/argus"

[[project]]
id = "omnis"
path = "~/Projects/Base"
"#,
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");
    home.git_repo("Projects/Base");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "argus\t{h}/Work/argus\n\
             babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\n\
             omnis\t{h}/Projects/Base\n"
        )
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn an_override_matches_its_folder_through_a_symlink() {
    // The registry names Base through a symlink; the override still
    // replaces the project found at the real location.
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"omnis\"\npath = \"~/links/base\"\n",
    );
    let base = home.git_repo("Projects/Base");
    home.folder("links");
    std::os::unix::fs::symlink(&base, home.join("links/base")).expect("symlink");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!("babylon\t{h}/Projects/babylon\nomnis\t{h}/links/base\n")
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_listed_path_that_is_not_a_git_repository_is_reported_and_left_out() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"notes\"\npath = \"~/Documents/notes\"\n",
    );
    home.folder("Documents/notes");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(
        out.stderr,
        format!(
            "babylon: warning: listed project `notes` is skipped: \
             {h}/Documents/notes is not a git repository\n"
        )
    );
    assert_eq!(out.stdout, format!("babylon\t{h}/Projects/babylon\n"));
    assert_eq!(out.code, Some(0));
}

#[test]
fn two_listed_entries_for_one_folder_through_a_symlink_are_an_invalid_registry() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n\n\
         [[project]]\nid = \"argus-link\"\npath = \"~/links/argus\"\n",
    );
    let argus = home.git_repo("Work/argus");
    home.folder("links");
    std::os::unix::fs::symlink(&argus, home.join("links/argus")).expect("symlink");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    let file = checkout.join(support::REGISTRY);
    assert_eq!(
        out.stderr,
        format!(
            "babylon: the registry {} is invalid: projects `argus` ({h}/Work/argus) and \
             `argus-link` ({h}/links/argus) are the same folder\n",
            file.display()
        )
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
}

#[test]
fn two_listed_entries_differing_only_in_case_are_an_invalid_registry() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n\n\
         [[project]]\nid = \"ARGUS\"\npath = \"~/Work/ARGUS\"\n",
    );
    home.git_repo("Work/argus");
    // macOS volumes ignore case by default, as on the owner's machine and
    // CI. On a case-sensitive volume the second spelling names no folder,
    // so there is nothing to check.
    if !home.join("Work/ARGUS").exists() {
        return;
    }

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    let file = checkout.join(support::REGISTRY);
    assert_eq!(
        out.stderr,
        format!(
            "babylon: the registry {} is invalid: projects `argus` ({h}/Work/argus) and \
             `ARGUS` ({h}/Work/ARGUS) are the same folder\n",
            file.display()
        )
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
}

#[test]
fn a_registry_description_is_kept_to_one_line_without_tabs() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n\
         description = \"\"\"\n  Task\\tmanager.\nSecond line.\"\"\"\n",
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Projects/tabbed");
    home.write(
        "Projects/tabbed/package.json",
        r#"{"description": "Tab\there"}"#,
    );

    let text = home.babylon(["ls"]).dev_override(&checkout).run();
    let json = home.babylon(["ls", "--json"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(text.stderr, "");
    assert_eq!(
        text.stdout,
        format!(
            "babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\tTask manager.\n\
             tabbed\t{h}/Projects/tabbed\tTab here\n"
        )
    );
    assert_eq!(text.code, Some(0));
    // JSON carries the same description.
    let printed: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(
        printed["projects"][1]["description"],
        json!("Task manager.")
    );
    assert_eq!(json.code, Some(0));
}

/// macOS allows any character but `/` in a folder's name, and an ID may
/// hold any that is not a space. JSON escapes them in its own way, so there
/// the names are whole.
#[test]
fn a_control_character_in_an_id_or_a_path_is_shown_escaped() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"od\\u001bd\"\npath = \"~/SMU/x\\r\\nmen\"\n\
         description = \"Odd\"\n",
    );
    home.git_repo("SMU/x\r\nmen");
    home.git_repo("Projects/two\nlines\tand \u{1b}[1mé\\");

    let text = home.babylon(["ls"]).dev_override(&checkout).run();
    let json = home.babylon(["ls", "--json"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!((text.code, text.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        text.stdout,
        format!(
            "babylon\t{h}/Projects/babylon\n\
             od\\u{{1b}}d\t{h}/SMU/x\\r\\nmen\tOdd\n\
             two\\nlines\\tand \\u{{1b}}[1mé\\\t\
             {h}/Projects/two\\nlines\\tand \\u{{1b}}[1mé\\\n"
        )
    );
    let printed: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(printed["projects"][1]["id"], json!("od\u{1b}d"));
    assert_eq!(
        printed["projects"][2]["path"],
        json!(format!("{h}/Projects/two\nlines\tand \u{1b}[1mé\\"))
    );
}

#[test]
fn a_listed_path_that_does_not_exist_is_reported_and_the_rest_are_listed() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"nodal\"\npath = \"~/SMU/gone\"\n",
    );

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(
        out.stderr,
        format!(
            "babylon: warning: listed project `nodal` is skipped: {h}/SMU/gone does not exist\n"
        )
    );
    assert_eq!(out.stdout, format!("babylon\t{h}/Projects/babylon\n"));
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_missing_projects_root_is_reported_and_listed_projects_still_shown() {
    let home = Home::new();
    let checkout = home.git_repo("Code/babylon");
    home.registry(
        &checkout,
        "projects_root = \"~/Projects\"\n\n[[project]]\npath = \"~/Code/babylon\"\n",
    );

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert!(
        out.stderr.starts_with(&format!(
            "babylon: warning: the projects root {h}/Projects cannot be read: "
        )),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, format!("babylon\t{h}/Code/babylon\n"));
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_discovered_folder_whose_name_a_listed_project_already_uses_is_reported() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("Work/argus");
    home.git_repo("Projects/argus");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(
        out.stderr,
        format!(
            "babylon: warning: {h}/Projects/argus is not listed under ID `argus`: \
             the listed project at {h}/Work/argus already has it\n"
        )
    );
    assert_eq!(
        out.stdout,
        format!("argus\t{h}/Work/argus\nbabylon\t{h}/Projects/babylon\n")
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_description_comes_from_the_registry_then_the_manifest_then_is_absent() {
    let (home, checkout) = home_with_registry(
        r#"
projects_root = "~/Projects"

[[project]]
path = "~/Projects/described"
description = "From the registry"
"#,
    );
    // The registry's description wins over the manifest's.
    home.git_repo("Projects/described");
    home.write(
        "Projects/described/package.json",
        r#"{"name": "described", "description": "From package.json"}"#,
    );
    home.git_repo("Projects/crate");
    home.write(
        "Projects/crate/Cargo.toml",
        "[package]\nname = \"crate\"\ndescription = \"From Cargo.toml\"\n",
    );
    home.git_repo("Projects/node");
    home.write(
        "Projects/node/package.json",
        r#"{"name": "node", "description": "From package.json"}"#,
    );
    home.git_repo("Projects/python");
    home.write(
        "Projects/python/pyproject.toml",
        "[project]\nname = \"python\"\ndescription = \"From pyproject.toml\"\n",
    );
    // Only the first line of a long description is kept.
    home.git_repo("Projects/wordy");
    home.write(
        "Projects/wordy/package.json",
        r#"{"description": "  First line.\nSecond line."}"#,
    );
    // A manifest without a description, and a malformed one.
    home.git_repo("Projects/plain");
    home.write("Projects/plain/package.json", r#"{"name": "plain"}"#);
    home.git_repo("Projects/broken");
    home.write("Projects/broken/Cargo.toml", "[package\nname = ");
    // With several manifests, Cargo.toml is read first, then package.json,
    // then pyproject.toml; the first with a description wins.
    home.git_repo("Projects/mixed");
    home.write(
        "Projects/mixed/Cargo.toml",
        "[package]\nname = \"mixed\"\ndescription = \"\"\n",
    );
    home.write(
        "Projects/mixed/package.json",
        r#"{"description": "From package.json"}"#,
    );
    home.write(
        "Projects/mixed/pyproject.toml",
        "[project]\ndescription = \"From pyproject.toml\"\n",
    );
    home.git_repo("Projects/polyglot");
    home.write(
        "Projects/polyglot/Cargo.toml",
        "[package]\ndescription = \"From Cargo.toml\"\n",
    );
    home.write(
        "Projects/polyglot/package.json",
        r#"{"description": "From package.json"}"#,
    );

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let p = home.join("Projects");
    let p = p.display();
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "babylon\t{p}/babylon\n\
             broken\t{p}/broken\n\
             crate\t{p}/crate\tFrom Cargo.toml\n\
             described\t{p}/described\tFrom the registry\n\
             mixed\t{p}/mixed\tFrom package.json\n\
             node\t{p}/node\tFrom package.json\n\
             plain\t{p}/plain\n\
             polyglot\t{p}/polyglot\tFrom Cargo.toml\n\
             python\t{p}/python\tFrom pyproject.toml\n\
             wordy\t{p}/wordy\tFirst line.\n"
        )
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_listed_project_without_a_registry_description_uses_its_manifest() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("Work/argus");
    home.write(
        "Work/argus/pyproject.toml",
        "[project]\nname = \"argus\"\ndescription = \"Telemetry intelligence\"\n",
    );

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!("argus\t{h}/Work/argus\tTelemetry intelligence\nbabylon\t{h}/Projects/babylon\n")
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_manifest_that_is_a_pipe_or_an_endless_device_gives_no_description_and_no_wait() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    // Opening a named pipe to read it waits until something writes to it,
    // and `/dev/zero` never ends.
    home.git_repo("Projects/piped");
    home.fifo("Projects/piped/Cargo.toml");
    home.git_repo("Projects/endless");
    home.symlink(Path::new("/dev/zero"), "Projects/endless/package.json");
    home.write(
        "Projects/endless/pyproject.toml",
        "[project]\ndescription = \"From the next manifest\"\n",
    );

    let out = home
        .babylon(["ls"])
        .dev_override(&checkout)
        .run_within(Duration::from_secs(30));

    let p = home.join("Projects");
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "babylon\t{p}/babylon\n\
             endless\t{p}/endless\tFrom the next manifest\n\
             piped\t{p}/piped\n",
            p = p.display()
        )
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_manifest_that_is_a_symlink_to_a_file_gives_its_description() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Projects/linked");
    let real = home.write(
        "shared/Cargo.toml",
        "[package]\nname = \"linked\"\ndescription = \"Read through a symlink\"\n",
    );
    home.symlink(&real, "Projects/linked/Cargo.toml");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let p = home.join("Projects");
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "babylon\t{p}/babylon\nlinked\t{p}/linked\tRead through a symlink\n",
            p = p.display()
        )
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_registry_that_is_a_pipe_fails_without_waiting_on_it() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.fifo("Projects/babylon/config/projects.toml");

    let out = home
        .babylon(["ls"])
        .dev_override(&checkout)
        .run_within(Duration::from_secs(30));

    assert_eq!(
        out.stderr,
        format!(
            "babylon: cannot read the registry {}: it is not a regular file\n",
            checkout.join(support::REGISTRY).display()
        )
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
}

#[test]
fn json_prints_the_same_data() {
    let (home, checkout) = home_with_registry(
        r#"
projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = "Task manager"
"#,
    );
    home.git_repo("SMU/x-men");

    let out = home.babylon(["ls", "--json"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert!(out.stdout.ends_with('\n'));
    let printed: serde_json::Value = serde_json::from_str(&out.stdout).expect("valid JSON");
    let h = home.path().display().to_string();
    assert_eq!(
        printed,
        json!({
            "projects": [
                { "id": "babylon", "path": format!("{h}/Projects/babylon") },
                { "id": "nodal", "path": format!("{h}/SMU/x-men"), "description": "Task manager" },
            ]
        })
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn the_install_record_locates_the_registry() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, ROOT_ONLY);
    home.install_record(&checkout);
    // A development checkout with a different registry is not used while
    // Babylon is installed.
    let dev = home.git_repo("dev/babylon");
    home.registry(&dev, "projects_root = \"~/dev\"\n");

    let out = home.babylon(["ls"]).dev_override(&dev).run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, format!("babylon\t{h}/Projects/babylon\n"));
    assert_eq!(out.code, Some(0));
}

#[test]
fn without_an_install_record_or_development_override_ls_fails() {
    let (home, _checkout) = home_with_registry(ROOT_ONLY);

    let out = home.babylon(["ls"]).run();

    let h = home.path().display();
    assert_eq!(
        out.stderr,
        format!(
            "babylon: Babylon is not installed: there is no install record at \
             {h}/.local/state/babylon/install.toml. \
             For development, set BABYLON_ROOT to a Babylon checkout.\n"
        )
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
}

#[test]
fn an_invalid_install_record_fails_naming_the_problem() {
    let (home, _checkout) = home_with_registry(ROOT_ONLY);
    home.write(support::INSTALL_RECORD, "version = \"0.1.0\"\n");

    let out = home.babylon(["ls"]).run();

    let h = home.path().display();
    assert_eq!(
        out.stderr,
        format!(
            "babylon: the install record {h}/.local/state/babylon/install.toml is invalid: \
             line 1: missing field `checkout`\n"
        )
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
}

/// Runs `ls` against `registry`, checks it failed with status 1 and printed
/// nothing on standard output, and returns its standard error and the
/// registry's path.
fn ls_with_invalid_registry(registry: &str) -> (String, String) {
    let (home, checkout) = home_with_registry(registry);
    let out = home.babylon(["ls"]).dev_override(&checkout).run();
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
    let file = checkout.join(support::REGISTRY).display().to_string();
    (out.stderr, file)
}

#[test]
fn a_registry_that_is_not_valid_toml_fails_naming_the_line() {
    let (stderr, file) = ls_with_invalid_registry("projects_root = \"~/Projects\"\n[[project]\n");
    assert!(
        stderr.starts_with(&format!(
            "babylon: the registry {file} is invalid: line 2: "
        )),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
}

#[test]
fn a_registry_with_an_unknown_key_fails_naming_it() {
    let (stderr, file) = ls_with_invalid_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"x\"\npth = \"~/x\"\n",
    );
    assert!(
        stderr.starts_with(&format!(
            "babylon: the registry {file} is invalid: line 5: unknown field `pth`"
        )),
        "{stderr}"
    );
}

#[test]
fn a_registry_without_a_projects_root_fails() {
    let (stderr, file) = ls_with_invalid_registry("ignore = []\n");
    assert_eq!(
        stderr,
        format!("babylon: the registry {file} is invalid: line 1: missing field `projects_root`\n")
    );
}

#[test]
fn a_registry_with_a_relative_path_fails() {
    let (stderr, file) = ls_with_invalid_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\npath = \"SMU/x-men\"\n",
    );
    assert_eq!(
        stderr,
        format!(
            "babylon: the registry {file} is invalid: project path `SMU/x-men` \
             is neither an absolute path nor a path starting with ~/\n"
        )
    );
}

#[test]
fn a_registry_with_a_duplicate_id_fails() {
    let (stderr, file) = ls_with_invalid_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/a\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/b\"\n",
    );
    assert_eq!(
        stderr,
        format!("babylon: the registry {file} is invalid: two projects have the ID `nodal`\n")
    );
}

#[test]
fn a_registry_ignore_entry_must_be_a_folder_name() {
    let (stderr, file) =
        ls_with_invalid_registry("projects_root = \"~/Projects\"\nignore = [\"dragunov/old\"]\n");
    assert_eq!(
        stderr,
        format!(
            "babylon: the registry {file} is invalid: ignore entry `dragunov/old` is not a \
             folder name; list folder names directly under the projects root\n"
        )
    );
}

#[test]
fn a_missing_registry_fails() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let file = checkout.join(support::REGISTRY);
    assert!(
        out.stderr.starts_with(&format!(
            "babylon: cannot read the registry {}: ",
            file.display()
        )),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
}

#[test]
fn an_unexpected_argument_is_a_usage_error() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);

    let out = home.babylon(["ls", "--all"]).dev_override(&checkout).run();

    assert!(
        out.stderr
            .starts_with("babylon: unexpected argument `--all` for ls\nusage: babylon <command>\n"),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(2));
}

#[test]
fn ls_changes_no_files() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Projects/dragunov");
    home.claude_settings(r#"{"hooks": {}, "permissions": {"allow": []}}"#);
    home.install_record(&checkout);
    let before = home.files();

    let out = home.babylon(["ls", "--json"]).run();

    assert_eq!(out.code, Some(0));
    assert_eq!(home.files(), before);
}

#[test]
fn the_committed_registry_lists_nodal_and_argus_renames_base_and_ignores_dragunov_folders() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/projects.toml");
    let committed = std::fs::read_to_string(committed).expect("the committed registry");
    home.registry(&checkout, &committed);
    // The owner's machine, in miniature.
    home.git_repo("Projects/Base");
    let dragunov = home.git_repo("Projects/dragunov");
    home.git_repo("Projects/dragunov-archive-20261116");
    home.worktree(&dragunov, "Projects/dragunov-worktrees/feature");
    // On the real machine dragunov-owner is a plain folder; as a repository
    // here, its absence shows the ignore entry at work.
    home.git_repo("Projects/dragunov-owner");
    home.git_repo("Projects/grimoire");
    home.git_repo("SMU/Y3/SPM/x-men");
    home.git_repo("SMU/Y4/FYP/avengers-fyp-is484");

    let out = home.babylon(["ls"]).dev_override(&checkout).run();

    let h = home.path().display();
    assert_eq!(out.stderr, "");
    assert_eq!(
        out.stdout,
        format!(
            "argus\t{h}/SMU/Y4/FYP/avengers-fyp-is484\n\
             babylon\t{h}/Projects/babylon\n\
             dragunov\t{h}/Projects/dragunov\n\
             grimoire\t{h}/Projects/grimoire\n\
             nodal\t{h}/SMU/Y3/SPM/x-men\n\
             omnis\t{h}/Projects/Base\n"
        )
    );
    assert_eq!(out.code, Some(0));
}

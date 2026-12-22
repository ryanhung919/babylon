//! `babylon why <path>`: which project and worktree a path belongs to, or
//! whether it is a greenfield directory (ADR 0018).

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::json;
use support::Home;

const REGISTRY: &str = r#"
projects_root = "~/Projects"
ignore = ["dragunov-archive", "dragunov-worktrees"]

[[project]]
id = "nodal"
path = "~/SMU/x-men"

[[project]]
id = "omnis"
path = "~/Projects/Base"
"#;

/// A home with a Babylon checkout at `~/Projects/babylon` holding
/// [`REGISTRY`], and three projects: `dragunov` directly under the projects
/// root, `nodal` listed outside it, and `omnis`, an override for
/// `~/Projects/Base`. Dragunov and Nodal have a manifest; Base has none.
fn fixture() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    home.git_repo("Projects/dragunov");
    home.write("Projects/dragunov/package.json", "{}\n");
    home.git_repo("SMU/x-men");
    home.write("SMU/x-men/Cargo.toml", "[package]\nname = \"nodal\"\n");
    home.git_repo("Projects/Base");
    (home, checkout)
}

/// Runs `babylon why <path>` (plus any extra arguments) with the
/// development override naming `checkout`.
fn why(home: &Home, checkout: &Path, args: &[&str]) -> support::Outcome {
    let mut all = vec!["why"];
    all.extend_from_slice(args);
    home.babylon(all).dev_override(checkout).run()
}

/// Asserts a successful run printed exactly `expected`.
fn assert_prints(out: &support::Outcome, expected: &str) {
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, expected);
    assert_eq!(out.code, Some(0));
}

#[test]
fn a_repository_directly_under_the_projects_root_is_its_own_main_checkout() {
    let (home, checkout) = fixture();
    let h = home.path().display();

    let out = why(&home, &checkout, &[&format!("{h}/Projects/dragunov")]);

    assert_prints(
        &out,
        &format!(
            "path: {h}/Projects/dragunov\n\
             project: dragunov\n\
             worktree: {h}/Projects/dragunov\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("dragunov")
        ),
    );
}

#[test]
fn a_listed_project_outside_the_root_and_an_override_inside_it_use_their_listed_ids() {
    let (home, checkout) = fixture();
    let h = home.path().display();

    let nodal = why(&home, &checkout, &[&format!("{h}/SMU/x-men")]);
    let omnis = why(&home, &checkout, &[&format!("{h}/Projects/Base")]);

    assert_prints(
        &nodal,
        &format!(
            "path: {h}/SMU/x-men\n\
             project: nodal\n\
             worktree: {h}/SMU/x-men\n\
             worktree kind: main checkout\n\
             repository: {h}/SMU/x-men/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("nodal")
        ),
    );
    // Base has no manifest, but it is listed, so it is not a greenfield
    // directory.
    assert_prints(
        &omnis,
        &format!(
            "path: {h}/Projects/Base\n\
             project: omnis\n\
             worktree: {h}/Projects/Base\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/Base/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("omnis")
        ),
    );
}

#[test]
fn a_nested_directory_and_a_file_not_yet_created_belong_to_the_enclosing_worktree() {
    let (home, checkout) = fixture();
    home.folder("Projects/dragunov/src/deep");
    home.folder("SMU/x-men/docs");
    let h = home.path().display();

    let nested = why(
        &home,
        &checkout,
        &[&format!("{h}/Projects/dragunov/src/deep")],
    );
    let new_file = why(&home, &checkout, &[&format!("{h}/SMU/x-men/docs/new.md")]);

    assert_prints(
        &nested,
        &format!(
            "path: {h}/Projects/dragunov/src/deep\n\
             project: dragunov\n\
             worktree: {h}/Projects/dragunov\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("dragunov")
        ),
    );
    assert_prints(
        &new_file,
        &format!(
            "path: {h}/SMU/x-men/docs/new.md\n\
             project: nodal\n\
             worktree: {h}/SMU/x-men\n\
             worktree kind: main checkout\n\
             repository: {h}/SMU/x-men/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("nodal")
        ),
    );
}

#[test]
fn a_linked_worktree_anywhere_on_disk_belongs_to_its_project_without_running_git() {
    let (home, checkout) = fixture();
    let dragunov = home.join("Projects/dragunov");
    home.worktree(&dragunov, "scratch/dragunov-spike");
    home.worktree(&dragunov, "Projects/dragunov-worktrees/feature");
    home.worktree(&home.join("SMU/x-men"), "tmp/nodal-fix");
    home.folder("Projects/dragunov-worktrees/feature/src");
    // A `git` that leaves a mark if anything runs it.
    let marker = home.join("git-was-run");
    let fake_git = home.write(
        "fake-bin/git",
        &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    );
    fs::set_permissions(&fake_git, fs::Permissions::from_mode(0o755)).expect("chmod");
    let h = home.path().display();
    let run = |path: String| {
        home.babylon(["why", &path])
            .dev_override(&checkout)
            .env("PATH", home.join("fake-bin"))
            .run()
    };

    let spike = run(format!("{h}/scratch/dragunov-spike"));
    let feature = run(format!("{h}/Projects/dragunov-worktrees/feature/src"));
    let nodal_fix = run(format!("{h}/tmp/nodal-fix/README.md"));

    assert_prints(
        &spike,
        &format!(
            "path: {h}/scratch/dragunov-spike\n\
             project: dragunov\n\
             worktree: {h}/scratch/dragunov-spike\n\
             worktree kind: linked worktree\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("dragunov")
        ),
    );
    // Inside an ignored folder, a worktree still belongs to its project.
    assert_prints(
        &feature,
        &format!(
            "path: {h}/Projects/dragunov-worktrees/feature/src\n\
             project: dragunov\n\
             worktree: {h}/Projects/dragunov-worktrees/feature\n\
             worktree kind: linked worktree\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("dragunov")
        ),
    );
    assert_prints(
        &nodal_fix,
        &format!(
            "path: {h}/tmp/nodal-fix/README.md\n\
             project: nodal\n\
             worktree: {h}/tmp/nodal-fix\n\
             worktree kind: linked worktree\n\
             repository: {h}/SMU/x-men/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("nodal")
        ),
    );
    assert!(!marker.exists(), "babylon ran git");
}

#[test]
fn a_worktree_whose_links_git_wrote_as_relative_paths_belongs_to_its_project() {
    let (home, checkout) = fixture();
    let worktree = home.relative_worktree(&home.join("Projects/dragunov"), "scratch/relative");
    let link = fs::read_to_string(worktree.join(".git")).expect("read .git file");
    assert!(
        !link.contains(home.path().to_str().expect("UTF-8")),
        "{link}"
    );
    let h = home.path().display();

    let out = why(&home, &checkout, &[&format!("{h}/scratch/relative")]);

    assert_prints(
        &out,
        &format!(
            "path: {h}/scratch/relative\n\
             project: dragunov\n\
             worktree: {h}/scratch/relative\n\
             worktree kind: linked worktree\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("dragunov")
        ),
    );
}

#[test]
fn a_path_spelt_in_another_case_gives_the_same_answer() {
    let (home, checkout) = fixture();
    // macOS volumes ignore case by default, as on the owner's machine and
    // CI. On a case-sensitive volume the other spelling names nothing.
    if !home.join("projects/DRAGUNOV").exists() {
        return;
    }
    let h = home.path().display();

    let out = why(
        &home,
        &checkout,
        &[&format!("{h}/projects/DRAGUNOV/new.rs")],
    );

    assert_prints(
        &out,
        &format!(
            "path: {h}/Projects/dragunov/new.rs\n\
             project: dragunov\n\
             worktree: {h}/Projects/dragunov\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("dragunov")
        ),
    );
}

#[test]
fn a_symlinked_a_relative_and_an_absolute_path_to_one_place_give_one_answer() {
    let (home, checkout) = fixture();
    home.folder("Projects/dragunov/src");
    home.symlink(&home.join("Projects/dragunov"), "links/drag");
    home.worktree(&home.join("Projects/dragunov"), "scratch/spike");
    home.symlink(&home.join("scratch/spike"), "links/spike");
    let h = home.path().display();
    let in_project = format!(
        "path: {h}/Projects/dragunov/src/main.rs\n\
         project: dragunov\n\
         worktree: {h}/Projects/dragunov\n\
         worktree kind: main checkout\n\
         repository: {h}/Projects/dragunov/.git\n\
         greenfield directory: none\n\
         {}\
         claude chain: none\n",
        support::project_default_lines("dragunov")
    );
    let in_worktree = format!(
        "path: {h}/scratch/spike\n\
         project: dragunov\n\
         worktree: {h}/scratch/spike\n\
         worktree kind: linked worktree\n\
         repository: {h}/Projects/dragunov/.git\n\
         greenfield directory: none\n\
         {}\
         claude chain: none\n",
        support::project_default_lines("dragunov")
    );

    let absolute = why(
        &home,
        &checkout,
        &[&format!("{h}/Projects/dragunov/src/main.rs")],
    );
    let through_symlink = why(&home, &checkout, &[&format!("{h}/links/drag/src/main.rs")]);
    // The binary runs from the home directory unless told otherwise.
    let relative = why(&home, &checkout, &["Projects/dragunov/src/main.rs"]);
    let dotted = home
        .babylon(["why", "../dragunov/./src/main.rs"])
        .dev_override(&checkout)
        .current_dir(&home.join("Projects/babylon"))
        .run();
    let worktree_link = why(&home, &checkout, &["links/spike"]);

    assert_prints(&absolute, &in_project);
    assert_prints(&through_symlink, &in_project);
    assert_prints(&relative, &in_project);
    assert_prints(&dotted, &in_project);
    assert_prints(&worktree_link, &in_worktree);
}

#[test]
fn a_direct_child_of_the_root_without_a_manifest_is_a_greenfield_directory() {
    let (home, checkout) = fixture();
    home.folder("Projects/sketch");
    home.git_repo("Projects/fresh-repo");
    let h = home.path().display();

    let not_created = why(&home, &checkout, &[&format!("{h}/Projects/next-idea")]);
    let plain_folder = why(
        &home,
        &checkout,
        &[&format!("{h}/Projects/sketch/src/app.py")],
    );
    let fresh_repo = why(&home, &checkout, &[&format!("{h}/Projects/fresh-repo")]);
    let root = why(&home, &checkout, &[&format!("{h}/Projects")]);

    assert_prints(
        &not_created,
        &format!(
            "path: {h}/Projects/next-idea\n\
             project: none\n\
             {}",
            support::greenfield_lines(&format!("{h}/Projects/next-idea"))
        ),
    );
    assert_prints(
        &plain_folder,
        &format!(
            "path: {h}/Projects/sketch/src/app.py\n\
             project: none\n\
             {}",
            support::greenfield_lines(&format!("{h}/Projects/sketch"))
        ),
    );
    // A git repository directly under the root is a project, and with no
    // manifest yet it is a greenfield directory as well.
    assert_prints(
        &fresh_repo,
        &format!(
            "path: {h}/Projects/fresh-repo\n\
             project: fresh-repo\n\
             worktree: {h}/Projects/fresh-repo\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/fresh-repo/.git\n\
             {}\
             claude chain: none\n",
            support::greenfield_lines(&format!("{h}/Projects/fresh-repo"))
        ),
    );
    assert_prints(
        &root,
        &format!(
            "path: {h}/Projects\n\
             project: none\n\
             {}",
            support::greenfield_lines(&format!("{h}/Projects"))
        ),
    );
}

#[test]
fn a_direct_child_with_a_manifest_is_not_a_greenfield_directory() {
    let (home, checkout) = fixture();
    home.write("Projects/rusty/Cargo.toml", "[package]\nname = \"rusty\"\n");
    home.write(
        "Projects/snake/pyproject.toml",
        "[project]\nname = \"snake\"\n",
    );
    let h = home.path().display();

    let rusty = why(&home, &checkout, &[&format!("{h}/Projects/rusty")]);
    let snake = why(&home, &checkout, &[&format!("{h}/Projects/snake/main.py")]);

    assert_prints(
        &rusty,
        &format!(
            "path: {h}/Projects/rusty\n\
             project: none\n\
             greenfield directory: none\n\
             package managers:\n\
             \x20 javascript: pnpm (Babylon's default in the folder {h}/Projects/rusty)\n\
             \x20 python: uv (Babylon's default in the folder {h}/Projects/rusty)\n"
        ),
    );
    assert_prints(
        &snake,
        &format!(
            "path: {h}/Projects/snake/main.py\n\
             project: none\n\
             greenfield directory: none\n\
             package managers:\n\
             \x20 javascript: pnpm (Babylon's default in the folder {h}/Projects/snake)\n\
             \x20 python: uv (Babylon's default in the folder {h}/Projects/snake)\n"
        ),
    );
}

#[test]
fn an_ignored_folder_and_a_repository_that_is_not_a_project_are_neither() {
    let (home, checkout) = fixture();
    home.git_repo("Projects/dragunov-archive");
    home.folder("Projects/dragunov-worktrees");
    home.git_repo("scratch/tool");
    home.write("scratch/tool/package.json", "{}\n");
    // A repository nested inside a plain folder under the root is not
    // directly under the root, so it is not a project either.
    home.write("Projects/notes/package.json", "{}\n");
    home.git_repo("Projects/notes/nested");
    let h = home.path().display();
    let neither = |path: &str| {
        format!("path: {path}\nproject: none\ngreenfield directory: none\npackage managers: none\n")
    };

    for path in [
        format!("{h}/Projects/dragunov-archive"),
        format!("{h}/Projects/dragunov-archive/src/lib.rs"),
        format!("{h}/Projects/dragunov-worktrees"),
        format!("{h}/scratch/tool"),
        format!("{h}/scratch/tool/index.js"),
        format!("{h}/Projects/notes/nested"),
        format!("{h}/elsewhere/new.txt"),
    ] {
        let out = why(&home, &checkout, &[&path]);
        assert_prints(&out, &neither(&path));
    }
}

#[test]
fn a_folder_whose_name_a_listed_project_already_uses_is_not_that_project() {
    // As in `babylon ls`, the listed project keeps the ID and the folder
    // under the root found by location is not a project.
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(
        &checkout,
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("Work/argus");
    home.git_repo("Projects/argus");
    home.write("Projects/argus/package.json", "{}\n");
    let h = home.path().display();

    let listed = why(&home, &checkout, &[&format!("{h}/Work/argus")]);
    let shadowed = why(&home, &checkout, &[&format!("{h}/Projects/argus")]);

    assert_prints(
        &listed,
        &format!(
            "path: {h}/Work/argus\n\
             project: argus\n\
             worktree: {h}/Work/argus\n\
             worktree kind: main checkout\n\
             repository: {h}/Work/argus/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("argus")
        ),
    );
    assert_prints(
        &shadowed,
        &format!(
            "path: {h}/Projects/argus\n\
             project: none\n\
             greenfield directory: none\n\
             package managers: none\n"
        ),
    );
}

#[test]
fn json_prints_the_same_answers() {
    let (home, checkout) = fixture();
    home.worktree(&home.join("Projects/dragunov"), "scratch/spike");
    let h = home.path().display();

    let project = why(
        &home,
        &checkout,
        &["--json", &format!("{h}/scratch/spike/a.rs")],
    );
    let fresh = why(&home, &checkout, &[&format!("{h}/Projects/Base"), "--json"]);
    let greenfield = why(&home, &checkout, &[&format!("{h}/Projects/idea"), "--json"]);
    let neither = why(&home, &checkout, &[&format!("{h}/scratch"), "--json"]);

    let parse = |out: &support::Outcome| -> serde_json::Value {
        assert_eq!(out.stderr, "");
        assert_eq!(out.code, Some(0));
        assert!(out.stdout.ends_with('\n') && out.stdout.lines().count() == 1);
        serde_json::from_str(&out.stdout).expect("valid JSON")
    };
    assert_eq!(
        parse(&project),
        json!({
            "path": format!("{h}/scratch/spike/a.rs"),
            "project": {
                "id": "dragunov",
                "worktree": format!("{h}/scratch/spike"),
                "worktree_kind": "linked",
                "repository": format!("{h}/Projects/dragunov/.git"),
                "chains": {"claude": []},
            },
            "greenfield_directory": null,
            "package_managers": [
                {"ecosystem": "javascript", "manager": "pnpm", "evidence": "Babylon's default in project `dragunov`"},
                {"ecosystem": "python", "manager": "uv", "evidence": "Babylon's default in project `dragunov`"},
            ],
        })
    );
    assert_eq!(
        parse(&fresh),
        json!({
            "path": format!("{h}/Projects/Base"),
            "project": {
                "id": "omnis",
                "worktree": format!("{h}/Projects/Base"),
                "worktree_kind": "main",
                "repository": format!("{h}/Projects/Base/.git"),
                "chains": {"claude": []},
            },
            "greenfield_directory": null,
            "package_managers": [
                {"ecosystem": "javascript", "manager": "pnpm", "evidence": "Babylon's default in project `omnis`"},
                {"ecosystem": "python", "manager": "uv", "evidence": "Babylon's default in project `omnis`"},
            ],
        })
    );
    let default = format!("Babylon's default in the greenfield directory {h}/Projects/idea");
    assert_eq!(
        parse(&greenfield),
        json!({
            "path": format!("{h}/Projects/idea"),
            "project": null,
            "greenfield_directory": format!("{h}/Projects/idea"),
            "package_managers": [
                {"ecosystem": "javascript", "manager": "pnpm", "evidence": default},
                {"ecosystem": "python", "manager": "uv", "evidence": default},
                {"ecosystem": "task runner", "manager": "just", "evidence": default},
            ],
        })
    );
    assert_eq!(
        parse(&neither),
        json!({
            "path": format!("{h}/scratch"),
            "project": null,
            "greenfield_directory": null,
            "package_managers": [],
        })
    );
}

#[test]
fn why_changes_nothing_on_disk() {
    let (home, checkout) = fixture();
    home.worktree(&home.join("Projects/dragunov"), "scratch/spike");
    let h = home.path().display();
    let before = home.files();

    for args in [
        vec![format!("{h}/scratch/spike")],
        vec![format!("{h}/Projects/idea/new.txt"), "--json".to_string()],
        vec![format!("{h}/elsewhere")],
    ] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = why(&home, &checkout, &args);
        assert_eq!(out.code, Some(0), "{}", out.stderr);
    }

    assert_eq!(home.files(), before);
}

#[test]
fn why_needs_exactly_one_path() {
    let (home, checkout) = fixture();

    for args in [
        &[][..],
        &["a", "b"][..],
        &["--json"][..],
        &["--json", "a", "--json"][..],
    ] {
        let out = why(&home, &checkout, args);
        assert_eq!(out.stdout, "");
        assert_eq!(out.code, Some(2), "{args:?}: {}", out.stderr);
    }
}

#[test]
fn an_invalid_registry_is_a_failure_naming_it() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    let file = home.registry(&checkout, "projects_root = 3\n");

    let out = why(&home, &checkout, &[&home.path().display().to_string()]);

    assert!(
        out.stderr.starts_with(&format!(
            "babylon: the registry {} is invalid: ",
            file.display()
        )),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(1));
}

#[test]
fn a_symlinked_child_of_the_root_is_the_project_ls_lists_under_its_name() {
    let (home, checkout) = fixture();
    let repo = home.git_repo("elsewhere/repo");
    home.write("elsewhere/repo/package.json", "{}\n");
    home.symlink(&repo, "Projects/alias");
    home.worktree(&repo, "scratch/alias-fix");
    let h = home.path().display();

    let listing = home.babylon(["ls"]).dev_override(&checkout).run();
    let inside = why(&home, &checkout, &[&format!("{h}/Projects/alias/index.js")]);
    let worktree = why(&home, &checkout, &[&format!("{h}/scratch/alias-fix")]);

    assert!(
        listing
            .stdout
            .contains(&format!("alias\t{h}/Projects/alias\n")),
        "{}",
        listing.stdout
    );
    assert_prints(
        &inside,
        &format!(
            "path: {h}/elsewhere/repo/index.js\n\
             project: alias\n\
             worktree: {h}/elsewhere/repo\n\
             worktree kind: main checkout\n\
             repository: {h}/elsewhere/repo/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("alias")
        ),
    );
    assert_prints(
        &worktree,
        &format!(
            "path: {h}/scratch/alias-fix\n\
             project: alias\n\
             worktree: {h}/scratch/alias-fix\n\
             worktree kind: linked worktree\n\
             repository: {h}/elsewhere/repo/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("alias")
        ),
    );
}

#[test]
fn a_git_link_that_is_a_pipe_or_an_endless_device_does_not_hang_resolution() {
    let (home, checkout) = fixture();
    let dragunov = home.join("Projects/dragunov");
    // `.git` as a named pipe, and as a symlink to a device that never ends.
    home.fifo("Projects/dragunov/vendor/pipe/.git");
    home.symlink(Path::new("/dev/zero"), "Projects/dragunov/vendor/zero/.git");
    // A linked worktree whose `commondir` file is a named pipe.
    home.worktree(&dragunov, "scratch/piped");
    let commondir = dragunov.join(".git/worktrees/piped/commondir");
    fs::remove_file(&commondir).expect("remove commondir");
    home.fifo("Projects/dragunov/.git/worktrees/piped/commondir");
    let h = home.path().display();
    let deadline = std::time::Duration::from_secs(5);
    let run = |path: String| {
        home.babylon(["why", &path])
            .dev_override(&checkout)
            .run_within(deadline)
    };

    let pipe = run(format!("{h}/Projects/dragunov/vendor/pipe/a.rs"));
    let zero = run(format!("{h}/Projects/dragunov/vendor/zero"));
    let piped = run(format!("{h}/scratch/piped"));

    // An unusable `.git` is no repository, so the enclosing project's
    // worktree answers.
    let in_dragunov = |path: &str| {
        format!(
            "path: {path}\n\
             project: dragunov\n\
             worktree: {h}/Projects/dragunov\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("dragunov")
        )
    };
    assert_prints(
        &pipe,
        &in_dragunov(&format!("{h}/Projects/dragunov/vendor/pipe/a.rs")),
    );
    assert_prints(
        &zero,
        &in_dragunov(&format!("{h}/Projects/dragunov/vendor/zero")),
    );
    assert_prints(
        &piped,
        &format!(
            "path: {h}/scratch/piped\nproject: none\ngreenfield directory: none\npackage managers: none\n"
        ),
    );
}

#[test]
fn a_repository_inside_a_project_that_is_no_project_resolves_to_the_enclosing_one() {
    let (home, checkout) = fixture();
    let dragunov = home.join("Projects/dragunov");
    let library = home.git_repo("elsewhere/library");
    home.submodule(&dragunov, &library, "libs/library");
    home.git_repo("Projects/dragunov/vendor/nested");
    home.write("Projects/dragunov/stale/.git", "not a git link\n");
    let spike = home.worktree(&dragunov, "scratch/spike");
    home.git_repo("scratch/spike/vendor/nested");
    let h = home.path().display();
    let in_dragunov = |path: &str, managers: &str| {
        format!(
            "path: {path}\n\
             project: dragunov\n\
             worktree: {h}/Projects/dragunov\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             {managers}\
             claude chain: none\n"
        )
    };

    // The project's defaults are not for a repository nested in it.
    let none = "package managers: none\n";
    let defaults = support::project_default_lines("dragunov");
    for (path, managers) in [
        (
            format!("{h}/Projects/dragunov/libs/library/src/lib.rs"),
            none,
        ),
        (format!("{h}/Projects/dragunov/vendor/nested"), none),
        (format!("{h}/Projects/dragunov/stale/file.txt"), &defaults),
    ] {
        let out = why(&home, &checkout, &[&path]);
        assert_prints(&out, &in_dragunov(&path, managers));
    }
    let in_spike = why(
        &home,
        &checkout,
        &[&format!("{h}/scratch/spike/vendor/nested")],
    );
    assert_prints(
        &in_spike,
        &format!(
            "path: {}/vendor/nested\n\
             project: dragunov\n\
             worktree: {}\n\
             worktree kind: linked worktree\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             package managers: none\n\
             claude chain: none\n",
            spike.display(),
            spike.display()
        ),
    );
}

#[test]
fn a_nested_repository_that_is_a_project_itself_wins_over_the_enclosing_one() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(
        &checkout,
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"inner\"\npath = \"~/Projects/dragunov/tools/inner\"\n",
    );
    home.git_repo("Projects/dragunov");
    home.write("Projects/dragunov/package.json", "{}\n");
    home.git_repo("Projects/dragunov/tools/inner");
    let h = home.path().display();

    let out = why(
        &home,
        &checkout,
        &[&format!("{h}/Projects/dragunov/tools/inner/x")],
    );

    assert_prints(
        &out,
        &format!(
            "path: {h}/Projects/dragunov/tools/inner/x\n\
             project: inner\n\
             worktree: {h}/Projects/dragunov/tools/inner\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/dragunov/tools/inner/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain: none\n",
            support::project_default_lines("inner")
        ),
    );
}

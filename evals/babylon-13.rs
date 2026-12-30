//! What ticket #13 asks for, `babylon why`. Written from
//! the ticket alone: it checks no wording and no choice that the ticket leaves
//! open.

mod support;

use std::path::{Path, PathBuf};

use support::{Home, Outcome};

const REGISTRY: &str = r#"
projects_root = "~/Projects"
ignore = ["old"]

[[project]]
id = "nodal"
path = "~/SMU/x-men"
"#;

fn home() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    for project in ["Projects/web", "SMU/x-men", "Projects/old", "Elsewhere/lib"] {
        home.git_repo(project);
        home.write(&format!("{project}/package.json"), "{}\n");
    }
    (home, checkout)
}

#[track_caller]
fn why(home: &Home, checkout: &Path, path: &str) -> Outcome {
    let path = home.join(path);
    let path = path.to_str().expect("UTF-8");
    let out = home.babylon(["why", path]).dev_override(checkout).run();
    assert_eq!(out.code, Some(0), "{path}: {}", out.stderr);
    out
}

/// It names the project and the worktree.
#[track_caller]
fn says(out: &Outcome, project: &str, worktree: &Path) {
    for text in [project, worktree.to_str().expect("UTF-8")] {
        assert!(out.stdout.contains(text), "{text}: {}", out.stdout);
    }
}

#[test]
fn a_path_in_a_project_gives_its_id_and_worktree() {
    let (home, checkout) = home();
    home.folder("Projects/web/src/deep");
    let web = home.join("Projects/web");
    for path in [
        "Projects/web",
        "Projects/web/src/deep",
        "Projects/web/src/new.txt",
    ] {
        says(&why(&home, &checkout, path), "web", &web);
    }
    let nodal = home.join("SMU/x-men");
    says(&why(&home, &checkout, "SMU/x-men"), "nodal", &nodal);
}

#[test]
fn a_linked_worktree_belongs_to_its_project_and_git_is_not_run() {
    let (home, checkout) = home();
    let worktree = home.worktree(&home.join("Projects/web"), "trees/feature");
    let marker = home.join("git-ran");
    let git = home.write(
        "bin/git",
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(git, mode).expect("make it a program");
    let out = home
        .babylon(["why", worktree.to_str().expect("UTF-8")])
        .dev_override(&checkout)
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", home.join("bin").display()),
        )
        .run();
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    says(&out, "web", &worktree);
    // Without the path, what is left differs by the kind of worktree.
    let kind = |out: &Outcome, path: &Path| {
        let path = path.to_str().expect("UTF-8");
        out.stdout.replace(path, "PATH")
    };
    let web = home.join("Projects/web");
    let main = why(&home, &checkout, "Projects/web");
    assert_ne!(kind(&out, &worktree), kind(&main, &web));
    assert!(!marker.exists());
}

#[test]
fn a_symlink_and_a_relative_path_lead_to_the_same_answer() {
    let (home, checkout) = home();
    let web = home.join("Projects/web");
    home.symlink(&web, "Elsewhere/link");
    says(&why(&home, &checkout, "Elsewhere/link"), "web", &web);
    let out = home
        .babylon(["why", "../web/package.json"])
        .dev_override(&checkout)
        .current_dir(&home.join("Projects/babylon"))
        .run();
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    says(&out, "web", &web);
}

#[test]
fn a_new_folder_is_greenfield_and_an_ignored_or_foreign_one_is_neither() {
    let (home, checkout) = home();
    home.folder("Projects/idea");
    home.git_repo("Projects/fresh");
    // The kind of answer: what is left without the path.
    let kind = |path: &str| {
        let out = why(&home, &checkout, path).stdout;
        out.replace(home.join(path).to_str().expect("UTF-8"), "PATH")
    };
    let greenfield = kind("Projects/idea");
    assert!(greenfield.contains("greenfield"), "{greenfield}");
    let fresh = kind("Projects/fresh");
    assert!(fresh.contains("greenfield"), "{fresh}");
    for path in ["Elsewhere/lib", "Projects/old", "Projects/web"] {
        assert_ne!(kind(path), greenfield, "{path}");
    }
}

#[test]
fn json_holds_the_same_answer_and_nothing_is_changed() {
    let (home, checkout) = home();
    let web = home.join("Projects/web");
    let before = home.files();
    let out = home
        .babylon(["why", web.to_str().expect("UTF-8"), "--json"])
        .dev_override(&checkout)
        .run();
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let answer: serde_json::Value = serde_json::from_str(&out.stdout).expect("JSON");
    let answer = answer.to_string();
    for text in ["\"web\"", web.to_str().expect("UTF-8")] {
        assert!(answer.contains(text), "{text}: {answer}");
    }
    assert!(home.files() == before);
}

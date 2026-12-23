//! The names and folders `babylon init` refuses, a dry run too, with nothing
//! changed.

use std::path::Path;

use crate::machine::Machine;

/// The manifest of every stack. Each says that a folder is a project,
/// whatever profile is asked for.
const MANIFESTS: [&str; 3] = ["Cargo.toml", "package.json", "pyproject.toml"];

/// Asserts that `demo` is refused with `reason`, and nothing has changed.
#[track_caller]
fn assert_demo_refused(machine: &Machine, reason: &str) {
    let before = machine.files();
    for dry_run in [&[][..], &["--dry-run"]] {
        let args = [&["init", "demo", "--python", "--local"], dry_run].concat();
        let out = machine.babylon(&args);
        machine.assert_refused(&before, &out, &format!("babylon: {reason}\n"));
    }
}

/// Asserts that nothing stands in the way of `demo`.
#[track_caller]
fn assert_demo_accepted(machine: &Machine) {
    let out = machine.babylon(&["init", "demo", "--python", "--local", "--dry-run"]);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert!(out.stdout.contains("`uv init`"), "{out:?}");
}

#[test]
fn an_established_project_of_any_stack_is_refused() {
    let assert_established = |machine: &Machine, manifest: &str| {
        let reason = format!(
            "{} holds an established project, by its {manifest}, and init changes nothing in one",
            machine.demo()
        );
        assert_demo_refused(machine, &reason);
    };
    for manifest in MANIFESTS {
        // In no repository, in one without a commit, and in one with one.
        let machine = Machine::new();
        machine
            .home
            .write(&format!("Projects/demo/{manifest}"), "{}\n");
        assert_established(&machine, manifest);
        let demo = machine.home.git_repo("Projects/demo");
        assert_established(&machine, manifest);
        machine.home.commit_all(&demo);
        assert_established(&machine, manifest);

        // Below the root, where the repository tracks it.
        let machine = Machine::new();
        let demo = machine.home.git_repo("Projects/demo");
        let below = format!("services/api/{manifest}");
        machine
            .home
            .write(&format!("Projects/demo/{below}"), "{}\n");
        assert_demo_accepted(&machine);
        machine.home.commit_all(&demo);
        assert_established(&machine, &below);
    }
}

#[test]
fn a_folder_in_another_repository_is_refused() {
    let inside = |machine: &Machine, repository: &Path| {
        let reason = format!(
            "{} is inside the repository {}, and init creates no repository in another one",
            machine.demo(),
            repository.display()
        );
        assert_demo_refused(machine, &reason);
    };

    // The projects root itself, and one further up. The folder is not there,
    // then has a repository of its own.
    for around in ["Projects", ""] {
        let machine = Machine::new();
        let repository = machine.home.git_repo(around);
        let repository = repository.components().collect::<std::path::PathBuf>();
        inside(&machine, &repository);
        machine.home.git_repo("Projects/demo");
        inside(&machine, &repository);
    }

    // A symlink into one.
    let machine = Machine::new();
    let other = machine.home.git_repo("other");
    let below = machine.home.folder("other/below");
    machine.home.symlink(&below, "Projects/demo");
    inside(&machine, &other);
}

/// `init` would make a repository around it.
#[test]
fn a_folder_that_holds_a_repository_is_refused() {
    let holds = |machine: &Machine| {
        let reason = format!(
            "{0} holds the repository {0}/api, and init starts no project around another one",
            machine.demo()
        );
        assert_demo_refused(machine, &reason);
    };

    // One with a `.git` folder, in a folder and in the owner's repository.
    let machine = Machine::new();
    machine.home.git_repo("Projects/demo/api");
    holds(&machine);
    machine.home.git_repo("Projects/demo");
    holds(&machine);

    // One with a `.git` file.
    let machine = Machine::new();
    let other = machine.home.git_repo("other");
    machine.home.worktree(&other, "Projects/demo/api");
    holds(&machine);

    // A symlink is a link in the project, wherever it leads.
    let machine = Machine::new();
    let other = machine.home.git_repo("other");
    machine.home.symlink(&other, "Projects/demo/api");
    machine.home.folder("Projects/demo/docs");
    machine.home.write("Projects/demo/notes.txt", "notes\n");
    assert_demo_accepted(&machine);
}

#[test]
fn a_name_the_registry_ignores_or_gives_to_another_project_is_refused() {
    let machine = Machine::new();
    let register = |lines: &str| {
        let registry = format!("projects_root = \"~/Projects\"\n{lines}");
        machine.home.registry(&machine.checkout, &registry);
    };
    let elsewhere = machine.home.join("elsewhere");
    for (lines, reason) in [
        (
            "ignore = [\"demo\"]\n",
            "the registry ignores the folder of that name".to_string(),
        ),
        (
            "[[project]]\nid = \"demo\"\npath = \"~/elsewhere\"\n",
            format!(
                "the registry gives it to the project at {}",
                elsewhere.display()
            ),
        ),
        (
            "[[project]]\nid = \"shop\"\npath = \"~/Projects/demo\"\n",
            "the registry lists the folder of that name as the project `shop`".to_string(),
        ),
    ] {
        register(lines);
        assert_demo_refused(
            &machine,
            &format!("`demo` cannot be a project's name: {reason}"),
        );
    }

    // An entry for this very project says only more about it.
    register("[[project]]\npath = \"~/Projects/demo\"\ndescription = \"A demo\"\n");
    assert_demo_accepted(&machine);
}

/// On a disk that ignores case the folder `Demo` is there as `demo` too. On
/// another one the two have nothing to do with each other.
#[test]
fn a_folder_spelled_otherwise_is_not_used() {
    let machine = Machine::new();
    machine.home.folder("Projects/Demo");

    if machine.home.join("Projects/demo").exists() {
        assert_demo_refused(
            &machine,
            "`demo` cannot be a project's name: the folder there is spelled `Demo`",
        );
    } else {
        assert_demo_accepted(&machine);
    }
}

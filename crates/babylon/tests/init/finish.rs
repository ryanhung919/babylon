//! The last steps of a run: the project's own setup and check, and the first
//! commit, made of a project that passed.

use crate::machine::{IDENTITY, Machine};
use crate::overlays::{fails, said, succeeds};
use crate::support::changes;

const INIT: [&str; 4] = ["init", "demo", "--python", "--local"];

/// What is in a file of the owner's that the project's linter refuses.
const UNUSED_IMPORT: &str = "import os\n";

#[test]
fn a_run_ends_with_the_whole_scaffold_in_one_commit_of_the_owner() {
    let machine = Machine::new();
    machine.add_lefthook();

    machine.create_demo();

    assert_eq!(
        machine.git_says(&["log", "main", "--format=%s|%b|%an <%ae>|%cn <%ce>"]),
        "chore: scaffold the project||Test <test@example.com>|Test <test@example.com>"
    );
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
    assert_eq!(machine.home.read(".gitconfig"), IDENTITY);
    // Its dependencies are installed and its hooks active.
    succeeds(&machine.in_demo(".venv/bin/ruff", &["--version"]));
    machine.home.write("Projects/demo/notes.txt", "notes\n");
    machine.stage();
    fails(&machine.commit("Notes"), "is not a Conventional Commit");
}

/// The hook of the project's `lefthook.yml` sees the commit `init` makes.
#[test]
fn the_first_commit_goes_through_the_projects_hooks() {
    let machine = Machine::new();
    machine.add_lefthook();
    let log = machine.home.join("hook-log");
    machine.home.write(
        "Projects/demo/lefthook.yml",
        &format!(
            "commit-msg:\n  jobs:\n    - run: cat \"{{1}}\" >> '{0}'\n    \
             - run: sh scripts/check-commit-msg.sh \"{{1}}\"\n\
             pre-commit:\n  jobs:\n    - run: test ! -e refuse\n",
            log.display()
        ),
    );
    machine.home.write("Projects/demo/refuse", "");

    let out = machine.babylon(&INIT);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
    assert!(
        out.stderr.starts_with(
            "babylon: init stopped at the step `commit`: `git commit --quiet --message chore: \
             scaffold the project` failed (exit status: 1)\n"
        ),
        "{out:?}"
    );
    std::fs::remove_file(machine.home.join("Projects/demo/refuse")).expect("remove it");
    machine.create_demo();
    assert_eq!(
        machine.home.read("hook-log"),
        "chore: scaffold the project\n"
    );
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
}

#[test]
fn a_failed_check_leaves_no_commit_and_shows_what_it_said() {
    let machine = Machine::new();
    let bad = "Projects/demo/src/demo/bad.py";
    machine.home.write(bad, UNUSED_IMPORT);

    // The next run checks again: it resumes at the step that failed.
    for _ in 0..2 {
        let out = machine.babylon(&INIT);

        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
        assert!(
            out.stderr.starts_with(
                "babylon: init stopped at the step `check`: `just check` failed (exit status: 1)\n"
            ),
            "{out:?}"
        );
        assert!(out.stderr.contains("F401"), "{out:?}");
        assert!(
            out.stderr.ends_with(
                "\nOnce that is fixed, run the same command again: it resumes at this step.\n"
            ),
            "{out:?}"
        );
        assert_eq!(
            machine.git_says(&["for-each-ref"]),
            "",
            "there is no commit"
        );
    }

    std::fs::remove_file(machine.home.join(bad)).expect("remove the bad file");
    machine.create_demo();
    assert_eq!(
        machine.git_says(&["log", "--format=%s"]),
        "chore: scaffold the project"
    );
}

#[test]
fn a_failed_setup_is_named_with_what_it_said() {
    let machine = Machine::new();
    machine.home.write(
        "Projects/demo/justfile",
        "setup:\n    @echo no room >&2; exit 4\n",
    );

    let out = machine.babylon(&INIT);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
    assert!(
        out.stderr.starts_with(
            "babylon: init stopped at the step `setup`: `just setup` failed (exit status: 4)\n\
             no room\n"
        ),
        "{out:?}"
    );
    assert_eq!(machine.git_says(&["for-each-ref"]), "");
}

/// Git would make an identity up from the machine's names, which is not the
/// owner's.
#[test]
fn a_missing_identity_is_found_before_anything_is_created() {
    let machine = Machine::new();
    // One of the folder `babylon` is called from does not count.
    let elsewhere = machine.home.git_repo("elsewhere");
    for (key, value) in [("user.name", "Other"), ("user.email", "other@example.com")] {
        machine.home.git(&elsewhere, ["config", key, value]);
    }
    for global in ["", "[user]\n\tname = Test\n", "[user]\n\temail = t@e.com\n"] {
        machine.home.write(".gitconfig", global);
        let before = machine.files();
        for dry_run in [&[][..], &["--dry-run"]] {
            let out = machine
                .prepared(&machine.path(), &[&INIT[..], dry_run].concat())
                .current_dir(&elsewhere)
                .run();
            machine.assert_refused(
                &before,
                &out,
                "babylon: init stopped at the step `preflight`: git has no name and email \
                 address for the first commit: they are the settings `user.name` and \
                 `user.email`\n\
                 Once that is fixed, run the same command again: it resumes at this step.\n",
            );
        }
    }
}

/// The owner's folder holds a repository with an identity of its own, and
/// the machine has none.
#[test]
fn an_identity_and_signing_set_in_the_projects_repository_are_used() {
    let machine = Machine::new();
    machine.home.write(".gitconfig", "");
    // Stands in for a signing program: git takes what it prints for the
    // signature when it reports one.
    machine.stand_in(
        "sign",
        "cat >/dev/null; echo '[GNUPG:] SIG_CREATED ' >&2; echo signed-by-the-owner",
    );
    let demo = machine.home.folder("Projects/demo");
    let sign = machine.home.join("sign").display().to_string();
    machine.home.git(&demo, ["init", "--quiet"]);
    for (key, value) in [
        ("user.name", "Own"),
        ("user.email", "own@example.com"),
        ("commit.gpgSign", "true"),
        ("gpg.program", &sign),
    ] {
        machine.home.git(&demo, ["config", key, value]);
    }

    machine.create_demo();

    let commit = machine.git_says(&["cat-file", "commit", "HEAD"]);
    assert!(
        commit.contains("\nauthor Own <own@example.com> "),
        "{commit}"
    );
    assert!(
        commit.contains("\ngpgsig signed-by-the-owner\n"),
        "{commit}"
    );
}

/// The owner started a repository before the project: a commit without the
/// manifest is not the scaffold's.
#[test]
fn a_repository_with_a_commit_of_the_owner_gets_the_scaffold_as_its_next() {
    let machine = Machine::new();
    machine.home.write("Projects/demo/notes.txt", "notes\n");
    let demo = machine.home.join("Projects/demo");
    machine
        .home
        .git(&demo, ["init", "--quiet", "--initial-branch=main"]);
    machine.home.commit_all(&demo);

    machine.create_demo();

    assert_eq!(
        machine.git_says(&["log", "--format=%s"]),
        "chore: scaffold the project\na commit"
    );
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
}

/// What follows the first commit is the owner's work.
#[test]
fn a_run_on_a_finished_project_checks_and_commits_nothing() {
    let machine = Machine::new();
    machine.create_demo();
    machine
        .home
        .write("Projects/demo/src/demo/work.py", UNUSED_IMPORT);
    // No commit is made, so no identity is needed either.
    machine.home.write(".gitconfig", "");
    let before = machine.files();

    let out = machine.babylon(&INIT);

    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(
        out.stdout,
        format!("nothing to do: demo\t{}\n", machine.demo())
    );
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

/// Git tells a hook it starts which repository and index it works on. A run
/// from one must not stage or commit there.
#[test]
fn a_run_from_a_hook_of_another_repository_leaves_that_one_alone() {
    let machine = Machine::new();
    machine.add_lefthook();
    let other = machine.home.git_repo("other");
    machine.home.write("other/file", "text\n");
    machine.home.git(&other, ["add", "file"]);
    let before = machine.files();

    let out = machine
        .prepared(&machine.path(), &INIT)
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_WORK_TREE", &other)
        .env("GIT_INDEX_FILE", other.join(".git/index"))
        .run();

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    let touched: Vec<String> = changes(&before, &machine.files())
        .into_iter()
        .filter(|change| change.contains(" other"))
        .collect();
    assert_eq!(touched, Vec::<String>::new());
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
    let hooks = machine.in_demo("ls", &[".git/hooks/pre-commit", ".git/hooks/commit-msg"]);
    assert!(hooks.status.success(), "{}", said(&hooks));
}

//! The last steps of a run: the project's own setup and check, and the first
//! commit, made of a project that passed.

use crate::machine::{IDENTITY, Machine, NO_LEFTHOOK};
use crate::overlays::{FILES, fails, said, succeeds};
use crate::support::changes;

const INIT: [&str; 4] = ["init", "demo", "--python", "--local"];

/// A global Git configuration whose one identity is that of `~/included`, for
/// the repositories under the projects root.
const CONDITIONAL: &str = "[includeIf \"gitdir:~/Projects/\"]\n\tpath = ~/included\n";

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
        let failure = out.stderr.strip_prefix(NO_LEFTHOOK).expect("the warnings");
        assert!(
            failure.starts_with(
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

/// A global `core.hooksPath` keeps `lefthook` from activating the hooks. That
/// is the one line of a successful setup the owner is told.
#[test]
fn hooks_that_are_not_active_are_told_on_standard_error() {
    let machine = Machine::new();
    machine.add_lefthook();
    let global = format!("{IDENTITY}[core]\n\thooksPath = ~/hooks\n");
    machine.home.write(".gitconfig", &global);

    let out = machine.babylon(&INIT);

    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(
        out.stderr,
        "setup: warning: the Git hooks are not active, so none checks a commit here.\n"
    );
    assert_eq!(out.stdout, format!("created demo\t{}\n", machine.demo()));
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

/// Git reads such an include only in a repository in the folder it names, and
/// none is there before the run.
#[test]
fn an_identity_from_a_conditional_include_is_used() {
    let machine = Machine::new();
    machine.home.write(".gitconfig", CONDITIONAL);
    machine.home.write(
        "included",
        "[user]\n\tname = Included\n\temail = included@example.com\n",
    );
    let before = machine.files();

    let dry_run = machine.babylon(&[&INIT[..], &["--dry-run"]].concat());

    assert_eq!(
        (dry_run.code, dry_run.stderr.as_str()),
        (Some(0), ""),
        "{dry_run:?}"
    );
    let left = "create a Git repository in it, on main, with push.autoSetupRemote set\n\
                mark the project as unfinished, in its .git folder\n\
                check that Git has a name and email address for the first commit there\n\
                run `uv init` in it";
    assert!(dry_run.stdout.contains(left), "{dry_run:?}");
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());

    machine.create_demo();

    assert_eq!(
        machine.git_says(&["log", "main", "--format=%s|%an <%ae>|%cn <%ce>"]),
        "chore: scaffold the project|Included <included@example.com>|\
         Included <included@example.com>"
    );
}

/// The include gives no identity, or is for another folder.
#[test]
fn an_identity_missing_from_the_repository_stops_the_run_before_the_initializer() {
    for global in [
        CONDITIONAL,
        "[includeIf \"gitdir:~/work/\"]\n\tpath = ~/included\n",
    ] {
        let machine = Machine::new();
        machine.home.write(".gitconfig", global);
        if global != CONDITIONAL {
            machine.home.write("included", IDENTITY);
        }
        // The next run finds the repository, and stops as well.
        for step in ["identity", "preflight"] {
            let out = machine.babylon(&INIT);

            assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
            assert_eq!(
                out.stderr,
                format!(
                    "babylon: init stopped at the step `{step}`: git has no name and email \
                     address for the first commit: they are the settings `user.name` and \
                     `user.email`\n\
                     Once that is fixed, run the same command again: it resumes at this step.\n"
                )
            );
            assert_eq!(machine.demo_entries(), [".git"]);
        }

        machine.home.write(".gitconfig", IDENTITY);
        machine.create_demo();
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
    let settings = machine.git_says(&["config", "--local", "--list"]);

    machine.create_demo();

    assert_eq!(
        machine.git_says(&["config", "--local", "--list"]),
        format!("{settings}\npush.autosetupremote=true")
    );
    assert_eq!(machine.home.read(".gitconfig"), "");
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

/// The ignore file of the machine is for the owner's own files, which stay
/// out, and a file the owner committed before stays in.
#[test]
fn a_file_the_machine_ignores_is_committed_when_the_project_was_given_it() {
    let machine = Machine::new();
    machine.home.write("Projects/demo/old.log", "log\n");
    let demo = machine.home.join("Projects/demo");
    machine
        .home
        .git(&demo, ["init", "--quiet", "--initial-branch=main"]);
    machine.home.commit_all(&demo);
    machine.home.write("Projects/demo/new.log", "log\n");
    machine.home.write(
        ".config/git/ignore",
        "*.log\n*.lock\n*.toml\n.*\nsrc/\nscripts/\ntests/\njustfile\n*.md\nlefthook.yml\n",
    );
    // A run that is stopped with some of the files in place loses none.
    machine.home.folder("Projects/demo/tests");
    machine.home.set_mode("Projects/demo/tests", 0o555);
    let out = machine.babylon(&INIT);
    machine.home.set_mode("Projects/demo/tests", 0o755);
    assert!(
        out.stderr
            .starts_with("babylon: init stopped at the step `overlay`: cannot move "),
        "{out:?}"
    );

    machine.create_demo();

    assert_eq!(
        machine.git_says(&["ls-tree", "-r", "--name-only", "main"]),
        ".github/workflows/ci.yml\n.gitignore\n.python-version\n.worktreeinclude\nAGENTS.md\n\
         CLAUDE.md\nREADME.md\njustfile\nlefthook.yml\nold.log\npyproject.toml\npytest.toml\n\
         ruff.toml\nscripts/check-commit-msg.sh\nscripts/setup.sh\nsrc/demo/__init__.py\n\
         tests/test_main.py\nty.toml\nuv.lock"
    );
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
}

/// A file of the owner's at a path the project is given one at is the
/// owner's alone where the project's own ignore file, or the machine's,
/// lists it. What `init` writes itself is in the commit all the same.
#[test]
fn an_ignored_file_of_the_owner_stays_out_of_the_commit() {
    for ignored_by in ["Projects/demo/.gitignore", ".config/git/ignore"] {
        let machine = Machine::new();
        machine.home.write("Projects/demo/AGENTS.md", "private\n");
        machine
            .home
            .write(ignored_by, "AGENTS.md\nCLAUDE.md\nuv.lock\n");

        machine.create_demo();

        let given: Vec<&str> = FILES.lines().filter(|file| *file != "AGENTS.md").collect();
        assert_eq!(
            machine.git_says(&["ls-tree", "-r", "--name-only", "main"]),
            given.join("\n"),
            "{ignored_by}"
        );
        assert_eq!(machine.home.read("Projects/demo/AGENTS.md"), "private\n");
        assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
    }
}

/// The stand-in for `uv` writes a file that its own `.gitignore` lists, and
/// does not know the step after.
#[test]
fn a_file_the_initializer_itself_ignores_stays_out() {
    let machine = Machine::new();
    machine.home.write(".config/git/ignore", "given\n");
    let path = machine.fake_uv(
        "echo local > .gitignore; echo text > local; echo text > given; \
         echo '[project]' > pyproject.toml",
    );

    let out = machine.babylon_with(&path, &INIT);

    assert!(
        out.stderr
            .starts_with("babylon: init stopped at the step `dependencies`: "),
        "{out:?}"
    );
    assert_eq!(
        machine.git_says(&["ls-files", "given", "local", "pyproject.toml"]),
        "given\npyproject.toml"
    );
    assert!(machine.home.join("Projects/demo/local").is_file());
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
    // Nor is one made around a repository.
    machine.home.git_repo("Projects/demo/vendor");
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

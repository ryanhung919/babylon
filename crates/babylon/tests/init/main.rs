//! `babylon init`: a new project under the projects root (ADR 0015).
//!
//! The real `git`, `just` and tools of each profile run, as a contributor's
//! would, except where a test puts a stand-in; `gh` always is one. Each test
//! gives `babylon` a `PATH` of its own, so that a tool can be missing.
//!
//! This file holds the walk through the steps, `overlays.rs` the files and
//! tools a new project is given, `setup.rs` its `just setup`, `finish.rs` the
//! check and the first commit, `ignored.rs` what stays out of that
//! commit, `github.rs` the private repository and the push, `pushed.rs` what
//! counts as pushed and what is left once the project is committed,
//! `interfered.rs` what the owner does in Git while a run is unfinished,
//! `resume.rs` the runs that were stopped, `overlaps.rs` two at once,
//! `roles.rs` its subagents, `refusals.rs` what no project is created in, `typescript.rs` and
//! `rust.rs` what only those profiles have, `fastapi.rs` and `nextjs.rs`
//! what a framework adds, `e2e.rs` the end-to-end runs of `just e2e`, and
//! `machine.rs` what they all run on.

// The shared harness lives beside this folder, in tests/support/.
#[path = "../support/mod.rs"]
mod support;

mod e2e;
mod fastapi;
mod finish;
mod github;
mod ignored;
mod interfered;
mod machine;
mod nextjs;
mod overlaps;
mod overlays;
mod pushed;
mod refusals;
mod resume;
mod roles;
mod rust;
mod setup;
mod typescript;

use machine::{IDENTITY, Machine};
use support::changes;

#[test]
fn a_python_project_is_a_package_in_a_repository_on_main() {
    let machine = Machine::new();
    // The machine's own default is another branch.
    let global = format!("{IDENTITY}[init]\n\tdefaultBranch = trunk\n");
    machine.home.write(".gitconfig", &global);

    machine.create_demo();

    let manifest = machine.home.read("Projects/demo/pyproject.toml");
    assert!(manifest.contains("name = \"demo\"\n"), "{manifest}");
    assert!(manifest.contains("[build-system]\n"), "{manifest}");
    assert!(
        machine
            .home
            .join("Projects/demo/src/demo/__init__.py")
            .is_file()
    );
    assert_eq!(
        machine.git_says(&["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );
    assert_eq!(
        machine.git_says(&["config", "--show-scope", "--get", "push.autoSetupRemote"]),
        "local\ttrue"
    );
    assert_eq!(machine.git_says(&["config", "core.bare"]), "false");
    assert_eq!(machine.home.read(".gitconfig"), global);
}

#[test]
fn the_same_command_again_changes_nothing() {
    let machine = Machine::new();
    machine.create_demo();
    let before = machine.files();

    let out = machine.babylon(&["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        out.stdout,
        format!("nothing to do: demo\t{}\n", machine.demo())
    );
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

#[test]
fn a_run_on_another_branch_leaves_the_branches_alone() {
    let machine = Machine::new();
    machine.create_demo();
    let demo = machine.home.join("Projects/demo");
    machine
        .home
        .git(&demo, ["checkout", "--quiet", "-b", "feature"]);
    let before = machine.files();

    let out = machine.babylon(&["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

#[test]
fn an_empty_folder_of_the_owner_is_used() {
    let machine = Machine::new();
    machine.home.folder("Projects/demo");

    machine.create_demo();

    assert!(machine.home.join("Projects/demo/pyproject.toml").is_file());
    assert_eq!(
        machine.git_says(&["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );
}

#[test]
fn an_empty_repository_of_the_owner_is_used_and_moved_to_main() {
    let machine = Machine::new();
    let demo = machine.home.folder("Projects/demo");
    machine
        .home
        .git(&demo, ["init", "--quiet", "--initial-branch=trunk"]);
    machine
        .home
        .git(&demo, ["config", "--local", "push.autoSetupRemote", "true"]);

    machine.create_demo();

    assert!(machine.home.join("Projects/demo/pyproject.toml").is_file());
    assert_eq!(
        machine.git_says(&["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );
}

/// What a run killed inside `git init` leaves: git makes `objects` last,
/// after the settings, `refs` and `HEAD`.
#[test]
fn a_half_made_repository_is_finished() {
    let machine = Machine::new();
    let demo = machine.home.folder("Projects/demo");
    machine
        .home
        .git(&demo, ["init", "--quiet", "--initial-branch=main"]);
    std::fs::remove_dir_all(demo.join(".git/objects")).expect("remove the objects");

    machine.create_demo();

    assert_eq!(
        machine.git_says(&["log", "--format=%s"]),
        "chore: scaffold the project"
    );
    assert_eq!(
        machine.git_says(&["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );
    assert_eq!(machine.git_says(&["config", "core.bare"]), "false");
}

#[test]
fn a_worktree_of_another_repository_is_not_touched() {
    let machine = Machine::new();
    let other = machine.home.git_repo("other");
    machine.home.worktree(&other, "Projects/demo");
    let before = machine.files();

    let out = machine.babylon(&["init", "demo", "--python", "--local"]);

    machine.assert_refused(
        &before,
        &out,
        &format!(
            "babylon: init stopped at the step `repository`: {}/.git is not a folder, so the \
             repository is another one's worktree or submodule\n\
             Once that is fixed, run the same command again: it resumes at this step.\n",
            machine.demo()
        ),
    );
}

/// Git tells the programs it starts, such as a hook, which repository it is
/// in through `GIT_DIR`.
#[test]
fn a_repository_named_in_the_environment_is_not_touched() {
    let machine = Machine::new();
    let other = machine.home.git_repo("other");
    let before = machine.home.read("other/.git/config");

    let out = machine
        .prepared(&machine.path(), &["init", "demo", "--python", "--local"])
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_WORK_TREE", &other)
        .run();

    machine.assert_created(&out, "demo");
    assert_eq!(machine.home.read("other/.git/config"), before);
    assert_eq!(
        machine.git_says(&["config", "push.autoSetupRemote"]),
        "true"
    );
}

#[test]
fn a_package_above_the_projects_root_does_not_gain_a_member() {
    let machine = Machine::new();
    let manifest = "[project]\nname = \"above\"\nversion = \"0.1.0\"\n";
    machine.home.write("Projects/pyproject.toml", manifest);

    machine.create_demo();

    assert_eq!(machine.home.read("Projects/pyproject.toml"), manifest);
}

#[test]
fn a_dry_run_prints_the_steps_left_and_changes_nothing() {
    let machine = Machine::new();
    let before = machine.files();

    let out = machine.babylon(&["init", "--dry-run", "--local", "--python", "demo"]);

    let name = "check that `demo` is no name of the latest stable Python, which `uv` installs \
                where it is missing, or of the development tools\n";
    let folder = format!("create the folder {}\n", machine.demo());
    let rest = "create a Git repository in it, on main, with push.autoSetupRemote set\n\
                mark the project as unfinished, in its .git folder\n\
                run `uv init` in it, for a package with a source directory on that Python\n\
                add the files it lacks of .worktreeinclude, .github/workflows/ci.yml, \
                scripts/check-commit-msg.sh, README.md, AGENTS.md, CLAUDE.md, justfile, \
                scripts/setup.sh, lefthook.yml, \
                scripts/sync_agents.py, docs/agents/roles.toml, \
                .claude/agents/implementer.md, .claude/agents/reviewer.md, \
                .claude/agents/scout.md, .codex/config.toml, .codex/agents/implementer.toml, \
                .codex/agents/reviewer.toml, .codex/agents/scout.toml, \
                ruff.toml, ty.toml, pytest.toml, \
                tests/test_main.py, and the lines .gitignore lacks\n\
                stage uv.lock for the first commit, also where this machine ignores it\n\
                run `uv add --dev` in it, for the latest ruff, ty and pytest\n\
                run `just setup` in it, for the tools it lacks, its dependencies and the Git \
                hooks\n\
                run `just check` in it\n\
                commit everything in it as `chore: scaffold the project`\n\
                remove that mark\n";
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(out.stdout, format!("{name}{folder}{rest}"));
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());

    // Only what is left: the owner already made the folder.
    machine.home.folder("Projects/demo");
    let out = machine.babylon(&["init", "demo", "--python", "--local", "--dry-run"]);
    assert_eq!(
        (out.code, out.stdout.as_str()),
        (Some(0), format!("{name}{rest}").as_str())
    );
}

#[test]
fn every_missing_tool_is_named_before_anything_is_created() {
    let machine = Machine::new();
    let none = machine.home.folder("no-tools").display().to_string();
    let only_just = machine.home.folder("only-just");
    machine
        .home
        .symlink(&machine.home.join("tools/just"), "only-just/just");
    let before = machine.files();

    for (path, missing) in [
        (none, "git, just, uv"),
        (only_just.display().to_string(), "git, uv"),
    ] {
        for dry_run in [&[][..], &["--dry-run"]] {
            let args = [&["init", "demo", "--python", "--local"], dry_run].concat();
            let out = machine.babylon_with(&path, &args);
            machine.assert_refused(
                &before,
                &out,
                &format!(
                    "babylon: init stopped at the step `preflight`: not found on PATH: {missing}\n\
                     Once that is fixed, run the same command again: it resumes at this step.\n"
                ),
            );
        }
    }
}

/// The stand-in for `uv` fails with the manifest and half of the source
/// written.
#[test]
fn a_failed_step_is_named_with_what_its_program_said_and_the_next_run_resumes() {
    let machine = Machine::new();
    let path = machine.fake_uv(
        "mkdir src; echo half > pyproject.toml; echo half > README.md; \
         echo 'the disk is full' >&2; exit 3",
    );

    let out = machine.babylon_with(&path, &["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
    assert_eq!(
        out.stderr,
        "babylon: init stopped at the step `initializer`: `uv tool run uv@9.8.7 init --app \
         --package --vcs none --no-workspace --no-readme --python 3.10 --name demo` failed (exit status: 3)\n\
         the disk is full\n\
         Once that is fixed, run the same command again: it resumes at this step.\n"
    );
    assert_eq!(machine.demo_entries(), [".git"]);

    machine.create_demo();

    machine.assert_demo_is_complete();
    // Nothing of either run is left beside the project's own files.
    assert!(
        !machine
            .home
            .join("Projects/demo/.git/babylon-init")
            .exists()
    );
}

/// The stand-in for `uv` cannot fetch the newest one.
#[test]
fn a_run_without_the_network_stops_before_anything_is_created() {
    let machine = Machine::new();
    let path = machine.uv_stand_in("echo 'no network' >&2\nexit 2\n");
    let before = machine.files();

    let out = machine.babylon_with(&path, &["init", "demo", "--python", "--local"]);

    machine.assert_refused(
        &before,
        &out,
        "babylon: init stopped at the step `name`: `uv tool run uv@latest --version` failed \
         (exit status: 2)\n\
         no network\n\
         Once that is fixed, run the same command again: it resumes at this step.\n",
    );
}

/// What a run stopped while the initializer's files were moved leaves.
#[test]
fn a_python_version_already_in_the_folder_is_the_one_used() {
    let machine = Machine::new();
    machine
        .home
        .write("Projects/demo/.python-version", "# ours\n3.12.1\n");
    let path = machine.fake_uv("exit 3");

    let out = machine.babylon_with(&path, &["init", "demo", "--python", "--local"]);

    assert_eq!(out.code, Some(1), "{out:?}");
    let log = machine.home.read("uv-log");
    assert!(!log.contains(" python list "), "{log}");
    assert!(log.contains(" python install --no-bin 3.12.1\n"), "{log}");
    assert!(log.ends_with(" --python 3.12.1 --name demo\n"), "{log}");
}

/// `uv` follows the settings of the folder it runs in, and the one `babylon`
/// is called from is another project's.
#[test]
fn the_newest_uv_is_looked_for_in_the_projects_root() {
    let machine = Machine::new();
    let elsewhere = machine.home.folder("elsewhere");
    let args = ["init", "demo", "--python", "--local"];
    for (said, problem) in [
        ("exit 9", "`uv tool run uv@latest --version` failed"),
        ("echo uv", "this is no version: uv"),
    ] {
        let lines = format!("pwd > \"$HOME/ran-in\"; {said}; exit");
        let path = machine.intercept("uv tool run uv@latest", &lines);

        let out = machine.prepared(&path, &args).current_dir(&elsewhere);
        let out = out.run();

        let stopped = format!("babylon: init stopped at the step `name`: {problem}");
        assert!(out.stderr.starts_with(&stopped), "{out:?}");
        let root = machine.home.join("Projects");
        assert_eq!(
            machine.home.read("ran-in").trim_end(),
            root.to_str().unwrap()
        );
        assert!(!machine.home.join("Projects/demo").exists());
    }
}

#[test]
fn a_file_already_in_the_folder_is_kept() {
    let machine = Machine::new();
    machine.home.write("Projects/demo/README.md", "mine\n");
    machine
        .home
        .write("Projects/demo/src/demo/notes.txt", "mine\n");

    machine.create_demo();

    assert_eq!(machine.home.read("Projects/demo/README.md"), "mine\n");
    assert_eq!(
        machine.home.read("Projects/demo/src/demo/notes.txt"),
        "mine\n"
    );
    machine.assert_demo_is_complete();
}

/// The manifest is what says that the step is done, so it is in place only
/// once every other file is. Here `src` cannot be written to.
#[test]
fn files_that_could_not_all_be_moved_are_moved_by_the_next_run() {
    let machine = Machine::new();
    machine.home.folder("Projects/demo/src");
    machine.home.set_mode("Projects/demo/src", 0o555);

    let out = machine.babylon(&["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
    assert!(
        out.stderr
            .starts_with("babylon: init stopped at the step `initializer`: cannot move "),
        "{out:?}"
    );
    assert!(!machine.home.join("Projects/demo/pyproject.toml").exists());

    machine.home.set_mode("Projects/demo/src", 0o755);
    machine.create_demo();

    machine.assert_demo_is_complete();
}

/// The stand-in for `uv` reports success without having done its work.
#[test]
fn a_step_whose_result_is_missing_afterwards_has_failed() {
    let machine = Machine::new();
    let path = machine.fake_uv(":");

    let out = machine.babylon_with(&path, &["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
    assert_eq!(
        out.stderr,
        "babylon: init stopped at the step `initializer`: it ran without an error, but its \
         result is not there\n\
         Once that is fixed, run the same command again: it resumes at this step.\n"
    );
}

#[test]
fn a_new_project_is_listed_at_once_with_the_registry_unchanged() {
    let machine = Machine::new();
    let registry = machine.home.read("babylon/config/projects.toml");

    machine.create_demo();

    let out = machine.babylon(&["ls"]);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        out.stdout,
        format!("demo\t{}\tAdd your description here\n", machine.demo())
    );
    assert_eq!(machine.home.read("babylon/config/projects.toml"), registry);
}

#[test]
fn an_invalid_name_is_refused_with_the_reason() {
    let machine = Machine::new();
    let before = machine.files();
    let long = "a".repeat(65);
    let characters = "it may hold only lowercase ASCII letters, digits, `-` and `_`";
    for (name, reason) in [
        ("", "it is empty"),
        ("Demo", characters),
        ("de mo", characters),
        ("../demo", characters),
        ("demo.py", characters),
        ("d\u{e9}mo", characters),
        ("1demo", "it must start with a letter"),
        ("_demo", "it must start with a letter"),
        ("demo-", "it must end with a letter or a digit"),
        ("demo_", "it must end with a letter or a digit"),
        (&long, "it is longer than 64 characters"),
    ] {
        let out = machine.babylon(&["init", name, "--python", "--local"]);
        machine.assert_refused(
            &before,
            &out,
            &format!("babylon: `{name}` cannot be a project's name: {reason}\n"),
        );
    }
}

#[test]
fn a_name_may_use_every_allowed_character_up_to_the_limit() {
    let machine = Machine::new();
    let longest = "a".repeat(64);
    for name in ["a", "my-app_2", &longest] {
        let out = machine.babylon(&["init", name, "--python", "--local"]);
        machine.assert_created(&out, name);
        let module = name.replace('-', "_");
        assert!(
            machine
                .home
                .join(&format!("Projects/{name}/src/{module}/__init__.py"))
                .is_file(),
            "{name}"
        );
    }
}

#[test]
fn a_wrong_command_line_is_a_usage_error() {
    let machine = Machine::new();
    let before = machine.files();
    for (args, problem) in [
        (&["init"][..], "init needs a name"),
        (&["init", "--python", "--local"], "init needs a name"),
        (
            &["init", "demo", "--local"],
            "init needs a profile: --python or --typescript or --rust",
        ),
        (
            &["init", "demo", "--python", "--python"],
            "init takes one profile, and --python is a second one",
        ),
        (
            &["init", "demo", "--fastapi", "--typescript", "--local"],
            "--fastapi goes with --python, not with --typescript",
        ),
        (
            &["init", "demo", "--rust", "--fastapi", "--local"],
            "--fastapi goes with --python, not with --rust",
        ),
        (
            &["init", "demo", "--fastapi", "--local"],
            "init needs a profile: --python or --typescript or --rust",
        ),
        (
            &["init", "demo", "--python", "--fastapi", "--fastapi"],
            "init takes one framework, and --fastapi is a second one",
        ),
        (
            &["init", "demo", "--nextjs", "--python", "--local"],
            "--nextjs goes with --typescript, not with --python",
        ),
        (
            &["init", "demo", "--python", "--public"],
            "unexpected argument `--public` for init",
        ),
        (
            &["init", "demo", "other", "--python"],
            "unexpected argument `other` for init",
        ),
        (
            &["init", "demo", "--python", "--local", "--local"],
            "unexpected argument `--local` for init",
        ),
        (
            &["init", "demo", "--python", "--dry-run", "--dry-run"],
            "unexpected argument `--dry-run` for init",
        ),
    ] {
        let out = machine.babylon(args);
        assert_eq!((out.code, out.stdout.as_str()), (Some(2), ""), "{args:?}");
        assert!(
            out.stderr
                .starts_with(&format!("babylon: {problem}\nusage: ")),
            "{args:?}: {}",
            out.stderr
        );
    }
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

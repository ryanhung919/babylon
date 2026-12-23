//! `babylon init`: a new project under the projects root (ADR 0015).
//!
//! The real `git`, `just` and `uv` run, as a contributor's would. Each test
//! gives `babylon` a `PATH` of its own, so that a tool can be missing.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;

use support::{Entry, Home, Outcome, changes, real_program};

/// A home whose projects root is `~/Projects`, with the Babylon checkout
/// outside it, so that a new project is the only one there.
struct Machine {
    home: Home,
    checkout: PathBuf,
}

impl Machine {
    /// With `just` and `uv` in `~/tools`.
    fn new() -> Machine {
        let home = Home::new();
        let checkout = home.git_repo("babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        home.folder("Projects");
        home.symlink(&real_program("just"), "tools/just");
        home.symlink(&real_uv(), "tools/uv");
        Machine { home, checkout }
    }

    /// Runs `babylon` with every tool on `PATH`.
    fn babylon(&self, args: &[&str]) -> Outcome {
        let tools = self.home.join("tools");
        self.babylon_with(&format!("{}:/usr/bin:/bin", tools.display()), args)
    }

    fn babylon_with(&self, path: &str, args: &[&str]) -> Outcome {
        self.home
            .babylon(args)
            .dev_override(&self.checkout)
            .env("PATH", path)
            // A missing interpreter fails here and never downloads one.
            .env("UV_PYTHON_DOWNLOADS", "never")
            .run()
    }

    /// Creates the project `demo` and asserts that it worked.
    fn create_demo(&self) {
        let out = self.babylon(&["init", "demo", "--python", "--local"]);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
        assert_eq!(out.stdout, format!("created demo\t{}\n", self.demo()));
    }

    fn demo(&self) -> String {
        self.home.join("Projects/demo").display().to_string()
    }

    /// What git prints in the project `demo`, without the last line break.
    fn git_says(&self, args: &[&str]) -> String {
        self.home.git(&self.home.join("Projects/demo"), args)
    }

    /// Puts the shell script `lines` in place of `uv`, and returns a `PATH`
    /// that finds it there with the other tools behind it.
    fn uv_stand_in(&self, lines: &str) -> String {
        self.home
            .write("stand-in/uv", &format!("#!/bin/sh\n{lines}"));
        self.home.set_mode("stand-in/uv", 0o755);
        let [stand_in, tools] = ["stand-in", "tools"].map(|folder| self.home.join(folder));
        format!("{}:{}:/usr/bin:/bin", stand_in.display(), tools.display())
    }

    /// The names of what the project `demo` holds at its top, in order.
    fn demo_entries(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.demo())
            .expect("read the project's folder")
            .map(|entry| entry.expect("read an entry").file_name())
            .map(|name| name.into_string().expect("UTF-8"))
            .collect();
        names.sort();
        names
    }

    /// Asserts that `demo` holds every file `uv init` makes.
    #[track_caller]
    fn assert_demo_is_complete(&self) {
        assert_eq!(
            self.demo_entries(),
            [
                ".git",
                ".python-version",
                "README.md",
                "pyproject.toml",
                "src"
            ]
        );
        let manifest = self.home.read("Projects/demo/pyproject.toml");
        assert!(manifest.contains("name = \"demo\"\n"), "{manifest}");
        let code = self.home.read("Projects/demo/src/demo/__init__.py");
        assert!(code.contains("def main()"), "{code}");
    }

    /// The home's files, without the cache `uv` keeps there.
    fn files(&self) -> BTreeMap<PathBuf, Entry> {
        let mut files = self.home.files();
        files.retain(|path, _| !path.starts_with(".cache"));
        files
    }

    /// Asserts that `out` failed with `stderr` and that nothing has changed
    /// since `before`.
    #[track_caller]
    fn assert_refused(&self, before: &BTreeMap<PathBuf, Entry>, out: &Outcome, stderr: &str) {
        assert_eq!(out.stderr, stderr);
        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
        assert_eq!(changes(before, &self.files()), Vec::<String>::new());
    }
}

/// The machine's own `uv`: the one `scripts/nextest.sh` hands over, which
/// leaves it off `PATH`, else the one on `PATH`.
fn real_uv() -> PathBuf {
    std::env::var_os("BABYLON_TEST_UV")
        .filter(|path| !path.is_empty())
        .map_or_else(|| real_program("uv"), PathBuf::from)
}

#[test]
fn a_python_project_is_a_package_in_a_repository_on_main() {
    let machine = Machine::new();
    // The machine's own default is another branch.
    let global = "[init]\n\tdefaultBranch = trunk\n";
    machine.home.write(".gitconfig", global);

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
    machine.home.commit_all(&demo);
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
        machine.git_says(&["status", "--porcelain", "src"]),
        "?? src/"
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
    let tools = machine.home.join("tools");
    let before = machine.home.read("other/.git/config");

    let out = machine
        .home
        .babylon(["init", "demo", "--python", "--local"])
        .dev_override(&machine.checkout)
        .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_WORK_TREE", &other)
        .run();

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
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

    let folder = format!("create the folder {}\n", machine.demo());
    let rest = "create a Git repository in it, on main, with push.autoSetupRemote set\n\
                run `uv init` in it, for a package with a source directory\n";
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(out.stdout, format!("{folder}{rest}"));
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());

    // Only what is left: the owner already made the folder.
    machine.home.folder("Projects/demo");
    let out = machine.babylon(&["init", "demo", "--python", "--local", "--dry-run"]);
    assert_eq!((out.code, out.stdout.as_str()), (Some(0), rest));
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
    let path = machine.uv_stand_in(
        "mkdir src\necho half > pyproject.toml\necho half > README.md\n\
         echo 'the disk is full' >&2\nexit 3\n",
    );

    let out = machine.babylon_with(&path, &["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
    assert_eq!(
        out.stderr,
        "babylon: init stopped at the step `initializer`: `uv init --app --package --vcs none \
         --no-workspace --name demo` failed (exit status: 3)\n\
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

/// The stand-in for `uv` reports success without having done its work, and
/// keeps the arguments it was given.
#[test]
fn a_step_whose_result_is_missing_afterwards_has_failed() {
    let machine = Machine::new();
    let path = machine.uv_stand_in("printf '%s' \"$*\" > \"$HOME/arguments\"\n");

    let out = machine.babylon_with(&path, &["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
    assert_eq!(
        out.stderr,
        "babylon: init stopped at the step `initializer`: it ran without an error, but its \
         result is not there\n\
         Once that is fixed, run the same command again: it resumes at this step.\n"
    );
    // A repository of the initializer's own is ruled out in so many words.
    assert_eq!(
        machine.home.read("arguments"),
        "init --app --package --vcs none --no-workspace --name demo"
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
fn a_run_without_local_is_refused() {
    let machine = Machine::new();
    let before = machine.files();
    for args in [
        &["init", "demo", "--python"][..],
        &["init", "demo", "--python", "--dry-run"],
    ] {
        let out = machine.babylon(args);
        machine.assert_refused(
            &before,
            &out,
            "babylon: init cannot create the GitHub repository yet: give --local to create the \
             project on this machine only\n",
        );
    }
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
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{name}");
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
            "init needs a profile: --python",
        ),
        (
            &["init", "demo", "--python", "--python"],
            "init takes one profile, and --python is a second one",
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

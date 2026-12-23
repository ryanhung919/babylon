//! `babylon init`: a new project under the projects root (ADR 0015).
//!
//! The real `git`, `just` and `uv` run, as a contributor's would. Each test
//! gives `babylon` a `PATH` of its own, so that a tool can be missing.

mod support;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use support::{Entry, Home, Outcome, changes};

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
        home.symlink(&real("just", "BABYLON_TEST_JUST"), "tools/just");
        home.symlink(&real("uv", "BABYLON_TEST_UV"), "tools/uv");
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
        let out = Command::new("git")
            .env("HOME", self.home.path())
            .current_dir(self.demo())
            .args(args)
            .output()
            .expect("git runs");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout)
            .expect("UTF-8")
            .trim_end()
            .to_string()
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

/// The machine's own program `name`: the one the variable names, which
/// `scripts/nextest.sh` sets for a program it leaves off `PATH`, else the
/// one on `PATH`.
fn real(name: &str, variable: &str) -> PathBuf {
    let handed_over = std::env::var_os(variable).filter(|path| !path.is_empty());
    let on_path = || {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|folder| folder.join(name))
            .find(|program| program.is_file())
    };
    handed_over
        .map(PathBuf::from)
        .or_else(on_path)
        .unwrap_or_else(|| panic!("no `{name}` on PATH: run `just setup`"))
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

/// What a run killed inside `git init` may leave.
#[test]
fn a_half_made_repository_is_finished() {
    let machine = Machine::new();
    machine.home.folder("Projects/demo/.git/objects");

    machine.create_demo();

    assert_eq!(
        machine.git_says(&["symbolic-ref", "HEAD"]),
        "refs/heads/main"
    );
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

#[test]
fn a_failed_step_is_named_with_what_its_program_said_and_the_next_run_resumes() {
    let machine = Machine::new();
    // The initializer refuses a folder that has the manifest already.
    let manifest = machine.home.write(
        "Projects/demo/pyproject.toml",
        "[project]\nname = \"demo\"\n",
    );

    let out = machine.babylon(&["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
    let lines: Vec<&str> = out.stderr.lines().collect();
    assert!(
        lines[0].starts_with("babylon: init stopped at the step `initializer`: `uv init "),
        "{out:?}"
    );
    assert!(out.stderr.contains("already initialized"), "{out:?}");
    assert_eq!(
        lines.last(),
        Some(&"Once that is fixed, run the same command again: it resumes at this step.")
    );

    std::fs::remove_file(manifest).expect("remove the manifest");
    machine.create_demo();
}

/// The stand-in for `uv` reports success without having done its work, and
/// keeps the arguments it was given.
#[test]
fn a_step_whose_result_is_missing_afterwards_has_failed() {
    let machine = Machine::new();
    machine.home.write(
        "idle/uv",
        "#!/bin/sh\nprintf '%s' \"$*\" > \"$HOME/arguments\"\n",
    );
    machine.home.set_mode("idle/uv", 0o755);
    let path = format!(
        "{}:{}:/usr/bin:/bin",
        machine.home.join("idle").display(),
        machine.home.join("tools").display()
    );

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

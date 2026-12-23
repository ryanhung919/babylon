//! Runs of `babylon init` stopped at each step, and what the next one makes
//! of the marker they leave.

use crate::machine::Machine;
use crate::support::changes;

/// A program's command line, or part of one, that a step runs, and the step.
type Command = (&'static str, &'static str);

/// What every profile's run does, before and after the profile's own steps.
const BEFORE: [Command; 2] = [
    ("git init --quiet", "repository"),
    ("git config --local push.autoSetupRemote", "repository"),
];
const AFTER: [Command; 5] = [
    ("just setup", "setup"),
    ("just check", "check"),
    ("git add --all", "commit"),
    ("git add --force", "commit"),
    ("git commit", "commit"),
];

const PYTHON: [Command; 4] = [
    ("init --app", "initializer"),
    ("add --ignore-removal", "initializer"),
    ("git ls-remote", "overlay"),
    ("add --dev", "dependencies"),
];

#[test]
fn a_run_stopped_at_any_step_ends_as_an_uninterrupted_one() {
    resumes_after_every_stop("--python", &PYTHON);
}

/// Stops one run after another, each further on than the last: at each
/// command, first by its failure and then by a kill once it has done its work.
#[track_caller]
fn resumes_after_every_stop(profile: &str, own: &[Command]) {
    let args = ["init", "demo", profile, "--local"];
    let [stopped, whole] = [Machine::new(), Machine::new()];
    for machine in [&stopped, &whole] {
        machine.home.write("Projects/demo/README.md", "mine\n");
        machine.home.write("Projects/demo/.gitignore", "mine\n");
        machine.add_lefthook();
    }

    for (command, step) in BEFORE.iter().chain(own).chain(&AFTER) {
        let path = stopped.intercept(command, "echo 'no room' >&2; exit 9");
        let out = stopped.babylon_with(&path, &args);
        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
        assert_names_step(&out.stderr, step);
        assert!(out.stderr.contains("no room"), "{out:?}");

        let path = stopped.intercept(command, "\"$real\" \"$@\"; kill -9 $PPID; exit 9");
        let out = stopped.babylon_with(&path, &args);
        assert_eq!(out.code, None, "killed after `{command}`: {out:?}");
    }

    for machine in [&stopped, &whole] {
        let out = machine.babylon(&args);
        machine.assert_created(&out, "demo");
    }
    assert_eq!(state(&stopped), state(&whole));
    assert_eq!(stopped.home.read("Projects/demo/README.md"), "mine\n");
    assert_eq!(
        stopped.git_says(&["log", "--format=%s"]),
        "chore: scaffold the project"
    );
}

/// Every committed file with its checksum, what is not committed, the
/// repository's settings, and the names at the top of the project and of its
/// `.git` folder.
fn state(machine: &Machine) -> [String; 5] {
    let entries = |folder: &str| {
        let folder = machine.home.join(folder).display().to_string();
        let out = machine.in_demo("ls", &["-A", &folder]);
        String::from_utf8(out.stdout).expect("UTF-8")
    };
    [
        machine.git_says(&["ls-tree", "-r", "main"]),
        machine.git_says(&["status", "--porcelain"]),
        machine.git_says(&["config", "--local", "--list"]),
        entries("Projects/demo"),
        entries("Projects/demo/.git"),
    ]
}

#[track_caller]
fn assert_names_step(stderr: &str, step: &str) {
    let start = format!("babylon: init stopped at the step `{step}`: ");
    let end = "\nOnce that is fixed, run the same command again: it resumes at this step.\n";
    assert!(
        stderr.starts_with(&start) && stderr.ends_with(end),
        "{stderr}"
    );
}

/// The steps that run no program: the disk is what stops them.
#[test]
fn a_folder_that_cannot_be_written_to_names_the_step() {
    let args = ["init", "demo", "--python", "--local"];
    let machine = Machine::new();
    machine.add_lefthook();

    machine.home.set_mode("Projects", 0o555);
    let out = machine.babylon(&args);
    machine.home.set_mode("Projects", 0o755);
    assert_names_step(&out.stderr, "folder");

    let demo = machine.home.git_repo("Projects/demo");
    machine
        .home
        .git(&demo, ["config", "push.autoSetupRemote", "true"]);
    machine.home.set_mode("Projects/demo/.git", 0o555);
    let out = machine.babylon(&args);
    machine.home.set_mode("Projects/demo/.git", 0o755);
    assert_names_step(&out.stderr, "start");

    let lines = "\"$real\" \"$@\" && chmod 555 .git; exit";
    let out = machine.babylon_with(&machine.intercept("git commit", lines), &args);
    machine.home.set_mode("Projects/demo/.git", 0o755);
    assert_names_step(&out.stderr, "finish");

    machine.create_demo();
}

/// The marker says whose the project is: with it a run is resumed, and
/// without it a project that lacks something is the owner's.
#[test]
fn a_missing_file_is_added_again_only_where_a_run_is_unfinished() {
    let args = ["init", "demo", "--python", "--local"];
    let machine = Machine::new();
    machine.create_demo();
    let missing = ["justfile", "tests/test_main.py"].map(|file| format!("Projects/demo/{file}"));
    let texts = missing.clone().map(|file| machine.home.read(&file));
    let whole = machine.files();
    for file in &missing {
        std::fs::remove_file(machine.home.join(file)).expect("remove it");
    }
    let before = machine.files();

    let out = machine.babylon(&args);

    machine.assert_refused(
        &before,
        &out,
        &format!(
            "babylon: {} holds an established project, by its pyproject.toml, and init changes \
             nothing in one\n",
            machine.demo()
        ),
    );

    // As a run leaves it that was stopped while it moved the initializer's
    // files out of the scratch folder.
    machine
        .home
        .write("Projects/demo/.git/babylon-unfinished", "");
    machine
        .home
        .write("Projects/demo/.git/babylon-init/README.md", "");

    let out = machine.babylon(&args);

    // The project is committed, so its setup did not run again.
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(missing.clone().map(|file| machine.home.read(&file)), texts);
    assert_eq!(
        changes(&whole, &machine.files()),
        missing.map(|file| format!("rewritten {file}"))
    );
}

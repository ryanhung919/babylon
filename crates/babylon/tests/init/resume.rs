//! Runs of `babylon init` stopped at each step, and what the next one makes
//! of the marker they leave.

use std::fs::File;

use crate::machine::{MARKER, Machine};
use crate::support::changes;

/// A command that a step runs.
struct Command {
    /// Its command line, or a part no other one has.
    line: &'static str,
    step: &'static str,
    /// Whether `init` itself changes something between it and the next one.
    /// Only there is a run killed right after it another case than one the
    /// next command stops by its failure: neither cleans anything up.
    then_changes: bool,
}

const fn command(line: &'static str, step: &'static str) -> Command {
    Command {
        line,
        step,
        then_changes: false,
    }
}

const fn command_then_changes(line: &'static str, step: &'static str) -> Command {
    Command {
        line,
        step,
        then_changes: true,
    }
}

/// What every profile's run does, before and after the profile's own steps.
const BEFORE: [Command; 2] = [
    command("git init --quiet", "repository"),
    // The marker is written.
    command_then_changes("git config --local push.autoSetupRemote", "repository"),
];
const STAGE_AND_OVERLAY: [Command; 3] = [
    // The initializer's files are moved into the project.
    command_then_changes("add --ignore-removal", "initializer"),
    command("git ls-remote", "overlay"),
    // The overlay's files are moved into the project.
    command_then_changes("git add --force --ignore-removal", "overlay"),
];
const AFTER: [Command; 5] = [
    command("git add --force -- ", "lockfile"),
    command("just setup", "setup"),
    command("just check", "check"),
    command("git add --all", "commit"),
    // The marker is removed.
    command_then_changes("git commit", "commit"),
];

#[test]
fn a_python_run_stopped_at_any_step_ends_as_an_uninterrupted_one() {
    let [stopped, whole] = [Machine::new(), Machine::new()];
    resumes_after_every_stop(
        [&stopped, &whole],
        "--python",
        command("init --app", "initializer"),
        &[command("add --dev", "dependencies")],
    );
}

/// A test of its own, as each has a limit on its time.
#[test]
fn a_typescript_run_stopped_at_any_step_ends_as_an_uninterrupted_one() {
    let [(stopped, _), (whole, _)] = [Machine::with_node(), Machine::with_node()];
    resumes_after_every_stop(
        [&stopped, &whole],
        "--typescript",
        command("init --bare", "initializer"),
        &[
            command("pkg set", "manifest"),
            command("add -D", "dependencies"),
        ],
    );
}

/// Stops one run after another on the first machine, each further on than
/// the last: at each command by its failure and, where that is another case,
/// by a kill once it has done its work. The second machine's run is whole.
#[track_caller]
fn resumes_after_every_stop(
    machines: [&Machine; 2],
    profile: &str,
    initializer: Command,
    own: &[Command],
) {
    let args = ["init", "demo", profile, "--local"];
    let [stopped, whole] = machines;
    for machine in machines {
        machine.home.write("Projects/demo/README.md", "mine\n");
        machine.home.write("Projects/demo/.gitignore", "mine\n");
        // Files of every step that writes some, so that one a stopped run
        // did not stage is missing from the commit.
        machine.home.write(
            ".config/git/ignore",
            "pyproject.toml\npackage.json\njustfile\nscripts/\n*.lock\n*-lock.yaml\n",
        );
        machine.add_lefthook();
    }

    let commands = BEFORE
        .iter()
        .chain([&initializer])
        .chain(&STAGE_AND_OVERLAY);
    for Command {
        line,
        step,
        then_changes,
    } in commands.chain(own).chain(&AFTER)
    {
        let path = stopped.intercept(line, "echo 'no room' >&2; exit 9");
        let out = stopped.babylon_with(&path, &args);
        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
        assert_names_step(&out.stderr, step);
        assert!(out.stderr.contains("no room"), "{out:?}");

        if *then_changes {
            let path = stopped.intercept(line, "\"$real\" \"$@\"; kill -9 $PPID; exit 9");
            let out = stopped.babylon_with(&path, &args);
            assert_eq!(out.code, None, "killed after `{line}`: {out:?}");
        }
    }

    for machine in machines {
        let out = machine.babylon(&args);
        machine.assert_created(&out, "demo");
    }
    assert_eq!(state(stopped), state(whole));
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
    machine.mark_unfinished("python");
    machine
        .home
        .write("Projects/demo/.git/babylon-init/README.md", "");

    let out = machine.babylon(&args);

    // The project is committed, so its setup did not run again.
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(missing.clone().map(|file| machine.home.read(&file)), texts);
    let mut touched = changes(&whole, &machine.files());
    // They are staged too, as the commit has them.
    touched.retain(|change| !change.contains(" Projects/demo/.git/"));
    assert_eq!(touched, missing.map(|file| format!("rewritten {file}")));
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
}

/// The refusal of `asked` where a run was started with `started`.
fn other_profile(machine: &Machine, started: &str, asked: &str) -> String {
    format!(
        "{} holds an unfinished project that was started with `{started}`, not with `{asked}`, \
         and init puts one stack in a project: run the command with `{started}`",
        machine.demo()
    )
}

/// Otherwise the two stacks would be in one folder.
#[test]
fn an_unfinished_run_is_resumed_with_its_own_profile_only() {
    let python = ["init", "demo", "--python", "--local"];
    let typescript = ["init", "demo", "--typescript", "--local"];
    let machine = Machine::new();
    let path = machine.intercept("init --app", "exit 9");
    let out = machine.babylon_with(&path, &python);
    assert_names_step(&out.stderr, "initializer");
    assert_eq!(
        machine.home.read(MARKER),
        "# `babylon init` has not finished this project: run the same command again.\n\
         profile = \"python\"\n"
    );
    let before = machine.files();

    // The tools of the other profile are not even looked for.
    for dry_run in [&[][..], &["--dry-run"]] {
        let out = machine.babylon(&[&typescript, dry_run].concat());
        let reason = other_profile(&machine, "--python", "--typescript");
        machine.assert_refused(&before, &out, &format!("babylon: {reason}\n"));
    }

    machine.create_demo();

    machine.mark_unfinished("typescript");
    let before = machine.files();
    let out = machine.babylon(&python);
    let reason = other_profile(&machine, "--typescript", "--python");
    machine.assert_refused(&before, &out, &format!("babylon: {reason}\n"));
}

/// No profile can be told from it, so none is put in the folder.
#[test]
fn a_marker_that_names_no_profile_is_refused_and_says_what_to_write() {
    let machine = Machine::new();
    let marker = machine.home.join(MARKER);
    for text in [
        &b""[..],
        b"`babylon init` has not finished this project: run the same command again.\n",
        b"profile = \"pyth",
        b"profile = 1\n",
        b"profile = \"cobol\"\n",
        b"framework = \"fastapi\"\n",
        // Of a later Babylon: this one cannot finish what it asked for.
        b"profile = \"python\"\nframework = \"cobweb\"\n",
        b"\xff\xfe",
    ] {
        machine.home.write(MARKER, "");
        std::fs::write(&marker, text).expect("write the marker");
        let before = machine.files();
        for dry_run in [&[][..], &["--dry-run"]] {
            let args = [&["init", "demo", "--python", "--local"], dry_run].concat();
            let out = machine.babylon(&args);
            machine.assert_refused(
                &before,
                &out,
                &format!(
                    "babylon: {} was left by an unfinished run, and init cannot tell from it \
                     which one: write in it the profile that run was started with, as the line \
                     `profile = \"python\"` or `profile = \"typescript\"` or `profile = \"rust\"`, \
                     and nothing else\n",
                    marker.display()
                ),
            );
        }
    }

    machine.home.write(MARKER, "profile = \"python\"\n");
    machine.create_demo();
}

/// Two runs at once with different profiles: the one that marks the project
/// first has it.
#[test]
fn a_run_that_finds_the_marker_of_another_one_stops() {
    let machine = Machine::new();
    for tool in ["fnm", "pnpm"] {
        machine.stand_in(&format!("tools/{tool}"), "echo 12.3.4");
    }
    // The other one gets as far as its marker while this one makes the
    // repository.
    let path = machine.intercept(
        "git config --local push.autoSetupRemote",
        &format!(
            "\"$real\" \"$@\"; echo 'profile = \"python\"' > '{}'; exit",
            machine.home.join(MARKER).display()
        ),
    );

    let out = machine.babylon_with(&path, &["init", "demo", "--typescript", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
    assert_names_step(&out.stderr, "start");
    let reason = other_profile(&machine, "--python", "--typescript");
    assert!(out.stderr.contains(&reason), "{out:?}");
    assert_eq!(machine.home.read(MARKER), "profile = \"python\"\n");
    assert_eq!(machine.demo_entries(), [".git"]);
}

#[test]
fn two_runs_do_not_mark_a_project_at_the_same_time() {
    let machine = Machine::new();
    let demo = machine.home.git_repo("Projects/demo");
    let other = File::open(demo.join(".git")).expect("open the folder");
    other.lock().expect("lock it as the other run");

    let out = machine.babylon(&["init", "demo", "--python", "--local"]);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
    assert_names_step(&out.stderr, "start");
    assert!(
        out.stderr.contains("another run is marking the project"),
        "{out:?}"
    );
    assert!(!machine.home.join(MARKER).exists());

    drop(other);
    machine.create_demo();
}

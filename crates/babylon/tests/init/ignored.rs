//! The owner's ignored files, none of which is in the first commit, and what
//! the project is given, all of which is, whatever an ignore file lists.

use crate::machine::Machine;
use crate::overlays::FILES;

const INIT: [&str; 4] = ["init", "demo", "--python", "--local"];

/// The project's own ignore file and the machine's.
const IGNORED_BY: [&str; 2] = ["Projects/demo/.gitignore", ".config/git/ignore"];

/// Asserts that the commit holds every file a project is given but `private`,
/// and that Git ignores those.
#[track_caller]
fn assert_committed_without(machine: &Machine, private: &[&str]) {
    let given: Vec<&str> = FILES
        .lines()
        .filter(|file| !private.contains(file))
        .collect();
    let committed = machine.git_says(&["ls-tree", "-r", "--name-only", "main"]);
    assert_eq!(committed, given.join("\n"));
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
}

/// A program as `uv init` writes it, but the owner's own.
const PRIVATE: &str = "# private\n\n\ndef main() -> None:\n    print(\"Hello\")\n";

/// At paths the initializer and the overlay write, and beside them.
#[test]
fn an_ignored_file_of_the_owner_stays_out_of_the_commit() {
    let private = [
        ".python-version",
        "AGENTS.md",
        "docs/plan.md",
        "src/demo/__init__.py",
    ];
    for ignored_by in IGNORED_BY {
        let machine = Machine::new();
        let [_, python] = machine.newest();
        let texts = [&format!("{python}\n"), "private\n", "private\n", PRIVATE];
        for (file, text) in private.iter().zip(texts) {
            machine.home.write(&format!("Projects/demo/{file}"), text);
        }
        let list = format!(
            "{}\nCLAUDE.md\nuv.lock\npyproject.toml\n",
            private.join("\n")
        );
        machine.home.write(ignored_by, &list);

        machine.create_demo();

        assert_committed_without(&machine, &private);
        for (file, text) in private.iter().zip(texts) {
            assert_eq!(machine.home.read(&format!("Projects/demo/{file}")), text);
        }
    }
}

/// It gains the lines it lacks all the same.
#[test]
fn an_ignored_ignore_file_or_lockfile_of_the_owner_stays_out_of_the_commit() {
    let machine = Machine::new();
    machine
        .home
        .write("Projects/demo/.gitignore", ".gitignore\nuv.lock\n");
    let lockfile = "version = 1\nrequires-python = \">=3.12\"\n";
    machine.home.write("Projects/demo/uv.lock", lockfile);

    machine.create_demo();

    assert_committed_without(&machine, &[".gitignore", "uv.lock"]);
    let ignored = machine.home.read("Projects/demo/.gitignore");
    assert!(ignored.starts_with(".gitignore\nuv.lock\n\n"), "{ignored}");
}

/// The project shares agent configuration and `.env.example`, and its ignore
/// file says so, except where that would give away a file that is there.
#[test]
fn a_file_the_owner_ignores_is_not_un_ignored() {
    let private = [".claude/notes.md", ".env.example"];
    for ignored_by in IGNORED_BY {
        let machine = Machine::new();
        for file in private {
            machine
                .home
                .write(&format!("Projects/demo/{file}"), "private\n");
        }
        machine
            .home
            .write(ignored_by, ".agents/\n.claude/\n.env.example\n");

        machine.create_demo();

        assert_committed_without(&machine, &private);
        let ignored = machine.home.read("Projects/demo/.gitignore");
        assert!(ignored.contains("\n!.agents/\n!.codex/\n"), "{ignored}");
        let again = machine.babylon(&INIT);
        assert!(again.stdout.starts_with("nothing to do: "), "{again:?}");
    }
}

/// The initializer's own ignore file would ignore the first, which the owner
/// does not, and un-ignore the second, which the machine ignores.
#[test]
fn the_initializers_ignore_file_decides_over_no_file_of_the_owner() {
    for own in [None, Some("mine\n")] {
        let machine = Machine::new();
        machine.home.write("Projects/demo/.env.example", "KEY=\n");
        machine
            .home
            .write("Projects/demo/certs/ca.pem", "private\n");
        machine.home.write(".config/git/ignore", "ca.pem\n");
        if let Some(own) = own {
            machine.home.write("Projects/demo/.gitignore", own);
        }
        machine.home.write(
            "generated",
            "# See the manual.\n\n# secrets\n.env*\n*.pem\n!certs/ca.pem\n!certs/root.pem\n",
        );
        let path = machine.fake_uv("cp \"$HOME/generated\" .gitignore; echo > pyproject.toml");

        let out = machine.babylon_with(&path, &INIT);

        let stopped = "babylon: init stopped at the step `dependencies`: ";
        assert!(out.stderr.starts_with(stopped), "{out:?}");
        machine.stage();
        let staged = machine.git_says(&["ls-files", ".env.example", "certs"]);
        assert_eq!(staged, ".env.example", "{own:?}");
        let ignored = machine.home.read("Projects/demo/.gitignore");
        let before = own.map_or("# See the manual.\n", |own| own);
        let lines = "\n# secrets\n.env*\n*.pem\n!certs/root.pem\n";
        assert!(
            ignored.starts_with(&format!("{before}{lines}")),
            "{ignored}"
        );
    }
}

/// `.git/info/exclude` is the third place Git takes such lines from.
#[test]
fn what_the_project_is_given_is_committed_whatever_its_repository_excludes() {
    let machine = Machine::new();
    machine.home.git_repo("Projects/demo");
    machine.home.write(
        "Projects/demo/.git/info/exclude",
        "src/\n*.toml\n.*\n*.lock\nscripts/\n",
    );

    machine.create_demo();

    assert_committed_without(&machine, &[]);
}

/// A run stops while it moves the initializer's files, and another while it
/// moves the overlay's. The owner puts a file of his own where they had not
/// got yet.
#[test]
fn a_file_put_where_a_stopped_run_had_not_got_stays_out_of_the_commit() {
    let machine = Machine::new();
    let private = ["src/demo/__init__.py", "tests/test_main.py"];
    let test = "# private\n\n\ndef test_nothing() -> None:\n    pass\n";
    machine.home.write(
        ".config/git/ignore",
        &format!("{}\nscripts/\n*.md\n*.toml\n.*\n", private.join("\n")),
    );
    for (file, folder, step, text) in [
        (private[0], "Projects/demo/src", "initializer", PRIVATE),
        (private[1], "Projects/demo/tests", "overlay", test),
    ] {
        machine.home.folder(folder);
        machine.home.set_mode(folder, 0o555);
        let out = machine.babylon(&INIT);
        machine.home.set_mode(folder, 0o755);
        let stopped = format!("babylon: init stopped at the step `{step}`: cannot move ");
        assert!(out.stderr.starts_with(&stopped), "{out:?}");
        machine.home.write(&format!("Projects/demo/{file}"), text);
    }

    machine.create_demo();

    assert_committed_without(&machine, &private);
}

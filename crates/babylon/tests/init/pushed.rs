//! What `babylon init` takes for pushed, and what it still does once the
//! project is committed: only what is left on GitHub.

use crate::github::{ARGS, REPOSITORY, finished_locally};
use crate::machine::{MARKER, Machine};
use crate::support::changes;

const OWN: &str = "https://github.com/Owner/demo.git";
const TITLE: &str = "chore: scaffold the project";
const FETCH: &str = "+refs/heads/main:refs/remotes/origin/main";

impl Machine {
    /// Puts another project of the same name on the `main` there: one with a
    /// manifest, and a first commit titled as `init` titles one.
    fn other_project_on_github(&self) -> String {
        let other = self.home.git_repo("other");
        self.home.write("other/pyproject.toml", "# another one\n");
        self.home.commit_all(&other);
        self.home.git(&other, REWORD);
        let there = self.home.join(REPOSITORY).display().to_string();
        self.home
            .git(&other, ["push", "--quiet", "--force", &there, "main"]);
        self.on_github(&["rev-parse", "main"])
    }

    /// What `git fetch` does in the project.
    fn fetch(&self) {
        let there = self.home.join(REPOSITORY).display().to_string();
        self.git_says(&["fetch", "--quiet", &there, FETCH]);
    }

    fn removed(&self, path: &str) {
        std::fs::remove_file(self.home.join(path)).expect("remove the file");
    }
}

const REWORD: [&str; 9] = [
    "-c",
    "user.name=T",
    "-c",
    "user.email=t@example.com",
    "commit",
    "--quiet",
    "--amend",
    "--message",
    TITLE,
];

/// Another commit with a manifest is there, and git's own hint after the
/// rejected push is followed: it is noted here as a push would be.
#[test]
fn another_project_on_github_is_not_taken_for_this_one() {
    let machine = finished_locally();
    // Older than the other one, so that only the parents' order tells.
    let demo = machine.home.join("Projects/demo");
    let long_ago = [("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z")];
    let amend = ["commit", "--quiet", "--amend", "--no-edit"];
    let out = machine.run_in(&demo, &machine.path(), &long_ago, "git", &amend);
    assert!(out.status.success(), "{out:?}");
    let first = machine.git_says(&["rev-parse", "main"]);
    machine.git_says(&["config", "user.name", "Test"]);
    machine.git_says(&["config", "user.email", "test@example.com"]);
    for integrate in [
        &[
            "merge",
            "-q",
            "--allow-unrelated-histories",
            "-X",
            "ours",
            "origin/main",
        ][..],
        &["rebase", "-q", "-X", "theirs", "origin/main"],
    ] {
        machine.forget_github();
        machine.git_says(&["checkout", "--quiet", "-B", "main", &first]);
        machine.git_says(&["remote", "add", "origin", OWN]);
        machine.github_repository("PRIVATE");
        let other = machine.other_project_on_github();
        // Before the first run on GitHub too.
        machine.fetch();
        for _ in 0..2 {
            let out = machine.babylon(&ARGS);
            assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
            assert!(out.stderr.contains("at the step `push`"), "{out:?}");
            assert!(out.stderr.contains("[rejected]"), "{out:?}");
            assert_eq!(machine.on_github(&["rev-parse", "main"]), other);
            assert!(machine.home.join(MARKER).exists());
        }

        machine.git_says(integrate);
        // The scaffold is told by its title there, however git prints one.
        let encoding = "i18n.logOutputEncoding";
        machine.git_says(&["config", encoding, "UTF-16"]);
        machine.assert_on_github(&machine.babylon(&ARGS));
        machine.git_says(&["config", "--unset", encoding]);
        machine.on_github(&["merge-base", "--is-ancestor", &other, "main"]);
    }
}

#[test]
fn what_was_fetched_does_not_stand_for_the_login() {
    let machine = Machine::new();
    machine.add_github();
    machine.github_repository("PRIVATE");
    machine.home.git_repo("Projects/demo");
    let theirs = "https://github.com/Other/demo.git";
    machine.git_says(&["remote", "add", "origin", theirs]);
    let other = machine.other_project_on_github();
    machine.fetch();
    let before = machine.files();

    let path = machine.intercept("gh api user", "echo 'gh auth login' >&2; exit 4");
    let no_login = "`gh api user --jq .login` failed (exit status: 4)\ngh auth login";
    machine.assert_stopped(&machine.babylon_with(&path, &ARGS), "login", no_login);
    let mut touched = changes(&before, &machine.files());
    touched.retain(|change| !change.contains("intercept"));
    assert_eq!(touched, Vec::<String>::new());

    let out = machine.babylon(&ARGS);
    let not_own = format!("its remote origin is {theirs}, which is not its own repository");
    assert!(out.stderr.contains("at the step `remote`"), "{out:?}");
    assert!(out.stderr.contains(&not_own), "{out:?}");
    assert_eq!(machine.on_github(&["rev-parse", "main"]), other);
}

/// GitHub is asked, whatever git noted here of the last push.
#[test]
fn only_github_says_what_its_main_holds() {
    let machine = finished_locally();
    let not_held = "the main there does not hold the project as it is here";
    // Replaced by someone else right after the push.
    machine.github_repository("PRIVATE");
    let other = machine.other_project_on_github();
    machine.on_github(&["update-ref", "refs/other", &other]);
    machine.on_github(&["update-ref", "-d", "refs/heads/main"]);
    let there = machine.home.join(REPOSITORY).display().to_string();
    // It is a taken name with that ref, so the remote is set by hand.
    machine.git_says(&["remote", "add", "origin", OWN]);
    let replace = format!(
        "\"$real\" \"$@\"; \"$real\" --git-dir='{there}' update-ref refs/heads/main {other}; exit"
    );
    let path = machine.intercept("git push", &replace);
    machine.assert_stopped(&machine.babylon_with(&path, &ARGS), "verify", not_held);
    let out = machine.babylon(&ARGS);
    assert!(out.stderr.contains("[rejected]"), "{out:?}");

    // Accepted there, with the answer lost on the way; then gone on with
    // there. That is no failure, and nothing is pushed over it.
    machine.on_github(&["update-ref", "-d", "refs/heads/main"]);
    machine.git_says(&["config", "--remove-section", "branch.main"]);
    let lost = "GIT_DIR=.git \"$real\" push -q \"$HOME/github/Owner/demo.git\" main; exit 128";
    let path = machine.intercept("git push", lost);
    let out = machine.babylon_with(&path, &ARGS);
    assert!(out.stderr.contains("at the step `push`"), "{out:?}");
    machine
        .home
        .git(&machine.home.join(""), ["clone", "-q", &there, "web"]);
    machine.home.write("web/notes.txt", "notes\n");
    machine.home.commit_all(&machine.home.join("web"));
    machine
        .home
        .git(&machine.home.join("web"), ["push", "--quiet"]);
    let gone_on = machine.on_github(&["rev-parse", "main"]);
    let out = machine.babylon(&ARGS);
    machine_says_created(&machine, &out.stdout, out.code);
    assert_eq!(machine.on_github(&["rev-parse", "main"]), gone_on);
    assert_eq!(machine.git_says(&["rev-parse", "origin/main"]), gone_on);
    let upstream = ["rev-parse", "--abbrev-ref", "main@{upstream}"];
    assert_eq!(machine.git_says(&upstream), "origin/main");
    let again = machine.babylon(&ARGS).stdout;
    assert!(again.starts_with("nothing to do: "), "{again}");
}

/// Nothing is put back, checked or committed again, with none of the
/// profile's tools at hand, also after a run killed right after the commit.
#[test]
fn once_the_project_is_committed_only_github_is_left() {
    let stopped_by = [
        ("git commit", "\"$real\" \"$@\"; kill -9 $PPID; exit 9"),
        ("gh repo create", "exit 9"),
    ];
    for (command, lines) in stopped_by {
        let machine = Machine::new();
        machine.add_github();
        let out = machine.babylon_with(&machine.intercept(command, lines), &ARGS);
        assert_ne!(out.code, Some(0), "{out:?}");
        for tool in ["uv", "just"] {
            machine.removed(&format!("tools/{tool}"));
            machine.removed(&format!("intercept/{tool}"));
        }
        machine.removed("Projects/demo/justfile");
        let path = machine.intercept("gh repo create", "exit 9");
        let out = machine.babylon_with(&path, &ARGS);
        assert!(out.stderr.contains("at the step `remote`"), "{out:?}");
        assert!(!machine.home.join("Projects/demo/justfile").exists());

        // By now it is recorded, whatever the commits say.
        let demo = machine.home.join("Projects/demo");
        machine.removed("Projects/demo/pyproject.toml");
        machine.home.commit_all(&demo);
        machine.home.git_repo("Projects/demo/nested");
        let entries = machine.demo_entries();
        let left = machine.babylon(&[&ARGS[..], &["--dry-run"]].concat());
        assert_eq!(
            left.stdout,
            "check that `gh` is logged in to GitHub\n\
             create the private repository `demo` on GitHub, as its remote origin\n\
             push main to it\n\
             check that it is private and that its main holds the project\n\
             remove that mark\n"
        );

        // `--local` only removes the marker.
        let marker = machine.home.read(MARKER);
        assert!(marker.ends_with("profile = \"python\"\ncommitted = true\n"));
        let before = machine.files();
        let out = machine.babylon(&[&ARGS[..], &["--local"]].concat());
        machine_says_created(&machine, &out.stdout, out.code);
        assert_eq!(
            changes(&before, &machine.files()),
            [format!("removed {MARKER}")]
        );
        machine.home.write(MARKER, &marker);

        let out = machine.babylon(&ARGS);
        machine_says_created(&machine, &out.stdout, out.code);
        assert_eq!(machine.demo_entries(), entries);
        assert_eq!(
            machine.on_github(&["log", "--format=%s", "main"]),
            format!("a commit\n{TITLE}")
        );
    }
}

#[track_caller]
fn machine_says_created(machine: &Machine, stdout: &str, code: Option<i32>) {
    let created = format!("created demo\t{}\n", machine.demo());
    assert_eq!((code, stdout), (Some(0), created.as_str()));
}

/// Its URL may have been set by hand, or the repository deleted since.
#[test]
fn a_repository_that_origin_names_and_github_lacks_is_created() {
    let machine = finished_locally();
    let ssh = "git@github.com:Owner/demo.git";
    machine.git_says(&["remote", "add", "origin", ssh]);
    let dry_run = machine.babylon(&[&ARGS[..], &["--dry-run"]].concat());
    let line = "create the private repository `demo` on GitHub, where it is not there yet\n";
    assert!(dry_run.stdout.contains(line), "{dry_run:?}");

    // Pushed, and gone before it was looked at.
    let gone = "rm -rf \"$HOME/github/Owner\"; \"$real\" \"$@\"; exit";
    let push = "\"$real\" \"$@\"; rm -rf \"$HOME/github/Owner\"; exit 0";
    for (command, lines) in [("gh api user", gone), ("git push", push)] {
        let out = machine.babylon_with(&machine.intercept(command, lines), &ARGS);
        if command == "git push" {
            assert!(out.stderr.contains("at the step `verify`"), "{out:?}");
            machine.assert_on_github(&machine.babylon(&ARGS));
        } else {
            machine.assert_on_github(&out);
            machine.mark_unfinished("python");
            let github = machine.home.join("github/Owner");
            std::fs::remove_dir_all(github).expect("delete it on GitHub");
        }
        assert_eq!(machine.git_says(&["remote", "get-url", "origin"]), ssh);
    }
    let create = "\nrepo create Owner/demo --private\n";
    assert_eq!(machine.gh_log().matches(create).count(), 3);
}

/// The owner's own `ssh` command is run, with nobody to ask.
#[test]
fn ssh_cannot_ask_and_the_owners_command_for_it_is_kept() {
    let machine = finished_locally();
    machine.stand_in("tools/ssh", "echo 'a test ran ssh' >&2; exit 255");
    machine.stand_in(
        "own-ssh",
        "{ [ \"$SSH_ASKPASS_REQUIRE\" = force ] && ! \"$SSH_ASKPASS\" 'Enter passphrase'; } ||\n\
         echo asked >> \"$HOME/ssh-log\"\n\
         [ \"$1\" != -G ] || exit 0\n\
         echo ran >> \"$HOME/ssh-log\"\n\
         for command; do :; done\n\
         cd \"$HOME/github\" && eval \"$command\"",
    );
    let own = machine.home.join("own-ssh").display().to_string();
    machine.git_says(&["config", "--global", "core.sshCommand", &own]);
    machine.git_says(&["remote", "add", "origin", "git@github.com:Owner/demo.git"]);

    let out = machine
        .prepared(&machine.path(), &ARGS)
        .env("GIT_ALLOW_PROTOCOL", "ssh")
        .env("GIT_CONFIG_COUNT", "0")
        .run();

    machine.assert_on_github(&out);
    let log = machine.home.read("ssh-log");
    assert!(log.contains("ran"), "{log}");
    assert!(!log.contains("asked"), "{log}");
}

/// Colours are not asked of `gh`, and an answer that cannot be read stops
/// the run at each step: it does not say that nothing is there.
#[test]
fn an_answer_of_gh_that_cannot_be_read_is_an_error() {
    let machine = finished_locally();
    machine.github_repository("PRIVATE");
    let unreadable = "printf '\\033[1m{}\\n'; exit";
    for (command, step) in [
        ("gh api user", "login"),
        ("gh repo view", "remote"),
        ("gh config get", "remote"),
    ] {
        let path = machine.intercept(command, unreadable);
        let out = machine.babylon_with(&path, &ARGS);
        assert!(
            out.stderr.contains(&format!(
                "at the step `{step}`: cannot read what `gh` says: "
            )),
            "{out:?}"
        );
    }
    for (asked, step) in [(2, "push"), (3, "verify")] {
        let lines = format!(
            "echo >> \"$HOME/asked-{asked}\"\n\
             if [ \"$(grep -c '' \"$HOME/asked-{asked}\")\" = {asked} ]; then {unreadable}; fi"
        );
        let out = machine.babylon_with(&machine.intercept("gh repo view", &lines), &ARGS);
        assert!(
            out.stderr.contains(&format!(
                "at the step `{step}`: cannot read what `gh` says: "
            )),
            "{out:?}"
        );
    }
    let out = machine
        .prepared(&machine.path(), &ARGS)
        .env("CLICOLOR_FORCE", "1")
        .env("GH_FORCE_TTY", "100%")
        .run();
    machine.assert_on_github(&out);
    assert!(!machine.gh_log().contains("repo create"));
}

/// The manifest is in the last commit only: the owner is taking it out.
#[test]
fn a_project_whose_files_are_staged_for_removal_is_refused() {
    let machine = finished_locally();
    machine.git_says(&["rm", "-r", "--quiet", "."]);
    let before = machine.files();
    for local in [&[][..], &["--local"]] {
        let out = machine.babylon(&[&ARGS[..], local].concat());
        let refused = format!(
            "babylon: {} holds an established project, by its pyproject.toml, and init changes \
             nothing in one\n",
            machine.demo()
        );
        machine.assert_refused(&before, &out, &refused);
    }
}

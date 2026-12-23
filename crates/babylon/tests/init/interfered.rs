//! What a run makes of what the owner commits, amends, undoes and switches,
//! at any moment from the first file `init` writes until the marker is gone.
//! Only a commit that `init` made of a project that passed is gone on with.

use crate::github::{ARGS, REPOSITORY};
use crate::machine::{MARKER, Machine};
use crate::support::{Outcome, changes};

const TITLE: &str = "chore: scaffold the project";

impl Machine {
    /// With a `gh` that works, and `notes` committed in `demo` if so.
    fn before_the_run(notes: bool) -> Machine {
        let machine = Machine::new();
        machine.add_github();
        let git = crate::support::real_program("git");
        machine.home.symlink(&git, "only-git/git");
        let demo = machine.home.folder("Projects/demo");
        machine.home.git(&demo, ["init", "--quiet", "-b", "main"]);
        if notes {
            machine.home.write("Projects/demo/notes.txt", "notes\n");
            machine.home.commit_all(&demo);
        }
        machine
    }

    /// Runs `init` with `lines` in place of `command`, which end it.
    fn stopped_by(&self, command: &str, lines: &str) -> Outcome {
        let out = self.babylon_with(&self.intercept(command, lines), &ARGS);
        assert_ne!(out.code, Some(0), "{out:?}");
        assert!(self.home.join(MARKER).exists(), "{out:?}");
        out
    }

    /// Git as the owner runs it in the project.
    fn owner(&self, args: &[&str]) {
        self.git_says(args);
    }

    fn owner_commits(&self, title: &str) {
        self.owner(&["add", "--all"]);
        self.owner(&["commit", "--quiet", "--no-verify", "--message", title]);
    }

    /// Asserts that a run is refused, a dry one too, with nothing changed and
    /// GitHub not asked.
    #[track_caller]
    fn assert_owners_commit_refused(&self) {
        let before = self.files();
        let refused = format!("babylon: {}\n", self.committed_by_owner());
        for dry_run in [&[][..], &["--dry-run"]] {
            let out = self.babylon(&[&ARGS, dry_run].concat());
            self.assert_refused(&before, &out, &refused);
        }
    }

    fn committed_by_owner(&self) -> String {
        format!(
            "{} was committed before init had finished it, and init neither changes nor pushes \
             such a project: undo that commit, with its files kept staged, and the same command \
             resumes; or keep it, and the command with `--local` ends the run and leaves the \
             project as it is",
            self.demo()
        )
    }

    /// Asserts that `--local` removes the marker and does nothing else, with
    /// no tool at hand but git.
    #[track_caller]
    fn assert_local_only_ends_the_run(&self) {
        let path = self.home.join("only-git").display().to_string();
        let before = self.files();
        let local = [&ARGS[..], &["--local"]].concat();
        let left = self.babylon_with(&path, &[&local[..], &["--dry-run"]].concat());
        assert_eq!(left.stdout, "remove that mark\n", "{left:?}");
        let out = self.babylon_with(&path, &local);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
        let removed = [format!("removed {MARKER}")];
        assert_eq!(changes(&before, &self.files()), removed);
    }

    /// Asserts that a run finishes, and that `main` is on GitHub with every
    /// file and with `titles`.
    #[track_caller]
    fn assert_finishes(&self, titles: &str) {
        let out = self.babylon(&ARGS);
        assert_eq!(out.code, Some(0), "{out:?}");
        assert!(!self.home.join(MARKER).exists());
        assert_eq!(self.on_github(&["log", "--format=%s", "main"]), titles);
        for file in ["ty.toml", "uv.lock"] {
            self.on_github(&["cat-file", "-e", &format!("main:{file}")]);
        }
        let manifest = self.on_github(&["show", "main:pyproject.toml"]);
        assert!(manifest.contains("pytest"), "{manifest}");
    }
}

/// The two cases it was found by: a run stopped at `uv add --dev`, and one
/// whose check failed. The title does not make the commit `init`'s.
#[test]
fn a_commit_by_hand_before_the_run_was_done_is_refused_until_it_is_undone() {
    let machine = Machine::before_the_run(false);
    for (command, title) in [("add --dev", TITLE), ("just check", "wip")] {
        machine.stopped_by(command, "exit 9");
        if command == "just check" {
            std::fs::remove_file(machine.home.join("Projects/demo/ty.toml")).expect("remove it");
        }
        machine.owner_commits(title);
        machine.assert_owners_commit_refused();
        // With no branch `main` at all.
        machine.owner(&["branch", "-m", "mine"]);
        machine.assert_owners_commit_refused();
        // Another commit on top is no other case.
        machine.home.write("Projects/demo/more.txt", title);
        machine.owner_commits("more");
        machine.assert_owners_commit_refused();

        let marker = machine.home.read(MARKER);
        machine.assert_local_only_ends_the_run();
        // It lacks something, so it is the owner's.
        let before = machine.files();
        let out = machine.babylon(&ARGS);
        assert!(out.stderr.contains("an established project"), "{out:?}");
        assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());

        machine.home.write(MARKER, &marker);
        machine.owner(&["update-ref", "-d", "HEAD"]);
    }
    machine.assert_finishes(TITLE);
}

/// `main` is what is pushed, whatever is checked out, and the owner's notes
/// are no project.
#[test]
fn a_commit_by_hand_counts_on_main_and_on_what_is_checked_out() {
    let machine = Machine::before_the_run(true);
    machine.stopped_by("just check", "exit 9");
    machine.owner(&["branch", "docs"]);
    machine.owner_commits("wip");
    machine.owner(&["switch", "--quiet", "docs"]);
    machine.assert_owners_commit_refused();
    machine.owner(&["switch", "--quiet", "--detach", "main"]);
    machine.assert_owners_commit_refused();
    machine.owner(&["switch", "--quiet", "docs"]);
    machine.assert_local_only_ends_the_run();
    // Without the marker `main` counts too: no second project beside it.
    let before = machine.files();
    let out = machine.babylon(&ARGS);
    assert!(out.stderr.contains("an established project"), "{out:?}");
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());

    // Complete, so that it goes to GitHub as a finished project does.
    machine.owner(&["switch", "--quiet", "main"]);
    machine.assert_finishes("wip\na commit");
}

/// Undone on top of the owner's notes, or left on a branch of its own, where
/// `init` makes another one on `main`.
#[test]
fn a_commit_that_main_has_no_more_does_not_count() {
    for undo in [
        &["reset", "--quiet", "--soft", "HEAD~1"][..],
        &["reset", "--quiet", "--hard", "HEAD~1"],
        &["switch", "--quiet", "main"],
    ] {
        let machine = Machine::before_the_run(true);
        machine.stopped_by("just check", "exit 9");
        if undo[0] == "switch" {
            machine.owner(&["switch", "--quiet", "--create", "mine"]);
        }
        machine.owner_commits("wip");
        machine.owner(undo);
        // The owner's own work goes on beside it.
        machine.home.write("Projects/demo/notes.txt", "more\n");
        machine.owner(&["commit", "--quiet", "-m", "notes", "--only", "notes.txt"]);
        machine.assert_finishes(&format!("{TITLE}\nnotes\na commit"));
    }
}

/// While `init` is at work, too: the commit is not taken for its own.
#[test]
fn a_commit_by_hand_during_the_run_stops_it() {
    let commit = "\"$real\" \"$@\" || exit; git add --all\n\
                  git commit --quiet --no-verify --message 'chore: scaffold the project'; exit";
    for (command, step) in [
        ("add --dev", "setup"),
        ("just setup", "check"),
        ("just check", "commit"),
    ] {
        let machine = Machine::before_the_run(false);
        let out = machine.stopped_by(command, commit);
        let stopped = format!(
            "babylon: init stopped at the step `{step}`: {}\n",
            machine.committed_by_owner()
        );
        assert!(out.stderr.contains(&stopped), "{out:?}");
        machine.assert_owners_commit_refused();
        assert!(!machine.home.join(REPOSITORY).exists());
    }
}

/// Killed before it could record its commit. Git's reflog has who made it.
#[test]
fn a_commit_of_inits_own_that_is_not_recorded_is_gone_on_with() {
    let killed = "\"$real\" \"$@\"; kill -9 $PPID; exit 9";
    let machine = Machine::before_the_run(false);
    machine.stopped_by("git commit", killed);
    let marker = machine.home.read(MARKER);
    assert!(!marker.contains("committed"), "{marker}");
    let own = machine.git_says(&["rev-parse", "main"]);

    // The owner's from here on, by the title too.
    let amend = ["commit", "--quiet", "--amend", "--no-verify", "-m", TITLE];
    machine.home.write("Projects/demo/more.txt", "more\n");
    machine.owner(&["add", "--all"]);
    machine.owner(&amend);
    machine.assert_owners_commit_refused();
    // On another branch it stands in nobody's way.
    machine.owner(&["branch", "--quiet", "-m", "mine"]);
    machine.owner(&["branch", "main", &own]);
    machine.assert_local_only_ends_the_run();
    machine.home.write(MARKER, &marker);
    machine.assert_finishes(TITLE);
    assert_eq!(machine.on_github(&["rev-parse", "main"]), own);

    // Undone, all is done again.
    let machine = Machine::before_the_run(false);
    machine.stopped_by("git commit", killed);
    machine.owner(&["update-ref", "-d", "HEAD"]);
    std::fs::remove_file(machine.home.join("Projects/demo/ty.toml")).expect("remove it");
    machine.assert_finishes(TITLE);
}

/// Recorded, the project is the owner's to change, and `main` is pushed as it
/// is. No setting of theirs for `git log` hides which commit is the scaffold,
/// and without a reflog a run still knows its own commit.
#[test]
fn once_the_commit_is_recorded_main_is_pushed_whatever_the_owner_does() {
    let machine = Machine::before_the_run(false);
    for (key, value) in [
        ("core.logAllRefUpdates", "false"),
        ("log.showRoot", "false"),
        ("log.follow", "true"),
        ("log.showSignature", "true"),
        ("log.diffMerges", "off"),
        ("i18n.logOutputEncoding", "UTF-16"),
        ("format.pretty", "oneline"),
        ("color.ui", "always"),
    ] {
        machine.owner(&["config", key, value]);
    }
    let out = machine.stopped_by("gh repo create", "exit 9");
    assert!(out.stderr.contains("at the step `remote`"), "{out:?}");

    // No commit on `main`: there is nothing to push, and nothing is made.
    machine.owner(&["branch", "-m", "mine"]);
    let entries = machine.demo_entries();
    let out = machine.babylon(&ARGS);
    let no_main = "at the step `remote`: the project is not committed on the branch main here";
    assert!(out.stderr.contains(no_main), "{out:?}");
    assert_eq!(machine.demo_entries(), entries);
    assert!(!machine.home.join(REPOSITORY).exists());

    // Reworded, and another branch checked out.
    let amend = ["commit", "--quiet", "--amend", "--no-verify", "-m", "mine"];
    machine.owner(&amend);
    machine.owner(&["branch", "main"]);
    let marker = machine.home.read(MARKER);
    machine.assert_local_only_ends_the_run();
    machine.home.write(MARKER, &marker);
    machine.assert_finishes("mine");
    // Pushed is told by the same commit, with one more on top.
    machine.owner(&["switch", "--quiet", "main"]);
    machine.home.write("Projects/demo/more.txt", "more\n");
    machine.owner_commits("more");
    let out = machine.babylon(&ARGS);
    assert!(out.stdout.starts_with("nothing to do: "), "{out:?}");
}

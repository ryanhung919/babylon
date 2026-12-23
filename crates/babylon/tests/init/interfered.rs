//! What a run makes of what the owner commits, amends, undoes and switches,
//! at any moment from the first file `init` writes until the marker is gone.
//! Only a commit that `init` made of a project that passed is gone on with.

use crate::github::{ARGS, REPOSITORY};
use crate::machine::{MARKER, Machine};
use crate::support::{Outcome, changes};

const TITLE: &str = "chore: scaffold the project";

/// Command lines of git.
type Commands = &'static [&'static [&'static str]];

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
    fn assert_owners_commit_refused(&self, undo: &str) {
        self.assert_refused_with(&self.committed_by_owner(undo));
    }

    /// The same where `main` is not checked out and the commit is on
    /// `branch`: no command is named.
    #[track_caller]
    fn assert_commit_off_main_refused(&self, branch: &str) {
        self.assert_refused_with(&format!(
            "{} was committed on {branch} before init had finished it, and init neither changes \
             nor pushes such a project: the same command resumes once `main` is checked out \
             without that commit; or keep it, and the command with `--local` ends the run and \
             leaves the project as it is",
            self.demo()
        ));
    }

    #[track_caller]
    fn assert_refused_with(&self, reason: &str) {
        let before = self.files();
        let refused = format!("babylon: {reason}\n");
        for dry_run in [&[][..], &["--dry-run"]] {
            let out = self.babylon(&[&ARGS, dry_run].concat());
            self.assert_refused(&before, &out, &refused);
        }
    }

    fn committed_by_owner(&self, undo: &str) -> String {
        format!(
            "{} was committed before init had finished it, and init neither changes nor pushes \
             such a project: undo that with {undo}, which keeps its files staged, and the same \
             command resumes; or keep it, and the command with `--local` ends the run and leaves \
             the project as it is",
            self.demo()
        )
    }

    /// Runs the commands in backticks of `undo` as the owner would type them.
    fn owner_types(&self, undo: &str) {
        for command in undo.split('`').skip(1).step_by(2) {
            let words: Vec<&str> = command.split(' ').collect();
            assert_eq!(words[0], "git", "{undo}");
            self.owner(&words[1..]);
        }
    }

    /// Asserts that `--local` removes the marker and does nothing else, with
    /// no tool at hand but git.
    #[track_caller]
    fn assert_local_only_ends_the_run(&self, says: &str) {
        let path = self.home.join("only-git").display().to_string();
        let before = self.files();
        let local = [&ARGS[..], &["--local"]].concat();
        let left = self.babylon_with(&path, &[&local[..], &["--dry-run"]].concat());
        assert_eq!(left.stdout, "remove that mark\n", "{left:?}");
        let out = self.babylon_with(&path, &local);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
        let ended = format!("{says} demo\t{}\n", self.demo());
        assert_eq!(out.stdout, ended);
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

/// What `--local` says of a project that passed no check.
const ENDED: &str = "ended the run, with the project as it was committed and not checked:";

const UNDO_THE_FIRST: &str = "`git update-ref -d HEAD`";
const UNDO_THE_LAST: &str = "`git reset --soft HEAD~1`";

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
        machine.assert_owners_commit_refused(UNDO_THE_FIRST);
        // With no branch `main` at all.
        machine.owner(&["branch", "-m", "mine"]);
        machine.assert_commit_off_main_refused("`mine`");
        // Another commit on top is no other case.
        machine.home.write("Projects/demo/more.txt", title);
        machine.owner_commits("more");
        machine.assert_commit_off_main_refused("`mine`");

        let marker = machine.home.read(MARKER);
        machine.assert_local_only_ends_the_run(ENDED);
        // It lacks something, so it is the owner's.
        let before = machine.files();
        let out = machine.babylon(&ARGS);
        assert!(out.stderr.contains("an established project"), "{out:?}");
        assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());

        machine.home.write(MARKER, &marker);
        machine.owner(&["branch", "-m", "main"]);
        machine.assert_owners_commit_refused(UNDO_THE_FIRST);
        machine.owner_types(UNDO_THE_FIRST);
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
    machine.assert_owners_commit_refused(UNDO_THE_LAST);
    machine.owner(&["switch", "--quiet", "docs"]);
    machine.assert_commit_off_main_refused("`main`");
    machine.owner(&["switch", "--quiet", "--detach", "main"]);
    machine.assert_commit_off_main_refused("`main`");
    machine.owner(&["switch", "--quiet", "docs"]);
    machine.assert_local_only_ends_the_run(ENDED);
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

/// What the refusal names undoes all that the owner committed since, and
/// nothing older: the run resumes with every file.
#[test]
fn the_command_the_refusal_names_undoes_the_commit() {
    for (notes, undo) in [(true, "`git reset --soft HEAD~2`"), (false, UNDO_THE_FIRST)] {
        let machine = Machine::before_the_run(notes);
        machine.stopped_by("just check", "exit 9");
        machine.owner_commits("wip");
        machine.home.write("Projects/demo/more.txt", "more\n");
        machine.owner_commits("more");

        machine.assert_owners_commit_refused(undo);
        machine.owner_types(undo);

        let staged = machine.git_says(&["ls-files"]);
        for file in ["pyproject.toml", "ty.toml", "more.txt"] {
            assert!(staged.lines().any(|one| one == file), "{undo}: {staged}");
        }
        let titles = [TITLE, "\na commit"];
        machine.assert_finishes(&titles[..1 + usize::from(notes)].concat());
    }
}

/// Off `main` no one command is right: one that moves `HEAD` alone would take
/// from `main` what it has gained since, or leave the run on another branch.
#[test]
fn where_main_is_not_checked_out_the_refusal_names_no_command() {
    const DETACH: &[&str] = &["switch", "--quiet", "--detach"];
    const MINE: &[&str] = &["switch", "--quiet", "--create", "mine"];
    const TO_MAIN: &[&str] = &["switch", "--quiet", "main"];
    const NO_MAIN: &[&str] = &["branch", "--quiet", "-D", "main"];
    // `main` gains a file that the commit, one behind it, does not have.
    const BEHIND: Commands = &[
        &["mv", "notes.txt", "later.txt"],
        &[
            "commit",
            "--quiet",
            "-m",
            "later",
            "--only",
            "notes.txt",
            "later.txt",
        ],
        &["switch", "--quiet", "--detach", "HEAD~1"],
    ];
    // What the owner does in Git before the commit and after it, where that
    // is then, and what is on `main` once the run is done, if `main` lacks it.
    let cases: [(bool, Commands, Commands, &str, Option<&str>); 6] = [
        (true, BEHIND, &[], "no branch", Some("later\na commit")),
        (true, &[MINE], &[], "`mine`", Some("a commit")),
        (true, &[DETACH], &[], "no branch", Some("a commit")),
        (true, &[], &[MINE], "`main`", None),
        (false, &[], &[DETACH], "`main`", None),
        (false, &[], &[DETACH, NO_MAIN], "no branch", None),
    ];
    for (notes, before, after, branch, on_main) in cases {
        let machine = Machine::before_the_run(notes);
        machine.stopped_by("just check", "exit 9");
        before.iter().for_each(|command| machine.owner(command));
        machine.owner_commits("wip");
        after.iter().for_each(|command| machine.owner(command));

        machine.assert_commit_off_main_refused(branch);

        if let Some(titles) = on_main {
            machine.owner(TO_MAIN);
            machine.assert_finishes(&format!("{TITLE}\n{titles}"));
        }
    }
}

/// The manifest may be moved before the commit, or be of another stack: a
/// second project at the root is not what the owner wants beside it.
#[test]
fn a_commit_by_hand_with_the_manifest_in_a_subfolder_counts() {
    for moved in ["backend/pyproject.toml", "a b/c/package.json"] {
        let machine = Machine::before_the_run(true);
        machine.stopped_by("just check", "exit 9");
        let to = machine.home.join("Projects/demo").join(moved);
        std::fs::create_dir_all(to.parent().unwrap()).expect("make it");
        std::fs::rename(machine.home.join("Projects/demo/pyproject.toml"), to).expect("move it");
        machine.owner_commits(TITLE);
        machine.assert_owners_commit_refused(UNDO_THE_LAST);

        // Without the marker as well, on `main` and beside it.
        machine.assert_local_only_ends_the_run(ENDED);
        for place in ["main", "HEAD~1"] {
            machine.owner(&["switch", "--quiet", "--detach", place]);
            let before = machine.files();
            for args in [&ARGS[..], &["init", "demo", "--python", "--local"]] {
                let out = machine.babylon(args);
                let refused = format!("an established project, by its {moved}, and");
                assert!(out.stderr.contains(&refused), "{out:?}");
            }
            assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
        }
    }
}

/// `init`'s own commit is found by who made it, wherever the owner has moved
/// the manifest since.
#[test]
fn a_manifest_moved_after_inits_own_commit_does_not_make_that_the_owners() {
    let machine = Machine::before_the_run(false);
    machine.stopped_by("git commit", "\"$real\" \"$@\"; kill -9 $PPID; exit 9");
    machine.home.folder("Projects/demo/backend");
    machine.owner(&["mv", "pyproject.toml", "backend/pyproject.toml"]);
    machine.owner_commits("move");

    let out = machine.babylon(&ARGS);

    assert_eq!(out.code, Some(0), "{out:?}");
    let titles = machine.on_github(&["log", "--format=%s", "main"]);
    assert_eq!(titles, format!("move\n{TITLE}"));
    assert!(!machine.home.join("Projects/demo/pyproject.toml").exists());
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
            machine.committed_by_owner(UNDO_THE_FIRST)
        );
        assert!(out.stderr.contains(&stopped), "{out:?}");
        machine.assert_owners_commit_refused(UNDO_THE_FIRST);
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
    machine.assert_owners_commit_refused(UNDO_THE_FIRST);
    // On another branch it stands in nobody's way.
    machine.owner(&["branch", "--quiet", "-m", "mine"]);
    machine.owner(&["branch", "main", &own]);
    machine.assert_local_only_ends_the_run("created");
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
    machine.assert_local_only_ends_the_run("created");
    machine.home.write(MARKER, &marker);
    machine.assert_finishes("mine");
    // Pushed is told by the same commit, with one more on top.
    machine.owner(&["switch", "--quiet", "main"]);
    machine.home.write("Projects/demo/more.txt", "more\n");
    machine.owner_commits("more");
    let out = machine.babylon(&ARGS);
    assert!(out.stdout.starts_with("nothing to do: "), "{out:?}");
}

//! The steps of `babylon init` on GitHub: the private repository, the push
//! and the look at both. `gh` is a stand-in, and the repository it makes a
//! bare one in the test's home.

use crate::machine::{MARKER, Machine};
use crate::support::{Outcome, changes};

pub const ARGS: [&str; 3] = ["init", "demo", "--python"];

/// Where the stand-in keeps the repository of the owner's account.
pub const REPOSITORY: &str = "github/Owner/demo.git";

const RESUME: &str = "\nOnce that is fixed, run the same command again: it resumes at this step.\n";

/// What `gh` says when it cannot reach GitHub.
const NO_NETWORK: &str = "error connecting to api.github.com\n\
                          check your internet connection or https://githubstatus.com";

impl Machine {
    /// Puts a `gh` in place that is logged in as `Owner` and knows of one
    /// repository, `Owner/demo`, which is there once [`REPOSITORY`] is. The
    /// file `visibility` in it says what that is, and `renamed` its new name.
    pub fn add_github(&self) {
        self.stand_in(
            "tools/gh",
            r#"echo "$*" >> "$HOME/gh-log"
[ -z "$CLICOLOR_FORCE$GH_FORCE_TTY" ] || printf '\033[1;37m'
repo="$HOME/github/Owner/demo.git"
case "$GH_HOST $*" in
'github.com api user --jq .login') echo Owner ;;
'github.com config get git_protocol --host github.com')
    cat "$HOME/protocol" 2>/dev/null || echo https ;;
'github.com repo view Owner/demo --json nameWithOwner,visibility,isEmpty,url,sshUrl')
    if [ ! -d "$repo" ]; then
        echo "GraphQL: Could not resolve to a Repository with the name 'Owner/demo'. (repository)" >&2
        exit 1
    fi
    name=$(cat "$repo/renamed" 2>/dev/null || echo Owner/demo)
    visibility=$(cat "$repo/visibility" 2>/dev/null || echo PRIVATE)
    empty=true
    [ -z "$(git --git-dir="$repo" for-each-ref)" ] || empty=false
    echo "{\"isEmpty\":$empty,\"nameWithOwner\":\"$name\",\"sshUrl\":\"git@github.com:$name.git\",\"url\":\"https://github.com/$name\",\"visibility\":\"$visibility\"}" ;;
"github.com repo create Owner/demo --private --source $HOME/Projects/demo --remote origin" | \
'github.com repo create Owner/demo --private')
    if [ -d "$repo" ]; then
        echo 'GraphQL: Name already exists on this account (createRepository)' >&2
        exit 1
    fi
    git init --quiet --bare --initial-branch=main "$repo" || exit
    echo https://github.com/Owner/demo
    case "$*" in *--source*) git -C "$HOME/Projects/demo" remote add origin https://github.com/Owner/demo.git ;; esac ;;
*) echo "unexpected: $GH_HOST $*" >&2; exit 9 ;;
esac"#,
        );
    }

    /// What git prints in the repository on GitHub.
    pub fn on_github(&self, args: &[&str]) -> String {
        self.home.git(&self.home.join(REPOSITORY), args)
    }

    /// Makes the repository there by hand, as `visibility` and empty.
    pub fn github_repository(&self, visibility: &str) {
        let folder = self.home.folder(REPOSITORY);
        self.home
            .git(&folder, ["init", "--quiet", "--bare", "-b", "main"]);
        self.home
            .write(&format!("{REPOSITORY}/visibility"), visibility);
    }

    /// Puts a commit of someone else's on the `main` there.
    fn commit_on_github(&self) {
        let other = self.home.git_repo("other");
        self.home.write("other/notes.txt", "notes\n");
        self.home.commit_all(&other);
        let there = self.home.join(REPOSITORY).display().to_string();
        self.home.git(&other, ["push", "--quiet", &there, "main"]);
    }

    /// Takes the project back to where `--local` left it.
    pub fn forget_github(&self) {
        for remote in self.git_says(&["remote"]).lines() {
            self.git_says(&["remote", "remove", remote]);
        }
        for path in [REPOSITORY, "other", MARKER, "gh-log"].map(|path| self.home.join(path)) {
            if path.is_dir() {
                std::fs::remove_dir_all(path).expect("remove the folder");
            } else if path.exists() {
                std::fs::remove_file(path).expect("remove the file");
            }
        }
    }

    /// Every command line `gh` was run with.
    pub fn gh_log(&self) -> String {
        if self.home.join("gh-log").exists() {
            self.home.read("gh-log")
        } else {
            String::new()
        }
    }

    /// Asserts that `out` created `demo` or went on with it to the end, and
    /// that GitHub has its `main` and nothing else.
    #[track_caller]
    pub fn assert_on_github(&self, out: &Outcome) {
        assert_eq!(out.code, Some(0), "{out:?}");
        assert_eq!(out.stdout, format!("created demo\t{}\n", self.demo()));
        let main = self.git_says(&["rev-parse", "main"]);
        assert_eq!(
            self.on_github(&["for-each-ref", "--format=%(refname) %(objectname)"]),
            format!("refs/heads/main {main}")
        );
        assert_eq!(
            self.git_says(&["rev-parse", "--abbrev-ref", "main@{upstream}"]),
            "origin/main"
        );
        assert_eq!(self.git_says(&["status", "--porcelain"]), "");
        assert!(!self.home.join(MARKER).exists());
    }

    /// Asserts that `out` stopped at `step` by `problem`.
    #[track_caller]
    pub fn assert_stopped(&self, out: &Outcome, step: &str, problem: &str) {
        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
        assert_eq!(
            out.stderr,
            format!("babylon: init stopped at the step `{step}`: {problem}{RESUME}")
        );
    }
}

/// A machine whose `demo` was finished with `--local`.
pub fn finished_locally() -> Machine {
    let machine = Machine::new();
    machine.create_demo();
    // No step of that run asked `gh` anything: the one there fails.
    assert_eq!(machine.gh_log(), "");
    machine.add_github();
    machine
}

#[test]
fn a_new_project_is_pushed_to_a_private_repository() {
    let machine = Machine::new();
    machine.add_github();

    let out = machine.babylon(&ARGS);

    machine.assert_created(&out, "demo");
    machine.assert_on_github(&out);
    assert_eq!(
        machine.on_github(&["log", "--format=%s"]),
        "chore: scaffold the project"
    );
    assert_eq!(
        machine.git_says(&["remote", "-v"]),
        "origin\thttps://github.com/Owner/demo.git (fetch)\n\
         origin\thttps://github.com/Owner/demo.git (push)"
    );
    // Creating and pushing are two steps, and GitHub is asked before the
    // push and after it.
    let view = "repo view Owner/demo --json nameWithOwner,visibility,isEmpty,url,sshUrl\n";
    let create = format!(
        "repo create Owner/demo --private --source {} --remote origin\n",
        machine.demo()
    );
    let log = format!("api user --jq .login\n{view}{create}{view}{view}");
    assert_eq!(machine.gh_log(), log);

    // What comes later is the owner's: their commits, and what they make of
    // the repository.
    machine.home.write("Projects/demo/notes.txt", "notes\n");
    machine.home.commit_all(&machine.home.join("Projects/demo"));
    machine
        .home
        .write(&format!("{REPOSITORY}/visibility"), "PUBLIC");
    let before = machine.files();
    for dry_run in [&[][..], &["--dry-run"]] {
        let out = machine.babylon(&[&ARGS, dry_run].concat());
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
        assert_eq!(
            out.stdout,
            format!("nothing to do: demo\t{}\n", machine.demo())
        );
        assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
    }
}

#[test]
fn a_dry_run_lists_the_github_steps_without_gh() {
    let machine = Machine::new();
    let login = "check that `gh` is logged in to GitHub\n";
    let there = "create the private repository `demo` on GitHub, as its remote origin\n\
                 push main to it\n\
                 check that it is private and that its main holds the project\n\
                 remove that mark\n";
    let dry_run = |options: &[&str]| {
        let before = machine.files();
        let out = machine.babylon(&[&ARGS, &["--dry-run"][..], options].concat());
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
        assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
        out.stdout
    };

    let local = dry_run(&["--local"]);
    let local = local
        .strip_suffix("remove that mark\n")
        .expect("the last step");
    let note = "note in that mark that the project is committed\n";
    assert_eq!(dry_run(&[]), format!("{login}{local}{note}{there}"));

    machine.create_demo();
    let mark = "mark the project as unfinished, in its .git folder\n";
    assert_eq!(dry_run(&[]), format!("{login}{mark}{there}"));
    assert_eq!(machine.gh_log(), "");
}

#[test]
fn without_gh_or_its_login_nothing_is_created() {
    let machine = Machine::new();
    machine.add_github();
    for (program, real) in [
        ("just", machine.home.join("tools/just")),
        ("uv", machine.home.join("tools/uv")),
        ("git", crate::support::real_program("git")),
    ] {
        machine.home.symlink(&real, &format!("no-gh/{program}"));
    }
    let no_gh = machine.home.join("no-gh").display().to_string();
    let before = machine.files();
    for dry_run in [&[][..], &["--dry-run"]] {
        let out = machine.babylon_with(&no_gh, &[&ARGS, dry_run].concat());
        let stopped = "babylon: init stopped at the step `preflight`: not found on PATH: gh";
        machine.assert_refused(&before, &out, &format!("{stopped}{RESUME}"));
    }

    let no_login = "To get started with GitHub CLI, please run:  gh auth login";
    for (said, code) in [(no_login, 4), (NO_NETWORK, 1)] {
        let path = machine.intercept("gh api user", &format!("echo '{said}' >&2; exit {code}"));
        let before = machine.files();
        let out = machine.babylon_with(&path, &ARGS);
        let stopped = format!(
            "babylon: init stopped at the step `login`: `gh api user --jq .login` failed (exit \
             status: {code})\n{said}{RESUME}"
        );
        machine.assert_refused(&before, &out, &stopped);
    }
}

/// Each stops a project that `--local` finished, which stays as it was, and
/// the same command goes on once the cause is gone.
#[test]
fn a_failure_on_github_leaves_the_project_complete_and_the_next_run_finishes() {
    let machine = finished_locally();
    let commit = machine.git_says(&["rev-parse", "HEAD"]);
    let is_complete = |out: &Outcome| {
        assert_eq!(machine.git_says(&["rev-parse", "HEAD"]), commit, "{out:?}");
        assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
        machine.assert_demo_is_complete();
    };
    let create = format!(
        "`gh repo create Owner/demo --private --source {} --remote origin` failed (exit status: \
         1)\n{NO_NETWORK}",
        machine.demo()
    );
    let push = "`git push --quiet --set-upstream origin refs/heads/main:refs/heads/main` failed \
                (exit status: 128)\nno network";
    let no_network = format!("echo '{NO_NETWORK}' >&2; exit 1");
    for (command, lines, step, problem) in [
        (
            "gh api user",
            "echo 'gh auth login' >&2; exit 4",
            "login",
            "`gh api user --jq .login` failed (exit status: 4)\ngh auth login",
        ),
        ("gh repo", &no_network, "remote", &create),
        ("git push", "echo 'no network' >&2; exit 128", "push", push),
    ] {
        let path = machine.intercept(command, lines);
        let out = machine.babylon_with(&path, &ARGS);
        machine.assert_stopped(&out, step, problem);
        is_complete(&out);
    }
    machine.assert_on_github(&machine.babylon(&ARGS));

    // A name that is taken.
    let taken = |fault: &str, name: &str| {
        machine.assert_stopped(
            &machine.babylon(&ARGS),
            "remote",
            &format!(
                "the name is taken on GitHub: https://github.com/{name} {fault}, and init uses \
                 only an empty private repository of yours"
            ),
        );
        assert_eq!(machine.git_says(&["remote"]), "");
        assert!(!machine.gh_log().contains("repo create"));
    };
    machine.forget_github();
    machine.github_repository("PRIVATE");
    machine.commit_on_github();
    let theirs = machine.on_github(&["rev-parse", "main"]);
    taken("has commits", "Owner/demo");
    assert_eq!(machine.on_github(&["rev-parse", "main"]), theirs);

    machine.forget_github();
    machine.github_repository("PUBLIC");
    taken("is public", "Owner/demo");
    machine.github_repository("INTERNAL");
    taken("is internal", "Owner/demo");
    machine.github_repository("PRIVATE");
    let renamed = format!("{REPOSITORY}/renamed");
    machine.home.write(&renamed, "Owner/shop");
    taken("is where `Owner/demo` leads now", "Owner/shop");
    assert_eq!(machine.on_github(&["for-each-ref"]), "");

    std::fs::remove_dir_all(machine.home.join(REPOSITORY)).expect("free the name");
    let out = machine.babylon(&ARGS);
    is_complete(&out);
    machine.assert_on_github(&out);
}

/// Stopped inside `gh`, once GitHub has the repository, and right after it.
#[test]
fn a_run_stopped_around_the_creation_uses_what_is_there() {
    let machine = finished_locally();
    let made = "git init --quiet --bare --initial-branch=main \"$HOME/github/Owner/demo.git\"";
    let after_gh = "\"$real\" \"$@\"; kill -9 $PPID; exit 9";
    for (protocol, lines, origin) in [
        (
            "https",
            format!("{made}; kill -9 $PPID; exit 9"),
            "https://github.com/Owner/demo.git",
        ),
        (
            "ssh",
            format!("{made}; exit 9"),
            "git@github.com:Owner/demo.git",
        ),
        (
            "https",
            after_gh.to_string(),
            "https://github.com/Owner/demo.git",
        ),
    ] {
        machine.forget_github();
        machine.home.write("protocol", protocol);
        let path = machine.intercept("gh repo create", &lines);
        let out = machine.babylon_with(&path, &ARGS);
        assert_ne!(out.code, Some(0), "{out:?}");
        assert!(machine.home.join(MARKER).exists());

        machine.assert_on_github(&machine.babylon(&ARGS));
        assert_eq!(
            machine.git_says(&["config", "--get-all", "remote.origin.url"]),
            origin
        );
    }
}

#[test]
fn a_remote_of_another_repository_stops_the_run_and_is_kept() {
    let machine = finished_locally();
    let own = "https://github.com/Owner/demo.git";
    let not_own = |url: &str| {
        format!(
            "its remote origin is {url}, which is not its own repository on GitHub, and init \
             changes no remote"
        )
    };
    for url in [
        "https://gitlab.com/Owner/demo.git",
        "https://github.com/Owner/shop.git",
        "https://github.com.example.com/Owner/demo.git",
        "https://example.com/x@github.com/Owner/demo",
        "http://github.com/Owner/demo.git",
        "git@example.com:Owner/demo.git",
        "/srv/git/demo.git",
    ] {
        machine.forget_github();
        machine.git_says(&["remote", "add", "origin", url]);
        let before = machine.files();
        for dry_run in [&[][..], &["--dry-run"]] {
            let out = machine.babylon(&[&ARGS, dry_run].concat());
            machine.assert_stopped(&out, "remote", &not_own(url));
            assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
        }
    }

    // Another account's, which only `gh` can tell.
    machine.forget_github();
    let theirs = "https://github.com/Other/demo.git";
    machine.git_says(&["remote", "add", "origin", theirs]);
    let out = machine.babylon(&ARGS);
    machine.assert_stopped(&out, "remote", &not_own(theirs));
    assert_eq!(machine.gh_log(), "api user --jq .login\n");
    assert_eq!(
        machine.git_says(&["config", "--get-regexp", "^remote.*url"]),
        format!("remote.origin.url {theirs}")
    );

    // One that is pushed to elsewhere.
    machine.forget_github();
    machine.git_says(&["remote", "add", "origin", own]);
    machine.git_says(&["remote", "set-url", "--push", "origin", "/srv/demo.git"]);
    let out = machine.babylon(&ARGS);
    machine.assert_stopped(&out, "remote", &not_own("/srv/demo.git"));
}

#[test]
fn the_projects_own_remote_is_gone_on_with_while_it_is_private() {
    let machine = finished_locally();
    for url in [
        "https://github.com/Owner/demo.git",
        "https://github.com/owner/Demo/",
        "https://Owner@github.com/Owner/demo",
        "git@github.com:Owner/demo.git",
        "ssh://git@github.com/Owner/demo.git",
    ] {
        machine.forget_github();
        machine.git_says(&["remote", "add", "origin", url]);
        let out = machine.babylon(&[&ARGS, &["--dry-run"][..]].concat());
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{url}");
        assert!(!out.stdout.contains("as its remote origin"), "{out:?}");
    }
    machine.forget_github();
    machine.git_says(&[
        "remote",
        "add",
        "origin",
        "https://github.com/Owner/demo.git",
    ]);
    machine.github_repository("PUBLIC");
    let is_public = "https://github.com/Owner/demo is public, and init pushes only to a private \
                     repository of yours";
    let out = machine.babylon(&ARGS);
    machine.assert_stopped(&out, "push", is_public);
    assert_eq!(machine.on_github(&["for-each-ref"]), "");

    // It has commits that the project lacks: they are not pushed over.
    machine.github_repository("PRIVATE");
    machine.commit_on_github();
    let theirs = machine.on_github(&["rev-parse", "main"]);
    let out = machine.babylon(&ARGS);
    assert!(out.stderr.contains("at the step `push`"), "{out:?}");
    assert!(out.stderr.contains("[rejected]"), "{out:?}");
    assert_eq!(machine.on_github(&["rev-parse", "main"]), theirs);

    machine.on_github(&["update-ref", "-d", "refs/heads/main"]);
    machine.assert_on_github(&machine.babylon(&ARGS));
    assert!(!machine.gh_log().contains("repo create"));
}

/// The clone's `origin/main` is there before anything is pushed.
#[test]
fn a_clone_of_the_owners_own_repository_is_used() {
    let machine = Machine::new();
    machine.add_github();
    machine.github_repository("PRIVATE");
    machine.commit_on_github();
    let there = machine.home.join(REPOSITORY).display().to_string();
    machine.home.git(
        &machine.home.join("Projects"),
        ["clone", "-q", &there, "demo"],
    );
    let origin = "https://github.com/Owner/demo.git";
    machine.git_says(&["remote", "set-url", "origin", origin]);

    let out = machine.babylon(&ARGS);

    machine.assert_on_github(&out);
    assert_eq!(
        machine.on_github(&["log", "--format=%s"]).lines().next(),
        Some("chore: scaffold the project")
    );
    assert!(!machine.gh_log().contains("repo create"));
}

/// Until GitHub is found as it should be, no run says that it is.
#[test]
fn a_push_that_left_github_otherwise_is_not_confirmed() {
    let machine = finished_locally();
    let visibility = machine.home.join(REPOSITORY).join("visibility");
    let publish = format!(
        "\"$real\" \"$@\"; echo PUBLIC > '{}'; exit",
        visibility.display()
    );
    let is_public = "https://github.com/Owner/demo is public, and init pushes only to a private \
                     repository of yours";

    let out = machine.babylon_with(&machine.intercept("git push", &publish), &ARGS);
    machine.assert_stopped(&out, "verify", is_public);
    let out = machine.babylon(&ARGS);
    machine.assert_stopped(&out, "push", is_public);
    std::fs::remove_file(visibility).expect("make it private");

    let not_held = "the main there does not hold the project as it is here";
    let commit = "1".repeat(40);
    for said in ["true", &format!("echo '{commit}\trefs/heads/main'")] {
        let path = machine.intercept("git ls-remote origin", &format!("{said}; exit"));
        let out = machine.babylon_with(&path, &ARGS);
        machine.assert_stopped(&out, "verify", not_held);
    }

    // The owner has gone on with the project in the meantime.
    let pushed = machine.on_github(&["rev-parse", "main"]);
    machine.home.write("Projects/demo/notes.txt", "notes\n");
    machine.home.commit_all(&machine.home.join("Projects/demo"));
    let out = machine.babylon(&ARGS);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(machine.on_github(&["rev-parse", "main"]), pushed);
    assert!(!machine.home.join(MARKER).exists());
}

#[test]
fn a_run_stopped_on_github_is_finished_without_it_by_local() {
    let machine = finished_locally();
    let path = machine.intercept("gh repo create", "exit 9");
    machine.babylon_with(&path, &ARGS);
    assert!(machine.home.join(MARKER).exists());
    let log = machine.gh_log();

    let out = machine.babylon(&[&ARGS, &["--local"][..]].concat());

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert!(!machine.home.join(MARKER).exists());
    assert_eq!(machine.gh_log(), log);
    assert_eq!(machine.git_says(&["remote"]), "");
}

/// More than the steps on GitHub is left, so the project is the owner's.
#[test]
fn a_local_project_that_lacks_something_is_not_pushed() {
    let machine = finished_locally();
    std::fs::remove_file(machine.home.join("Projects/demo/justfile")).expect("remove it");
    let before = machine.files();

    let out = machine.babylon(&ARGS);

    let refused = format!(
        "babylon: {} holds an established project, by its pyproject.toml, and init changes \
         nothing in one\n",
        machine.demo()
    );
    machine.assert_refused(&before, &out, &refused);
}

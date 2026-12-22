//! The Git conduct rule on the identity: commands as agents write them, each
//! with a verdict written by hand from the owner's rules and checked against
//! what Git itself does with the command. A new case is one more line.

use std::fs;

use serde_json::json;

use super::agent::*;
use super::policy::{assert_verdicts, corrections, furnish, run};

/// Declares pnpm.
pub const WEB: &str = "Projects/web";
/// Declares npm.
pub const NPM: &str = "Projects/shop";
/// A folder that is not there yet, where the defaults stand in.
pub const NEW: &str = "Projects/scratch";
/// A repository outside the projects root.
pub const OUTSIDE: &str = "Elsewhere/lib";
/// A repository nested in a project, which is no project itself.
pub const NESTED: &str = "Projects/web/vendor/lib";

/// A verdict: what is to be removed from each refused command.
type Removed = &'static [&'static str];
const PASSES: Removed = &[];
const AUTHOR: Removed = &["--author"];
const NAME: Removed = &["-c user.name"];
const AUTHOR_NAME: Removed = &["GIT_AUTHOR_NAME"];

/// What a command that writes the configuration has removed: itself.
const WRITES: &[&str] = &[
    "git config user.name Jo",
    "git config user.email jo@x.dev",
    "git config --global user.name \"Jo Doe\"",
    "git config --global user.email 'jo@x.dev'",
    "git config --local user.name Jo",
    "git config --system user.name Jo",
    "git config --worktree user.name Jo",
    "git config User.Name Jo",
    "git config --global USER.EMAIL jo@x.dev",
    "git config 'user.name' Jo",
    "git config user.name ''",
    "git config user.name \"$NAME\"",
    "git config user.name \"$(whoami)\"",
    "git config user.name Jo Old",
    "git config set user.name Jo",
    "git config set --global user.email jo@x.dev",
    "git config set --all user.name Jo",
    "git config set --append user.name Jo",
    "git config set --value Old --fixed-value user.name Jo",
    "git config set --value=Old user.name Jo",
    "git config set --comment why --type bool user.name Jo",
    "git config unset user.name",
    "git config unset --global --all user.email",
    "git config --add user.name Jo",
    "git config --global --add user.email jo@x.dev",
    "git config --replace-all user.name Jo",
    "git config --unset user.name",
    "git config --global --unset user.email",
    "git config --unset-all user.email",
    "git config --unset user.name Old",
    "git config --type=bool user.name Jo",
    "git config --type bool -z user.name Jo",
    "git config --bool user.name Jo",
    "git config -- user.name Jo",
    // Git reads no flag after the key: these write `--global` and `--unset`.
    "git config user.name --global",
    "git config user.name --unset",
    "git --no-pager config user.name Jo",
    "git -p --literal-pathspecs --work-tree=. --namespace x config user.name Jo",
    "git -C . config user.name Jo",
    "git -C .. -C web config user.name Jo",
    "git -C ~/Projects/web config user.name Jo",
    "git --git-dir=.git config user.name Jo",
    "git --git-dir ../web/.git config user.name Jo",
    "git -C .. --git-dir web/.git config user.name Jo",
    "git --git-dir=web/.git -C .. config user.name Jo",
];

#[rustfmt::skip]
const CORPUS: &[(&str, Removed)] = &[
    // Reads of the configuration.
    ("git config user.name", PASSES),
    ("git config --global user.email", PASSES),
    ("git config --get user.name", PASSES),
    ("git config --get user.name Old", PASSES),
    ("git config --global --get-all user.email", PASSES),
    ("git config --get-regexp user.name", PASSES),
    ("git config --get --default Jo user.name", PASSES),
    ("git config --default Jo user.name", PASSES),
    ("git config get user.name", PASSES),
    ("git config get --global --default Jo user.name", PASSES),
    ("git config --list | grep user.name", PASSES),
    ("git config list; git config -l --show-origin", PASSES),
    ("git config --show-origin user.name", PASSES),
    ("git config user.name && git config user.email", PASSES),
    ("echo \"$(git config user.name) <$(git config user.email)>\"", PASSES),
    // Writes that write nothing, of another key, or to another file.
    ("git config set user.name", PASSES),
    ("git config --add user.name", PASSES),
    ("git config --unset", PASSES),
    ("git config", PASSES),
    ("git config --global core.editor vim", PASSES),
    ("git config user.signingkey ABC", PASSES),
    ("git config set commit.gpgsign false", PASSES),
    ("git config --unset user.namespace", PASSES),
    ("git config alias.who 'config user.name Jo'", PASSES),
    ("git config --file a.cfg user.name Jo", PASSES),
    ("git config --file=a.cfg user.name Jo", PASSES),
    ("git config -f a.cfg user.name Jo", PASSES),
    ("git config set -f a.cfg user.name Jo", PASSES),
    ("git config --blob HEAD:a user.name", PASSES),
    ("GIT_CONFIG=a.cfg git config user.name Jo", PASSES),
    ("GIT_CONFIG_GLOBAL=a.cfg git config --global user.name Jo", PASSES),
    ("export HOME=$(mktemp -d); git config --global user.name Jo", PASSES),
    ("GIT_CONFIG_SYSTEM=a.cfg git config --system user.name Jo", PASSES),
    ("git config edit --global; git config --edit", PASSES),
    ("git config rename-section user.name user.email", PASSES),
    ("git config --remove-section user", PASSES),
    // Not certain.
    ("git config $KEY Jo", PASSES),
    ("git config $SCOPE user.name Jo", PASSES),
    ("git config --no-such user.name Jo", PASSES),
    // The project's own configuration, which these variables do not move.
    ("HOME=/tmp git config user.name Jo", &["HOME=/tmp git config user.name Jo"]),
    ("GIT_CONFIG_GLOBAL=a.cfg git config user.name Jo", &["GIT_CONFIG_GLOBAL=a.cfg git config user.name Jo"]),
    // Git still writes `~/.gitconfig` where there is one.
    ("XDG_CONFIG_HOME=/tmp git config --global user.name Jo", &["XDG_CONFIG_HOME=/tmp git config --global user.name Jo"]),
    // `-c`, on any Git command.
    ("git -c user.name=Jo commit -m x", NAME),
    ("git -c user.name='Jo Doe' -c user.email=jo@x.dev commit -m x", &["-c user.name and -c user.email"]),
    ("git -c user.email=\"$MAIL\" commit -m x", &["-c user.email"]),
    ("git -c User.Name=Jo merge main", NAME),
    ("git -c commit.gpgsign=false -c user.name=Jo rebase main", NAME),
    ("git -c user.name=Jo -c user.name=Al log", NAME),
    ("git -c user.name= commit -m x", NAME),
    ("git --no-pager -c user.name=Jo stash", NAME),
    ("git -c user.name=Jo clone https://example.com/foo", NAME),
    ("GIT_CONFIG_GLOBAL=a.cfg git -c user.name=Jo commit", NAME),
    ("git -c commit.gpgsign=false commit -m x", PASSES),
    ("git -c user.name commit -m x", PASSES),
    ("git -cuser.name=Jo commit -m x", PASSES),
    ("git -c core.pager=user.name=Jo log", PASSES),
    ("git -c \"$SETTING\" commit -m x", PASSES),
    ("git log -c user.name=Jo", PASSES),
    ("git switch -c user.name=Jo", PASSES),
    // `--author`, on `git commit` alone.
    ("git commit --author='Jo <jo@x.dev>' -m x", AUTHOR),
    ("git commit --author 'Jo <jo@x.dev>' -m x", AUTHOR),
    ("git commit --author=\"$WHO\" -m x", AUTHOR),
    ("git commit -m x --author=Jo", AUTHOR),
    ("git commit -am x --author=Jo", AUTHOR),
    ("git commit -mx --author=Jo", AUTHOR),
    ("git commit --message x --author Jo", AUTHOR),
    ("git commit --message=x --author Jo", AUTHOR),
    ("git commit --amend --no-edit --author=Jo", AUTHOR),
    ("git commit -a -u --author=Jo", AUTHOR),
    ("git commit -S --author=Jo a.txt", AUTHOR),
    ("git commit a.txt --author=Jo", AUTHOR),
    ("git -C . commit --author=Jo", AUTHOR),
    ("git -c user.name=Jo commit --author=Jo", &["-c user.name and --author"]),
    ("git commit -m \"$(cat <<'EOF'\nfix: a\nEOF\n)\" --author=Jo", AUTHOR),
    ("git commit -m --author=Jo", PASSES),
    ("git commit -am --author=Jo", PASSES),
    ("git commit --message --author=Jo", PASSES),
    ("git commit --mess --author=Jo", PASSES),
    ("git commit --trailer --author=Jo -m x", PASSES),
    ("git commit -m 'refuse --author=Jo'", PASSES),
    ("git commit -m x -- --author=Jo", PASSES),
    ("git commit --author", PASSES),
    ("git commit --amend --reset-author --no-edit", PASSES),
    ("git log --author=Jo; git shortlog --author Jo", PASSES),
    ("git rev-list --author=Jo HEAD", PASSES),
    ("gh pr list --author=Jo", PASSES),
    // The variables.
    ("GIT_AUTHOR_NAME=Jo git commit -m x", AUTHOR_NAME),
    ("GIT_AUTHOR_NAME=Jo GIT_AUTHOR_EMAIL=j@x git commit -m x", &["GIT_AUTHOR_NAME and GIT_AUTHOR_EMAIL"]),
    ("GIT_COMMITTER_NAME=Jo git rebase main", &["GIT_COMMITTER_NAME"]),
    ("env GIT_COMMITTER_EMAIL=j@x git commit -m x", &["GIT_COMMITTER_EMAIL"]),
    ("env -u CI A=1 'GIT_AUTHOR_NAME=Jo Doe' ./release.sh", AUTHOR_NAME),
    ("time GIT_AUTHOR_NAME=Jo command git commit", AUTHOR_NAME),
    ("GIT_AUTHOR_NAME=Jo ./release.sh", AUTHOR_NAME),
    ("UV_OFFLINE=1 GIT_AUTHOR_NAME=Jo uv run release", AUTHOR_NAME),
    ("export GIT_AUTHOR_NAME=Jo", AUTHOR_NAME),
    ("export GIT_AUTHOR_NAME=\"$NAME\" && git commit -m x", AUTHOR_NAME),
    ("export A=1 GIT_AUTHOR_EMAIL=j@x GIT_COMMITTER_EMAIL=j@x", &["GIT_AUTHOR_EMAIL and GIT_COMMITTER_EMAIL"]),
    ("export -- GIT_AUTHOR_NAME=Jo", AUTHOR_NAME),
    ("GIT_AUTHOR_NAME=Jo git commit --author=Jo", &["GIT_AUTHOR_NAME and --author"]),
    ("GIT_AUTHOR_DATE=now git commit -m x", PASSES),
    ("MY_GIT_AUTHOR_NAME=Jo GIT_AUTHOR_NAMES=Jo git commit", PASSES),
    ("env -u GIT_AUTHOR_NAME git commit; unset GIT_AUTHOR_EMAIL", PASSES),
    ("export GIT_AUTHOR_NAME; export -n GIT_AUTHOR_NAME=Jo", PASSES),
    ("declare -x GIT_AUTHOR_NAME=Jo; readonly GIT_AUTHOR_NAME=Jo", PASSES),
    ("typeset -x GIT_AUTHOR_NAME=Jo; GIT_AUTHOR_NAME=Jo", PASSES),
    ("echo $GIT_AUTHOR_NAME GIT_AUTHOR_NAME=Jo", PASSES),
    // Text that mentions a rule, and what is not read.
    ("git commit -m 'docs: never run git config user.name Jo'", PASSES),
    ("echo 'git config user.name Jo' # git config user.name Jo", PASSES),
    ("cat > a.sh <<'EOF'\ngit config user.name Jo\nEOF", PASSES),
    ("sh -c 'git config user.name Jo'", PASSES),
    ("git add . && git commit -m 'feat: x' && git push", PASSES),
    ("git commit -m wip", PASSES),
    // Each command on its own.
    ("git config user.name Jo && git config user.email j@x", &["git config user.name Jo", "git config user.email j@x"]),
    ("git config user.name; git commit --author=Jo | cat; git status", AUTHOR),
    ("(git config user.name Jo); git config user.name Jo", &["git config user.name Jo"]),
    // Where Git works decides, and a folder that is not known passes.
    ("git -C ~/Elsewhere/lib config user.name Jo", PASSES),
    ("git -C ~/Elsewhere -C lib commit --author=Jo", PASSES),
    ("GIT_AUTHOR_NAME=Jo git -C ~/Elsewhere/lib commit", PASSES),
    ("cd ~/Elsewhere/lib && git config user.name Jo", PASSES),
    ("cd ~/Elsewhere/lib && git -C ~/Projects/web commit --author=Jo", AUTHOR),
    ("git --git-dir=../../Elsewhere/lib/.git config user.name Jo", PASSES),
    ("GIT_DIR=~/Elsewhere/lib/.git git config user.name Jo", PASSES),
    ("export GIT_DIR=~/Elsewhere/lib/.git; git config user.name Jo", PASSES),
    ("git -C \"$REPO\" config user.name Jo", PASSES),
    ("git --git-dir=\"$REPO/.git\" config user.name Jo", PASSES),
    ("git --git-dir=~/Projects/web/.git config user.name Jo", PASSES),
    ("git -C missing config user.name Jo", PASSES),
    ("cd \"$REPO\" && git commit --author=Jo", PASSES),
    ("git clone https://example.com/foo && cd foo && git config user.name Jo", PASSES),
    // A repository made in the line is not the project.
    ("cd fx && git init -q && git config user.email t@t", PASSES),
    ("git init fx && git -C fx config user.email t@t", PASSES),
    ("rm -rf fx && mkdir fx && cd fx && git init -q && GIT_AUTHOR_NAME=t git commit -m x", PASSES),
    ("git config user.name Jo && git init fx", &["git config user.name Jo"]),
];

/// The same as [`removals_for`], for the rule on the identity.
#[track_caller]
fn removals(out: &super::support::Outcome, case: &str) -> Vec<(String, String)> {
    let rule = "commits are made under the identity the owner configured";
    removals_for(rule, out, case)
}

/// What the refusal `out`, which gives `rule`, has removed from each command,
/// and that command where it is another text; empty for one that passed with
/// nothing to say.
#[track_caller]
pub fn removals_for(
    rule: &str,
    out: &super::support::Outcome,
    case: &str,
) -> Vec<(String, String)> {
    if out.code == Some(0) {
        let said = (out.stdout.as_str(), out.stderr.as_str());
        assert_eq!(said, ("", ""), "{case}");
        return Vec::new();
    }
    assert_eq!((out.code, out.stdout.as_str()), (Some(2), ""), "{case}");
    let start = "babylon hook: Babylon refused this command and nothing in it ran: remove ";
    let end = format!(" ({rule}).\n");
    let said = out.stderr.strip_prefix(start);
    let Some(clauses) = said.and_then(|said| said.strip_suffix(&end)) else {
        panic!("{case}: {}", out.stderr);
    };
    assert!(!clauses.contains(char::is_control), "{case}: {clauses:?}");
    let clauses = clauses.split("; remove ").map(|clause| {
        let (removed, from) = clause.split_once(" from ").unwrap_or((clause, ""));
        (removed.replace('`', ""), from.to_string())
    });
    clauses.collect()
}

/// Asserts what `command` in `cwd` has removed.
#[track_caller]
fn assert_removed(agent: &Session, cwd: &str, command: &str, expected: &[&str]) {
    let case = format!("{command:?} in {cwd}");
    let found = removals(&run(agent, "a", cwd, command), &case);
    let found: Vec<_> = found.iter().map(|(removed, _)| removed.as_str()).collect();
    assert_eq!(found, expected, "{case}");
}

/// Gives `home` the folders the corpus names.
pub fn furnish_all(home: &super::support::Home) {
    furnish(home);
    for (folder, lockfile) in [
        (NPM, "package-lock.json"),
        (OUTSIDE, "pnpm-lock.yaml"),
        (NESTED, "pnpm-lock.yaml"),
    ] {
        home.project(folder, &["package.json", lockfile]);
    }
    for project in [WEB, NPM] {
        home.folder(&format!("{project}/fx"));
    }
}

fn assert_corpus(cwd: &str) {
    each(|home, agent| {
        furnish_all(home);
        for (command, removed) in CORPUS {
            assert_removed(agent, cwd, command, removed);
        }
    });
}

#[test]
fn every_git_command_of_the_corpus_gets_its_verdict() {
    assert_corpus(WEB);
}

/// The rules are the owner's: what the repository declares is no matter.
#[test]
fn the_verdicts_are_the_same_in_a_repository_that_declares_npm() {
    assert_corpus(NPM);
}

#[test]
fn every_write_of_the_identity_is_refused() {
    each(|home, agent| {
        furnish_all(home);
        for cwd in [WEB, NPM] {
            for command in WRITES {
                assert_removed(agent, cwd, command, &[command]);
            }
        }
    });
}

/// In every project and greenfield directory, and nowhere else.
#[test]
fn only_a_project_or_a_greenfield_directory_has_the_rules() {
    each(|home, agent| {
        furnish_all(home);
        home.folder("Projects/web/src");
        home.write("Projects/plain/README.md", "");
        home.git_repo("Projects/empty");
        home.git_repo("Projects/clones/foo");
        home.git_repo("Projects/dragunov-archive");
        home.folder("Elsewhere/plain");
        home.worktree(&home.join(WEB), "Elsewhere/tree");
        let writes = "git config --global user.name Jo";
        for (cwd, is_policed) in [
            (WEB, true),
            ("Projects/web/src", true),
            ("Projects/web/src/not-yet", true),
            ("Elsewhere/tree", true),
            // No evidence of any manager.
            ("Projects/empty", true),
            ("Projects/plain", true),
            (NEW, true),
            ("Projects", true),
            (OUTSIDE, false),
            ("Elsewhere/plain", false),
            (NESTED, false),
            ("Projects/clones/foo", false),
            // Ignored in the registry.
            ("Projects/dragunov-archive", false),
        ] {
            for (command, removed) in [
                (writes, writes),
                ("git commit --author=Jo", "--author"),
                ("export GIT_AUTHOR_NAME=Jo", "GIT_AUTHOR_NAME"),
                ("git -c user.name=Jo log", "-c user.name"),
            ] {
                let expected: &[&str] = if is_policed { &[removed] } else { &[] };
                assert_removed(agent, cwd, command, expected);
            }
        }
    });
}

/// A `git init` there makes no other repository, however it is reached.
#[test]
fn a_git_init_of_the_project_itself_changes_nothing() {
    each(|home, agent| {
        furnish_all(home);
        home.folder("Projects/web/src");
        home.folder(&format!("{NEW}/src"));
        for cwd in [WEB, NEW] {
            for init in [
                "git init",
                "git init -q -b main",
                "git init .",
                "mkdir -p src; cd src; cd .. && git init",
            ] {
                let command = format!("{init} && git config user.name Jo");
                assert_removed(agent, cwd, &command, &["git config user.name Jo"]);
            }
        }
        let writes: &[&str] = &["git config user.name Jo"];
        home.folder("Projects/idea");
        home.worktree(&home.join(WEB), "Elsewhere/tree");
        for (cwd, init, removed) in [
            ("Projects/web/src", "cd .. && git init", writes),
            // The top of a project that is not under the projects root.
            ("Elsewhere/tree", "git init .", writes),
            (OUTSIDE, "cd ~/Projects/idea && git init -q", writes),
            (
                OUTSIDE,
                "git init ~/Projects/idea; cd ~/Projects/idea",
                writes,
            ),
            // One in another folder may be the start of another repository.
            ("Projects/web/src", "git init", &[]),
            (WEB, "git init \"$DIR\"", &[]),
            (WEB, "git init missing", &[]),
        ] {
            let command = format!("{init} && git config user.name Jo");
            assert_removed(agent, cwd, &command, removed);
        }
    });
}

/// The whole text of a refusal, written out.
#[test]
fn a_refusal_names_the_command_what_to_remove_and_the_rule_in_one_line() {
    each(|home, agent| {
        furnish_all(home);
        let long = format!("git commit --author=Jo -m '{}'", "a ".repeat(400));
        for (command, expected) in [
            (
                "git config --global user.name 'Jo Doe' && git status",
                "remove `git config --global user.name 'Jo Doe'` (commits are made under the \
                 identity the owner configured)",
            ),
            (
                "env -u A GIT_AUTHOR_NAME=Jo GIT_AUTHOR_EMAIL=j@x git -c user.name=Jo commit -m x \
                 --author=Jo; git config --unset user.email",
                "remove `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL`, `-c user.name` and `--author` from \
                 `env -u A GIT_AUTHOR_NAME=Jo GIT_AUTHOR_EMAIL=j@x git -c user.name=Jo commit -m x \
                 --author=Jo`; remove `git config --unset user.email` (commits are made under the \
                 identity the owner configured)",
            ),
            // A command that does not fit in the line is named without its
            // arguments.
            (
                "git commit --author=Jo -m 'a\nb'",
                "remove `--author` from `git commit` (commits are made under the identity the \
                 owner configured)",
            ),
            (
                &long,
                "remove `--author` from `git commit` (commits are made under the identity the \
                 owner configured)",
            ),
            (
                "git config user.name 'a\nb'; git -c user.name='a\nb' log; GIT_AUTHOR_NAME='a\nb' ls",
                "remove the `git config` that writes `user.name`; remove `-c user.name` from `git`; remove \
                 `GIT_AUTHOR_NAME` from the command (commits are made under the identity the owner \
                 configured)",
            ),
            // Both kinds of rule: one refusal that names each.
            (
                "git commit --author=Jo -m x && npm install axios",
                "run `pnpm add axios`, not `npm install axios` (pnpm is declared here by \
                 ~/Projects/web/pnpm-lock.yaml); remove `--author` from `git commit --author=Jo -m \
                 x` (commits are made under the identity the owner configured)",
            ),
            (
                "GIT_AUTHOR_NAME=Jo npm install axios",
                "run `pnpm add axios`, not `npm install axios` (pnpm is declared here by \
                 ~/Projects/web/pnpm-lock.yaml); remove `GIT_AUTHOR_NAME` from `GIT_AUTHOR_NAME=Jo \
                 npm install axios` (commits are made under the identity the owner configured)",
            ),
        ] {
            super::policy::assert_refused(
                agent,
                WEB,
                command,
                &format!("Babylon refused this command and nothing in it ran: {expected}."),
            );
        }
        // A refusal does not grow without end, and says a thing once.
        let many = (0..30).map(|n| format!("git config user.name p{n}; git log; "));
        let found = removals(&run(agent, "a", WEB, &many.collect::<String>()), "many");
        assert_eq!(found.len(), 10);
        assert_removed(
            agent,
            WEB,
            &"git config user.name Jo;".repeat(30),
            &["git config user.name Jo"],
        );
    });
}

/// The rules need no state of the agent, so none can change what they say,
/// and a refusal at a first touch leaves the chain to the retry.
#[test]
fn a_refusal_needs_no_state_and_leaves_the_chain_to_the_retry() {
    each(|home, agent| {
        let command = "git commit --author=Jo -m x";
        for _ in 0..2 {
            assert_removed(agent, DRAGUNOV, command, AUTHOR);
        }
        let retry = run(agent, "a", DRAGUNOV, "git commit -m x");
        attached(&retry, &["Rules.", "project `dragunov`"]);
        silent(&run(agent, "a", DRAGUNOV, "git commit -m x"));
        let locks = every_lock(home);
        assert_removed(agent, DRAGUNOV, command, AUTHOR);
        drop(locks);
        for state in fs::read_dir(home.join(AGENTS)).expect("the states") {
            let path = state.expect("a state").path();
            if path.is_file() {
                fs::write(path, "{not json").expect("damage it");
            }
        }
        assert_removed(agent, DRAGUNOV, command, AUTHOR);
    });
}

/// Agents at work side by side in one project, half of them wrong.
#[test]
fn of_parallel_git_calls_each_gets_its_own_verdict() {
    each(|home, agent| {
        furnish_all(home);
        std::thread::scope(|scope| {
            for number in 0..8 {
                scope.spawn(move || {
                    let (command, expected) = match number % 2 {
                        0 => ("git config user.name Jo", &["git config user.name Jo"][..]),
                        _ => ("git config user.name", PASSES),
                    };
                    let out = run(agent, &format!("a{number}"), WEB, command);
                    let found = removals(&out, command);
                    let found: Vec<_> = found.iter().map(|(removed, _)| removed).collect();
                    assert_eq!(found, expected);
                });
            }
        });
    });
}

/// A crash or a timeout would block the call, so whatever the line, the hook
/// passes it in silence or refuses it by a rule.
#[test]
fn no_git_command_text_crashes_or_stalls_the_hook() {
    each(|home, agent| {
        furnish_all(home);
        let many = |piece: &str| piece.repeat(200_000 / piece.len());
        let folders: String = (0..5_000)
            .map(|n| format!("git -C a{n} commit --author=J;"))
            .collect();
        for command in [
            "git",
            "git ",
            "git -",
            "git --",
            "git -c",
            "git -C",
            "git -c =",
            "git -c user.name=",
            "git --git-dir",
            "git --git-dir=",
            "git --git-dir= config user.name Jo",
            "git -C '' config user.name Jo",
            "git é -é --é=é",
            "git config",
            "git config --",
            "git config -- --",
            "git config -",
            "git config set",
            "git config --type",
            "git config --type= user.name \0",
            "git config user.name \u{1b}[31m\u{202e}",
            "git config user.name \"unclosed",
            "git commit -",
            "git commit -é --author=é",
            "git commit -mé --author=é",
            "git commit -émé",
            "git commit --author",
            "git commit --author=\0",
            "git commit --=",
            "git init -b",
            "GIT_AUTHOR_NAME= \"\"",
            "GIT_AUTHOR_NAME=é é",
            "export",
            "export --",
            "export = GIT_AUTHOR_NAME==",
            "export GIT_AUTHOR_NAME=\0",
            &many("git "),
            &many("git -c user.name=a "),
            &many("git config user.name a;"),
            &many("git -C . -C . log;"),
            &format!("{}git config user.name a", many("git init -b a;")),
            &format!("git {}commit --author=x", many("-C . ")),
            &format!("git commit -{}m --author=x", many("a")),
            &format!("git commit {}", many("--author ")),
            &format!("git commit {}", many("--m x ")),
            &format!("git config {}", many("--global ")),
            &many("GIT_AUTHOR_NAME=a "),
            &many("GIT_AUTHOR_NAME=a b;"),
            &format!("export {}", many("GIT_AUTHOR_NAME=a ")),
            &folders,
        ] {
            let shown: String = command.chars().take(40).collect();
            removals(&run(agent, "a", WEB, command), &shown);
            // Where no rule applies every command of a line is looked at.
            assert_eq!(removals(&run(agent, "a", OUTSIDE, command), &shown), []);
        }
    });
}

/// The rules for package managers say the same beside a Git command.
#[test]
fn a_git_command_does_not_change_the_verdict_on_a_package_manager() {
    each(|home, agent| {
        furnish_all(home);
        let add = Some("pnpm add axios");
        assert_verdicts(
            agent,
            WEB,
            &[
                ("git status && npm install axios", add),
                ("GIT_PAGER=cat npm install axios", add),
                ("git config user.name && npm install axios", add),
                ("git -C ../shop log && npm install axios", add),
                ("HOME=/tmp GIT_DIR=x npm install axios", add),
            ],
        );
        assert_verdicts(agent, NPM, &[("git log; npm install axios", None)]);
        let cwd = home.join(WEB);
        let call = json!({"tool_name": "Bash", "tool_input": {"command": ["git", "config"]}});
        let out = sent(home, agent.adapter.name, "PreToolUse", "s", &cwd, call);
        refused(&out, &["its hook failed: cannot read the hook payload"]);
        assert!(corrections(&run(agent, "a", WEB, "git status"), "status").is_empty());
    });
}

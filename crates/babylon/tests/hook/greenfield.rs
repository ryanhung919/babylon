//! Command policy in a greenfield directory (ADR 0012, 0018): Babylon's
//! defaults hold there with nobody saying so, evidence of its own beats
//! them, and a folder that is neither a project nor greenfield is never
//! policed. Replayed through every adapter, verdicts written by hand.

use super::agent::*;
use super::policy::{assert_refused, assert_verdicts};

/// A rival of each default, and the default's equivalent.
const RIVALS: [(&str, Option<&str>); 4] = [
    ("npm install axios", Some("pnpm add axios")),
    ("npm run dev", Some("pnpm run dev")),
    (
        "pip install pandas",
        Some("uv init --bare` and then `uv add pandas"),
    ),
    ("make test", Some("just test")),
];

#[test]
fn npm_pip_and_make_are_refused_in_a_greenfield_directory() {
    each(|home, agent| {
        home.folder("Projects/idea/src/deep");
        home.git_repo("Projects/fresh");
        home.folder("Projects/fresh/api");
        for folder in [
            "Projects/idea",
            "Projects/idea/src/deep",
            // `git init` alone changes nothing.
            "Projects/fresh",
            "Projects/fresh/api",
        ] {
            assert_verdicts(agent, folder, &RIVALS);
            let correct = [
                "pnpm add axios",
                "uv add pandas",
                "just test",
                "cargo new a",
            ];
            assert_verdicts(agent, folder, &correct.map(|command| (command, None)));
        }
        assert_verdicts(
            agent,
            "Elsewhere/unrelated",
            &[("cd ~/Projects/idea && make test", Some("just test"))],
        );
        assert_refused(
            agent,
            "Projects/idea/src/deep",
            "npm install axios && pip install pandas && make test",
            "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not `npm \
             install axios` (pnpm is declared here by Babylon's default in the greenfield \
             directory ~/Projects/idea); run `uv init --bare` and then `uv add pandas`, not `pip install pandas` (uv is \
             declared here by Babylon's default in the greenfield directory ~/Projects/idea); run \
             `just test`, not `make test` (just is declared here by Babylon's default in the \
             greenfield directory ~/Projects/idea).",
        );
    });
}

/// Each folder has the evidence for all three, so that only its place keeps
/// policy out, also of a call that is Babylon's to look at because it names
/// a project.
#[test]
fn a_scratch_directory_an_ignored_folder_and_a_repository_that_is_no_project_are_never_policed() {
    each(|home, agent| {
        home.git_repo("Elsewhere/library");
        for folder in [
            "Elsewhere/scratch",
            "Projects/dragunov-archive",
            "Elsewhere/library",
        ] {
            for file in ["pnpm-lock.yaml", "uv.lock", "justfile", "src/notes.txt"] {
                home.write(&format!("{folder}/{file}"), "");
            }
            for cwd in [folder.to_string(), format!("{folder}/src")] {
                assert_verdicts(agent, &cwd, &RIVALS.map(|(command, _)| (command, None)));
                assert_verdicts(agent, &cwd, &[("npm install ~/SMU/x-men", None)]);
            }
        }
    });
}

#[test]
fn evidence_in_a_greenfield_directory_beats_the_default_it_speaks_against() {
    each(|home, agent| {
        for (file, expected) in [
            ("package-lock.json", [None, None, RIVALS[2].1, RIVALS[3].1]),
            (
                "requirements.txt",
                [RIVALS[0].1, RIVALS[1].1, None, RIVALS[3].1],
            ),
            ("Makefile", [RIVALS[0].1, RIVALS[1].1, RIVALS[2].1, None]),
        ] {
            let folder = format!("Projects/with-{file}");
            home.write(&format!("{folder}/{file}"), "");
            home.folder(&format!("{folder}/src"));
            let commands = RIVALS.map(|(command, _)| command);
            let cases: Vec<_> = commands.into_iter().zip(expected).collect();
            for cwd in [folder.clone(), format!("{folder}/src")] {
                assert_verdicts(agent, &cwd, &cases);
            }
        }
        // The rule is symmetric: npm is the manager there now.
        assert_verdicts(
            agent,
            "Projects/with-package-lock.json",
            &[("pnpm add axios", Some("npm install axios"))],
        );
        home.write("Projects/tasks/justfile", "");
        assert_refused(
            agent,
            "Projects/tasks",
            "make hello",
            "Babylon refused this command and nothing in it ran: run `just hello`, not `make \
             hello` (just is declared here by ~/Projects/tasks/justfile).",
        );
    });
}

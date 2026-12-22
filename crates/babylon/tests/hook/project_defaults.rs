//! Command policy in a project whose own files declare no manager (ADR
//! 0012): Babylon's pnpm and uv fill the silence, and anything the project
//! does say beats them. Replayed through every adapter, verdicts written by
//! hand.

use super::agent::*;
use super::policy::{assert_refused, assert_verdicts, run};
use super::support::mode::Mode;

/// Makes the repository `name` a project holding `files`, each with its
/// text, and gives its path.
fn project(home: &super::Home, name: &str, files: &[(&str, &str)]) -> String {
    let folder = format!("Projects/{name}");
    home.git_repo(&folder);
    for (file, text) in files {
        home.write(&format!("{folder}/{file}"), text);
    }
    folder
}

/// What `uv init` leaves before anything is installed.
const PYPROJECT: (&str, &str) = ("pyproject.toml", "[project]\nname = \"a\"\n");

#[test]
fn pip_is_refused_in_a_project_with_only_a_pyproject_toml() {
    each(|home, agent| {
        let etl = project(home, "etl", &[PYPROJECT]);
        assert_refused(
            agent,
            &etl,
            "pip install pandas",
            "Babylon refused this command and nothing in it ran: run `uv add pandas`, not `pip \
             install pandas` (uv is declared here by Babylon's default in project `etl`).",
        );
        home.folder("Projects/etl/src");
        assert_verdicts(
            agent,
            "Projects/etl/src",
            &[("pip install pandas", Some("uv add pandas"))],
        );
        assert_verdicts(agent, &etl, &[("uv add pandas", None)]);
    });
}

#[test]
fn npm_is_refused_in_a_project_with_only_a_package_json() {
    each(|home, agent| {
        let site = project(home, "site", &[("package.json", "{\"name\": \"site\"}")]);
        assert_refused(
            agent,
            &site,
            "npm install axios",
            "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not `npm \
             install axios` (pnpm is declared here by Babylon's default in project `site`).",
        );
        assert_verdicts(agent, &site, &[("pnpm add axios", None)]);
        // A linked worktree is its project's, wherever it is.
        home.worktree(&home.join(&site), "Elsewhere/tree");
        assert_verdicts(
            agent,
            "Elsewhere/tree",
            &[("npm install axios", Some("pnpm add axios"))],
        );
    });
}

/// A Cloudflare worker kept in a Python repository.
#[test]
fn npm_is_refused_in_a_nested_package_of_a_project_that_declares_uv_alone() {
    each(|home, agent| {
        let files = [
            PYPROJECT,
            ("uv.lock", ""),
            ("cloudflare/worker/package.json", "{}"),
        ];
        project(home, "pipeline", &files);
        assert_verdicts(
            agent,
            "Projects/pipeline/cloudflare/worker",
            &[
                ("npm test", Some("pnpm test")),
                ("npx wrangler@4 deploy", Some("pnpm dlx wrangler@4 deploy")),
                ("pip install pandas", Some("uv add pandas")),
            ],
        );
    });
}

#[test]
fn a_project_that_uses_pip_keeps_it() {
    each(|home, agent| {
        home.registry(
            &home.join("Projects/babylon"),
            &format!(
                "{}\n[[project]]\npath = \"~/Projects/told\"\npackage_manager = \"pip\"\n",
                super::REGISTRY
            ),
        );
        for (name, files) in [
            ("listed-needs", vec![PYPROJECT, ("requirements.txt", "")]),
            ("signed", vec![PYPROJECT, ("setup.py", "")]),
            ("told", vec![PYPROJECT]),
        ] {
            let folder = project(home, name, &files);
            home.folder(&format!("{folder}/src"));
            for cwd in [folder.clone(), format!("{folder}/src")] {
                let pip = ["pip install pandas", "python -m venv .venv"];
                assert_verdicts(agent, &cwd, &pip.map(|command| (command, None)));
            }
        }
        // Declared, pip is the manager there; a sign declares nothing.
        let uv = "uv add pandas";
        let pip = Some("pip install pandas");
        assert_verdicts(agent, "Projects/listed-needs", &[(uv, pip)]);
        assert_verdicts(agent, "Projects/told", &[(uv, pip)]);
        assert_verdicts(agent, "Projects/signed", &[(uv, None)]);
    });
}

/// `just` is a default for a new folder alone.
#[test]
fn make_is_left_alone_in_a_project_with_neither_a_justfile_nor_a_makefile() {
    each(|home, agent| {
        let tool = project(home, "tool", &[("Cargo.toml", "[package]\nname = \"t\"\n")]);
        assert_verdicts(
            agent,
            &tool,
            &[
                ("make test", None),
                ("npm install axios", Some("pnpm add axios")),
            ],
        );
    });
}

#[test]
fn a_repository_that_is_no_project_gets_no_default() {
    each(|home, agent| {
        project(home, "outer", &[("package.json", "{}")]);
        for repository in ["Elsewhere/library", "Projects/outer/vendor/library"] {
            home.git_repo(repository);
            home.write(&format!("{repository}/package.json"), "{}");
            home.write(&format!("{repository}/pyproject.toml"), "");
            let commands = ["npm install axios", "pip install pandas", "make test"];
            assert_verdicts(agent, repository, &commands.map(|command| (command, None)));
        }
    });
}

/// What the project's files say but Babylon cannot read is no silence, and
/// neither is a folder that could hold a sign.
#[test]
fn a_default_is_not_given_where_the_projects_own_files_cannot_be_read() {
    each(|home, agent| {
        let shut = project(home, "shut", &[PYPROJECT, ("package.json", "{}")]);
        let rivals = |npm, pip| [("npm install axios", npm), ("pip install pandas", pip)];
        let refused = rivals(Some("pnpm add axios"), Some("uv add pandas"));
        assert_verdicts(agent, &shut, &refused);

        let package = home.join("Projects/shut/package.json");
        let locked = Mode::set(&package, 0o000, 0o600);
        assert_verdicts(agent, &shut, &rivals(None, Some("uv add pandas")));
        drop(locked);
        let folder = home.join(&shut);
        // Files can be looked up by name, but not listed.
        let locked = Mode::set(&folder, 0o300, 0o700);
        assert_verdicts(agent, &shut, &rivals(Some("pnpm add axios"), None));
        drop(locked);
        assert_verdicts(agent, &shut, &refused);
    });
}

/// Makes `~/Projects/<name>`, which is in no repository, hold `files`, each
/// with its text, and gives its path: what an agent leaves that writes a
/// manifest before `git init`.
fn folder(home: &super::Home, name: &str, files: &[(&str, &str)]) -> String {
    let folder = format!("Projects/{name}");
    for (file, text) in files {
        home.write(&format!("{folder}/{file}"), text);
    }
    folder
}

#[test]
fn npm_and_pip_are_refused_in_a_folder_with_a_manifest_and_no_repository() {
    each(|home, agent| {
        let site = folder(home, "site", &[("package.json", "{}")]);
        let etl = folder(home, "etl", &[PYPROJECT]);
        assert_refused(
            agent,
            &site,
            "npm install axios",
            "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not `npm \
             install axios` (pnpm is declared here by Babylon's default in the folder \
             ~/Projects/site).",
        );
        assert_refused(
            agent,
            &etl,
            "pip install pandas",
            "Babylon refused this command and nothing in it ran: run `uv add pandas`, not `pip \
             install pandas` (uv is declared here by Babylon's default in the folder \
             ~/Projects/etl).",
        );
        home.folder("Projects/site/src");
        assert_verdicts(
            agent,
            "Projects/site/src",
            &[
                ("npm install axios", Some("pnpm add axios")),
                ("pnpm add axios", None),
                // `just` is a default for a new folder alone.
                ("make test", None),
            ],
        );
        // The Git conduct rules hold where command policy does.
        let out = run(agent, "a", &site, "git commit --author=Jo -m a");
        assert_eq!((out.code, out.stdout.as_str()), (Some(2), ""));
        assert!(out.stderr.contains("`--author`"), "{}", out.stderr);
    });
}

#[test]
fn a_folder_with_a_manifest_and_no_repository_keeps_the_manager_its_files_declare() {
    each(|home, agent| {
        let npm = [("package.json", "{}"), ("package-lock.json", "")];
        let shop = folder(home, "shop", &npm);
        let signed = folder(home, "signed", &[PYPROJECT, ("setup.py", "")]);
        // What lies in the projects root is not this folder's.
        home.write("Projects/yarn.lock", "");
        assert_verdicts(
            agent,
            &shop,
            &[
                ("npm install axios", None),
                ("pnpm add axios", Some("npm install axios")),
            ],
        );
        assert_verdicts(
            agent,
            &signed,
            &[
                ("pip install pandas", None),
                ("npm install axios", Some("pnpm add axios")),
            ],
        );
    });
}

#[test]
fn an_ignored_folder_and_a_repository_below_a_folder_with_a_manifest_are_left_alone() {
    each(|home, agent| {
        folder(home, "dragunov-archive", &[("package.json", "{}")]);
        folder(home, "site", &[("package.json", "{}")]);
        home.git_repo("Projects/site/vendor/library");
        home.write("Projects/site/vendor/library/package.json", "{}");
        home.write("Elsewhere/plain/package.json", "{}");
        for left_alone in [
            "Projects/dragunov-archive",
            "Projects/site/vendor/library",
            "Elsewhere/plain",
        ] {
            assert_verdicts(agent, left_alone, &[("npm install axios", None)]);
            silent(&run(agent, "a", left_alone, "git commit --author=Jo -m a"));
        }
    });
}

/// It is no project, so its instructions are nobody's to deliver.
#[test]
fn a_file_write_in_a_folder_with_a_manifest_and_no_repository_is_not_gated() {
    each(|home, agent| {
        let site = folder(home, "site", &[("package.json", "{}")]);
        home.write(&format!("{site}/{}", agent.adapter.file), "Rules.\n");
        silent(&agent.write(&format!("{site}/src/a.js")));
        silent(&run(agent, "a", &site, "ls"));
    });
}

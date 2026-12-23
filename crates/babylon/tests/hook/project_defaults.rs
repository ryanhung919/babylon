//! Command policy in a project whose own files declare no manager (ADR
//! 0012): Babylon's pnpm or uv fills the silence where the ecosystem's own
//! manifest is, and anything the project does say beats it. Replayed through every adapter, verdicts written by
//! hand.

use super::agent::*;
use super::policy::{assert_refused, assert_verdicts, run};
use super::support::mode::Mode;

#[test]
fn pip_is_refused_in_a_project_with_only_a_pyproject_toml() {
    each(|home, agent| {
        let etl = "Projects/etl";
        home.project(etl, &["pyproject.toml"]);
        assert_refused(
            agent,
            etl,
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
        assert_verdicts(agent, etl, &[("uv add pandas", None)]);
    });
}

#[test]
fn npm_is_refused_in_a_project_with_only_a_package_json() {
    each(|home, agent| {
        let site = "Projects/site";
        home.project(site, &["package.json"]);
        assert_refused(
            agent,
            site,
            "npm install axios",
            "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not `npm \
             install axios` (pnpm is declared here by Babylon's default in project `site`).",
        );
        assert_verdicts(agent, site, &[("pnpm add axios", None)]);
        // A linked worktree is its project's, wherever it is.
        home.worktree(&home.join(site), "Elsewhere/tree");
        home.furnish("Elsewhere/tree", &["package.json"]);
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
            "pyproject.toml",
            "uv.lock",
            "cloudflare/worker/package.json",
        ];
        home.project("Projects/pipeline", &files);
        assert_verdicts(
            agent,
            "Projects/pipeline/cloudflare/worker",
            &[
                ("npm test", Some("pnpm test")),
                ("npx wrangler@4 deploy", None),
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
            ("listed-needs", vec!["pyproject.toml", "requirements.txt"]),
            ("signed", vec!["pyproject.toml", "setup.py"]),
            ("told", vec!["pyproject.toml"]),
        ] {
            let folder = format!("Projects/{name}");
            home.project(&folder, &files);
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
        home.project("Projects/tool", &["Cargo.toml", "package.json"]);
        assert_verdicts(
            agent,
            "Projects/tool",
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
        home.project("Projects/outer", &["package.json"]);
        for repository in ["Elsewhere/library", "Projects/outer/vendor/library"] {
            home.project(repository, &["package.json", "pyproject.toml"]);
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
        let shut = "Projects/shut";
        home.project(shut, &["pyproject.toml", "package.json"]);
        let rivals = |npm, pip| [("npm install axios", npm), ("pip install pandas", pip)];
        let refused = rivals(Some("pnpm add axios"), Some("uv add pandas"));
        assert_verdicts(agent, shut, &refused);

        let package = home.join("Projects/shut/package.json");
        let locked = Mode::set(&package, 0o000, 0o600);
        assert_verdicts(agent, shut, &rivals(None, Some("uv add pandas")));
        drop(locked);
        let folder = home.join(shut);
        // Files can be looked up by name, but not listed.
        let locked = Mode::set(&folder, 0o300, 0o700);
        assert_verdicts(agent, shut, &rivals(Some("pnpm add axios"), None));
        drop(locked);
        assert_verdicts(agent, shut, &refused);
    });
}

#[test]
fn npm_and_pip_are_refused_in_a_folder_with_a_manifest_and_no_repository() {
    each(|home, agent| {
        let (site, etl) = ("Projects/site", "Projects/etl");
        home.furnish(site, &["package.json"]);
        home.furnish(etl, &["pyproject.toml"]);
        assert_refused(
            agent,
            site,
            "npm install axios",
            "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not `npm \
             install axios` (pnpm is declared here by Babylon's default in the folder \
             ~/Projects/site).",
        );
        assert_refused(
            agent,
            etl,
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
        let out = run(agent, "a", site, "git commit --author=Jo -m a");
        assert_eq!((out.code, out.stdout.as_str()), (Some(2), ""));
        assert!(out.stderr.contains("`--author`"), "{}", out.stderr);
    });
}

#[test]
fn a_folder_with_a_manifest_and_no_repository_keeps_the_manager_its_files_declare() {
    each(|home, agent| {
        let (shop, signed) = ("Projects/shop", "Projects/signed");
        home.furnish(shop, &["package.json", "package-lock.json"]);
        home.furnish(signed, &["package.json", "pyproject.toml", "setup.py"]);
        // What lies in the projects root is not this folder's.
        home.write("Projects/yarn.lock", "");
        assert_verdicts(
            agent,
            shop,
            &[
                ("npm install axios", None),
                ("pnpm add axios", Some("npm install axios")),
            ],
        );
        assert_verdicts(
            agent,
            signed,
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
        home.furnish("Projects/dragunov-archive", &["package.json"]);
        home.furnish("Projects/site", &["package.json"]);
        home.project("Projects/site/vendor/library", &["package.json"]);
        home.furnish("Elsewhere/plain", &["package.json"]);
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
        let site = "Projects/site";
        home.furnish(site, &["package.json"]);
        home.write(&format!("{site}/{}", agent.adapter.file), "Rules.\n");
        silent(&agent.write(&format!("{site}/src/a.js")));
        silent(&run(agent, "a", site, "ls"));
    });
}

/// uv can add nothing where there is no `pyproject.toml`, and a project
/// without a `package.json` has no JavaScript for pnpm to manage.
#[test]
fn a_project_without_the_manifest_of_an_ecosystem_gets_no_default_for_it() {
    each(|home, agent| {
        home.project("Projects/rusty", &["Cargo.toml", "web/package.json"]);
        home.project("Projects/etl", &["pyproject.toml", "uv.lock"]);
        home.furnish("Projects/draft", &["Cargo.toml"]);
        let npm = ["npm exec tsc", "npm install axios"];
        let commands = [npm[0], npm[1], "pip install pandas"].map(|command| (command, None));
        for folder in ["Projects/rusty", "Projects/draft"] {
            assert_verdicts(agent, folder, &commands);
        }
        assert_verdicts(agent, "Projects/etl", &commands[..2]);
        assert_verdicts(
            agent,
            "Projects/rusty/web",
            &[
                (npm[0], Some("pnpm exec tsc` or `pnpm dlx tsc")),
                (npm[1], Some("pnpm add axios")),
                ("pip install pandas", None),
            ],
        );
    });
}

#[test]
fn a_new_folder_is_told_to_start_the_project_that_uv_adds_to() {
    each(|home, agent| {
        home.furnish("Projects/idea", &["notes.txt", "api/pyproject.toml"]);
        assert_refused(
            agent,
            "Projects/idea",
            "pip install pandas",
            "Babylon refused this command and nothing in it ran: run `~/.local/bin/babylon init idea --python` and then \
             `uv add pandas`, not `pip install pandas` (uv is declared here by Babylon's default \
             in the greenfield directory ~/Projects/idea).",
        );
        let added = Some("~/.local/bin/babylon init idea --python` and then `uv add pandas");
        assert_verdicts(
            agent,
            "Projects/idea",
            &[
                ("poetry add pandas", added),
                ("python -m venv .venv", Some("uv venv .venv")),
                ("npm install axios", Some("pnpm add axios")),
            ],
        );
        let api = [("pip install pandas", Some("uv add pandas"))];
        assert_verdicts(agent, "Projects/idea/api", &api);
    });
}

#[test]
fn a_default_does_not_overrule_a_requirements_file_the_command_names() {
    each(|home, agent| {
        home.project("Projects/etl", &["pyproject.toml"]);
        home.project("Projects/told", &["pyproject.toml", "uv.lock"]);
        home.furnish("Projects/draft", &["pyproject.toml"]);
        let commands = [
            "pip install -r backend/requirements.txt",
            "python -m pip install -qr a.txt pandas",
            "pip install --requirement=a.txt",
        ];
        for folder in ["Projects/etl", "Projects/draft", "Projects/new"] {
            assert_verdicts(agent, folder, &commands.map(|command| (command, None)));
        }
        // A lockfile is no default.
        let refused = Some("uv add -r backend/requirements.txt");
        assert_verdicts(agent, "Projects/told", &[(commands[0], refused)]);
        let constrained = [("pip install -c a.txt pandas", Some("uv add"))];
        assert_verdicts(agent, "Projects/etl", &constrained);
    });
}

/// A `git init` of the folder that the commands are judged by makes no other
/// repository, however it is reached.
#[test]
fn a_git_init_of_a_folder_under_the_projects_root_lifts_nothing() {
    each(|home, agent| {
        home.folder("Projects/idea/fx");
        home.furnish("Projects/site", &["package.json"]);
        let refused = Some("pnpm add axios");
        for (command, expected) in [
            (
                "cd ~/Projects/idea && git init -q && npm install axios",
                refused,
            ),
            (
                "cd ~/Projects/site && git init . && npm install axios",
                refused,
            ),
            (
                "git init ~/Projects/site; cd ~/Projects/site; npm install axios",
                refused,
            ),
            (
                "cd ~/Projects/idea/fx && git init -q && npm install axios",
                None,
            ),
            (
                "cd ~/Projects/idea && git init fx && cd fx && npm install axios",
                None,
            ),
        ] {
            assert_verdicts(agent, "Elsewhere/unrelated", &[(command, expected)]);
        }
    });
}

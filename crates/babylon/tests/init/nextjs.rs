//! What a Next.js project has beside a plain TypeScript one.

use crate::machine::Machine;
use crate::machine::{fails, said, succeeds};
use crate::support::changes;

/// What `git ls-files` prints for a new project.
pub const FILES: &str = ".claude/agents/implementer.md\n.claude/agents/reviewer.md\n.claude/agents/scout.md\n\
    .codex/agents/implementer.toml\n.codex/agents/reviewer.toml\n\
    .codex/agents/scout.toml\n.codex/config.toml\n.github/workflows/ci.yml\n.gitignore\n\
    .node-version\n.oxfmtrc.json\n.oxlintrc.json\n.worktreeinclude\nAGENTS.md\n\
    CLAUDE.md\nCONTRIBUTING.md\nREADME.md\napp/favicon.ico\napp/globals.css\n\
    app/layout.tsx\napp/page.tsx\ndocs/agents/roles.toml\njustfile\nlefthook.yml\n\
    next.config.ts\npackage.json\npnpm-lock.yaml\npnpm-workspace.yaml\npublic/file.svg\n\
    public/globe.svg\npublic/next.svg\npublic/vercel.svg\npublic/window.svg\n\
    scripts/check-commit-msg.sh\nscripts/setup.sh\nscripts/sync_agents.py\n\
    tests/page.test.tsx\ntsconfig.json\nvitest.config.mts\nvitest.setup.ts";

/// `create-next-app` refuses the name `http`, and what the owner chose for
/// another project has no say, not even in CI, as `create-next-app` tells it
/// by `CI` or the variables of a service.
#[test]
fn a_nextjs_project_is_the_official_one_and_passes_its_own_check() {
    let (machine, node) = Machine::with_node();
    for folder in ["Library/Preferences", ".config"] {
        machine.home.write(
            &format!("{folder}/create-next-app-nodejs/config.json"),
            r#"{"preferences": {"srcDir": true, "tailwind": false, "empty": true}}"#,
        );
    }
    let init = ["init", "http", "--nextjs", "--typescript", "--local"];

    let out = machine
        .prepared(&machine.path(), &init)
        .env("CI", "true")
        .env("BUILD_ID", "1")
        .env("GITHUB_ACTIONS", "true")
        .run();

    let folder = machine.home.join("Projects/http");
    let created = format!("created http\t{}\n", folder.display());
    // In CI `just setup` says nothing of the Git hooks.
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(out.stdout, created);
    let read = |file: &str| machine.home.read(&format!("Projects/http/{file}"));
    let write = |file: &str, text: &str| machine.home.write(&format!("Projects/http/{file}"), text);
    let just = |recipe: &str| machine.in_project(&folder, "just", &[recipe]);
    assert_eq!(machine.home.git(&folder, ["ls-files"]), FILES);
    let package: serde_json::Value = serde_json::from_str(&read("package.json")).expect("JSON");
    assert_eq!(package["name"], "http");
    let scripts = serde_json::json!({
        "dev": "next dev",
        "build": "next build",
        "start": "next start",
        "format": "oxfmt",
        "format-check": "oxfmt --check",
        "lint": "oxlint",
        "typecheck": "next typegen && tsc",
        "test": "vitest run",
    });
    assert_eq!(package["scripts"], scripts);
    let major = node.split('.').next().expect("a major version");
    let types = package["devDependencies"]["@types/node"].as_str();
    assert!(types.is_some_and(|types| types.starts_with(&format!("^{major}."))));
    assert!(read("README.md").contains("create-next-app"));
    assert!(!read("justfile").contains("dist/"));
    assert!(read("CONTRIBUTING.md").starts_with("# Contributing\n\n## Setup\n"));
    let agents = read("AGENTS.md");
    assert!(agents.contains("`CONTRIBUTING.md` says"), "{agents}");
    assert!(
        agents.contains("`node_modules/next/dist/docs/`"),
        "{agents}"
    );
    assert!(folder.join("node_modules/next/dist/docs/index.md").exists());
    for file in FILES.lines().filter(|file| !file.ends_with(".ico")) {
        let text = read(file);
        for word in ["babylon", "PROJECT_", "eslint", "prettier"] {
            // Named in the lockfile as what a package can do without.
            let optional = file == "pnpm-lock.yaml" && word != "babylon";
            assert!(optional || !text.contains(word), "{word} in {file}");
        }
    }

    let check = just("check");
    succeeds(&check);
    assert!(said(&check).contains("1 passed"), "{}", said(&check));
    let page = read("app/page.tsx");
    let hook = "import { useState } from \"react\";\n\nexport function count() {\n  \
                return useState(0);\n}\n";
    for (file, text, why) in [
        (
            "app/page.tsx",
            page.replace("  return", "return"),
            "Format issues found",
        ),
        ("app/count.ts", hook.to_string(), "rules-of-hooks"),
        (
            "app/one.ts",
            "export const one: string = 1;\n".to_string(),
            "TS2322",
        ),
        ("app/page.tsx", page.replace("h1", "h2"), "1 failed"),
    ] {
        let path = write(file, &text);
        fails(&just("check"), why);
        std::fs::remove_file(path).expect("remove it");
        write("app/page.tsx", &page);
    }
    assert_eq!(machine.home.git(&folder, ["status", "--porcelain"]), "");

    let before = machine.files();
    let again = machine.babylon(&init);
    let nothing = format!("nothing to do: http\t{}\n", folder.display());
    assert_eq!((again.code, again.stdout), (Some(0), nothing));
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

#[test]
fn a_nextjs_project_in_a_folder_that_holds_files_is_clean_after_its_check() {
    let (machine, _) = Machine::with_node();
    let init = ["init", "demo", "--typescript", "--nextjs", "--local"];
    machine.starts_clean_among_the_owners_files(&init, &[".next/x", "next-env.d.ts", "out/x"]);
}

/// At paths `create-next-app` writes: one that the project's own ignore file
/// lists and one that the machine's does.
#[test]
fn a_private_file_at_a_path_of_create_next_app_stays_out_of_the_commit() {
    let (machine, _) = Machine::with_node();
    let page = "export default function Home() {\n  return <h1>Private</h1>;\n}\n";
    let private = [("app/page.tsx", page), ("public/vercel.svg", "private\n")];
    for (file, text) in private {
        machine.home.write(&format!("Projects/demo/{file}"), text);
    }
    machine
        .home
        .write("Projects/demo/.gitignore", "/app/page.tsx\n");
    machine.home.write(".config/git/ignore", "vercel.svg\n");

    let out = machine.babylon(&["init", "demo", "--typescript", "--nextjs", "--local"]);

    machine.assert_created(&out, "demo");
    let expected: Vec<&str> = FILES
        .lines()
        .filter(|file| private.iter().all(|(path, _)| path != file))
        .collect();
    assert_eq!(
        machine.git_says(&["ls-tree", "-r", "--name-only", "main"]),
        expected.join("\n")
    );
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
    for (file, text) in private {
        assert_eq!(machine.home.read(&format!("Projects/demo/{file}")), text);
    }
}

#[test]
fn a_nextjs_dry_run_names_its_own_steps_and_files() {
    let (machine, _) = Machine::with_node();
    let before = machine.files();

    let out = machine.babylon(&[
        "init",
        "demo",
        "--typescript",
        "--nextjs",
        "--local",
        "--dry-run",
    ]);

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    for part in [
        "run the latest `create-next-app` in it, without its linter and its Git setup, on that \
         Node, which `fnm` installs where it is missing\n",
        "CONTRIBUTING.md, .oxlintrc.json, .oxfmtrc.json, vitest.config.mts, vitest.setup.ts, \
         tests/page.test.tsx, and the lines",
        "for the latest oxlint, oxfmt, vitest, @vitejs/plugin-react, jsdom, \
         @testing-library/react and @testing-library/dom, and the types of its Node\n",
    ] {
        assert!(out.stdout.contains(part), "{}", out.stdout);
    }
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

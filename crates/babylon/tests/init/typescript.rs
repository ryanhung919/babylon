//! What only the TypeScript profile has: its versions, manifest, tools and
//! `just setup`. What it shares with Python is tested there.

use std::fs::File;
use std::path::Path;

use crate::machine::{Machine, handed_over};
use crate::overlays::{fails, said, succeeds};
use crate::support::changes;

const INIT: [&str; 4] = ["init", "demo", "--typescript", "--local"];

/// What `git ls-files` prints for a new project.
pub const FILES: &str = ".github/workflows/ci.yml\n.gitignore\n.node-version\n.oxfmtrc.json\n\
    .oxlintrc.json\n.worktreeinclude\nAGENTS.md\nCLAUDE.md\nREADME.md\njustfile\nlefthook.yml\n\
    package.json\npnpm-lock.yaml\nscripts/check-commit-msg.sh\nscripts/setup.sh\n\
    src/greeting.ts\nsrc/main.ts\ntests/greeting.test.ts\ntsconfig.build.json\ntsconfig.json\n\
    vitest.config.ts";

impl Machine {
    /// With the real `fnm` and `pnpm` too, and the newest LTS release of Node
    /// installed: two tests at once must not both install it. Returns that
    /// release, `26.15.1`.
    pub fn with_node() -> (Machine, String) {
        let machine = Machine::new();
        for tool in ["fnm", "pnpm"] {
            let link = format!("tools/{tool}");
            machine.home.symlink(&handed_over(tool), &link);
        }
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let lock = File::create(folder.join("node.lock")).expect("create the lock");
        lock.lock().expect("lock it");
        let home = machine.home.path();
        let list = machine.in_project(home, "fnm", &["ls-remote", "--lts", "--latest"]);
        succeeds(&list);
        let said = String::from_utf8(list.stdout).expect("UTF-8");
        let node = said.split(' ').next().expect("a version");
        succeeds(&machine.in_project(home, "fnm", &["install", node]));
        let node = node.trim_start_matches('v').to_string();
        (machine, node)
    }

    fn package(&self) -> serde_json::Value {
        serde_json::from_str(&self.home.read("Projects/demo/package.json")).expect("JSON")
    }
}

#[test]
fn a_typescript_project_has_its_tools_and_passes_its_own_check() {
    let (machine, node) = Machine::with_node();
    let major = node.split('.').next().expect("a major version");

    machine.create("--typescript");

    assert_eq!(machine.git_says(&["ls-files"]), FILES);
    assert_eq!(
        machine.git_says(&["log", "--format=%s"]),
        "chore: scaffold the project"
    );
    assert_eq!(
        machine.home.read("Projects/demo/.node-version"),
        format!("{major}\n")
    );
    let package = machine.package();
    let newest = machine.in_project(
        machine.home.path(),
        "pnpm",
        &["with", "latest", "--version"],
    );
    let pnpm = String::from_utf8_lossy(&newest.stdout).trim().to_string();
    assert_eq!(package["packageManager"], format!("pnpm@{pnpm}"));
    assert_eq!(package["name"], "demo");
    let scripts = serde_json::json!({
        "dev": "node src/main.ts",
        "build": "tsc --project tsconfig.build.json",
        "format": "oxfmt",
        "format-check": "oxfmt --check",
        "lint": "oxlint",
        "typecheck": "tsc",
        "test": "vitest run",
    });
    assert_eq!(package["scripts"], scripts);
    let tools: Vec<&String> = package["devDependencies"]
        .as_object()
        .expect("a table")
        .keys()
        .collect();
    assert_eq!(
        tools,
        ["@types/node", "oxfmt", "oxlint", "typescript", "vitest"]
    );
    let types = package["devDependencies"]["@types/node"].as_str();
    assert!(types.is_some_and(|types| types.starts_with(&format!("^{major}."))));
    for file in FILES.lines() {
        let text = machine.home.read(&format!("Projects/demo/{file}"));
        for word in ["babylon", "PROJECT_", "eslint", "prettier"] {
            assert!(!text.contains(word), "{word} in {file}");
        }
    }

    let check = machine.just(&["check"]);
    succeeds(&check);
    assert!(said(&check).contains("1 passed"), "{}", said(&check));
    let code = "Projects/demo/src/greeting.ts";
    let good = machine.home.read(code);
    machine
        .home
        .write(code, &good.replace("  return", "return"));
    succeeds(&machine.just(&["fmt"]));
    assert_eq!(machine.home.read(code), good);
    for recipe in ["build", "dev"] {
        let out = machine.just(&[recipe]);
        succeeds(&out);
        assert!(recipe != "dev" || said(&out).contains("Hello from demo!"));
    }
    let built = machine.in_demo("fnm", &["exec", "--", "node", "dist/main.js"]);
    assert!(said(&built).contains("Hello from demo!"), "{built:?}");
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");

    let before = machine.files();
    let again = machine.babylon(&INIT);
    let nothing = format!("nothing to do: demo\t{}\n", machine.demo());
    assert_eq!((again.code, again.stdout), (Some(0), nothing));
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

#[test]
fn a_typescript_check_finds_each_kind_of_problem_and_changes_no_file() {
    let (machine, _) = Machine::with_node();
    machine.create("--typescript");
    let code = "Projects/demo/src/greeting.ts";
    let good = machine.home.read(code);
    for (text, why) in [
        (good.replace("  return", "return"), "Format issues found"),
        (format!("{good}\ndebugger;\n"), "no-debugger"),
        (good.replace("): string", "): number"), "TS2322"),
        (good.replace("demo", "nobody"), "1 failed"),
    ] {
        machine.home.write(code, &text);
        fails(&machine.just(&["check"]), why);
        assert_eq!(machine.home.read(code), text);
    }
    machine.home.write(code, &good);

    // A dependency written into the manifest by hand is not in the lockfile.
    let manifest = machine.home.read("Projects/demo/package.json");
    let by_hand = manifest.replacen('{', "{\n  \"dependencies\": { \"is-odd\": \"3.0.1\" },", 1);
    machine.home.write("Projects/demo/package.json", &by_hand);
    let lockfile = machine.home.read("Projects/demo/pnpm-lock.yaml");
    assert!(!machine.just(&["test"]).status.success());
    assert_eq!(machine.home.read("Projects/demo/pnpm-lock.yaml"), lockfile);
}

/// Every file `vitest` takes for a test by itself, and none that Git ignores.
#[test]
fn a_typescript_check_runs_a_test_wherever_it_is() {
    let (machine, _) = Machine::with_node();
    machine.create("--typescript");
    let failing = "import { expect, test } from \"vitest\";\n\ntest(\"one is two\", () => {\n  \
                   expect(1).toBe(2);\n});\n";

    for file in ["dist/a.test.js", ".claude/worktrees/one/tests/a.test.ts"] {
        machine
            .home
            .write(&format!("Projects/demo/{file}"), failing);
    }
    let out = machine.just(&["check"]);
    succeeds(&out);
    assert!(said(&out).contains("1 passed"), "{}", said(&out));

    for file in ["tests/a.spec.ts", "tests/b.test.tsx", "src/c.test.ts"] {
        let path = machine
            .home
            .write(&format!("Projects/demo/{file}"), failing);
        let out = machine.just(&["check"]);
        fails(&out, "1 failed");
        assert!(said(&out).contains(file), "{}", said(&out));
        std::fs::remove_file(path).expect("remove it");
    }
}

#[test]
fn a_typescript_commit_checks_the_staged_files_only() {
    let (machine, _) = Machine::with_node();
    machine.add_lefthook();
    machine.create("--typescript");
    let write = |file: &str, text: &str| machine.home.write(&format!("Projects/demo/{file}"), text);
    write("src/other.ts", "debugger\n");
    let manifest = machine.home.read("Projects/demo/package.json");
    let workflow = machine.home.read("Projects/demo/.github/workflows/ci.yml");
    let (code, unformatted) = ("src/with space.ts", Some("Format issues found"));
    for (file, text, problem) in [
        (code, "export const x = 1;\n", None),
        (code, "export const x  = 1;\n", unformatted),
        (code, "debugger;\n", Some("no-debugger")),
        // `oxfmt` formats more than code, and `just check` runs it on all.
        (
            "package.json",
            &manifest.replace("  \"name\"", "\"name\""),
            unformatted,
        ),
        (
            ".github/workflows/ci.yml",
            &workflow.replace("name: CI", "name:   CI"),
            unformatted,
        ),
        // It has no format for these.
        ("notes.txt", "a  b\n", None),
        ("README.md", "*  a\n", None),
    ] {
        write(file, text);
        succeeds(&machine.in_demo("git", &["add", file]));
        let out = machine.commit("feat: change a file");
        match problem {
            None => succeeds(&out),
            Some(why) => fails(&out, why),
        }
        succeeds(&machine.in_demo("git", &["restore", "--staged", "."]));
    }
}

/// The versions an interrupted run recorded stay, and so does the owner's
/// own script.
#[test]
fn a_resumed_typescript_run_keeps_what_is_recorded() {
    let (machine, node) = Machine::with_node();
    // A new project records `26`.
    machine
        .home
        .write("Projects/demo/.node-version", &format!("{node}\n"));
    let manifest = "{\n  \"name\": \"mine\",\n  \"type\": \"module\",\n  \"scripts\": { \"dev\": \"node mine.ts\" }\n}\n";
    machine.home.write("Projects/demo/package.json", manifest);
    machine.mark_unfinished("typescript");

    let out = machine.babylon(&INIT);

    assert_eq!(out.code, Some(0), "{out:?}");
    let package = machine.package();
    assert_eq!(package["name"], "mine");
    assert_eq!(package["scripts"]["dev"], "node mine.ts");
    assert_eq!(package["scripts"]["lint"], "oxlint");
    assert_eq!(
        machine.home.read("Projects/demo/.node-version"),
        format!("{node}\n")
    );
}

#[test]
fn a_typescript_run_that_cannot_work_stops_before_anything_is_created() {
    let machine = Machine::new();
    machine.stand_in("tools/fnm", "exit 9");
    machine.stand_in("tools/pnpm", "echo 'no network' >&2; exit 1");
    let before = machine.files();

    let out = machine.babylon(&INIT);
    machine.assert_refused(
        &before,
        &out,
        "babylon: init stopped at the step `versions`: `pnpm with latest --version` failed \
         (exit status: 1)\n\
         no network\n\
         Once that is fixed, run the same command again: it resumes at this step.\n",
    );
    let out = machine.babylon(&["init", "node_modules", "--typescript", "--local"]);
    machine.assert_refused(
        &before,
        &out,
        "babylon: `node_modules` cannot be a project's name: pnpm keeps that name for the \
         packages it installs\n",
    );

    let out = machine.babylon(&[&INIT[..], &["--dry-run"]].concat());
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        out.stdout,
        format!(
            "find the latest `pnpm` and the latest LTS release of Node\n\
             create the folder {}\n\
             create a Git repository in it, on main, with push.autoSetupRemote set\n\
             mark the project as unfinished, in its .git folder\n\
             run `pnpm init` in it, which declares that `pnpm`\n\
             add the files it lacks of .worktreeinclude, .github/workflows/ci.yml, \
             scripts/check-commit-msg.sh, README.md, AGENTS.md, CLAUDE.md, justfile, \
             scripts/setup.sh, lefthook.yml, .node-version, .oxlintrc.json, .oxfmtrc.json, \
             tsconfig.json, tsconfig.build.json, vitest.config.ts, src/main.ts, \
             src/greeting.ts, tests/greeting.test.ts, and the lines .gitignore lacks\n\
             run `pnpm pkg set` in it, for its name and the scripts it lacks\n\
             run `pnpm add -D` in it, for the latest oxlint, oxfmt, typescript and vitest, and \
             the types of its Node\n\
             stage pnpm-lock.yaml for the first commit, also where this machine ignores it\n\
             run `just setup` in it, for the tools it lacks, its dependencies and the Git \
             hooks\n\
             run `just check` in it\n\
             commit everything in it as `chore: scaffold the project`\n\
             remove that mark\n",
            machine.demo()
        )
    );
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

/// The installers and the tools they install are stand-ins, which write what
/// they are asked to `~/log`.
#[test]
fn a_typescript_setup_installs_only_what_is_missing() {
    let machine = Machine::new();
    let justfile = concat!(
        include_str!("../../src/init/overlays/typescript/settings.just"),
        "setup:\n    bash scripts/setup.sh\n"
    );
    let script = include_str!("../../src/init/overlays/base/project-setup.sh")
        .replace("PROJECT_TOOLS", "fnm pnpm")
        .replace(
            "PROJECT_INSTALL\n",
            include_str!("../../src/init/overlays/typescript/install.sh"),
        );
    machine.home.write("Projects/demo/justfile", justfile);
    machine
        .home
        .write("Projects/demo/scripts/setup.sh", &script);
    let log = "echo \"$(basename \"$0\") $*\" >> \"$HOME/log\"";
    machine.stand_in(
        "made/fnm",
        &format!(
            "{log}\ncase \"$*\" in\n'exec -- node --version') test -e \"$HOME/node\";;\n\
             install) touch \"$HOME/node\";;\nesac"
        ),
    );
    machine.stand_in("made/pnpm", log);
    machine.stand_in(
        "tools/curl",
        &format!(
            "{log}\ncase \"$*\" in\n\
             *fnm*) echo 'mkdir -p \"$2\"; cp \"$HOME/made/fnm\" \"$2\"';;\n\
             *) echo 'mkdir -p \"$PNPM_HOME/bin\"; cp \"$HOME/made/pnpm\" \"$PNPM_HOME/bin\"';;\n\
             esac"
        ),
    );
    machine.stand_in("tools/sudo", log);
    let setup = || {
        machine.home.write("log", "");
        let demo = machine.demo();
        let out = machine.run_in(
            Path::new(&demo),
            &machine.path(),
            &[("CI", "1")],
            "just",
            &["setup"],
        );
        succeeds(&out);
        (said(&out), machine.home.read("log"))
    };

    let (told, first) = setup();
    assert!(told.contains("setup: missing: fnm pnpm\n"), "{told}");
    assert_eq!(
        first,
        "curl -fsSL https://fnm.vercel.app/install\n\
         curl -fsSL https://get.pnpm.io/install.sh\n\
         fnm exec -- node --version\nfnm install\n\
         fnm exec -- pnpm install --frozen-lockfile\n"
    );
    let (told, second) = setup();
    assert!(!told.contains("setup: "), "{told}");
    assert_eq!(
        second,
        "fnm exec -- node --version\nfnm exec -- pnpm install --frozen-lockfile\n"
    );
}

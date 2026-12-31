//! What a FastAPI project has beside a plain Python one.

use crate::machine::Machine;
use crate::machine::{fails, said, succeeds};
use crate::support::changes;

const INIT: [&str; 5] = ["init", "demo", "--python", "--fastapi", "--local"];

/// What `git ls-files` prints for a new project.
pub const FILES: &str = ".claude/agents/implementer.md\n.claude/agents/reviewer.md\n.claude/agents/scout.md\n\
    .codex/agents/implementer.toml\n.codex/agents/reviewer.toml\n\
    .codex/agents/scout.toml\n.codex/config.toml\n.github/workflows/ci.yml\n.gitignore\n\
    .python-version\n.worktreeinclude\nAGENTS.md\nCLAUDE.md\nREADME.md\n\
    docs/agents/roles.toml\njustfile\nlefthook.yml\npyproject.toml\npytest.toml\n\
    ruff.toml\nscripts/check-commit-msg.sh\nscripts/setup.sh\nscripts/sync_agents.py\n\
    src/demo/__init__.py\nsrc/demo/main.py\ntests/test_main.py\nty.toml\nuv.lock";

#[test]
fn a_fastapi_project_has_an_application_and_passes_its_own_check() {
    let machine = Machine::new();

    let out = machine.babylon(&INIT);

    machine.assert_created(&out, "demo");
    assert_eq!(machine.git_says(&["ls-files"]), FILES);
    let manifest = machine.home.read("Projects/demo/pyproject.toml");
    assert!(
        manifest.contains("\"fastapi[standard]>=") && !manifest.contains("[project.scripts]"),
        "{manifest}"
    );
    for file in FILES.lines() {
        let text = machine.home.read(&format!("Projects/demo/{file}"));
        assert!(!text.contains("PROJECT_"), "{file}: {text}");
    }
    let check = machine.just(&["check"]);
    succeeds(&check);
    assert!(said(&check).contains("1 passed"), "{}", said(&check));
    let dev = machine.just(&["--dry-run", "dev"]);
    assert_eq!(
        said(&dev).trim(),
        "uv run fastapi dev --entrypoint demo.main:app"
    );
    succeeds(&machine.just(&["build"]));
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");

    let code = "Projects/demo/src/demo/main.py";
    let good = machine.home.read(code);
    machine.home.write(code, &good.replace("Hello", "Bye"));
    fails(&machine.just(&["check"]), "1 failed");
    machine.home.write(code, &good);

    let before = machine.files();
    let again = machine.babylon(&INIT);
    let nothing = format!("nothing to do: demo\t{}\n", machine.demo());
    assert_eq!((again.code, again.stdout), (Some(0), nothing));
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

/// The module of `my-app__2` is `my_app_2`.
#[test]
fn a_fastapi_file_the_owner_has_is_kept_under_the_modules_name() {
    let machine = Machine::new();
    let own = "from fastapi import FastAPI\n\n# Mine.\napp = FastAPI()\n\n\n@app.get(\"/\")\n\
               def root() -> dict[str, str]:\n    return {\"message\": \"Hello World\"}\n";
    let code = "Projects/my-app__2/src/my_app_2/main.py";
    machine.home.write(code, own);

    let out = machine.babylon(&["init", "my-app__2", "--fastapi", "--python", "--local"]);

    machine.assert_created(&out, "my-app__2");
    assert_eq!(machine.home.read(code), own);
    let folder = machine.home.join("Projects/my-app__2");
    assert_eq!(
        machine.home.git(&folder, ["ls-files", "src"]),
        "src/my_app_2/__init__.py\nsrc/my_app_2/main.py"
    );
}

/// A plain project may have the name of a package that only FastAPI brings,
/// and of a module in one.
#[test]
fn a_name_that_fastapi_needs_is_refused_only_with_it() {
    let machine = Machine::new();
    machine.newest();
    let before = machine.files();
    let package = "FastAPI or the development tools need the package of that name";
    let module = |package| format!("the package {package} brings a module of that name");
    for (name, reason) in [
        ("fastapi", package.to_string()),
        ("starlette", package.to_string()),
        ("uvicorn", package.to_string()),
        ("yaml", module("PyYAML")),
        ("dns", module("dnspython")),
        ("dotenv", module("python-dotenv")),
        ("multipart", module("python-multipart")),
        (
            "json",
            "Python has a module of that name in its standard library".to_string(),
        ),
    ] {
        let out = machine.babylon(&["init", name, "--python", "--fastapi", "--local"]);
        machine.assert_refused(
            &before,
            &out,
            &format!("babylon: `{name}` cannot be a project's name: {reason}\n"),
        );
    }
    for name in ["starlette", "yaml"] {
        let out = machine.babylon(&["init", name, "--python", "--local"]);
        machine.assert_created(&out, name);
    }
}

#[test]
fn a_fastapi_project_in_a_folder_that_holds_files_is_clean_after_its_check() {
    let machine = Machine::new();
    machine.starts_clean_among_the_owners_files(&INIT, &[".venv/x", "src/demo/__pycache__/x"]);
}

#[test]
fn a_fastapi_dry_run_names_its_own_steps_and_files() {
    let machine = Machine::new();
    let before = machine.files();

    let out = machine.babylon(&[&INIT[..], &["--dry-run"]].concat());

    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    for part in [
        "run `uv init --bare` in it, for a package on that Python without code\n",
        "src/demo/__init__.py, src/demo/main.py, tests/test_main.py, and the lines",
        "run `uv add` in it, for the latest FastAPI\n",
    ] {
        assert!(out.stdout.contains(part), "{}", out.stdout);
    }
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

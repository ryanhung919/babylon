//! What a new Python project is given beside what `uv init` makes: its files,
//! `.gitignore` and development tools. Most tests judge the project as a
//! contributor would, by running its own recipes and hooks.

use std::path::Path;
use std::process::Output;

use crate::machine::Machine;
use crate::support::changes;

/// What `git ls-files` prints for a new project.
pub const FILES: &str = ".github/workflows/ci.yml\n.gitignore\n.python-version\n.worktreeinclude\nAGENTS.md\n\
         CLAUDE.md\nREADME.md\njustfile\nlefthook.yml\npyproject.toml\npytest.toml\nruff.toml\n\
         scripts/check-commit-msg.sh\nscripts/setup.sh\nsrc/demo/__init__.py\n\
         tests/test_main.py\nty.toml\nuv.lock";

const INIT: [&str; 4] = ["init", "demo", "--python", "--local"];

impl Machine {
    /// Runs a recipe in the project `demo`.
    pub fn just(&self, args: &[&str]) -> Output {
        self.in_demo("just", args)
    }

    /// Creates `demo` with `lefthook` on `PATH`, and so its hooks active.
    fn create_demo_with_hooks(&self) {
        self.add_lefthook();
        self.create_demo();
    }

    pub fn stage(&self) {
        succeeds(&self.in_demo("git", &["add", "--all"]));
    }

    pub fn commit(&self, message: &str) -> Output {
        self.in_demo("git", &["commit", "--message", message])
    }

    /// Which of `paths` git ignores in `demo`.
    fn ignored<'a>(&self, paths: &[&'a str]) -> Vec<&'a str> {
        let ignored = |path: &&&str| {
            let out = self.in_demo("git", &["check-ignore", "--quiet", path]);
            match out.status.code() {
                Some(0) => true,
                Some(1) => false,
                _ => panic!("{}", said(&out)),
            }
        };
        paths.iter().filter(ignored).copied().collect()
    }

    /// `uv` with every command line it is given written to `~/uv-log`, on
    /// the `PATH` returned.
    pub fn logged_uv(&self) -> String {
        self.uv_stand_in("echo \"$*\" >> \"$HOME/uv-log\"\nexec \"$HOME/tools/uv\" \"$@\"")
    }
}

pub fn said(out: &Output) -> String {
    [&out.stdout, &out.stderr]
        .map(|said| String::from_utf8_lossy(said))
        .concat()
}

#[track_caller]
pub fn succeeds(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{}", said(out));
}

/// Asserts that `out` failed and said `why`.
#[track_caller]
pub fn fails(out: &Output, why: &str) {
    assert!(
        !out.status.success() && said(out).contains(why),
        "{}",
        said(out)
    );
}

#[test]
fn a_project_is_given_these_files() {
    let machine = Machine::new();

    machine.create_demo();

    assert_eq!(machine.git_says(&["ls-files"]), FILES);
    assert_eq!(
        machine.home.read("Projects/demo/.worktreeinclude"),
        "# Project skills and Claude's relative links to them.\n.agents/skills/\n\
         .claude/skills/\n.claude/agents/\n.claude/commands/\n.claude/rules/\n"
    );
    assert_eq!(machine.home.read("Projects/demo/CLAUDE.md"), "@AGENTS.md\n");
    for file in ["AGENTS.md", "README.md"] {
        let text = machine.home.read(&format!("Projects/demo/{file}"));
        assert!(text.starts_with("# demo\n"), "{text}");
    }
    let readme = machine.home.read("Projects/demo/README.md");
    assert!(
        readme.contains("The one prerequisite is [`just`]"),
        "{readme}"
    );
    for recipe in ["setup", "dev", "check", "fmt", "lint", "test", "build"] {
        assert!(readme.contains(&format!("| `just {recipe}` |")), "{recipe}");
    }
}

#[test]
fn a_project_names_babylon_nowhere() {
    let machine = Machine::new();
    machine.create_demo();

    let files = machine.git_says(&["ls-files"]);
    for file in files.lines().chain([".git/config"]) {
        let text = machine.home.read(&format!("Projects/demo/{file}"));
        assert!(!text.to_lowercase().contains("babylon"), "{file}: {text}");
        assert!(!text.contains("PROJECT_"), "{file}: {text}");
    }
}

#[test]
fn a_file_the_owner_has_is_never_overwritten() {
    let machine = Machine::new();
    let files = [
        ".github/workflows/ci.yml",
        ".worktreeinclude",
        "AGENTS.md",
        "CLAUDE.md",
        "README.md",
        "lefthook.yml",
        "pytest.toml",
        "ruff.toml",
        "scripts/check-commit-msg.sh",
        "scripts/setup.sh",
        "tests/test_main.py",
        "ty.toml",
    ];
    for file in files {
        machine.home.write(&format!("Projects/demo/{file}"), "mine");
    }
    machine
        .home
        .write("Projects/demo/justfile", "setup:\ncheck:\n");
    // Files no step knows of, one of them the owner's alone.
    machine.home.write("Projects/demo/docs/notes.txt", "mine");
    machine.home.write("Projects/demo/src/demo/key", "mine");
    machine.home.set_mode("Projects/demo/src/demo/key", 0o600);
    let before = machine.files();

    let out = machine.babylon(&INIT);

    // The owner's own `just setup` has nothing to warn of.
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    let mut touched = changes(&before, &machine.files());
    touched.retain(|change| !change.starts_with("created "));
    assert_eq!(touched, Vec::<String>::new());
}

#[test]
fn an_existing_gitignore_gains_the_lines_it_lacks() {
    let all_but_env = "\n# Agent configuration is shared, except what belongs to one person or \
                       checkout.\n!.agents/\n!.claude/\n!.codex/\n.claude/settings.local.json\n\
                       .claude/worktrees/\n\n# macOS\n.DS_Store\n\n# Python\n__pycache__/\n\
                       .venv/\n.pytest_cache/\n.ruff_cache/\n/dist/\n";
    let env = "# Secrets stay out; the example of them, which holds none, stays in.\n.env\n\
               .env.*\n!.env.example\n";
    for (existing, expected) in [
        ("", format!("{env}{all_but_env}")),
        ("mine\n", format!("mine\n\n{env}{all_but_env}")),
        // No line break at the end, and a line that is there already.
        (
            "mine/\n.env",
            format!(
                "mine/\n.env\n\n# Secrets stay out; the example of them, which holds none, stays \
                 in.\n.env.*\n!.env.example\n{all_but_env}"
            ),
        ),
        // Git lets the last match decide, so what the file un-ignores has to
        // stay behind the lines added.
        (
            ".env*\n!.env.example\nmine\n",
            format!(
                ".env*\n# Secrets stay out; the example of them, which holds none, stays \
                 in.\n.env\n.env.*\n!.env.example\nmine\n{all_but_env}"
            ),
        ),
        // Nothing of the first list is missing, so its comment is not added.
        (
            ".env\r\n.env.*\r\n!.env.example\r\n",
            format!(".env\r\n.env.*\r\n!.env.example\r\n{all_but_env}"),
        ),
    ] {
        let machine = Machine::new();
        machine.home.write("Projects/demo/.gitignore", existing);

        machine.create_demo();

        let found = machine.home.read("Projects/demo/.gitignore");
        assert_eq!(found, expected, "from {existing:?}");
        assert_eq!(
            machine.ignored(&[".env", ".env.local", ".env.example"]),
            [".env", ".env.local"],
            "from {existing:?}"
        );
    }
}

/// The stand-in for `uv` writes one too, as many initializers do. What the
/// owner's un-ignores has to stay so, and the lines keep their order.
#[test]
fn an_existing_gitignore_gains_the_lines_of_the_initializers_own() {
    let machine = Machine::new();
    let own = ".next/\n!.env.example\n!certs/ca.pem\nmine";
    machine.home.write("Projects/demo/.gitignore", own);
    machine.home.write(
        "generated",
        "# See the manual.\n\n# dependencies\n/node_modules\n.yarn/*\n!.yarn/patches\n\n\
         # next.js\n.next/\n\n# secrets\n.env*\n*.pem\n",
    );
    let path = machine.fake_uv("cp \"$HOME/generated\" .gitignore; echo > pyproject.toml");

    let out = machine.babylon_with(&path, &INIT);

    let stopped = "babylon: init stopped at the step `dependencies`: ";
    assert!(out.stderr.starts_with(stopped), "{out:?}");
    assert_eq!(
        machine.home.read("Projects/demo/.gitignore"),
        ".next/\n# secrets\n.env*\n\
         # Secrets stay out; the example of them, which holds none, stays in.\n.env\n.env.*\n\
         !.env.example\n*.pem\n!certs/ca.pem\nmine\n\n\
         # dependencies\n/node_modules\n.yarn/*\n!.yarn/patches\n\n\
         # Agent configuration is shared, except what belongs to one person or checkout.\n\
         !.agents/\n!.claude/\n!.codex/\n.claude/settings.local.json\n.claude/worktrees/\n\n\
         # macOS\n.DS_Store\n\n\
         # Python\n__pycache__/\n.venv/\n.pytest_cache/\n.ruff_cache/\n/dist/\n"
    );
    let ignored = [".env", "certs/other.pem", ".yarn/cache"];
    let kept = [".env.example", "certs/ca.pem", ".yarn/patches"];
    assert_eq!(machine.ignored(&[ignored, kept].concat()), ignored);
}

/// The owner saves the file between the look at it and the write, in each of
/// the two steps that write it. The next run takes both in.
#[test]
fn a_gitignore_that_the_owner_changes_meanwhile_is_kept_and_stops_the_run() {
    let edit = "echo theirs >> \"$HOME/Projects/demo/.gitignore\"";
    for (written, command, step) in [
        (
            "echo /made > .gitignore;",
            "git ls-files --others --excl",
            "initializer",
        ),
        ("", "git --literal-pathspecs add --force", "overlay"),
    ] {
        let machine = Machine::new();
        machine.home.write("Projects/demo/.gitignore", "mine\n");
        // The initializer's files are staged with the same command.
        let there = format!("[ {step} = initializer ] || [ -e \"$HOME/Projects/demo/justfile\" ]");
        let uv = machine.fake_uv(&format!("{written} echo > pyproject.toml"));
        let git = machine.intercept(command, &format!("if {there}; then {edit}; fi"));
        let path = format!("{}:{git}", machine.home.join("stand-in").display());

        let out = machine.babylon_with(&path, &INIT);

        let ignore = machine.home.join("Projects/demo/.gitignore");
        let stopped = format!(
            "babylon: init stopped at the step `{step}`: {} was changed meanwhile\n",
            ignore.display()
        );
        assert!(out.stderr.starts_with(&stopped), "{out:?}");
        let kept = machine.home.read("Projects/demo/.gitignore");
        assert!(kept.starts_with("mine\ntheirs\n"), "{kept}");
        assert!(!kept.contains(".DS_Store"), "{kept}");

        let out = machine.babylon_with(&uv, &INIT);
        let stopped = "babylon: init stopped at the step `dependencies`: ";
        assert!(out.stderr.starts_with(stopped), "{out:?}");
        let lines = machine.home.read("Projects/demo/.gitignore");
        assert!(lines.starts_with("mine\ntheirs\n"), "{lines}");
        assert!(lines.contains("\n.DS_Store\n"), "{lines}");
    }
}

/// Git does not follow a `.gitignore` that is a symlink, so with one a
/// project's secrets would be staged, whatever it leads to.
#[test]
fn a_gitignore_that_is_a_symlink_is_an_error_that_names_it() {
    for target in ["config/ignored", "gone"] {
        let machine = Machine::new();
        let shared = machine.home.write("Projects/demo/config/ignored", "mine\n");
        let link = machine
            .home
            .symlink(Path::new(target), "Projects/demo/.gitignore");

        let out = machine.babylon(&INIT);

        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{target}");
        assert_eq!(
            out.stderr,
            format!(
                "babylon: init stopped at the step `overlay`: {} is a symlink, which Git does \
                 not follow, so it would ignore nothing\n\
                 Once that is fixed, run the same command again: it resumes at this step.\n",
                link.display()
            )
        );
        let kept = std::fs::read_link(link).expect("still a symlink");
        assert_eq!(kept, Path::new(target));
        assert_eq!(std::fs::read_to_string(shared).expect("read it"), "mine\n");
    }
}

#[test]
fn secrets_and_build_results_are_ignored_and_agent_configuration_is_not() {
    let machine = Machine::new();
    // The machine ignores what a project shares.
    machine
        .home
        .write(".config/git/ignore", ".agents/\n.claude/\n.codex/\n");
    machine.create_demo();

    let ignored = [
        ".env",
        ".env.local",
        "src/.env",
        ".claude/settings.local.json",
        ".claude/worktrees/one/README.md",
        ".DS_Store",
        "src/demo/__pycache__/x.pyc",
        ".venv/bin/python",
        ".pytest_cache/x",
        ".ruff_cache/x",
        "dist/demo.whl",
    ];
    let kept = [
        ".env.example",
        "src/.env.example",
        ".agents/skills/one/SKILL.md",
        ".claude/settings.json",
        ".claude/skills/one/SKILL.md",
        ".codex/config.toml",
        "src/demo/dist/x.py",
        "uv.lock",
    ];
    assert_eq!(machine.ignored(&[&ignored[..], &kept].concat()), ignored);
}

#[test]
fn python_and_the_development_tools_are_set_through_uv_and_only_where_missing() {
    let machine = Machine::new();
    let [uv, release] = machine.newest();
    let (python, _) = release.rsplit_once('.').expect("a patch version");
    let resolved = "tool run uv@latest --version\n";
    let newest = format!("tool run uv@{uv}");
    let path = machine.logged_uv();
    // Each is a run that was stopped and is resumed, up to its `just setup`.
    let run = |expected: &str| {
        machine.home.write("uv-log", "");
        let out = machine.babylon_with(&path, &INIT);
        assert!(out.stderr.contains("at the step `setup`"), "{out:?}");
        assert_eq!(machine.home.read("uv-log"), expected);
    };

    let out = machine.babylon_with(&path, &INIT);
    machine.assert_created(&out, "demo");
    let log = machine.home.read("uv-log");
    let (first, rest) = log.split_once('\n').expect("two lines");
    assert_eq!(format!("{first}\n"), resolved);
    assert!(
        !rest.contains("uv@latest"),
        "the version is asked for once: {log}"
    );
    assert!(
        rest.contains(&format!("{newest} python install --no-bin {release}\n")),
        "{log}"
    );
    // What follows is the project's own `just setup`.
    assert!(
        rest.contains(&format!(
            "{newest} init --app --package --vcs none --no-workspace --no-readme --python \
             {python} --name demo\n{newest} add --dev --no-sync ruff ty pytest\n\
             python find\nsync --locked\n"
        )),
        "{log}"
    );
    let manifest = machine.home.read("Projects/demo/pyproject.toml");
    assert!(
        manifest.contains(&format!("requires-python = \">={python}\"\n")),
        "{manifest}"
    );
    assert_eq!(
        machine.home.read("Projects/demo/.python-version"),
        format!("{python}\n")
    );

    machine.mark_uncommitted("python");
    machine.stand_in("stand-in/just", "exit 9");
    run("");

    std::fs::remove_file(machine.home.join("Projects/demo/uv.lock")).expect("remove the lockfile");
    run(&format!("{resolved}{newest} lock\n"));

    succeeds(&machine.in_demo("uv", &["remove", "--dev", "--no-sync", "ty", "ruff"]));
    machine.home.write("uv-log", "");
    run(&format!("{resolved}{newest} add --dev --no-sync ruff ty\n"));

    // The owner's own version stays.
    succeeds(&machine.in_demo("uv", &["add", "--dev", "--no-sync", "ty<1"]));
    run("");
}

/// Creates the project `name` and runs every recipe in it. Its program must
/// print `greeting`.
#[track_caller]
fn passes_its_own_check(name: &str, greeting: &str) {
    let machine = Machine::new();
    let out = machine.babylon(&["init", name, "--python", "--local"]);
    machine.assert_created(&out, name);
    let folder = machine.home.join("Projects").join(name);
    // What is left of Babylon goes: a project works without it.
    std::fs::remove_dir_all(&machine.checkout).expect("remove Babylon");
    let just = |recipe: &str| machine.in_project(&folder, "just", &[recipe]);
    succeeds(&just("setup"));
    let check = just("check");

    succeeds(&check);
    assert!(said(&check).contains("1 passed"), "{}", said(&check));
    succeeds(&just("fmt"));
    succeeds(&just("build"));
    let dev = just("dev");
    succeeds(&dev);
    assert!(said(&dev).contains(greeting), "{}", said(&dev));
    assert_eq!(machine.home.git(&folder, ["status", "--porcelain"]), "");
}

#[test]
fn a_new_project_passes_its_own_check_and_runs() {
    passes_its_own_check("demo", "Hello from demo!");
}

/// `uv` calls the script `my-app-2` and the module `my_app_2`.
#[test]
fn a_project_whose_name_uv_changes_passes_its_own_check_and_runs() {
    passes_its_own_check("my-app__2", "Hello from my-app-2!");
}

/// Its name makes the longest lines of code.
#[test]
fn a_project_with_the_longest_name_passes_its_own_check_and_runs() {
    passes_its_own_check(&"a".repeat(64), "Hello from aaaa");
}

#[test]
fn check_finds_each_kind_of_problem_and_changes_no_file() {
    let machine = Machine::new();
    machine.create_demo();
    let code = "Projects/demo/src/demo/__init__.py";
    let good = machine.home.read(code);
    let raise = "\n\ndef f() -> None:\n    try:\n        main()\n    except OSError:\n        \
                 raise ValueError(\"x\")\n";
    for (text, why) in [
        (
            format!("{good}\n\nx = 'one'\n"),
            "File would be reformatted",
        ),
        (format!("import os\n\n\n{good}"), "F401"),
        // One of the rules the project adds to ruff's defaults.
        (format!("{good}{raise}"), "B904"),
        (
            format!("{good}\n\nx: int = \"one\"\n"),
            "invalid-assignment",
        ),
        (good.replace("Hello", "Bye"), "1 failed"),
    ] {
        machine.home.write(code, &text);

        fails(&machine.just(&["check"]), why);

        assert_eq!(machine.home.read(code), text);
    }
    machine.home.write(code, &good);

    // A dependency written into the manifest by hand is not in the lockfile.
    let manifest = machine.home.read("Projects/demo/pyproject.toml");
    machine.home.write(
        "Projects/demo/pyproject.toml",
        &manifest.replace("dependencies = []", "dependencies = [\"idna\"]"),
    );
    let lockfile = machine.home.read("Projects/demo/uv.lock");
    fails(&machine.just(&["check"]), "uv.lock");
    assert_eq!(machine.home.read("Projects/demo/uv.lock"), lockfile);
}

#[test]
fn a_commit_checks_the_staged_files_only() {
    let machine = Machine::new();
    machine.create_demo_with_hooks();
    let home = &machine.home;

    // Not staged, so not this commit's problem.
    home.write("Projects/demo/src/demo/other.py", "import os\nx = 'one'\n");
    home.write("Projects/demo/tests/with space.py", "x = 1\n");
    succeeds(&machine.in_demo("git", &["add", "tests/with space.py"]));
    succeeds(&machine.commit("feat: add a constant"));

    home.write("Projects/demo/tests/with space.py", "x = 'one'\n");
    succeeds(&machine.in_demo("git", &["add", "tests/with space.py"]));
    fails(
        &machine.commit("feat: change it"),
        "File would be reformatted",
    );

    home.write("Projects/demo/tests/with space.py", "import os\n");
    succeeds(&machine.in_demo("git", &["add", "tests/with space.py"]));
    fails(&machine.commit("feat: change it"), "F401");
    assert_eq!(
        machine.git_says(&["log", "--format=%s"]),
        "feat: add a constant\nchore: scaffold the project"
    );
}

#[test]
fn a_commit_message_is_checked() {
    let machine = Machine::new();
    machine.create_demo_with_hooks();
    machine.home.write("Projects/demo/notes.txt", "notes\n");
    machine.stage();

    fails(
        &machine.commit("Added notes"),
        "is not a Conventional Commit",
    );
    fails(
        &machine.commit("docs: add notes\n\nCo-Authored-By: Claude Code <noreply@anthropic.com>"),
        "credits an AI",
    );
    succeeds(&machine.commit("docs: add notes\n\nCo-Authored-By: Ada <ada@example.com>"));
}

#[test]
fn a_commit_works_without_lefthook() {
    let machine = Machine::new();
    machine.create_demo_with_hooks();
    std::fs::remove_file(machine.home.join("tools/lefthook")).expect("remove lefthook");
    machine
        .home
        .write("Projects/demo/src/demo/bad.py", "x = 'one'\n");
    machine.stage();

    let out = machine.commit("Not checked");

    succeeds(&out);
    assert!(
        said(&out).contains("Can't find lefthook in PATH"),
        "{}",
        said(&out)
    );
}

#[test]
fn ci_runs_what_a_contributor_runs_and_nothing_else() {
    let machine = Machine::new();
    machine.create_demo();

    let workflows = Path::new(&machine.demo()).join(".github/workflows");
    assert_eq!(std::fs::read_dir(workflows).expect("read it").count(), 1);
    let workflow = machine.home.read("Projects/demo/.github/workflows/ci.yml");
    let values = |key: &str| -> Vec<String> {
        workflow
            .lines()
            .filter_map(|line| line.trim_start_matches([' ', '-']).strip_prefix(key))
            .map(|value| value.trim().to_string())
            .collect()
    };
    assert_eq!(values("run:"), ["just setup", "just check"]);
    assert_eq!(values("runs-on:"), ["ubuntu-latest"]);
    assert_eq!(
        values("uses:"),
        ["actions/checkout@v10", "extractions/setup-just@v3"]
    );
}

/// GitHub itself is asked, by `init` and then by the test.
#[test]
fn each_action_of_ci_is_at_the_newest_major_version_github_has() {
    let machine = Machine::new();

    let out = machine.prepared_with_github(&machine.path(), &INIT).run();

    machine.assert_created(&out, "demo");
    let workflow = machine.home.read("Projects/demo/.github/workflows/ci.yml");
    for action in ["actions/checkout", "extractions/setup-just"] {
        let (_, rest) = workflow
            .split_once(&format!("uses: {action}@v"))
            .expect("the action");
        let version: u32 = rest
            .lines()
            .next()
            .and_then(|version| version.parse().ok())
            .expect("a number");
        let url = format!("https://github.com/{action}");
        let has = |version: u32| {
            let tag = format!("refs/tags/v{version}");
            !machine.git_says(&["ls-remote", &url, &tag]).is_empty()
        };
        assert!(has(version) && !has(version + 1), "{action}: v{version}");
    }
}

#[test]
fn an_action_whose_versions_cannot_be_read_stops_the_run_and_the_next_resumes() {
    let machine = Machine::new();
    let away = machine.home.join("github/extractions");
    let gone = machine.home.join("github/gone");
    std::fs::rename(&away, &gone).expect("move the repository away");

    let out = machine.babylon(&INIT);

    assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
    assert!(
        out.stderr.starts_with(
            "babylon: init stopped at the step `overlay`: `git ls-remote --tags --refs \
             https://github.com/extractions/setup-just` failed "
        ),
        "{out:?}"
    );
    let workflow = Path::new(&machine.demo()).join(".github/workflows/ci.yml");
    assert!(!workflow.exists());

    std::fs::rename(&gone, &away).expect("move it back");
    machine.create_demo();

    machine.assert_demo_is_complete();
}

/// Each would make a project whose own check fails, or tests nothing.
#[test]
fn a_name_python_or_a_development_tool_uses_is_refused_with_the_reason() {
    let machine = Machine::new();
    machine.newest();
    let before = machine.files();
    let library = "Python has a module of that name in its standard library";
    let tools = "the development tools need the package of that name";
    let program = "uv keeps that name for Python's own program";
    for (name, reason) in [
        ("class", "it is a keyword of Python"),
        ("json", library),
        ("calendar", library),
        // The module would be `py_compile`.
        ("py-compile", library),
        ("pytest", tools),
        ("ruff", tools),
        ("ty", tools),
        // A package that pytest brings, and one only on Windows.
        ("pluggy", tools),
        ("colorama", tools),
        ("tests", "the project's tests are in a folder of that name"),
        ("python", program),
        ("python3", program),
        ("py", "the package pytest brings a module of that name"),
    ] {
        let out = machine.babylon(&["init", name, "--python", "--local"]);
        machine.assert_refused(
            &before,
            &out,
            &format!("babylon: `{name}` cannot be a project's name: {reason}\n"),
        );
    }
}

/// Of the shell that `init` runs in, or in the projects root.
#[test]
fn a_module_of_another_environment_refuses_no_name() {
    let machine = Machine::new();
    let [uv, python] = machine.newest();
    let root = machine.home.join("Projects");
    let uv = format!("uv@{uv}");
    let made = machine.in_project(
        &root,
        "uv",
        &["tool", "run", &uv, "venv", "--python", &python],
    );
    assert!(made.status.success(), "{made:?}");
    let minor = python.rsplit_once('.').expect("a patch version").0;
    let module = format!("Projects/.venv/lib/python{minor}/site-packages/demo.py");
    machine.home.write(&module, "");

    machine.create_demo();
}

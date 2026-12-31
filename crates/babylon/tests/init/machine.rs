//! The machine the tests of `babylon init` run on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::support::{Entry, Home, Outcome, Run, changes, real_program};

/// A home whose projects root is `~/Projects`, with the Babylon checkout
/// outside it, so that a new project is the only one there.
pub struct Machine {
    pub home: Home,
    pub checkout: PathBuf,
}

impl Machine {
    /// With `just` and `uv` in `~/tools`, a Git identity, and in `~/github`
    /// what git is given for GitHub: two repositories with tags of this
    /// test's own. `lefthook` is on no `PATH` until
    /// [`Machine::add_lefthook`]. A `curl` and a `gh` that fail are, so that
    /// no test downloads an installer or finds the machine's own `gh`, whose
    /// login is not in the home. A run of `gh` leaves a line in `~/gh-log`.
    pub fn new() -> Machine {
        let home = Home::new();
        let checkout = home.git_repo("babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        home.folder("Projects");
        home.symlink(&real_program("just"), "tools/just");
        home.symlink(&handed_over("uv"), "tools/uv");
        home.write(".gitconfig", IDENTITY);
        for (action, tags) in ACTIONS {
            let commit = "1".repeat(40);
            let tags: String = tags
                .iter()
                .map(|tag| format!("{commit} refs/tags/{tag}\n"))
                .collect();
            home.git_repo(&format!("github/{action}"));
            home.write(&format!("github/{action}/.git/packed-refs"), &tags);
        }
        let machine = Machine { home, checkout };
        machine.stand_in("tools/curl", "echo 'a test ran curl' >&2; exit 9");
        machine.stand_in(
            "tools/gh",
            "echo \"$*\" >> \"$HOME/gh-log\"; echo 'a test ran gh' >&2; exit 9",
        );
        machine
    }

    /// Puts an executable shell script of `lines` at `path` in the home.
    pub fn stand_in(&self, path: &str, lines: &str) {
        self.home.write(path, &format!("#!/bin/sh\n{lines}\n"));
        self.home.set_mode(path, 0o755);
    }

    /// Puts the real `lefthook` with the other tools: a copy, as the hook
    /// file names the program that wrote it, which a test may take away.
    pub fn add_lefthook(&self) {
        std::fs::copy(real_program("lefthook"), self.home.join("tools/lefthook"))
            .expect("copy lefthook");
    }

    /// The `PATH` with every tool on it.
    pub fn path(&self) -> String {
        format!("{}:/usr/bin:/bin", self.home.join("tools").display())
    }

    /// Runs `babylon` with every tool on `PATH`.
    pub fn babylon(&self, args: &[&str]) -> Outcome {
        self.babylon_with(&self.path(), args)
    }

    pub fn babylon_with(&self, path: &str, args: &[&str]) -> Outcome {
        self.prepared(path, args).run()
    }

    /// A run of `babylon`, not started yet.
    pub fn prepared(&self, path: &str, args: &[&str]) -> Run {
        let github = format!("url.{}/.insteadOf", self.home.join("github").display());
        let run = self
            .home
            .babylon(args)
            .dev_override(&self.checkout)
            .env("PATH", path);
        download_folders()
            .into_iter()
            .chain(rustup())
            .fold(run, |run, (key, value)| run.env(key, value))
            // Whatever a test pushes, it stays on this machine.
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", &github)
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .env("GIT_CONFIG_KEY_1", &github)
            .env("GIT_CONFIG_VALUE_1", "git@github.com:")
    }

    /// [`Machine::prepared`], with GitHub itself in place of `~/github`, for
    /// the public tags of the actions: only for a run with `--local`.
    pub fn prepared_with_github(&self, path: &str, args: &[&str]) -> Run {
        assert!(args.contains(&"--local"), "{args:?}");
        self.prepared(path, args)
            .env("GIT_CONFIG_COUNT", "0")
            .env("GIT_ALLOW_PROTOCOL", "https")
    }

    /// Runs `program` in the project `demo`, as [`Machine::in_project`] does.
    pub fn in_demo(&self, program: &str, args: &[&str]) -> Output {
        self.in_project(Path::new(&self.demo()), program, args)
    }

    /// Runs `program` in the project at `folder`, as a contributor with
    /// every tool on `PATH` would.
    pub fn in_project(&self, folder: &Path, program: &str, args: &[&str]) -> Output {
        self.run_in(folder, &self.path(), &[], program, args)
    }

    /// Runs `program`, found on `path`, in the project at `folder`, with
    /// `env` added to what every contributor's terminal has.
    pub fn run_in(
        &self,
        folder: &Path,
        path: &str,
        env: &[(&str, &str)],
        program: &str,
        args: &[&str],
    ) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(folder)
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.home.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(download_folders())
            .envs(rustup())
            .envs(env.iter().copied())
            .output()
            .unwrap_or_else(|error| panic!("run {program}: {error}"))
    }

    /// The versions of the newest `uv` and of the newest stable Python it
    /// knows, as their own source gives them today.
    pub fn newest(&self) -> [String; 2] {
        let uv = |args: &[&str]| {
            let out = self.in_project(&self.home.join("tools"), "uv", args);
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).expect("UTF-8")
        };
        let version = uv(&["tool", "run", "uv@latest", "--version"]);
        let version = version.split(' ').nth(1).expect("a version").to_string();
        // The newest first: `cpython-3.16.0a3-macos-aarch64-none  <...>`.
        let newest = format!("uv@{version}");
        let list = uv(&["tool", "run", &newest, "python", "list", "--only-downloads"]);
        let python = list
            .lines()
            .filter_map(|line| line.strip_prefix("cpython-")?.split('-').next())
            .find(|python| python.chars().all(|c| c.is_ascii_digit() || c == '.'))
            .expect("a stable Python");
        [version, python.to_string()]
    }

    /// Creates the project `demo` and asserts that it worked.
    pub fn create_demo(&self) {
        self.create("--python");
    }

    /// Creates `demo` for the profile given and asserts that it worked.
    pub fn create(&self, profile: &str) {
        let out = self.babylon(&["init", "demo", profile, "--local"]);
        self.assert_created(&out, "demo");
    }

    /// Asserts that `out` created the project `name` and, on standard error,
    /// said only that no Git hook is active, where `lefthook` is missing.
    #[track_caller]
    pub fn assert_created(&self, out: &Outcome, name: &str) {
        let warnings = if self.home.join("tools/lefthook").exists() {
            ""
        } else {
            NO_LEFTHOOK
        };
        assert_eq!(
            (out.code, out.stderr.as_str()),
            (Some(0), warnings),
            "{out:?}"
        );
        let folder = self.home.join("Projects").join(name);
        assert_eq!(
            out.stdout,
            format!("created {name}\t{}\n", folder.display())
        );
    }

    /// Runs `init`, which creates `demo`, in a folder that holds files of the
    /// owner, and asserts that these stay, that the first commit ignores
    /// `ignored`, and that neither `just check` nor a second run leaves
    /// anything to commit.
    #[track_caller]
    pub fn starts_clean_among_the_owners_files(&self, init: &[&str], ignored: &[&str]) {
        let own = [
            (".gitignore", "/mine/\n!.env.example\n"),
            ("README.md", "Mine\n"),
            (".env.example", "KEY=\n"),
            ("notes/today.txt", "mine\n"),
        ];
        for (file, text) in own.iter().chain(&[("mine/secret.txt", "mine\n")]) {
            self.home.write(&format!("Projects/demo/{file}"), text);
        }

        self.assert_created(&self.babylon(init), "demo");

        let committed = |file: &str| self.git_says(&["show", &format!("HEAD:{file}")]);
        for (file, text) in &own[1..] {
            assert_eq!(committed(file), text.trim_end());
        }
        let mut lines = committed(".gitignore");
        lines.push('\n');
        assert_eq!(lines, self.home.read("Projects/demo/.gitignore"));
        assert!(lines.starts_with("/mine/\n"), "{lines}");
        for file in ignored.iter().chain(&["mine/secret.txt", ".env"]) {
            let out = self.in_demo("git", &["check-ignore", "--quiet", file]);
            assert!(out.status.success(), "{file} is not ignored: {lines}");
        }
        let check = self.in_demo("just", &["check"]);
        assert!(check.status.success(), "{check:?}");
        assert_eq!(self.git_says(&["status", "--porcelain"]), "");
        let before = self.files();
        let again = self.babylon(init);
        let nothing = format!("nothing to do: demo\t{}\n", self.demo());
        assert_eq!((again.code, again.stdout), (Some(0), nothing));
        assert_eq!(changes(&before, &self.files()), Vec::<String>::new());
    }

    /// Puts back the marker of an unfinished run for `profile`, as if the
    /// one that made `demo` had been stopped.
    pub fn mark_unfinished(&self, profile: &str) {
        let text = format!(
            "# `babylon init` has not finished this project: run the same command again.\n\
             profile = \"{profile}\"\n"
        );
        self.home.write(MARKER, &text);
    }

    /// [`Machine::mark_unfinished`], for a run stopped before its commit: the
    /// one in `demo` is undone, with its files kept staged.
    pub fn mark_uncommitted(&self, profile: &str) {
        self.mark_unfinished(profile);
        self.git_says(&["update-ref", "-d", "HEAD"]);
    }

    pub fn demo(&self) -> String {
        self.home.join("Projects/demo").display().to_string()
    }

    /// What git prints in the project `demo`, without the last line break.
    pub fn git_says(&self, args: &[&str]) -> String {
        self.home.git(&self.home.join("Projects/demo"), args)
    }

    /// Puts the shell script `lines` in place of `uv`, and returns a `PATH`
    /// that finds it there with the other tools behind it.
    pub fn uv_stand_in(&self, lines: &str) -> String {
        self.stand_in("stand-in/uv", lines);
        let [stand_in, tools] = ["stand-in", "tools"].map(|folder| self.home.join(folder));
        format!("{}:{}:/usr/bin:/bin", stand_in.display(), tools.display())
    }

    /// Runs the shell script `lines` in place of each command line that has
    /// `command` in it, whichever tool's, on the `PATH` returned; a `;` ends
    /// the line, for a command that is the start of another one. In `lines`
    /// `"$real" "$@"` is that command itself, and `$PPID` is who runs it.
    pub fn intercept(&self, command: &str, lines: &str) -> String {
        let tools = std::fs::read_dir(self.home.join("tools")).expect("read the tools");
        let tools = tools.map(|entry| entry.expect("read an entry").path());
        for real in tools.chain([real_program("git")]) {
            let program = real.file_name().and_then(|name| name.to_str());
            let program = program.expect("a UTF-8 name");
            self.stand_in(
                &format!("intercept/{program}"),
                &format!(
                    "real='{}'\ncase \"{program} $*;\" in\n*'{command}'*)\n{lines}\n;;\nesac\n\
                     exec \"$real\" \"$@\"",
                    real.display()
                ),
            );
        }
        format!("{}:{}", self.home.join("intercept").display(), self.path())
    }

    /// A stand-in for `uv` that fetches nothing: its newest version is
    /// 9.8.7, which knows the Pythons of [`PYTHONS`] and has nothing against
    /// any name. It runs `init` for the initializer, with its arguments in
    /// `$*`, and writes every command line to `~/uv-log`.
    pub fn fake_uv(&self, init: &str) -> String {
        self.home.write("pythons.json", PYTHONS);
        self.uv_stand_in(&format!(
            "echo \"$*\" >> \"$HOME/uv-log\"\n\
             case \"$*\" in\n\
             'tool run uv@latest --version') echo 'uv 9.8.7 (0123abc 2030-01-01)';;\n\
             'tool run uv@9.8.7 python list '*) cat \"$HOME/pythons.json\";;\n\
             'tool run uv@9.8.7 python install '*) ;;\n\
             'tool run uv@9.8.7 run '*) ;;\n\
             'tool run uv@9.8.7 pip compile '*) echo 'ruff==1.0.0';;\n\
             'tool run uv@9.8.7 init '*) {init};;\n\
             *) echo \"unexpected: $*\" >&2; exit 9;;\n\
             esac\n"
        ))
    }

    /// The names of what the project `demo` holds at its top, in order.
    pub fn demo_entries(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.demo())
            .expect("read the project's folder")
            .map(|entry| entry.expect("read an entry").file_name())
            .map(|name| name.into_string().expect("UTF-8"))
            .collect();
        names.sort();
        names
    }

    /// Asserts that `demo` holds all it is given and what its check left.
    #[track_caller]
    pub fn assert_demo_is_complete(&self) {
        assert_eq!(
            self.demo_entries(),
            [
                ".claude",
                ".codex",
                ".git",
                ".github",
                ".gitignore",
                ".pytest_cache",
                ".python-version",
                ".ruff_cache",
                ".venv",
                ".worktreeinclude",
                "AGENTS.md",
                "CLAUDE.md",
                "README.md",
                "docs",
                "justfile",
                "lefthook.yml",
                "pyproject.toml",
                "pytest.toml",
                "ruff.toml",
                "scripts",
                "src",
                "tests",
                "ty.toml",
                "uv.lock",
            ]
        );
        let manifest = self.home.read("Projects/demo/pyproject.toml");
        assert!(manifest.contains("name = \"demo\"\n"), "{manifest}");
        let code = self.home.read("Projects/demo/src/demo/__init__.py");
        assert!(code.contains("def main()"), "{code}");
    }

    /// The home's files, without the cache `uv` keeps there.
    pub fn files(&self) -> BTreeMap<PathBuf, Entry> {
        let mut files = self.home.files();
        files.retain(|path, _| !path.starts_with(".cache"));
        files
    }

    /// Asserts that `out` failed with `stderr` and that nothing has changed
    /// since `before`.
    #[track_caller]
    pub fn assert_refused(&self, before: &BTreeMap<PathBuf, Entry>, out: &Outcome, stderr: &str) {
        assert_eq!(out.stderr, stderr);
        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""));
        assert_eq!(changes(before, &self.files()), Vec::<String>::new());
    }
}

/// All that `out` said.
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

/// The marker that an unfinished run leaves in `demo`.
pub const MARKER: &str = "Projects/demo/.git/babylon-unfinished";

/// What a project's `just setup` says where `lefthook` is not installed.
pub const NO_LEFTHOOK: &str = "\
setup: warning: lefthook is not installed, so no Git hook checks a commit here.
setup: warning: Install it as https://lefthook.dev/install/ says, then run 'just setup' again.
";

/// The global Git configuration of the machine. What git tidies up after a
/// commit goes on when the commit has ended, and its lock file comes and goes
/// under a test that lists the home.
pub const IDENTITY: &str = "[user]\n\tname = Test\n\temail = test@example.com\n\
    [maintenance]\n\tauto = false\n";

/// The actions a new project's workflow uses, with tags in no order. The
/// newest major versions are v10 and v3.
const ACTIONS: [(&str, &[&str]); 2] = [
    (
        "actions/checkout",
        &[
            "v10",
            "v10.1.0",
            "v11.0.0-beta",
            "v11-rc",
            "v2",
            "v9",
            "w12",
        ],
    ),
    ("extractions/setup-just", &["v1", "v3", "v3.4.0"]),
];

/// A list as `uv python list` prints it, with the entries in no order. The
/// newest stable Python is 3.10.2.
const PYTHONS: &str = r#"[
{"version": "3.11.0rc1", "implementation": "cpython", "variant": "default", "path": null},
{"version": "3.11.0", "implementation": "cpython", "variant": "freethreaded", "path": null},
{"version": "3.9.25", "implementation": "cpython", "variant": "default", "path": null},
{"version": "3.10.2", "implementation": "cpython", "variant": "default", "path": null},
{"version": "3.10.1", "implementation": "cpython", "variant": "default", "path": null},
{"version": "7.3.0", "implementation": "pypy", "variant": "default", "path": null}
]"#;

/// The machine's own `program`: the one `scripts/nextest.sh` hands over,
/// which may leave it off `PATH`, else the one on `PATH`.
pub fn handed_over(program: &str) -> PathBuf {
    std::env::var_os(format!("BABYLON_TEST_{}", program.to_uppercase()))
        .filter(|path| !path.is_empty())
        .map_or_else(|| real_program(program), PathBuf::from)
}

/// Where `uv`, `fnm` and `pnpm` keep their downloads, with the variables that
/// say so: one place for all tests of this checkout, in its build folder. In
/// each test's own home every project would download its interpreter and the
/// development tools again.
fn download_folders() -> [(&'static str, PathBuf); 7] {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
    [
        ("UV_CACHE_DIR", folder.join("uv-cache")),
        ("UV_PYTHON_INSTALL_DIR", folder.join("uv-python")),
        // Only a lock file: nothing here is installed as a tool.
        ("UV_TOOL_DIR", folder.join("uv-tools")),
        ("FNM_DIR", folder.join("fnm")),
        ("PNPM_HOME", folder.join("pnpm")),
        ("PNPM_CONFIG_STORE_DIR", folder.join("pnpm-store")),
        ("PNPM_CONFIG_CACHE_DIR", folder.join("pnpm-cache")),
    ]
}

/// The toolchains `rustup` has on this machine, one of which builds Babylon.
/// It may install none there: a test that lacks one fails.
fn rustup() -> [(&'static str, PathBuf); 2] {
    let home = std::env::var_os("RUSTUP_HOME").expect("a test is run by rustup's cargo");
    [
        ("RUSTUP_HOME", PathBuf::from(home)),
        ("RUSTUP_AUTO_INSTALL", PathBuf::from("0")),
    ]
}

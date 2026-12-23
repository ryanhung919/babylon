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
    /// With `just` and `uv` in `~/tools`.
    pub fn new() -> Machine {
        let home = Home::new();
        let checkout = home.git_repo("babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        home.folder("Projects");
        home.symlink(&real_program("just"), "tools/just");
        home.symlink(&real_uv(), "tools/uv");
        Machine { home, checkout }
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
        let [cache, python] = uv_folders();
        self.home
            .babylon(args)
            .dev_override(&self.checkout)
            .env("PATH", path)
            .env(cache.0, cache.1)
            .env(python.0, python.1)
    }

    /// Runs `program` in the project `demo`, as [`Machine::in_project`] does.
    pub fn in_demo(&self, program: &str, args: &[&str]) -> Output {
        self.in_project(Path::new(&self.demo()), program, args)
    }

    /// Runs `program` in the project at `folder`, as a contributor with
    /// every tool on `PATH` would.
    pub fn in_project(&self, folder: &Path, program: &str, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(folder)
            .env_clear()
            .env("PATH", self.path())
            .env("HOME", self.home.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(uv_folders())
            .output()
            .unwrap_or_else(|error| panic!("run {program}: {error}"))
    }

    /// Creates the project `demo` and asserts that it worked.
    pub fn create_demo(&self) {
        let out = self.babylon(&["init", "demo", "--python", "--local"]);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
        assert_eq!(out.stdout, format!("created demo\t{}\n", self.demo()));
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
        self.home
            .write("stand-in/uv", &format!("#!/bin/sh\n{lines}"));
        self.home.set_mode("stand-in/uv", 0o755);
        let [stand_in, tools] = ["stand-in", "tools"].map(|folder| self.home.join(folder));
        format!("{}:{}:/usr/bin:/bin", stand_in.display(), tools.display())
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

    /// Asserts that `demo` holds all it is given.
    #[track_caller]
    pub fn assert_demo_is_complete(&self) {
        assert_eq!(
            self.demo_entries(),
            [
                ".git",
                ".github",
                ".gitignore",
                ".python-version",
                ".worktreeinclude",
                "AGENTS.md",
                "CLAUDE.md",
                "README.md",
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

/// The machine's own `uv`: the one `scripts/nextest.sh` hands over, which
/// leaves it off `PATH`, else the one on `PATH`.
fn real_uv() -> PathBuf {
    std::env::var_os("BABYLON_TEST_UV")
        .filter(|path| !path.is_empty())
        .map_or_else(|| real_program("uv"), PathBuf::from)
}

/// Where `uv` keeps its downloads, with the variables that say so: one place
/// for all tests of this checkout, in its build folder. In each test's own
/// home every project would download the Python interpreter and the
/// development tools again.
fn uv_folders() -> [(&'static str, PathBuf); 2] {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
    [
        ("UV_CACHE_DIR", folder.join("uv-cache")),
        ("UV_PYTHON_INSTALL_DIR", folder.join("uv-python")),
    ]
}

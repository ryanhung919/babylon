//! What a result stands for: the code, the check and the tools.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use babylon_shared::Worktree;

use crate::init::in_its_own_repository;
use crate::nonce::nonce;

/// Variables that change what common tools do.
const VARIABLES: [&str; 8] = [
    "CI",
    "NODE_ENV",
    "NODE_OPTIONS",
    "PYTEST_ADDOPTS",
    "PYTHONPATH",
    "RUSTFLAGS",
    "RUSTUP_TOOLCHAIN",
    "UV_PYTHON",
];

/// The tools a repository with a file of this name is built and tested with.
const TOOLS: [(&str, &[&str]); 5] = [
    ("Cargo.toml", &["cargo", "rustc"]),
    ("pyproject.toml", &["uv", "python3", ".venv/bin/python"]),
    ("package.json", &["node", "npm", "pnpm", "yarn", "bun"]),
    ("go.mod", &["go"]),
    ("Package.swift", &["swift"]),
];

pub struct State {
    /// The same for two states only when all of it is the same.
    pub key: String,
    /// What of the code git does not show, if anything. A result for such a
    /// state may not stand for later ones.
    pub unseen: Option<String>,
}

impl State {
    /// The state of the code in `worktree`: every file that git does not
    /// ignore, committed or not.
    pub fn of(worktree: &Worktree, check: &[String]) -> Result<State, String> {
        let index = Index::copy(worktree)?;
        // A flag that has git not look at a file would hide a change to it.
        // `ls-files -v` shows them: a small letter, or an `S`.
        let listed = index.git(&["ls-files", "-v", "-z"])?;
        let is_flagged = |entry: &str| {
            let tag = entry.chars().next();
            tag.is_some_and(|tag| tag.is_lowercase() || tag == 'S')
        };
        let mut unseen = listed
            .split('\0')
            .any(is_flagged)
            .then(|| "git is told not to look at some files".to_string());

        index.git(&["add", "--all"])?;
        let staged = index.git(&["ls-files", "--stage", "-z"])?;
        let files: Vec<_> = staged
            .split('\0')
            .filter(|entry| !entry.is_empty())
            .collect();
        if files.iter().any(|entry| entry.starts_with("160000 ")) {
            unseen = Some("what is in a repository inside this one is not looked at".to_string());
        }
        let tree = index.git(&["write-tree"])?;

        let names: Vec<_> = files
            .iter()
            .filter_map(|entry| entry.split_once('\t'))
            .filter_map(|(_, path)| Path::new(path).file_name())
            .collect();
        let mut text = format!("code {}\n", tree.trim());
        for word in check {
            text.push_str(&format!("check {word:?}\n"));
        }
        for tool in tools(&worktree.root, &names, check) {
            text.push_str(&format!("tool {tool:?}\n"));
        }
        for name in VARIABLES {
            text.push_str(&format!("variable {name} {:?}\n", std::env::var_os(name)));
        }
        let key = index.hash(&text)?;
        Ok(State { key, unseen })
    }
}

/// What each tool and the system say of their version, and which file the
/// check's program is.
fn tools(root: &Path, names: &[&OsStr], check: &[String]) -> Vec<String> {
    let mut programs = vec!["/usr/bin/uname"];
    for (file, tools) in TOOLS {
        if names.iter().any(|name| *name == file) {
            programs.extend(tools);
        }
    }
    let ask = |program: &str| {
        // A name with a slash is a path from the repository's top.
        let path = match program.contains('/') {
            true => root.join(program),
            false => PathBuf::from(program),
        };
        let flag = if program.ends_with("uname") {
            "-rm"
        } else {
            "--version"
        };
        let said = Command::new(path)
            .arg(flag)
            .current_dir(root)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());
        format!("{program} {said:?}")
    };
    // Each starts a program, some of them slow ones.
    let mut tools: Vec<_> = thread::scope(|scope| {
        let asked: Vec<_> = programs
            .iter()
            .map(|program| scope.spawn(|| ask(program)))
            .collect();
        asked
            .into_iter()
            .map(|answer| answer.join().unwrap_or_default())
            .collect()
    });
    // It is not asked for its version: a script may take that for a call.
    let found = std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|folder| folder.join(&check[0]))
        .find(|path| path.is_file());
    let file = found.map(|path| {
        let stat = path.metadata().ok();
        let stat = stat.map(|stat| (stat.len(), stat.modified().ok()));
        (path, stat)
    });
    tools.push(format!("{file:?}"));
    tools
}

/// A copy of a worktree's index, with a place of its own for new objects: the
/// repository is only read.
struct Index<'a> {
    worktree: &'a Worktree,
    folder: PathBuf,
}

impl Drop for Index<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl Index<'_> {
    fn copy(worktree: &Worktree) -> Result<Index<'_>, String> {
        let folder = std::env::temp_dir().join(format!("babylon-verify-{:016x}", nonce()));
        crate::files::create_folder(&folder.join("objects"), 0o700)?;
        let index = Index { worktree, folder };
        let from = worktree.git_dir.join("index");
        // A repository without a first file has none.
        if from.exists() {
            fs::copy(&from, index.folder.join("index"))
                .map_err(|error| format!("cannot copy {}: {error}", from.display()))?;
        }
        Ok(index)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut git = Command::new("git");
        in_its_own_repository(&mut git)
            .env("GIT_INDEX_FILE", self.folder.join("index"))
            .env("GIT_OBJECT_DIRECTORY", self.folder.join("objects"))
            .env(
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                self.worktree.common_dir.join("objects"),
            )
            // Both remember what changed instead of looking.
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.untrackedCache=false",
            ])
            .args(args)
            .current_dir(&self.worktree.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        git
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        said(self.command(args).output(), args)
    }

    /// Git's own hash of `text`.
    fn hash(&self, text: &str) -> Result<String, String> {
        let args = ["hash-object", "--stdin"];
        let hashed = self
            .command(&args)
            .stdin(Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                if let Some(mut input) = child.stdin.take() {
                    input.write_all(text.as_bytes())?;
                }
                child.wait_with_output()
            });
        Ok(said(hashed, &args)?.trim().to_string())
    }
}

fn said(output: std::io::Result<std::process::Output>, args: &[&str]) -> Result<String, String> {
    let output = output.map_err(|error| format!("cannot run `git`: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

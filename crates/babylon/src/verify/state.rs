//! What a result stands for: the code, the check, the tools and the
//! environment. Everything is read as it is on the disk, not as git would
//! store it, and nothing is written.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use xxhash_rust::xxh3::{Xxh3, xxh3_128};

use super::Check;
use crate::init::in_its_own_repository;

/// Variables of a terminal or an agent's session: they differ from one
/// session to the next and say nothing of the code. `PATH` is among them, as
/// the tools it leads to are looked at themselves.
const OF_A_SESSION: [&str; 15] = [
    "AI_AGENT",
    "COLUMNS",
    "HISTFILE",
    "LINES",
    "LaunchInstanceID",
    "OLDPWD",
    "PATH",
    "PWD",
    "SECURITYSESSIONID",
    "SHLVL",
    "TMPDIR",
    "FNM_MULTISHELL_PATH",
    "WINDOWID",
    "GIT_EDITOR",
    "COLORTERM",
];
const OF_A_SESSION_STARTS: [&str; 9] = [
    "CLAUDE", "CODEX_", "ITERM_", "ORCA_", "SSH_", "TERM", "VSCODE_", "XPC_", "_",
];

/// Each is told by the file it is: its place, size and date.
const TOOLS: [&str; 24] = [
    "bun",
    "cargo",
    "cargo-nextest",
    "cc",
    "clang",
    "deno",
    "gcc",
    "go",
    "gradle",
    "java",
    "just",
    "make",
    "mvn",
    "node",
    "npm",
    "pnpm",
    "pytest",
    "python",
    "python3",
    "ruby",
    "rustc",
    "swift",
    "uv",
    "yarn",
];

/// Programs that may only pass a call on to a version chosen elsewhere, so
/// that the file says too little. They are asked where a repository has one
/// of these files.
const ASKED: [(&str, &[&str]); 5] = [
    ("rustc", &["Cargo.toml"]),
    ("python3", &PYTHON),
    ("node", &["package.json"]),
    (
        "cc",
        &["GNUmakefile", "makefile", "Makefile", "CMakeLists.txt"],
    ),
    ("swift", &["Package.swift"]),
];
const PYTHON: [&str; 5] = [
    "pyproject.toml",
    "requirements.txt",
    "setup.cfg",
    "setup.py",
    "tox.ini",
];

/// How long a tool may take to say its version.
const ANSWER: Duration = Duration::from_secs(10);

#[derive(PartialEq)]
pub struct State {
    /// The same for two states only when all of it is the same.
    pub key: String,
    /// The files' dates, which also tell a change that was taken back.
    dates: u128,
    /// What of the code is not looked at, if anything. No result may stand
    /// for such a state.
    pub unseen: Option<String>,
}

/// One file of the code.
#[derive(Default)]
struct Seen {
    line: String,
    date: String,
    unseen: Option<String>,
}

impl State {
    /// The state of the code in the repository at `root`: every file that git
    /// does not ignore, committed or not.
    pub fn of(root: &Path, check: &Check) -> Result<State, String> {
        let names = listed(root)?;
        let names: Vec<_> = names.iter().collect();
        let parts = thread::available_parallelism().map_or(1, usize::from);
        let size = names.len().div_ceil(parts).max(1);
        let real_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let seen: Vec<Seen> = thread::scope(|scope| {
            let read: Vec<_> = names
                .chunks(size)
                .map(|names| {
                    let real_root = &real_root;
                    let each = move |name: &&OsString| see(root, real_root, name);
                    scope.spawn(move || names.iter().map(each).collect::<Vec<_>>())
                })
                .collect();
            read.into_iter()
                .flat_map(|part| part.join().unwrap_or_default())
                .collect()
        });
        if seen.len() != names.len() {
            return Err("cannot read the repository's files".to_string());
        }

        let folder = check.folder.strip_prefix(root).unwrap_or(&check.folder);
        let mut text = format!("in {folder:?}\n");
        for word in &check.words {
            text.push_str(&format!("check {word:?}\n"));
        }
        for tool in tools(root, &names, check) {
            text.push_str(&format!("tool {tool}\n"));
        }
        for (name, value) in environment() {
            text.push_str(&format!("variable {name:?} {value:?}\n"));
        }
        let mut dates = String::new();
        for file in &seen {
            text.push_str(&file.line);
            dates.push_str(&file.date);
        }
        Ok(State {
            key: format!("{:032x}", xxh3_128(text.as_bytes())),
            dates: xxh3_128(dates.as_bytes()),
            unseen: seen.into_iter().find_map(|file| file.unseen),
        })
    }
}

/// The names of the files that git does not ignore, from the repository's
/// top. A repository inside this one that is not a submodule is named with a
/// slash at the end.
fn listed(root: &Path) -> Result<BTreeSet<OsString>, String> {
    let output = in_its_own_repository(&mut Command::new("git"))
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run `git`: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot list the repository's files: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| OsString::from_vec(name.to_vec()))
        .collect())
}

fn see(root: &Path, real_root: &Path, name: &OsStr) -> Seen {
    let path = root.join(name);
    let shown = name.to_string_lossy();
    let shown = shown.trim_end_matches('/');
    let mut unseen = None;
    let mut date = String::new();
    let said = match path.symlink_metadata() {
        // Removed, or left out of a sparse checkout: as if git did not know it.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Seen::default(),
        Err(error) => {
            unseen = Some(format!("cannot read {shown}: {error}"));
            String::new()
        }
        Ok(stat) => {
            date = format!("{} {} {}\n", stat.ino(), stat.ctime(), stat.ctime_nsec());
            if stat.is_dir() {
                unseen = Some(format!("{shown} is a repository of its own"));
                "repository".to_string()
            } else {
                let link = stat.is_symlink().then(|| fs::read_link(&path));
                let leads_out = link.is_some()
                    && path
                        .canonicalize()
                        .is_ok_and(|real| !real.starts_with(real_root));
                if leads_out && path.is_dir() {
                    unseen = Some(format!("{shown} leads to a folder outside the repository"));
                }
                let is_read = stat.is_file() || leads_out && path.is_file();
                let content = match is_read.then(|| hash(&path)) {
                    None => 0,
                    Some(Ok(hash)) => hash,
                    Some(Err(error)) => {
                        unseen = Some(format!("cannot read {shown}: {error}"));
                        0
                    }
                };
                format!("{:o} {link:?} {content:032x}", stat.mode())
            }
        }
    };
    Seen {
        line: format!("file {name:?} {said}\n"),
        date,
        unseen,
    }
}

fn hash(path: &Path) -> io::Result<u128> {
    let mut file = File::open(path)?;
    let mut hash = Xxh3::new();
    let mut part = vec![0; 1 << 17];
    loop {
        match file.read(&mut part)? {
            0 => return Ok(hash.digest128()),
            length => hash.update(&part[..length]),
        }
    }
}

fn environment() -> Vec<(OsString, OsString)> {
    let mut variables: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy();
            !OF_A_SESSION.contains(&&*name)
                && !OF_A_SESSION_STARTS
                    .iter()
                    .any(|start| name.starts_with(start))
        })
        .collect();
    variables.sort();
    variables
}

fn tools(root: &Path, names: &[&OsString], check: &Check) -> Vec<String> {
    let has = |wanted: &[&str]| {
        names.iter().any(|name| {
            let name = Path::new(name).file_name();
            name.is_some_and(|name| wanted.iter().any(|one| name == *one))
        })
    };
    // Each starts a program.
    let mut said: Vec<_> = thread::scope(|scope| {
        let asked: Vec<_> = ASKED
            .iter()
            .filter(|(_, files)| has(files))
            .map(|(tool, _)| (tool, "--version"))
            .chain([(&"/usr/bin/uname", "-rm")])
            .map(|(tool, flag)| {
                scope.spawn(move || format!("{tool} {:?}", answer(tool, flag, root)))
            })
            .collect();
        asked
            .into_iter()
            .map(|answer| answer.join().unwrap_or_default())
            .collect()
    });

    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders: Vec<_> = std::env::split_paths(&path).collect();
    let found = |tool: &str| {
        let mut places = folders.iter().map(|folder| folder.join(tool));
        places.find(|place| place.is_file())
    };
    // The check's own program is not asked for its version: a script may take
    // that for a call.
    let program = check.words.first().map_or("", String::as_str);
    let mut files: Vec<_> = TOOLS
        .iter()
        .copied()
        .chain([program])
        .filter_map(found)
        .collect();
    // A Python project's own interpreter.
    files.extend(
        names
            .iter()
            .map(|name| root.join(name))
            .filter(|path| {
                PYTHON
                    .iter()
                    .any(|one| path.file_name() == Some(one.as_ref()))
            })
            .map(|path| path.with_file_name(".venv/bin/python"))
            .collect::<BTreeSet<_>>(),
    );
    said.extend(files.into_iter().map(|file| {
        let real = file.canonicalize().ok();
        let stat = real.as_ref().and_then(|real| real.metadata().ok());
        let stat = stat.map(|stat| (stat.len(), stat.mtime(), stat.mtime_nsec()));
        // A shell may reach the same file by a folder of its session.
        format!("{:?} {real:?} {stat:?}", file.file_name())
    }));
    said
}

/// What `tool` prints for `flag`, if it does so in time.
fn answer(tool: &str, flag: &str, folder: &Path) -> Option<String> {
    let mut child = Command::new(tool)
        .arg(flag)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > ANSWER {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(5));
    }
    // A version is short, so it never waited for this to read it.
    let mut said = Vec::new();
    child.stdout?.take(1 << 14).read_to_end(&mut said).ok()?;
    Some(OsStr::from_bytes(&said).to_string_lossy().into_owned())
}

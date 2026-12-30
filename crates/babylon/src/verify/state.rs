//! What a result stands for: the code, the check, the tools and the
//! environment. Everything is read as it is on the disk, not as git would
//! store it, and nothing is written.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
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
const ASKED: [(&str, &[&str]); 7] = [
    ("rustc", &["Cargo.toml"]),
    ("python3", &PYTHON),
    ("node", &["package.json"]),
    (
        "cc",
        &["GNUmakefile", "makefile", "Makefile", "CMakeLists.txt"],
    ),
    ("swift", &["Package.swift"]),
    ("java", &["pom.xml", "build.gradle", "build.gradle.kts"]),
    ("ruby", &["Gemfile"]),
];
/// Files that choose a version for their folder and those below it.
const CHOOSES: [&str; 7] = [
    "rust-toolchain",
    "rust-toolchain.toml",
    ".python-version",
    ".node-version",
    ".nvmrc",
    ".ruby-version",
    ".tool-versions",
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
        let listed = listed(root)?;
        let files: Vec<_> = listed.iter().collect();
        let names: Vec<_> = listed.keys().collect();
        let parts = thread::available_parallelism().map_or(1, usize::from);
        let size = files.len().div_ceil(parts).max(1);
        let real_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let seen: Vec<Seen> = thread::scope(|scope| {
            let read: Vec<_> = files
                .chunks(size)
                .map(|files| {
                    let real_root = &real_root;
                    let each = move |(name, is_tracked): &(&OsString, &bool)| {
                        see(root, real_root, name, **is_tracked)
                    };
                    scope.spawn(move || files.iter().map(each).collect::<Vec<_>>())
                })
                .collect();
            read.into_iter()
                .flat_map(|part| part.join().unwrap_or_default())
                .collect()
        });
        if seen.len() != files.len() {
            return Err("cannot read the repository's files".to_string());
        }

        let folder = check.folder.strip_prefix(root).unwrap_or(&check.folder);
        let mut text = format!("in {folder:?}\n");
        for word in &check.words {
            text.push_str(&format!("check {word:?}\n"));
        }
        let (tools, silent) = tools(root, &real_root, &names, check);
        for tool in tools {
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
            unseen: seen.into_iter().find_map(|file| file.unseen).or(silent),
        })
    }
}

/// The names of the files that git does not ignore, from the repository's
/// top, and whether git tracks each: a check may look at those alone. A
/// repository inside this one that is not a submodule is named with a
/// slash at the end.
fn listed(root: &Path) -> Result<BTreeMap<OsString, bool>, String> {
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
            "-t",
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
        // `H price`, or `? price` for one that is not tracked.
        .filter_map(|file| Some((file.first()?, file.get(2..)?)))
        .map(|(tag, name)| (OsString::from_vec(name.to_vec()), *tag != b'?'))
        .collect())
}

fn see(root: &Path, real_root: &Path, name: &OsStr, is_tracked: bool) -> Seen {
    let path = root.join(name);
    let shown = name.to_string_lossy();
    let shown = shown.trim_end_matches('/');
    let mut unseen = None;
    let mut date = String::new();
    let said = match path.symlink_metadata() {
        // Removed, or left out of a sparse checkout.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            "gone".to_string()
        }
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
                if leads_out && let Ok(stat) = path.metadata() {
                    date.push_str(&format!("{} {}\n", stat.ctime(), stat.ctime_nsec()));
                }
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
        line: format!("file {name:?} {is_tracked} {said}\n"),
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

/// What the tools are, and which of them did not say, if any.
fn tools(
    root: &Path,
    real_root: &Path,
    names: &[&OsString],
    check: &Check,
) -> (Vec<String>, Option<String>) {
    let has = |wanted: &[&str]| {
        names.iter().any(|name| {
            let name = Path::new(name).file_name();
            name.is_some_and(|name| wanted.iter().any(|one| name == *one))
        })
    };
    // A version may be chosen for one folder.
    let mut asked_in = BTreeSet::from([root.to_path_buf(), check.folder.clone()]);
    asked_in.extend(
        names
            .iter()
            .map(|name| root.join(name))
            .filter(|path| {
                CHOOSES
                    .iter()
                    .any(|one| path.file_name() == Some(one.as_ref()))
            })
            .filter_map(|path| Some(path.parent()?.to_path_buf()))
            .filter(|folder| folder.is_dir()),
    );
    // Each starts a program, one at a time for each tool.
    let answers: Vec<_> = thread::scope(|scope| {
        let asked: Vec<_> = ASKED
            .iter()
            .filter(|(_, files)| has(files))
            .map(|(tool, _)| (tool, "--version"))
            .chain([(&"/usr/bin/uname", "-rm")])
            .map(|(tool, flag)| {
                let folders = &asked_in;
                scope.spawn(move || {
                    let each = |folder: &PathBuf| {
                        let below = folder.strip_prefix(root).unwrap_or(folder);
                        answer(tool, flag, folder).map(|said| format!("{tool} {below:?} {said:?}"))
                    };
                    folders.iter().map(each).collect::<Vec<_>>()
                })
            })
            .collect();
        asked
            .into_iter()
            .flat_map(|answers| answers.join().unwrap_or_default())
            .collect()
    });
    let mut said = Vec::new();
    let mut silent = None;
    for answer in answers {
        match answer {
            Ok(answer) => said.push(answer),
            Err(problem) => silent = Some(problem),
        }
    }

    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders: Vec<_> = std::env::split_paths(&path).collect();
    let found = |tool: &str| {
        let mut places = folders.iter().map(|folder| folder.join(tool));
        places.find(|place| place.is_file())
    };
    // The check's own program is not asked for its version: a script may take
    // that for a call.
    let program = check.words.first().map_or("", String::as_str);
    let program = match program.contains('/') {
        true => Some(check.folder.join(program)),
        false => found(program),
    };
    // One that is part of the code has been read, and its place and date
    // differ in another worktree.
    let program = program.filter(|program| {
        let real = program.canonicalize().unwrap_or_default();
        let name = real.strip_prefix(real_root).ok();
        !name.is_some_and(|name| names.iter().any(|one| *one == name.as_os_str()))
    });
    let mut files: Vec<_> = TOOLS
        .iter()
        .filter_map(|tool| found(tool))
        .chain(program)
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
    (said, silent)
}

/// What `tool` prints for `flag` in `folder`: nothing if there is no such
/// tool, and an error if it takes too long.
fn answer(tool: &str, flag: &str, folder: &Path) -> Result<Option<String>, String> {
    let child = Command::new(tool)
        .arg(flag)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return Ok(None);
    };
    let started = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if started.elapsed() > ANSWER {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{tool} did not say its version"));
        }
        thread::sleep(Duration::from_millis(5));
    }
    // A version is short, so it never waited for this to read it.
    let mut said = Vec::new();
    if let Some(printed) = child.stdout {
        let _ = printed.take(1 << 14).read_to_end(&mut said);
    }
    Ok(Some(
        OsStr::from_bytes(&said).to_string_lossy().into_owned(),
    ))
}

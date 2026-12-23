//! The process-boundary test harness every Babylon test uses.
//!
//! A test builds a [`Home`]: a temporary home directory it fills with a
//! projects root, git repositories, worktrees, a registry, an install record
//! and a Claude settings file. It then runs the built `babylon` binary with
//! that directory as `HOME` and checks only what the binary prints, how it
//! exits and which files it leaves behind. Nothing here reaches inside the
//! binary, so its internals can change freely.
//!
//! Each file in `tests/` is compiled as its own program and includes this
//! module with `mod support;`. A program that uses only some helpers would
//! warn about the rest, hence the `allow` below.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub mod fixture;
mod fresh;
mod git;
pub mod mode;

/// The registry's path inside a Babylon checkout.
pub const REGISTRY: &str = "config/projects.toml";

/// The install record's path inside the home directory.
pub const INSTALL_RECORD: &str = ".local/state/babylon/install.toml";

/// The environment variable that names a development checkout when there is
/// no install record.
pub const DEV_OVERRIDE: &str = "BABYLON_ROOT";

/// The variable a test build of `babylon` reads Claude Code's managed
/// settings folder from, and where every run here points it: a folder in
/// the home directory, so no test reads the machine's managed settings.
const CLAUDE_MANAGED_FOLDER_VARIABLE: &str = "BABYLON_TEST_CLAUDE_MANAGED_FOLDER";
pub const CLAUDE_MANAGED_FOLDER: &str = "Library/Application Support/ClaudeCode";

/// The variable a test build of `babylon` reads Codex's system
/// configuration folder from (`/etc/codex` on the machine), and where every
/// run here points it: a folder in the home directory.
const CODEX_SYSTEM_FOLDER_VARIABLE: &str = "BABYLON_TEST_CODEX_SYSTEM_FOLDER";
pub const CODEX_SYSTEM_FOLDER: &str = "etc/codex";

/// The release [`Home::installed_release`] installs the binary under test
/// as, and the installation identity it records: that release, a dot and a
/// nonce of sixteen hexadecimal digits. Both written by hand.
pub const RELEASE: &str = "0.1.0-00000000000000ab";
pub const INSTALLATION: &str = "0.1.0-00000000000000ab.00000000000000a1";

/// User-level Claude Code settings holding exactly Babylon's managed hook
/// entries, as the spec's hook table asks for them, and an `attribution` of
/// the owner's that adds none. Written by hand.
pub const MANAGED_HOOKS: &str = r#"{
  "attribution": { "commit": "", "pr": "" },
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "*",
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5, "onFailure": "block" }
        ]
      }
    ],
    "SessionStart": [
      {
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5 }
        ]
      }
    ],
    "SessionEnd": [
      {
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5 }
        ]
      }
    ],
    "PostToolBatch": [
      {
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5 }
        ]
      }
    ],
    "Stop": [
      {
        "hooks": [
          { "type": "command", "command": "~/.local/bin/babylon hook claude", "timeout": 5 }
        ]
      }
    ]
  }
}
"#;

/// Babylon's `statusLine` setting as install writes it into the
/// user-level Claude Code settings, written by hand.
pub const MANAGED_STATUSLINE: &str =
    r#"{ "type": "command", "command": "~/.local/bin/statusline claude", "refreshInterval": 60 }"#;

/// User-level Claude Code settings as install leaves them: [`MANAGED_HOOKS`]
/// and [`MANAGED_STATUSLINE`].
pub fn managed_settings() -> String {
    let mut settings: serde_json::Value = serde_json::from_str(MANAGED_HOOKS).expect("JSON");
    settings["statusLine"] = serde_json::from_str(MANAGED_STATUSLINE).expect("JSON");
    serde_json::to_string_pretty(&settings).expect("JSON") + "\n"
}

/// The label of the upkeep job of `home`, worked out here by the rule and
/// not by Babylon: the prefix, then the home's path with each `/` as a `.`,
/// letters, digits, `_` and `-` as themselves, and any other byte as `%`
/// and two hexadecimal digits.
pub fn upkeep_label(home: &Path) -> String {
    let mut label = String::from("dev.babylon.upkeep");
    for byte in home.as_os_str().as_bytes() {
        if *byte == b'/' {
            label.push('.');
        } else if byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-' {
            label.push(char::from(*byte));
        } else {
            label.push_str(&format!("%{byte:02X}"));
        }
    }
    label
}

/// The upkeep job file of `home`, as a path inside it.
pub fn upkeep_job_file(home: &Path) -> String {
    format!("Library/LaunchAgents/{}.plist", upkeep_label(home))
}

/// The upkeep job file `babylon install` writes for `home` and `checkout`,
/// written out by hand. Both paths must hold nothing XML would escape. It
/// watches `~/.local/bin`, where Babylon's and Claude Code's symlinks
/// change on an update, the folder of Codex's `current` symlink, and the
/// checkout's `HEAD` log.
pub fn upkeep_job_text(home: &Path, checkout: &Path) -> String {
    let home_text = home.to_str().expect("UTF-8");
    let checkout_text = checkout.to_str().expect("UTF-8");
    assert!(
        !format!("{home_text}{checkout_text}").contains(['&', '<', '>']),
        "a path XML would escape"
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Babylon's upkeep job (ADR 0019). `babylon install` writes this file: do not edit it. -->
<plist version="1.0">
<dict>
	<key>EnvironmentVariables</key>
	<dict>
		<key>HOME</key>
		<string>{home_text}</string>
	</dict>
	<key>Label</key>
	<string>{label}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{home_text}/.local/bin/babylon</string>
		<string>upkeep</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>StandardErrorPath</key>
	<string>{home_text}/.local/state/babylon/upkeep/job.log</string>
	<key>StandardOutPath</key>
	<string>{home_text}/.local/state/babylon/upkeep/job.log</string>
	<key>StartInterval</key>
	<integer>21600</integer>
	<key>WatchPaths</key>
	<array>
		<string>{home_text}/.local/bin</string>
		<string>{home_text}/.codex/packages/standalone</string>
		<string>{checkout_text}/.git/logs/HEAD</string>
	</array>
</dict>
</plist>
"#,
        label = upkeep_label(home),
    )
}

/// The end of the session-start notice when Babylon is broken and no
/// previous release is kept. Written by hand.
pub const BROKEN_UNINSTALL: &str = "Babylon's hooks will block every tool call, in every \
     directory, until it is repaired, and the agent cannot repair it. The owner must run \
     `~/.local/bin/babylon uninstall` from a terminal outside the agent.";

/// The same, when `~/.local/bin/babylon-previous` leads to a complete
/// release.
pub const BROKEN_ROLLBACK: &str = "Babylon's hooks will block every tool call, in every \
     directory, until it is repaired, and the agent cannot repair it. The owner must run \
     `~/.local/bin/babylon-previous rollback` from a terminal outside the agent.";

/// Asserts `out` is the session-start notice of a broken Babylon: exit 0,
/// nothing on standard error, one JSON line whose context starts with
/// `Babylon is broken: ` and ends with `ending`, and never sends the agent to
/// `doctor`, whose tools are blocked. Returns the context.
#[track_caller]
pub fn assert_broken_notice(out: &Outcome, ending: &str) -> String {
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(out.stdout.lines().count(), 1, "{out:?}");
    let notice: serde_json::Value = serde_json::from_str(&out.stdout).expect("one JSON line");
    assert_eq!(
        notice["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    let context = notice["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext")
        .to_string();
    assert!(
        context.starts_with("Babylon is broken: ") && context.ends_with(ending),
        "{context}"
    );
    assert!(!context.contains("doctor"), "{context}");
    context
}

/// `text` with the nonce of the one installation identity in it replaced
/// by `<nonce>`, so that an install record or a snapshot can be compared
/// with text written by hand. The nonce differs from run to run; this
/// checks only its shape: a dot, then sixteen hexadecimal digits, at the
/// end of the identity.
#[track_caller]
pub fn without_nonce(text: &str) -> String {
    let (nonce, at) = nonce_in(text);
    format!("{}<nonce>{}", &text[..at], &text[at + nonce.len()..])
}

/// The nonce of the one installation identity in `text`.
#[track_caller]
pub fn nonce_of(text: &str) -> String {
    nonce_in(text).0
}

#[track_caller]
fn nonce_in(text: &str) -> (String, usize) {
    let found: Vec<(String, usize)> = text
        .match_indices('.')
        .filter_map(|(dot, _)| {
            let nonce = text.get(dot + 1..dot + 17)?;
            let ends = matches!(text[dot + 17..].chars().next(), Some('"' | '\n'));
            let hex = nonce
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
            (hex && ends).then(|| (nonce.to_string(), dot + 1))
        })
        .collect();
    assert_eq!(
        found.len(),
        1,
        "not exactly one installation identity in {text:?}"
    );
    found[0].clone()
}

/// The managers `babylon why` says a greenfield directory declares when it
/// holds no evidence of any: Babylon's defaults, one line each.
pub fn default_managers(greenfield: &str) -> [String; 3] {
    ["javascript: pnpm", "python: uv", "task runner: just"].map(|declared| {
        format!("{declared} (Babylon's default in the greenfield directory {greenfield})")
    })
}

/// The lines `babylon why` prints for the greenfield directory `path`, which
/// holds no evidence of any package manager.
pub fn greenfield_lines(path: &str) -> String {
    let [javascript, python, task_runner] = default_managers(path);
    format!(
        "greenfield directory: {path}\npackage managers:\n  {javascript}\n  {python}\n  \
         {task_runner}\n"
    )
}

/// The lines `babylon why` prints for the package managers of the project
/// `id`, which has a `package.json` and no evidence of any.
pub fn project_default_lines(id: &str) -> String {
    format!("package managers:\n  javascript: pnpm (Babylon's default in project `{id}`)\n")
}

/// The program `name` as the test's own `PATH` finds it.
pub fn real_program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    std::env::split_paths(&path)
        .map(|folder| folder.join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{name} is not on the test's PATH: run `just setup`"))
}

/// A temporary home directory, deleted when the test ends.
pub struct Home {
    root: PathBuf,
}

impl Home {
    /// Creates an empty temporary home directory.
    pub fn new() -> Home {
        // Every path a test writes in an expectation is the real one: the
        // folder's path has its symlinks resolved.
        Home {
            root: fresh::folder("babylon-test"),
        }
    }

    /// The home directory itself.
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// A path inside the home directory, such as `Projects/nodal`.
    pub fn join(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Creates a folder (and its parents) that is not a git repository.
    pub fn folder(&self, relative: &str) -> PathBuf {
        let path = self.join(relative);
        fs::create_dir_all(&path).expect("create folder");
        path
    }

    /// Writes a file (creating its folders) and returns its path.
    pub fn write(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.join(relative);
        write_file(&path, contents);
        path
    }

    /// Creates a git repository with `git init` and returns its path.
    pub fn git_repo(&self, relative: &str) -> PathBuf {
        let path = self.folder(relative);
        self.git(&path, ["init", "--quiet", "--initial-branch=main"]);
        path
    }

    /// Makes `folder` a git repository that holds `files`, as
    /// [`Home::furnish`] writes them.
    pub fn project(&self, folder: &str, files: &[&str]) {
        self.git_repo(folder);
        self.furnish(folder, files);
    }

    /// Writes `files` in `folder`, each empty but for a manifest.
    pub fn furnish(&self, folder: &str, files: &[&str]) {
        for file in files {
            let text = match file.rsplit('/').next() {
                Some("package.json") => "{}\n",
                Some("pyproject.toml") => "[project]\nname = \"a\"\n",
                Some("Cargo.toml") => "[package]\nname = \"a\"\n",
                _ => "",
            };
            self.write(&format!("{folder}/{file}"), text);
        }
    }

    /// Adds a linked worktree of `repo` at `relative`, the way
    /// `git worktree add` does, and returns its path.
    pub fn worktree(&self, repo: &Path, relative: &str) -> PathBuf {
        self.add_worktree(repo, relative, &[])
    }

    /// Like [`Home::worktree`], but git records the links between the
    /// worktree and the repository as relative paths.
    pub fn relative_worktree(&self, repo: &Path, relative: &str) -> PathBuf {
        self.add_worktree(repo, relative, &["--relative-paths"])
    }

    fn add_worktree(&self, repo: &Path, relative: &str, options: &[&str]) -> PathBuf {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create the worktree's parent");
        }
        // A worktree needs a commit to check out.
        self.git(
            repo,
            [
                "-c",
                "user.name=Babylon Test",
                "-c",
                "user.email=test@babylon.invalid",
                "commit",
                "--quiet",
                "--allow-empty",
                "--message=initial",
            ],
        );
        let target = path.to_str().expect("UTF-8 worktree path");
        let mut args = vec!["worktree", "add", "--quiet", "--detach"];
        args.extend_from_slice(options);
        args.push(target);
        self.git(repo, args);
        path
    }

    /// Creates a symlink at `relative` pointing to `target` and returns its
    /// path.
    pub fn symlink(&self, target: &Path, relative: &str) -> PathBuf {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create the symlink's folder");
        }
        std::os::unix::fs::symlink(target, &path).expect("create symlink");
        path
    }

    /// Creates a named pipe (FIFO) at `relative` and returns its path.
    /// Opening one for reading waits until something writes to it, so a
    /// test that makes one must not call [`Home::files`].
    pub fn fifo(&self, relative: &str) -> PathBuf {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create the FIFO's folder");
        }
        let status = Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo runs");
        assert!(status.success(), "mkfifo failed");
        path
    }

    /// Adds the repository at `source` to `repo` as a submodule at
    /// `relative` (inside `repo`), the way `git submodule add` does, and
    /// returns the submodule's path.
    pub fn submodule(&self, repo: &Path, source: &Path, relative: &str) -> PathBuf {
        // A submodule needs a commit to check out.
        self.git(
            source,
            [
                "-c",
                "user.name=Babylon Test",
                "-c",
                "user.email=test@babylon.invalid",
                "commit",
                "--quiet",
                "--allow-empty",
                "--message=initial",
            ],
        );
        let source = source.to_str().expect("UTF-8 source path");
        // Git refuses local file URLs for submodules unless allowed.
        self.git(
            repo,
            [
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "--quiet",
                source,
                relative,
            ],
        );
        repo.join(relative)
    }

    /// Writes the registry into the Babylon checkout at `checkout`.
    pub fn registry(&self, checkout: &Path, contents: &str) -> PathBuf {
        let path = checkout.join(REGISTRY);
        write_file(&path, contents);
        path
    }

    /// Writes an install record naming `checkout` as the canonical checkout,
    /// as `babylon install` will.
    pub fn install_record(&self, checkout: &Path) -> PathBuf {
        let record = format!(
            "checkout = \"{}\"\ninstallation_id = \"test-installation\"\nversion = \"0.1.0\"\n",
            checkout.display()
        );
        self.write(INSTALL_RECORD, &record)
    }

    /// Makes this home one where the binary under test is the installed
    /// release [`RELEASE`]: a copy of it stands in that release's folder,
    /// and the install record names `checkout` and the identity
    /// [`INSTALLATION`]. Run that copy with [`Home::installed_babylon`]. A
    /// program trusts the recorded identity only when it runs from the
    /// release the identity names, so tests of state tagged with it (the
    /// registry snapshot) need this and not [`Home::install_record`].
    pub fn installed_release(&self, checkout: &Path) -> PathBuf {
        let folder = self.folder(&format!(".local/share/babylon/releases/{RELEASE}"));
        place_binary_under_test(&folder.join("babylon"));
        let record = format!(
            "checkout = \"{}\"\ninstallation_id = \"{INSTALLATION}\"\nversion = \"0.1.0\"\n",
            checkout.display()
        );
        self.write(INSTALL_RECORD, &record)
    }

    /// Makes this home one where Babylon is installed and healthy, as far as
    /// the session-start checks see: [`Home::installed_release`], plus the
    /// release's `statusline`, the stable symlinks `~/.local/bin/babylon`
    /// and `~/.local/bin/statusline` leading into it, user-level Claude
    /// settings as install leaves them ([`managed_settings`]), and the
    /// upkeep job file install writes for this home and `checkout`.
    pub fn healthy_install(&self, checkout: &Path) -> PathBuf {
        let record = self.installed_release(checkout);
        let release = format!(".local/share/babylon/releases/{RELEASE}");
        self.write(&format!("{release}/statusline"), "statusline\n");
        self.symlink(
            &self.join(&format!("{release}/babylon")),
            ".local/bin/babylon",
        );
        self.symlink(
            &self.join(&format!("{release}/statusline")),
            ".local/bin/statusline",
        );
        self.claude_settings(&managed_settings());
        self.write(
            &upkeep_job_file(&self.root),
            &upkeep_job_text(&self.root, checkout),
        );
        record
    }

    /// Prepares a run of the copy [`Home::installed_release`] put in the
    /// release folder, as [`Home::babylon`] does for the binary itself.
    pub fn installed_babylon<I, S>(&self, args: I) -> Run
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let binary = self.join(&format!(".local/share/babylon/releases/{RELEASE}/babylon"));
        self.run(&binary, args)
    }

    /// Writes the user-level Claude Code settings file.
    pub fn claude_settings(&self, json: &str) -> PathBuf {
        self.write(".claude/settings.json", json)
    }

    /// Writes a managed Claude Code settings file, in the folder a test
    /// build reads instead of the machine's ([`CLAUDE_MANAGED_FOLDER`]).
    pub fn claude_managed_settings(&self, json: &str) -> PathBuf {
        self.write(
            &format!("{CLAUDE_MANAGED_FOLDER}/managed-settings.json"),
            json,
        )
    }

    /// Writes Codex's system configuration, in the folder a test build
    /// reads instead of the machine's ([`CODEX_SYSTEM_FOLDER`]).
    pub fn codex_system_config(&self, toml: &str) -> PathBuf {
        self.write(&format!("{CODEX_SYSTEM_FOLDER}/config.toml"), toml)
    }

    /// The variables that point a test build at folders in this home in
    /// place of the machine's own system folders.
    fn system_folders(&self) -> [(&'static str, PathBuf); 2] {
        [
            (
                CLAUDE_MANAGED_FOLDER_VARIABLE,
                self.join(CLAUDE_MANAGED_FOLDER),
            ),
            (CODEX_SYSTEM_FOLDER_VARIABLE, self.join(CODEX_SYSTEM_FOLDER)),
        ]
    }

    /// Prepares a run of the built `babylon` binary with this home.
    pub fn babylon<I, S>(&self, args: I) -> Run
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.run(Path::new(env!("CARGO_BIN_EXE_babylon")), args)
    }

    /// Prepares a run in which a shell first runs `script` and then turns
    /// into the `babylon` binary. `exec` replaces the shell's program but
    /// keeps its process ID, so `$$` in `script` is the ID babylon will run
    /// under. The environment is as empty as [`Home::babylon`] makes it, so
    /// `script` can use only what the shell has built in, such as `printf`.
    pub fn babylon_after<I, S>(&self, script: &str, args: I) -> Run
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::new("/bin/sh");
        // After `-c <script>`, the next argument becomes `$0` and the rest
        // become `"$@"`.
        command
            .env_clear()
            .env("HOME", &self.root)
            .envs(self.system_folders())
            .current_dir(&self.root)
            .arg("-c")
            .arg(format!("{script}\nexec \"$0\" \"$@\""))
            .arg(env!("CARGO_BIN_EXE_babylon"))
            .args(args);
        Run::new(command)
    }

    /// Everything under the home directory, keyed by path relative to the
    /// home: every file with its contents and mode, every symlink with its
    /// target, every folder. Each entry also carries a [`Stamp`], so two
    /// snapshots are equal only when nothing was written in between, not
    /// even the same bytes again. Use [`changes`] to list what differs.
    pub fn files(&self) -> BTreeMap<PathBuf, Entry> {
        let mut files = BTreeMap::new();
        collect_files(&self.root, &self.root, &mut files);
        files
    }

    /// Reads a file in the home as text.
    pub fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.join(relative)).expect("read file")
    }

    /// The permission bits of a file or folder in the home, such as
    /// `0o644`. A symlink is followed.
    pub fn mode(&self, relative: &str) -> u32 {
        let metadata = fs::metadata(self.join(relative)).expect("file metadata");
        metadata.permissions().mode() & 0o7777
    }

    /// Sets the permission bits of a file or folder in the home.
    pub fn set_mode(&self, relative: &str, mode: u32) {
        fs::set_permissions(self.join(relative), fs::Permissions::from_mode(mode))
            .expect("set permissions");
    }

    /// Puts a build of Babylon into the checkout at `checkout`, where
    /// `cargo build --release` leaves one: `target/release/babylon` is a
    /// copy of the binary under test, and `target/release/statusline` is
    /// [`statusline_stand_in`] of `statusline`, a stand-in that passes
    /// install's self-test. Returns the path of the `babylon`
    /// copy, to run with [`Home::run`]. `babylon install` installs the
    /// build it is run from, so tests of it run this copy. A copy already
    /// there is replaced by a new file, never written over: see
    /// [`place_binary_under_test`].
    pub fn release_build(&self, checkout: &Path, statusline: &str) -> PathBuf {
        let folder = checkout.join("target/release");
        fs::create_dir_all(&folder).expect("create the build folder");
        let babylon = folder.join("babylon");
        place_binary_under_test(&babylon);
        let stand_in = folder.join("statusline");
        fs::write(&stand_in, statusline_stand_in(statusline))
            .expect("write the statusline stand-in");
        fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755))
            .expect("make the stand-in executable");
        babylon
    }

    /// Prepares a run of the program at `binary` with this home, as
    /// [`Home::babylon`] does for the binary under test.
    pub fn run<I, S>(&self, binary: &Path, args: I) -> Run
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::new(binary);
        // Start from an empty environment so nothing from the machine
        // running the tests (a real BABYLON_ROOT, say) leaks in.
        command
            .env_clear()
            .env("HOME", &self.root)
            .envs(self.system_folders())
            .current_dir(&self.root)
            .args(args);
        Run::new(command)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Puts a copy of the binary under test at `path`, replacing whatever is
/// there in one step.
///
/// The copy is written under a temporary name and renamed into place. It
/// must not be written over a file at `path`: when that file is a program
/// that has already run, macOS remembers its code signature, finds the
/// changed bytes do not match and kills the next run of it with a signal.
/// A rename gives the path a new file, which the system checks afresh.
/// A stand-in `statusline` that answers install's self-test as the real
/// one does, written by hand, with `text` added as comment lines: each text
/// makes another file, and so another release.
pub fn statusline_stand_in(text: &str) -> String {
    let stand_in = include_str!("../fixtures/statusline-stand-in.sh");
    let comments: String = text.lines().map(|line| format!("# {line}\n")).collect();
    format!("{stand_in}{comments}")
}

fn place_binary_under_test(path: &Path) {
    // Unique among the threads of this process and among test processes.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let temporary = path.with_file_name(format!(
        ".babylon-under-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::copy(env!("CARGO_BIN_EXE_babylon"), &temporary).expect("copy the babylon binary");
    fs::rename(&temporary, path).expect("move the babylon binary into place");
}

/// One prepared run of the binary. Add arguments or environment, then call
/// [`Run::run`].
pub struct Run {
    command: Command,
    /// What to send on standard input, or `None` for an empty one.
    stdin: Option<Vec<u8>>,
    /// Whether standard input stays open, with nothing sent, for as long as
    /// the binary runs.
    stdin_left_open: bool,
}

impl Run {
    fn new(mut command: Command) -> Run {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        Run {
            command,
            stdin: None,
            stdin_left_open: false,
        }
    }

    /// Names a development checkout through the development override.
    pub fn dev_override(mut self, checkout: &Path) -> Run {
        self.command.env(DEV_OVERRIDE, checkout);
        self
    }

    /// Runs the binary from `dir` instead of the home directory.
    pub fn current_dir(mut self, dir: &Path) -> Run {
        self.command.current_dir(dir);
        self
    }

    /// Sets one more environment variable.
    pub fn env(mut self, key: &str, value: impl AsRef<OsStr>) -> Run {
        self.command.env(key, value);
        self
    }

    /// Sends `payload` on standard input, as Claude Code sends a hook its
    /// payload, then closes it.
    pub fn stdin(mut self, payload: impl Into<Vec<u8>>) -> Run {
        self.stdin = Some(payload.into());
        self
    }

    /// Leaves standard input open with nothing on it, as a terminal nobody
    /// types at would be. A command that tried to prompt would wait for
    /// ever, so pair this with [`Run::run_within`].
    pub fn stdin_left_open(mut self) -> Run {
        self.stdin_left_open = true;
        self
    }

    /// Sends standard output to `to`, and leaves [`Outcome::stdout`] empty.
    pub fn stdout(mut self, to: impl Into<Stdio>) -> Run {
        self.command.stdout(to);
        self
    }

    /// Sends standard error to `to`, and leaves [`Outcome::stderr`] empty.
    pub fn stderr(mut self, to: impl Into<Stdio>) -> Run {
        self.command.stderr(to);
        self
    }

    /// Starts the binary and returns it running, for a test that kills it or
    /// looks at it on the way. Its payload may still be on its way.
    pub fn spawn(self) -> Child {
        self.start().0
    }

    /// Runs the binary to completion. Without [`Run::stdin`], standard input
    /// is empty, so a command that tried to prompt would read end-of-file
    /// instead of waiting.
    pub fn run(self) -> Outcome {
        let (child, writer) = self.start();
        let output = child.wait_with_output().expect("collect babylon's output");
        finish_writing(writer);
        Outcome::from(output)
    }

    /// Like [`Run::run`], but fails the test if the binary has not finished
    /// within `deadline`, killing it, so that a hang shows up as a failure
    /// instead of stopping the whole test run.
    pub fn run_within(self, deadline: Duration) -> Outcome {
        let (mut child, writer) = self.start();
        let started = Instant::now();
        // `try_wait` returns `Some` once the process has exited.
        while child.try_wait().expect("check on babylon").is_none() {
            if started.elapsed() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("babylon did not finish within {deadline:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let output = child.wait_with_output().expect("collect babylon's output");
        finish_writing(writer);
        Outcome::from(output)
    }

    /// Starts the binary. A payload for standard
    /// input is written from a separate thread: a large one fills the pipe,
    /// and the write then waits for the binary to read, which it may never
    /// do. The thread closes standard input when it is done.
    fn start(mut self) -> (Child, Option<JoinHandle<()>>) {
        let stdin = if self.stdin.is_some() || self.stdin_left_open {
            Stdio::piped()
        } else {
            Stdio::null()
        };
        let mut child = self.command.stdin(stdin).spawn().expect("babylon runs");
        if self.stdin_left_open {
            // Forgetting the pipe's writing end, instead of dropping it,
            // never closes it: the binary's standard input stays open until
            // this test's process ends.
            std::mem::forget(child.stdin.take());
            return (child, None);
        }
        let writer = self.stdin.map(|payload| {
            let mut pipe = child.stdin.take().expect("standard input is piped");
            std::thread::spawn(move || {
                // The binary may exit without reading everything; the write
                // then fails, which is not the test's concern.
                let _ = pipe.write_all(&payload);
            })
        });
        (child, writer)
    }
}

/// Waits for the thread writing standard input, if there is one.
fn finish_writing(writer: Option<JoinHandle<()>>) {
    if let Some(writer) = writer {
        writer.join().expect("the standard input writer finishes");
    }
}

impl From<Output> for Outcome {
    fn from(output: Output) -> Outcome {
        Outcome {
            code: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("UTF-8 stdout"),
            stderr: String::from_utf8(output.stderr).expect("UTF-8 stderr"),
        }
    }
}

/// What a run of the binary produced.
#[derive(Debug)]
pub struct Outcome {
    /// The exit status, or `None` if a signal killed the process.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The line every session start gives before the project index: the command
/// that creates a project. Written by hand.
pub const CREATE_LINE: &str = "To create a project, run `~/.local/bin/babylon init <name> \
    --python|--typescript|--rust [--fastapi|--nextjs] [--local] [--dry-run]`: it sets up the whole \
    repository as the owner wants it.";

impl Outcome {
    /// A session start as it would be without the project index and the
    /// line before it, which every one carries (`tests/hook/project_index.rs`): what Babylon says
    /// of itself, or nothing. Any other outcome is unchanged.
    pub fn without_index(mut self) -> Outcome {
        let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&self.stdout) else {
            return self;
        };
        let context = &mut json["hookSpecificOutput"]["additionalContext"];
        let Some((before, _)) = context
            .as_str()
            .and_then(|text| text.split_once(CREATE_LINE))
        else {
            return self;
        };
        let before = before.trim_end().to_string();
        self.stdout = if before.is_empty() {
            String::new()
        } else {
            *context = before.into();
            format!("{json}\n")
        };
        self
    }
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create the file's folder");
    }
    fs::write(path, contents).expect("write file");
}

/// One thing found in a home directory by [`Home::files`].
#[derive(Clone, PartialEq, Eq)]
pub enum Entry {
    /// A regular file. `mode` is its permission bits, such as `0o644`.
    File {
        contents: Vec<u8>,
        mode: u32,
        stamp: Stamp,
    },
    /// A symlink, with the target exactly as the link stores it.
    Symlink { target: PathBuf, stamp: Stamp },
    /// A folder. Its stamp changes when anything is created, deleted or
    /// renamed directly inside it, even a temporary file that is gone again.
    Directory { mode: u32, stamp: Stamp },
}

/// Tells one writing of a file from the next. Replacing a file by renaming
/// a new one over it gives it a new file number; writing into it in place
/// moves its modification time. So an equal stamp means "not rewritten".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// The file number (inode) the operating system gave it.
    file_number: u64,
    /// When it was last modified: seconds and nanoseconds.
    modified: (i64, i64),
}

impl Entry {
    /// Whether the entry is a folder.
    pub fn is_directory(&self) -> bool {
        matches!(self, Entry::Directory { .. })
    }

    /// What the entry holds, leaving out the stamp: equal for a file that
    /// was rewritten with the same bytes and mode.
    fn substance(&self) -> (u8, &[u8], u32) {
        match self {
            Entry::File { contents, mode, .. } => (0, contents, *mode),
            Entry::Symlink { target, .. } => (1, target.as_os_str().as_encoded_bytes(), 0),
            Entry::Directory { mode, .. } => (2, &[], *mode),
        }
    }

    fn stamp(&self) -> Stamp {
        match self {
            Entry::File { stamp, .. }
            | Entry::Symlink { stamp, .. }
            | Entry::Directory { stamp, .. } => *stamp,
        }
    }
}

/// Printed when an assertion on a snapshot fails. A long or binary file is
/// shown by its length only, so that an installed binary does not fill the
/// screen.
impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Entry::File {
                contents,
                mode,
                stamp,
            } => {
                let mut shown = f.debug_struct("File");
                match std::str::from_utf8(contents) {
                    Ok(text) if text.len() <= 2000 => shown.field("contents", &text),
                    _ => shown.field("length", &contents.len()),
                };
                shown
                    .field("mode", &format_args!("{mode:#o}"))
                    .field("stamp", stamp)
                    .finish()
            }
            Entry::Symlink { target, stamp } => f
                .debug_struct("Symlink")
                .field("target", target)
                .field("stamp", stamp)
                .finish(),
            Entry::Directory { mode, stamp } => f
                .debug_struct("Directory")
                .field("mode", &format_args!("{mode:#o}"))
                .field("stamp", stamp)
                .finish(),
        }
    }
}

/// Lists what differs between two snapshots from [`Home::files`], one line
/// each, sorted by path: `created <path>`, `removed <path>`, `changed
/// <path>` (other contents, mode, target or kind) and `rewritten <path>`
/// (a file or symlink written again with what it already held). A folder
/// whose stamp alone moved is not listed: the entries inside it are.
pub fn changes(before: &BTreeMap<PathBuf, Entry>, after: &BTreeMap<PathBuf, Entry>) -> Vec<String> {
    let mut paths: Vec<&PathBuf> = before.keys().chain(after.keys()).collect();
    paths.sort();
    paths.dedup();
    let mut lines = Vec::new();
    for path in paths {
        let what = match (before.get(path), after.get(path)) {
            (None, Some(_)) => "created",
            (Some(_), None) => "removed",
            (Some(old), Some(new)) if old.substance() != new.substance() => "changed",
            (Some(old), Some(new))
                if old.stamp() != new.stamp() && !matches!(new, Entry::Directory { .. }) =>
            {
                "rewritten"
            }
            _ => continue,
        };
        lines.push(format!("{what} {}", path.display()));
    }
    lines
}

fn collect_files(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Entry>) {
    for entry in fs::read_dir(dir).expect("read folder") {
        let path = entry.expect("folder entry").path();
        // `symlink_metadata` describes a symlink itself, not what it leads
        // to.
        let metadata = fs::symlink_metadata(&path).expect("file metadata");
        let relative = path.strip_prefix(root).expect("inside home").to_path_buf();
        let stamp = Stamp {
            file_number: metadata.ino(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        };
        let mode = metadata.permissions().mode() & 0o7777;
        let found = if metadata.is_dir() {
            collect_files(root, &path, files);
            Entry::Directory { mode, stamp }
        } else if metadata.is_symlink() {
            Entry::Symlink {
                target: fs::read_link(&path).expect("read symlink"),
                stamp,
            }
        } else {
            Entry::File {
                contents: fs::read(&path).expect("read file"),
                mode,
                stamp,
            }
        };
        files.insert(relative, found);
    }
}

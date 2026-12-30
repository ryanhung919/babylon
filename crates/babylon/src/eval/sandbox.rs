//! What a replay may touch: the one folder it works in. It reads nothing
//! else of the owner's but downloaded toolchains and packages, and has no
//! network. The agent's shell commands and the hidden tests, which run what
//! the agent wrote, are held to it by macOS's `sandbox-exec`.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::scratch;
use crate::files;

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// The shell of the agent's commands.
pub const SHELL: &str = "/bin/zsh";

/// Where the owner's files and other programs' temporary files are, besides
/// the home directory.
const HIDDEN: [&str; 4] = [
    "/private/tmp",
    "/private/var/folders",
    "/Users/Shared",
    "/Volumes",
];

/// The downloads of Rust's tools, from the home directory. Credentials are
/// beside them, never in them.
const DOWNLOADS: [&str; 5] = [
    ".cargo/bin",
    ".cargo/registry",
    ".cargo/git",
    ".rustup/toolchains",
    ".rustup/update-hashes",
];

/// The variables a replay takes from Babylon's own environment. Others may
/// hold a token.
const KEPT: [&str; 6] = ["HOME", "USER", "LOGNAME", "PATH", "SHELL", "LANG"];

pub struct Sandbox {
    /// The only folder it may write to.
    pub writable: PathBuf,
    home: PathBuf,
    /// Where it may read nothing, but for `readable` and `writable`.
    hidden: Vec<PathBuf>,
    readable: Vec<PathBuf>,
    /// The terminal Babylon runs in, if any. A program that has it can type
    /// a command there, which the owner's shell would run.
    terminal: Option<PathBuf>,
}

/// What an agent's own program is given so that the commands it starts are in
/// the sandbox, although it is not. All of it is out of the agent's reach but
/// for `notes`.
pub struct Guard {
    /// Runs its first argument, a line for [`SHELL`], in the sandbox.
    pub shell: PathBuf,
    /// Where the program and its commands leave each other files. A command
    /// can write files there but not put a symlink in place of one, which
    /// the program would follow.
    pub notes: PathBuf,
    /// Holds a `git` in the sandbox: the clone's configuration, which the
    /// agent may write, can name programs for git to run.
    programs: PathBuf,
}

impl Guard {
    /// The whole environment of the agent's own program.
    pub fn environment(&self) -> Vec<(&'static str, OsString)> {
        kept_with_path(&self.programs)
    }
}

/// The variables in [`KEPT`], with `programs` first on `PATH`.
fn kept_with_path(programs: &Path) -> Vec<(&'static str, OsString)> {
    KEPT.into_iter()
        .filter_map(|name| {
            let value = std::env::var_os(name)?;
            if name != "PATH" {
                return Some((name, value));
            }
            let mut path = programs.as_os_str().to_os_string();
            path.push(":");
            path.push(value);
            Some((name, path))
        })
        .collect()
}

impl Sandbox {
    /// A sandbox around `folder`, an absolute path with symlinks resolved.
    /// It puts there what the tools need to write to. `hidden` is what must
    /// not be read wherever it is, such as the repository with the fix.
    pub fn new(home: &Path, folder: &Path, hidden: &[PathBuf]) -> Result<Sandbox, String> {
        let resolved = |path: PathBuf| path.canonicalize().unwrap_or(path);
        let hidden = [home.to_path_buf()]
            .into_iter()
            .chain(HIDDEN.map(PathBuf::from))
            .chain(hidden.iter().cloned())
            .map(resolved)
            .collect();
        let sandbox = Sandbox {
            writable: folder.to_path_buf(),
            home: home.to_path_buf(),
            hidden,
            readable: DOWNLOADS.map(|path| resolved(home.join(path))).to_vec(),
            terminal: terminal()?,
        };
        sandbox.fill()?;
        Ok(sandbox)
    }

    /// Makes its folder what it was when new, but for what is at `kept`.
    pub fn renew(&self, kept: &Path) -> Result<(), String> {
        let cannot = |error| format!("cannot empty {}: {error}", self.writable.display());
        for entry in fs::read_dir(&self.writable).map_err(cannot)? {
            let path = entry.map_err(cannot)?.path();
            if path != kept {
                scratch::remove(&path).map_err(cannot)?;
            }
        }
        self.fill()
    }

    fn fill(&self) -> Result<(), String> {
        let folder = &self.writable;
        files::create_folder(&folder.join("tmp"), 0o700)?;
        files::put(
            &folder.join("gitconfig"),
            b"[user]\n\tname = Replay\n\temail = replay@example.invalid\n",
            0o600,
        )?;
        // Cargo and rustup write a lock beside their downloads: they get
        // homes of their own, where the downloads are the owner's.
        for tool in ["cargo", "rustup"] {
            files::create_folder(&folder.join(tool), 0o700)?;
        }
        for download in DOWNLOADS {
            let path = self.home.join(download);
            let link = folder.join(&download[1..]);
            if path.is_dir() {
                symlink(&path, &link)
                    .map_err(|error| format!("cannot create {}: {error}", link.display()))?;
            }
        }
        if let Ok(settings) = fs::read(self.home.join(".rustup/settings.toml")) {
            files::put(&folder.join("rustup/settings.toml"), &settings, 0o600)?;
        }
        put_program(
            &folder.join("bin/git"),
            &format!("exec {} \"$@\"", quoted(&git())),
        )
    }

    /// The whole environment of a program in the sandbox.
    pub fn environment(&self) -> Vec<(&'static str, OsString)> {
        let mut environment = kept_with_path(&self.writable.join("bin"));
        for (name, inside) in [
            ("TMPDIR", "tmp"),
            ("GIT_CONFIG_GLOBAL", "gitconfig"),
            ("CARGO_HOME", "cargo"),
            ("RUSTUP_HOME", "rustup"),
            ("XDG_CONFIG_HOME", "config"),
            ("CARGO_TARGET_DIR", "build"),
        ] {
            environment.push((name, self.writable.join(inside).into_os_string()));
        }
        environment.push(("CARGO_NET_OFFLINE", "true".into()));
        environment
    }

    /// `line` as a shell runs it, held to this sandbox by macOS.
    pub fn shell(&self, line: &str) -> Command {
        let mut command = Command::new(SANDBOX_EXEC);
        command.env_clear().envs(self.environment()).args([
            "-p",
            &self.profile(),
            "/bin/sh",
            "-c",
            line,
        ]);
        command
    }

    /// Puts a [`Guard`] for this sandbox in `folder`, which is outside it.
    pub fn guard(&self, folder: &Path) -> Result<Guard, String> {
        let guard = Guard {
            shell: folder.join("shell"),
            notes: folder.join("notes"),
            programs: folder.join("bin"),
        };
        files::create_folder(&guard.notes, 0o700)?;
        let notes = subpaths([&guard.notes]);
        let profile = folder.join("profile.sb");
        let text = format!(
            "{}(allow file-write-data file-write-create (require-all{notes} (vnode-type REGULAR-FILE)))\n\
             (allow file-read-data{notes})\n",
            self.profile()
        );
        files::put(&profile, text.as_bytes(), 0o600)?;
        let mut enter = String::new();
        for (name, value) in self.environment() {
            enter.push_str(&format!("export {name}={}\n", quoted(Path::new(&value))));
        }
        enter.push_str(&format!("exec {SANDBOX_EXEC} -f {}", quoted(&profile)));
        put_program(&guard.shell, &format!("{enter} {SHELL} -c \"$1\""))?;
        put_program(
            &guard.programs.join("git"),
            &format!("{enter} {} \"$@\"", quoted(&git())),
        )?;
        Ok(guard)
    }

    /// A later line of a profile wins over an earlier one for the same
    /// operation, so what is allowed again names the operation refused.
    /// `lsopen` is what `open` does: the program it starts is not a child of
    /// this one, and would be in no sandbox. A preference is written by a
    /// service too, whatever files are refused. The two services named hold
    /// the keychain.
    fn profile(&self) -> String {
        let writable = subpaths([&self.writable]);
        format!(
            "(version 1)\n\
             (allow default)\n\
             (deny network*)\n\
             (allow network-bind network-inbound (local ip \"localhost:*\"))\n\
             (allow network-outbound (remote ip \"localhost:*\"))\n\
             (allow network* (remote unix-socket{writable}) (local unix-socket{writable}))\n\
             (deny lsopen)\n\
             (deny appleevent-send)\n\
             (deny user-preference-write)\n\
             (deny signal)\n\
             (allow signal (target same-sandbox))\n\
             (deny mach-lookup (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\"))\n\
             (deny file-write*)\n\
             (allow file-write*{writable} (subpath \"/dev\"))\n\
             (deny file-read-data{})\n\
             (allow file-read-data{writable}{})\n\
             (deny file-read* file-write* file-ioctl (literal \"/dev/tty\"){})\n",
            subpaths(&self.hidden),
            subpaths(&self.readable),
            subpaths(&self.terminal)
        )
    }
}

/// The device of the terminal this process runs in, if it has one.
fn terminal() -> Result<Option<PathBuf>, String> {
    let output = Command::new("/bin/ps")
        .args(["-o", "tty=", "-p", &std::process::id().to_string()])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run `ps`: {error}"))?;
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    match name.as_str() {
        "" => Err("cannot tell which terminal this is".to_string()),
        "??" => Ok(None),
        name => Ok(Some(Path::new("/dev").join(name))),
    }
}

/// Apple's own `git`. The one in `/usr/bin` looks it up each time, and
/// complains when it cannot write down where.
fn git() -> PathBuf {
    Command::new("/usr/bin/xcrun")
        .args(["--find", "git"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map_or_else(|| PathBuf::from("/usr/bin/git"), |path| path.trim().into())
}

/// Puts a program at `path` that runs `script` with `sh`.
fn put_program(path: &Path, script: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        files::create_folder(folder, 0o700)?;
    }
    files::put(path, format!("#!/bin/sh\n{script}\n").as_bytes(), 0o700).map(|_| ())
}

/// `path` as one word of a shell's line.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

/// The filters for everything below `folders`.
fn subpaths<'a>(folders: impl IntoIterator<Item = &'a PathBuf>) -> String {
    folders
        .into_iter()
        .map(|folder| {
            let quoted = folder
                .to_string_lossy()
                .replace('\\', "\\\\")
                .replace('"', "\\\"");
            format!(" (subpath \"{quoted}\")")
        })
        .collect()
}

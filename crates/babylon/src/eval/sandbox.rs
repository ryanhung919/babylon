//! What a replay may touch: the one folder it works in. It reads nothing
//! else of the owner's but downloaded toolchains and packages, and has no
//! network. The agent's shell commands and the hidden tests, which run what
//! the agent wrote, are held to it by macOS's `sandbox-exec`.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
    /// Where it may read nothing, but for `readable` and `writable`.
    hidden: Vec<PathBuf>,
    readable: Vec<PathBuf>,
}

impl Sandbox {
    /// A sandbox around `folder`, an absolute path with symlinks resolved.
    /// It puts there what the tools need to write to. `hidden` is what must
    /// not be read wherever it is, such as the repository with the fix.
    pub fn new(home: &Path, folder: &Path, hidden: &[PathBuf]) -> Result<Sandbox, String> {
        let resolved = |path: PathBuf| path.canonicalize().unwrap_or(path);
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
        let mut readable = Vec::new();
        for download in DOWNLOADS {
            let path = home.join(download);
            let link = folder.join(&download[1..]);
            if path.is_dir() && link.symlink_metadata().is_err() {
                symlink(&path, &link)
                    .map_err(|error| format!("cannot create {}: {error}", link.display()))?;
            }
            readable.push(resolved(path));
        }
        if let Ok(settings) = fs::read(home.join(".rustup/settings.toml")) {
            files::put(&folder.join("rustup/settings.toml"), &settings, 0o600)?;
        }
        put_git(&folder.join("bin"))?;
        let hidden = [home.to_path_buf()]
            .into_iter()
            .chain(HIDDEN.map(PathBuf::from))
            .chain(hidden.iter().cloned())
            .map(resolved)
            .collect();
        Ok(Sandbox {
            writable: folder.to_path_buf(),
            hidden,
            readable,
        })
    }

    /// The whole environment of a program in the sandbox.
    pub fn environment(&self) -> Vec<(&'static str, OsString)> {
        let mut environment: Vec<_> = KEPT
            .into_iter()
            .filter_map(|name| Some((name, std::env::var_os(name)?)))
            .collect();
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
        if let Some((_, path)) = environment.iter_mut().find(|(name, _)| *name == "PATH") {
            let mut longer = self.writable.join("bin").into_os_string();
            longer.push(":");
            longer.push(&path);
            *path = longer;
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

    /// A program beside the sandbox's folder, out of its own reach, that runs
    /// its first argument with [`SHELL`] in the sandbox. The environment is the
    /// caller's.
    pub fn wrapper(&self) -> Result<PathBuf, String> {
        let profile = self.writable.with_extension("sb");
        files::put(&profile, self.profile().as_bytes(), 0o600)?;
        let program = self.writable.with_extension("sh");
        let quoted = profile.to_string_lossy().replace('\'', "'\\''");
        let script = format!("#!/bin/sh\nexec {SANDBOX_EXEC} -f '{quoted}' {SHELL} -c \"$1\"\n");
        files::put(&program, script.as_bytes(), 0o700)?;
        Ok(program)
    }

    /// A later line of a profile wins over an earlier one for the same
    /// operation, so what is allowed again names the operation refused.
    /// `lsopen` is what `open` does: the program it starts is not a child of
    /// this one, and would be in no sandbox. The two services hold the keychain.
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
             (deny mach-lookup (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd.xpc\"))\n\
             (deny file-write*)\n\
             (allow file-write*{writable} (subpath \"/dev\"))\n\
             (deny file-read-data{})\n\
             (allow file-read-data{writable}{})\n",
            subpaths(&self.hidden),
            subpaths(&self.readable)
        )
    }
}

/// Puts a `git` in `bin` that starts Apple's directly. The one in `/usr/bin`
/// looks it up each time, and complains when it cannot write down where.
fn put_git(bin: &Path) -> Result<(), String> {
    let found = Command::new("/usr/bin/xcrun")
        .args(["--find", "git"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    let Some(git) = found else {
        return Ok(());
    };
    files::create_folder(bin, 0o700)?;
    let script = format!("#!/bin/sh\nexec '{}' \"$@\"\n", git.trim());
    files::put(&bin.join("git"), script.as_bytes(), 0o700).map(|_| ())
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

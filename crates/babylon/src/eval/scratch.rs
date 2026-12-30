//! The temporary folder of a replay.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::files;
use crate::nonce::nonce;

/// A temporary folder, deleted when this is dropped.
pub struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // A program that a run left could swap a folder for a symlink while
        // it is opened. Under another name, no sandbox reaches it.
        let gone = self.0.with_extension("gone");
        let removed = fs::rename(&self.0, &gone).and_then(|()| remove(&gone));
        if let Err(error) = removed {
            eprintln!(
                "babylon: warning: cannot delete {}: {error}",
                gone.display()
            );
        }
    }
}

impl Scratch {
    pub fn new() -> Result<Scratch, String> {
        let path = std::env::temp_dir().join(format!("babylon-eval-{:016x}", nonce()));
        files::create_folder(&path, 0o700)?;
        let resolved = path
            .canonicalize()
            .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
        Ok(Scratch(resolved))
    }

    /// The path of `name` in it.
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn folder(&self, name: &str) -> Result<PathBuf, String> {
        let path = self.path(name);
        files::create_folder(&path, 0o700)?;
        Ok(path)
    }
}

/// Deletes what is at `path`, with folders that may not be written to and
/// files that are locked.
pub fn remove(path: &Path) -> std::io::Result<()> {
    if !path.symlink_metadata()?.is_dir() {
        return fs::remove_file(path);
    }
    open(path);
    fs::remove_dir_all(path).or_else(|_| {
        // It follows no symlink either.
        Command::new("/usr/bin/chflags")
            .args(["-R", "nouchg"])
            .arg(path)
            .stderr(Stdio::null())
            .status()?;
        open(path);
        fs::remove_dir_all(path)
    })
}

/// Lets the owner write to `folder` and every folder below it. It follows no
/// symlink: the downloads linked from a run are not its own. No program that
/// may still run can be left with access to `folder`.
pub fn open(folder: &Path) {
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            open(&entry.path());
        }
    }
}

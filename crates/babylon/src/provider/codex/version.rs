//! Which Codex is installed: as its standalone installer's `current`
//! symlink names it, or as `codex --version` says.
//!
//! The installer keeps each release in a folder of its own under
//! `~/.codex/packages/standalone/releases/` (`0.179.0-aarch64-apple-darwin`)
//! and points `~/.codex/packages/standalone/current` at the one in use; an
//! update replaces that symlink. Each release folder holds a
//! `codex-package.json` that names its version. `~/.local/bin/codex` leads
//! through `current`, so a release is in use once the symlink names it,
//! whatever else the update rewrites. Seen on Codex 0.179.0.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;

use super::super::version;
use super::folder;

/// The installer's folder, inside Codex's folder.
const STANDALONE: &str = "packages/standalone";

/// The symlink to the release in use, inside [`STANDALONE`].
const CURRENT: &str = "current";

/// The file in a release folder that names its version.
const PACKAGE: &str = "codex-package.json";

/// The most bytes read of [`PACKAGE`]: it holds a few hundred.
const MOST_READ: u64 = 64 * 1024;

/// The version `codex --version` prints, the last word of its output:
/// `codex-cli 0.179.0`.
pub fn of(codex: &Path) -> Result<String, String> {
    version::printed(codex, |text| text.split_whitespace().last())
}

/// The folder that holds the installer's `current` symlink, which an
/// update replaces.
pub fn updated_in(home: &Path) -> PathBuf {
    folder(home).join(STANDALONE)
}

#[derive(Deserialize)]
struct Package {
    version: String,
}

/// The Codex version the installer's `current` symlink leads to, and when
/// that symlink itself last changed. `None` when it is not a symlink, or
/// the release it leads to names no version; then only `codex --version`
/// can tell. One `lstat` and one small file read, so a hook may call it.
pub fn linked(home: &Path) -> Option<(String, SystemTime)> {
    use std::io::Read;
    let current = updated_in(home).join(CURRENT);
    let metadata = fs::symlink_metadata(&current).ok()?;
    if !metadata.file_type().is_symlink() {
        return None;
    }
    let mut text = String::new();
    fs::File::open(current.join(PACKAGE))
        .ok()?
        .take(MOST_READ)
        .read_to_string(&mut text)
        .ok()?;
    let package: Package = serde_json::from_str(&text).ok()?;
    if !version::is_version(&package.version) {
        return None;
    }
    Some((package.version, metadata.modified().ok()?))
}

//! Which Claude Code is installed: as the symlink its installer keeps in
//! `~/.local/bin` names it, or as `claude --version` says.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::super::version;

/// Where the Claude Code launcher stands, as its installer puts it.
const LINK: &str = ".local/bin/claude";

/// The folder that holds the launcher symlink, which an update replaces.
pub fn updated_in(home: &Path) -> PathBuf {
    let link = home.join(LINK);
    link.parent()
        .map_or_else(|| home.to_path_buf(), Path::to_path_buf)
}

/// The version `claude --version` prints, the first word of its output:
/// `2.1.353 (Claude Code)`.
pub fn of(claude: &Path) -> Result<String, String> {
    version::printed(claude, |text| text.split_whitespace().next())
}

/// The Claude Code version `~/.local/bin/claude` names, and when that
/// symlink itself last changed, when it is a symlink into a folder named
/// `versions`: the version is the name of the file it leads to. `None`
/// otherwise; then only `claude --version` can tell. One `lstat` and one
/// `readlink`, so a hook may call it.
pub fn linked(home: &Path) -> Option<(String, SystemTime)> {
    let link = home.join(LINK);
    let metadata = fs::symlink_metadata(&link).ok()?;
    if !metadata.file_type().is_symlink() {
        return None;
    }
    let target = fs::read_link(&link).ok()?;
    let folder = target.parent()?.file_name()?;
    if folder != "versions" {
        return None;
    }
    let version = target.file_name()?.to_str()?.to_string();
    Some((version, metadata.modified().ok()?))
}

//! Permission bits set for part of a test only.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Sets permission bits for as long as this value lives, then puts back
/// the ones given, a failed assertion included, so that the temporary home
/// can be cleared away.
pub struct Mode<'a>(&'a Path, u32);

impl<'a> Mode<'a> {
    pub fn set(path: &'a Path, mode: u32, after: u32) -> Mode<'a> {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set permissions");
        Mode(path, after)
    }
}

impl Drop for Mode<'_> {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(self.1));
    }
}

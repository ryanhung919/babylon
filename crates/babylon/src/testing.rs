//! Helpers for the unit tests inside this crate. Compiled only for tests.
//!
//! Most of Babylon is tested from outside, by running the built binary
//! (`tests/`). A few things cannot be shown that way, such as what install
//! does with a candidate that misbehaves, because `babylon install` only
//! ever installs the program that is running. Those tests live beside the
//! code and use what is here.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[path = "../tests/support/fresh.rs"]
mod fresh;

/// A temporary folder, deleted when the test ends.
pub struct Temp(PathBuf);

impl Temp {
    /// Creates an empty temporary folder no other test uses.
    pub fn new() -> Temp {
        Temp(fresh::folder("babylon-unit"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The names of what is directly inside `relative`, sorted. Empty when
    /// the folder is not there.
    pub fn names(&self, relative: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.join(relative))
            .map(|entries| {
                entries
                    .map(|entry| {
                        entry
                            .expect("entry")
                            .file_name()
                            .into_string()
                            .expect("UTF-8")
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// A path inside the folder.
    pub fn join(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    /// Writes a file, creating its folders, and returns its path.
    pub fn write(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create the file's folder");
        }
        fs::write(&path, contents).expect("write the file");
        path
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A stand-in for a `babylon` binary: a shell script that runs `body`. The
/// self-test runs a candidate with an empty environment, so `body` can use
/// only what the shell has built in (`read`, `echo`, `exit`, `kill`).
pub fn script(body: &str) -> Vec<u8> {
    format!("#!/bin/sh\n{body}\n").into_bytes()
}

/// A stand-in that answers as the hook contract says: no objection to a
/// payload it can read, and a block, with a reason, for the malformed one.
/// Asked for its version, it starts and says one.
pub const ANSWERS_AS_A_HOOK_SHOULD: &str = "\
if [ \"$1\" = --version ]; then echo 'babylon stand-in'; exit 0; fi
read -r line
case \"$line\" in
  '{\"session_id\"'*) exit 0 ;;
  *) echo 'cannot read the payload' >&2; exit 2 ;;
esac";

/// A stand-in `statusline` that answers the statusline self-test as the
/// real one does, for both providers. Written by hand; the builds in
/// `tests/` use the same file.
pub const ANSWERS_AS_A_STATUSLINE_SHOULD: &str =
    include_str!("../tests/fixtures/statusline-stand-in.sh");

/// Writes `bytes` to `path` as an executable file.
pub fn executable(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create the program's folder");
    }
    fs::write(path, bytes).expect("write the program");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("make it executable");
}

/// Numbers that look random and are the same on every run
/// (xorshift64).
pub struct Numbers(pub u64);

impl Numbers {
    /// One of the numbers from 0 to before `end`.
    pub fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % end as u64).expect("below end")
    }

    /// Up to `longest` characters of `alphabet`.
    pub fn text(&mut self, alphabet: &[char], longest: usize) -> String {
        (0..self.below(longest + 1))
            .map(|_| alphabet[self.below(alphabet.len())])
            .collect()
    }
}

mod tests {
    use super::*;

    /// A killed run leaves its folders behind, and a later run can be given
    /// the same process ID.
    #[test]
    fn a_temporary_folder_never_takes_over_the_one_of_a_killed_run() {
        // Each test runs in a process of its own, so the next name is free.
        let first = Temp::new();
        let path = first.path().to_str().expect("UTF-8");
        let (start, number) = path.rsplit_once('-').expect("a numbered folder");
        let next = number.parse::<usize>().expect("a number") + 1;
        let leftover = PathBuf::from(format!("{start}-{next}"));
        fs::create_dir(&leftover).expect("create the leftover");
        fs::write(leftover.join("old"), "old").expect("fill it");

        let temp = Temp::new();
        let kept = leftover.join("old").exists();
        let _ = fs::remove_dir_all(&leftover);
        assert!(temp.names("").is_empty());
        assert!(kept, "another run's folder is left alone");
    }
}

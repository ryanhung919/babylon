//! Spelling a path one way, and reading a small file with a bound on how
//! much of it is read.

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// `path` with symlinks resolved, even when its last parts do not exist
/// yet: the longest part that exists is resolved, and the rest is added
/// back with `.` dropped and `..` taking off the part before it. Two
/// spellings of one place (through a symlink, relative, or in another case
/// on a volume that ignores case) come out the same.
pub fn real_path(path: &Path) -> PathBuf {
    let parts: Vec<Component> = path.components().collect();
    for split in (1..=parts.len()).rev() {
        let head: PathBuf = parts[..split].iter().collect();
        if let Ok(mut real) = fs::canonicalize(&head) {
            for part in &parts[split..] {
                match part {
                    Component::ParentDir => {
                        real.pop();
                    }
                    Component::Normal(name) => real.push(name),
                    Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
                }
            }
            return real;
        }
    }
    path.to_path_buf()
}

/// What [`read_small_file`] gives for a file longer than its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Longer {
    /// Nothing: a file that should be short and is not is left unread.
    Refused,
    /// The whole lines among its first `limit` bytes. A line the limit
    /// cuts is left out, so a value is never read cut short.
    WholeLines,
}

/// Reads a small file, such as a `.git` file, a git directory's
/// `commondir` or the start of a repository's `config`, and returns its
/// bytes. No more than one byte past `limit` is ever read; `longer` says
/// what a file longer than that gives.
///
/// `None` when the file is not a regular file (a named pipe would wait
/// for a writer for ever, and a device such as `/dev/zero` never ends) or
/// cannot be read. What the bytes are is the caller's to say: whether
/// text that is not UTF-8 is refused or read as far as it can be.
pub fn read_small_file(path: &Path, limit: u64, longer: Longer) -> Option<Vec<u8>> {
    // `fs::metadata` follows symlinks, so this checks what the file really
    // is, not the link to it.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    // `take` stops reading after the limit; one byte more than the limit
    // tells a file that is too long from one that fits exactly.
    fs::File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > limit {
        match longer {
            Longer::Refused => return None,
            Longer::WholeLines => {
                let last_line_end = bytes.iter().rposition(|&byte| byte == b'\n');
                bytes.truncate(last_line_end.map_or(0, |end| end + 1));
            }
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// An empty folder of this test's own, removed when the test ends.
    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Temp {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "babylon-shared-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create the temporary folder");
            Temp(path)
        }

        fn write(&self, name: &str, contents: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, contents).expect("write");
            path
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A file within the limit is read whole, whatever is asked for a
    /// longer one, and its bytes come back as they are.
    #[test]
    fn a_file_within_the_limit_is_read_whole() {
        let temp = Temp::new();
        let exact = temp.write("exact", b"one\ntwo\n");
        let not_text = temp.write("not-text", b"caf\xe9");

        for longer in [Longer::Refused, Longer::WholeLines] {
            assert_eq!(
                read_small_file(&exact, 8, longer),
                Some(b"one\ntwo\n".to_vec())
            );
            assert_eq!(
                read_small_file(&not_text, 8, longer),
                Some(b"caf\xe9".to_vec())
            );
            assert_eq!(read_small_file(&temp.0.join("missing"), 8, longer), None);
        }
    }

    /// One byte past the limit, the file is refused, or read up to the
    /// last line that fits whole.
    #[test]
    fn a_longer_file_is_refused_or_read_up_to_its_last_whole_line() {
        let temp = Temp::new();
        let lines = temp.write("lines", b"one\ntwo\nthree\n");
        let one_line = temp.write("one-line", b"0123456789");

        assert_eq!(read_small_file(&lines, 8, Longer::Refused), None);
        // The limit falls on `t` of `three`: that line is left out.
        assert_eq!(
            read_small_file(&lines, 8, Longer::WholeLines),
            Some(b"one\ntwo\n".to_vec())
        );
        // It falls inside `two`: so is that one.
        assert_eq!(
            read_small_file(&lines, 6, Longer::WholeLines),
            Some(b"one\n".to_vec())
        );
        // No line fits whole.
        assert_eq!(
            read_small_file(&one_line, 8, Longer::WholeLines),
            Some(Vec::new())
        );
    }

    /// A named pipe is not read, although it has bytes waiting. The test
    /// holds the pipe open for writing with more than the limit in it, so
    /// a read that went ahead would end, and return those bytes, where
    /// one of an idle pipe would wait for ever.
    #[test]
    fn a_named_pipe_is_not_read() {
        let temp = Temp::new();
        let pipe = temp.0.join("pipe");
        let made = Command::new("mkfifo").arg(&pipe).status().expect("mkfifo");
        assert!(made.success());
        // Opened for reading too, so that opening does not wait for a
        // reader.
        let mut writer = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&pipe)
            .expect("open the pipe");
        writer.write_all(b"one\ntwo\nthree\n").expect("write");

        assert_eq!(read_small_file(&pipe, 8, Longer::WholeLines), None);
        assert_eq!(read_small_file(&pipe, 8, Longer::Refused), None);
    }
}

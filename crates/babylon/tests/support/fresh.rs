//! A new temporary folder: the one way the tests of the built binary (`Home`)
//! and the unit tests in `src/` (`Temp`) make theirs.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Creates a folder that was not there before, named `prefix`, this
/// process's ID and a counter, and returns its path with symlinks resolved:
/// on macOS the temporary folder is reached through one (/var ->
/// /private/var).
///
/// Process IDs are used again, so the name can be that of a folder a killed
/// run left behind. That one is left alone and the next name is taken.
pub fn folder(prefix: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&path) {
            Ok(()) => return path.canonicalize().expect("resolve the temporary folder"),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => panic!("create the temporary folder {}: {error}", path.display()),
        }
    }
}

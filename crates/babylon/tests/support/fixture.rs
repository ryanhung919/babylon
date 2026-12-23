//! The recorded hook payloads, filled in for one test.

use std::fs;
use std::path::Path;

/// The recorded payload in the file `path`, from the crate's folder, with
/// its working directory (and the paths recorded inside it) moved to `cwd`
/// and its home to `home`.
pub fn payload(path: &str, home: &Path, cwd: &Path) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .expect("read fixture")
        .replace("{CWD}", cwd.to_str().expect("UTF-8 path"))
        .replace("{HOME}", home.to_str().expect("UTF-8 path"))
}

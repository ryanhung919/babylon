//! The recipes' shell scripts under `scripts/` that hold logic, run with
//! macOS's `/bin/bash` against stand-in programs (`cargo`) on a `PATH`
//! of a scratch folder and the system's, in a temporary home. No real
//! build folder is touched.

// The shared harness lives beside this folder, in tests/support/.
#[path = "../support/mod.rs"]
mod support;

mod nextest_path;
mod prune_builds;
mod stress;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Writes an executable stand-in named `name` into `bin`.
fn stand_in(bin: &Path, name: &str, body: &str) {
    let path = bin.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write the stand-in");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("make it executable");
}

/// The path of `scripts/<name>` in this checkout.
fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts")
        .join(name)
}

/// A command that runs `scripts/<name>` with `/bin/bash`, the shell macOS
/// ships, in `dir`, with only `HOME` set and a `PATH` of `bin` and the
/// system's folders.
fn bash(name: &str, home: &Path, bin: &Path, dir: &Path) -> Command {
    let mut command = Command::new("/bin/bash");
    command
        .arg(script(name))
        .current_dir(dir)
        .env_clear()
        .env("HOME", home)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
    command
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

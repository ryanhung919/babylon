//! The statusline half of install's self-test, on the real `statusline`
//! (ADR 0008, ADR 0020). The other tests' builds carry a stand-in written
//! by hand; this one carries a build of `statusline` from the sources
//! under test, so the self-test's expectations are checked against the
//! program they stand for.

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use super::{Machine, ok};

/// `statusline`, built by Cargo from the sources under test.
///
/// Not the one beside the `babylon` under test: `cargo test -p babylon`
/// builds no `statusline`, so that one may be missing or stale. Nor is it
/// built there: Cargo copies a binary into place on each build, which
/// races the `statusline` crate's own tests running from it, and `-p
/// statusline` alone resolves features unlike a build of every crate, so
/// the two would keep rebuilding each other's.
///
/// So it is built into a folder of this test's own, in Cargo's scratch
/// folder for tests, with the Cargo that built the test. The build's
/// intermediate files go there too (`CARGO_BUILD_BUILD_DIR`), so the
/// build shares no lock with the one running the tests. A file lock keeps
/// two test runs from building and reading it at once. The first build
/// takes some seconds; later ones find it up to date.
fn built_statusline() -> Vec<u8> {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("real-statusline");
    fs::create_dir_all(&folder).expect("create the folder for the real statusline");
    let lock = File::create(folder.join("lock")).expect("create the build's lock file");
    lock.lock().expect("take the build's lock");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let built = Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "-p",
            "statusline",
            "--bin",
            "statusline",
        ])
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&folder)
        .env("CARGO_BUILD_BUILD_DIR", &folder)
        .output()
        .expect("run cargo");
    assert!(
        built.status.success(),
        "cargo could not build statusline:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let path = folder.join("debug/statusline");
    fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

#[test]
fn a_build_whose_real_statusline_renders_for_both_providers_is_activated() {
    let machine = Machine::with_owner_settings();
    let stand_in = machine.checkout.join("target/release/statusline");
    let built = built_statusline();
    fs::write(&stand_in, &built).expect("put the real statusline in the build");
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).expect("make it executable");

    ok(machine.install());

    let release = machine.release();
    let installed = machine.home.join(&format!(
        ".local/share/babylon/releases/{release}/statusline"
    ));
    assert_eq!(
        fs::read(installed).expect("the release's statusline"),
        built
    );
}

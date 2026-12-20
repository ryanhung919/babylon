//! The statusline half of install's self-test, on the real `statusline`
//! (ADR 0008, ADR 0020). The other tests' builds carry a stand-in written
//! by hand; this one carries Cargo's own build of `statusline`,
//! beside the `babylon` under test, so the self-test's expectations are
//! checked against the program they stand for.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::{Machine, ok};

/// The `statusline` Cargo built beside the `babylon` under test. Running
/// every crate's tests (`just check`) builds it.
fn built_statusline() -> Vec<u8> {
    let path = Path::new(env!("CARGO_BIN_EXE_babylon")).with_file_name("statusline");
    fs::read(&path).unwrap_or_else(|error| {
        panic!(
            "cannot read {}: {error}; build it first (`cargo build -p statusline`)",
            path.display()
        )
    })
}

#[test]
fn a_build_whose_real_statusline_renders_for_both_providers_is_activated() {
    let machine = Machine::with_owner_settings();
    let stand_in = machine.checkout.join("target/release/statusline");
    fs::write(&stand_in, built_statusline()).expect("put the real statusline in the build");
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).expect("make it executable");

    ok(machine.install());

    let release = machine.release();
    let installed = machine.home.join(&format!(
        ".local/share/babylon/releases/{release}/statusline"
    ));
    assert_eq!(
        fs::read(installed).expect("the release's statusline"),
        built_statusline()
    );
}

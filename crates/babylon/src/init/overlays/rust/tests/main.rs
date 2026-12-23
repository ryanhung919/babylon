//! Runs the program as its user would.

use std::process::Command;

#[test]
fn it_greets() {
    let program = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));
    let output = Command::new(program).output().expect("run the program");

    assert!(output.status.success());
    assert_eq!(output.stdout, b"Hello, world!\n");
}

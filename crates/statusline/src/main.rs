//! The `statusline` binary. For now it only reports its version.

use std::io::{self, Write};
use std::process::ExitCode;

const USAGE: &str = "usage: statusline --version";

fn main() -> ExitCode {
    // Skip the first argument, which is the program's own path.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            let version = concat!("statusline ", env!("CARGO_PKG_VERSION"));
            // A failed write to standard output is a failure, not a panic.
            match writeln!(io::stdout(), "{version}") {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            }
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

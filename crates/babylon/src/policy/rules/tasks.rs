//! `make` where a `justfile` with no `Makefile` beside it declares `just`.

use super::*;

static MAKE: Program = Program {
    names: &[&["make"]],
    exempt: &[
        "-C",
        "--directory",
        "-f",
        "--file",
        "--makefile",
        "-h",
        "--help",
        "-v",
        "--version",
        "-n",
        "--just-print",
        "--dry-run",
        "--recon",
        "-p",
        "--print-data-base",
        "-q",
        "--question",
    ],
    with_value: &[
        "-I",
        "--include-dir",
        "-o",
        "--old-file",
        "--assume-old",
        "-W",
        "--what-if",
        "--new-file",
        "--assume-new",
    ],
    switches: &[
        "-b",
        "-m",
        "-B",
        "--always-make",
        "-d",
        "--debug",
        "-e",
        "--environment-overrides",
        "-i",
        "--ignore-errors",
        "-j",
        "--jobs",
        "-k",
        "--keep-going",
        "-l",
        "--load-average",
        "--max-load",
        "-L",
        "--check-symlink-times",
        "-O",
        "--output-sync",
        "-r",
        "--no-builtin-rules",
        "-R",
        "--no-builtin-variables",
        "-s",
        "--silent",
        "--quiet",
        "-S",
        "--no-keep-going",
        "--stop",
        "-t",
        "--touch",
        "-w",
        "--print-directory",
        "--no-print-directory",
        "--trace",
        "--warn-undefined-variables",
    ],
    // A number, or what the shell makes one of: `$(nproc)`. In `build-$ARCH`
    // a target is certain.
    optional: |flag, word| {
        let expands = word.starts_with(['$', '`']);
        match flag {
            "-j" | "--jobs" => expands || word.bytes().all(|byte| byte.is_ascii_digit()),
            "-l" | "--load-average" | "--max-load" => expands || word.parse::<f64>().is_ok(),
            _ => false,
        }
    },
    names_only: true,
    ..PROGRAM
};

pub static RIVALS: &[Rival] = &[Rival {
    declared: PackageManager::Just,
    program: &MAKE,
    commands: &[packages(&[], Some(to("just", &[])), Some(to("just", &[])))],
    script: None,
}];

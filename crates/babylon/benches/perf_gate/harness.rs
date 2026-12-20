//! What the two benchmark programs do alike around their measurements
//! (ADR 0017): their command line, the baseline file they read or record,
//! how many runs a work figure comes from and which of them is gated, the
//! wait before a second attempt, and the times they print as targets.
//!
//! `benches/hook.rs` and `benches/statusline.rs` each set up their own
//! temporary home and run their own program; everything else they share is
//! here, so the two gates cannot drift apart.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use super::Usage;

/// How many runs the instruction and memory figures come from. The gated
/// figure is the smallest of them: noise only ever adds instructions, and a
/// median of 15 runs was seen jumping by about 6% on a busy machine, which
/// the smallest did not.
pub const WORK_RUNS: usize = 15;

/// How long to wait before measuring the work again after a failure.
pub const REMEASURE_WAIT_SECONDS: u64 = 10;

/// The quiet-machine targets, in milliseconds (ADR 0017,
/// `docs/statusline.md`). Shown, never gated.
pub const P95_TARGET_MS: f64 = 10.0;
pub const P99_TARGET_MS: f64 = 20.0;

/// What a benchmark program is asked to do.
#[derive(Debug, PartialEq)]
pub enum Mode {
    /// Everything: the work gated, and the times.
    Full,
    /// Instructions and memory only, gated.
    Work,
    /// Everything, then rewrite the baseline.
    Record,
}

/// Reads a benchmark program's arguments, without the program's own path:
/// what to run, and the release binary to measure.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<(Mode, PathBuf), String> {
    let mut mode = None;
    let mut binary = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            // `cargo bench` appends this to every benchmark program.
            "--bench" => {}
            "--binary" => binary = Some(args.next().ok_or("--binary needs a path")?),
            "full" => mode = Some(Mode::Full),
            "work" => mode = Some(Mode::Work),
            "record" => mode = Some(Mode::Record),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let mode = mode.ok_or("say what to run: full, work or record")?;
    let binary = PathBuf::from(binary.ok_or("--binary <path> is required")?);
    Ok((mode, binary))
}

/// A benchmark program's `main`: reads the arguments, runs `run`, which
/// returns whether the gate passed, and turns that into the exit status.
/// `bench` is the benchmark's name and `binary` the program it measures.
pub fn main(
    bench: &str,
    binary: &str,
    run: impl FnOnce(&Mode, &Path) -> Result<bool, String>,
) -> ExitCode {
    let (mode, path) = match parse_args(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(usage) => {
            eprintln!("bench: {usage}");
            eprintln!("usage: {bench} <full|work|record> --binary <path to the release {binary}>");
            return ExitCode::from(2);
        }
    };
    match run(&mode, &path) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("bench: error: {error}");
            ExitCode::from(1)
        }
    }
}

/// How every run starts: checks that `binary` exists, then reads the
/// committed baseline at `path` with `parse`, before any measuring, so a
/// missing one fails at once. `None` when the run is to record a baseline.
pub fn start<Baseline>(
    mode: &Mode,
    binary: &Path,
    path: &str,
    parse: impl FnOnce(&str) -> Result<Baseline, String>,
) -> Result<Option<Baseline>, String> {
    if !binary.is_file() {
        return Err(format!(
            "{} does not exist; build it with `cargo build --release`",
            binary.display()
        ));
    }
    if *mode == Mode::Record {
        return Ok(None);
    }
    let text = fs::read_to_string(path).map_err(|error| {
        format!("cannot read the baseline {path}: {error}; record one with `just bench-baseline`")
    })?;
    parse(&text)
        .map(Some)
        .map_err(|error| format!("{path} is not a valid baseline: {error}"))
}

/// Writes `rendered` as the baseline file at `path` and says what to do
/// with it.
pub fn record(path: &str, rendered: &str) -> Result<(), String> {
    fs::write(path, rendered).map_err(|error| format!("cannot write {path}: {error}"))?;
    println!(
        "\nBaseline written to {path}\nReview it and commit it: the baseline changes only by a deliberate commit."
    );
    Ok(())
}

/// Waits before a second attempt at the work, so a passing disturbance can
/// end.
pub fn wait_to_remeasure() {
    std::thread::sleep(Duration::from_secs(REMEASURE_WAIT_SECONDS));
}

/// Says how the gate ended, and what to do when it failed.
pub fn report_result(passed: bool, on_second_attempt: bool) {
    if !passed {
        println!(
            "\nPerformance gate FAILED. Find the regression. If the change is deliberate, record a new\nbaseline with `just bench-baseline` and commit it."
        );
    } else if on_second_attempt {
        println!("\nPerformance gate passed, on the second attempt.");
    } else {
        println!("\nPerformance gate passed.");
    }
}

/// Writes a file of a temporary home, making its folders.
pub fn write(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    fs::write(path, contents).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// What [`WORK_RUNS`] runs of a program used.
#[derive(Debug, PartialEq)]
pub struct Work {
    /// The smallest instruction count of the runs: the figure that is gated.
    pub instructions: u64,
    /// The median instruction count of the same runs, printed beside it to
    /// show how much noise the smallest avoids. Never gated.
    pub median_instructions: u64,
    /// The smallest peak memory of the runs, in bytes.
    pub peak_memory: u64,
}

impl Work {
    /// Runs `once` [`WORK_RUNS`] times, each returning what that run used.
    pub fn of_runs(mut once: impl FnMut() -> Result<Usage, String>) -> Result<Work, String> {
        let mut instructions = Vec::new();
        let mut memory = Vec::new();
        for _ in 0..WORK_RUNS {
            let usage = once()?;
            instructions.push(usage.instructions);
            memory.push(usage.peak_memory);
        }
        Ok(Work {
            instructions: *instructions.iter().min().expect("at least one run"),
            median_instructions: super::median_u64(&mut instructions),
            peak_memory: *memory.iter().min().expect("at least one run"),
        })
    }

    /// The figures that are gated.
    pub fn usage(&self) -> Usage {
        Usage {
            instructions: self.instructions,
            peak_memory: self.peak_memory,
        }
    }
}

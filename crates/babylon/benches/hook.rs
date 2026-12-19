//! The performance gate for the no-op hook (ADR 0017), run by `just bench`
//! and, for the work-done half, by `just install`.
//!
//! A Cargo *benchmark* with its own `main` (`harness = false` in
//! `Cargo.toml`) instead of the default test harness. It runs the release
//! `babylon` binary it is given against a temporary home that holds an
//! install record and a registry, feeding it a recorded `PreToolUse`
//! payload from a project directory, so the hook takes the real in-scope
//! path and decides "allow, no output".
//!
//! Three things are measured, because load on the machine moves them very
//! differently:
//!
//! - **Work done**: instructions executed and peak memory, read from
//!   `/usr/bin/time -l`. Load barely moves them, so they are gated against
//!   the baseline file.
//! - **Relative time**: the hook and an empty program are run alternately,
//!   so load slows both alike, and the ratio of their median times is gated.
//! - **Absolute time**: the hook's p95 and p99, printed with the load average
//!   and never gated.
//!
//! Usage (the `justfile` supplies this):
//!
//! ```text
//! cargo bench -p babylon --bench hook -- <full|work|record> --binary <path>
//! ```
//!
//! `full` runs everything and gates, `work` gates instructions and memory
//! only, and `record` measures everything and rewrites the baseline file.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

mod gate;

use gate::{Baseline, Measured, Usage};

/// How many runs the instruction and memory figures are the median of. The
/// median of 15 runs stayed within about 0.3% of itself on a machine whose
/// load average was above 100.
const WORK_RUNS: usize = 15;

/// Runs of the hook and of the empty program, each, taken alternately.
const TIMED_PAIRS: usize = 300;

/// Pairs run first and thrown away, so the first timed run does not pay for
/// the operating system reading the binaries in.
const WARMUP_PAIRS: usize = 20;

/// The quiet-machine targets, in milliseconds (ADR 0017). Shown, never gated.
const P95_TARGET_MS: f64 = 10.0;
const P99_TARGET_MS: f64 = 20.0;

/// The recorded payload to feed the hook, and the registry its home holds.
const PAYLOAD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-code/2.1.352/pre-tool-use-bash.json"
);
const REGISTRY: &str = "projects_root = \"~/Projects\"\nignore = []\n";

/// The committed baseline file.
const BASELINE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/benches/baseline.toml");

enum Mode {
    /// Everything, gated.
    Full,
    /// Instructions and memory only, gated.
    Work,
    /// Everything, then rewrite the baseline.
    Record,
}

fn main() -> ExitCode {
    let (mode, binary) = match parse_args() {
        Ok(parsed) => parsed,
        Err(usage) => {
            eprintln!("bench: {usage}");
            eprintln!("usage: hook <full|work|record> --binary <path to the release babylon>");
            return ExitCode::from(2);
        }
    };
    match run(&mode, &binary) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("bench: error: {error}");
            ExitCode::from(1)
        }
    }
}

fn parse_args() -> Result<(Mode, PathBuf), String> {
    let mut mode = None;
    let mut binary = None;
    let mut args = std::env::args().skip(1);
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

/// Takes the measurements and reports. `Ok(true)` means the gate passed.
fn run(mode: &Mode, binary: &Path) -> Result<bool, String> {
    if !binary.is_file() {
        return Err(format!(
            "{} does not exist; build it with `cargo build --release`",
            binary.display()
        ));
    }
    // Read the baseline first, so a missing one fails before any measuring.
    let baseline = match mode {
        Mode::Record => None,
        Mode::Full | Mode::Work => Some(read_baseline()?),
    };

    let fixture = Fixture::new()?;
    let empty = fixture.build_empty_program()?;
    println!("Babylon hook performance, {}\n", binary.display());

    // Work done.
    let hook_work = measure_work(&fixture, binary)?;
    let empty_work = measure_work(&fixture, &empty)?;

    // Time. Not needed for the install gate.
    let timing = match mode {
        Mode::Work => None,
        Mode::Full | Mode::Record => Some(measure_time(&fixture, binary, &empty)?),
    };

    let measured = Measured {
        instructions: hook_work.instructions,
        peak_memory: hook_work.peak_memory,
        time_ratio: timing.as_ref().map_or(0.0, |timing| timing.ratio),
    };

    report_work(&hook_work, &empty_work);
    if let Some(timing) = &timing {
        report_time(timing);
    }

    match baseline {
        None => {
            let recorded = Baseline {
                instructions: measured.instructions,
                peak_memory: measured.peak_memory,
                time_ratio: measured.time_ratio,
            };
            fs::write(BASELINE, recorded.render())
                .map_err(|error| format!("cannot write {BASELINE}: {error}"))?;
            println!(
                "\nBaseline written to {BASELINE}\nReview it and commit it: the baseline changes only by a deliberate commit."
            );
            Ok(true)
        }
        Some(baseline) => {
            let outcomes = gate::judge(&baseline, &measured, timing.is_some());
            println!("\nGate against the committed baseline (a regression beyond 10% fails)");
            let mut passed = true;
            for outcome in &outcomes {
                let label = if outcome.passed { "pass" } else { "FAIL" };
                println!("  {label}  {:<13} {}", outcome.name, outcome.detail);
                passed &= outcome.passed;
            }
            if passed {
                println!("\nGate passed.");
            } else {
                println!(
                    "\nGate FAILED. Find the regression. If the change is deliberate, record a new\nbaseline with `just bench-baseline` and commit it."
                );
            }
            Ok(passed)
        }
    }
}

fn read_baseline() -> Result<Baseline, String> {
    let text = fs::read_to_string(BASELINE).map_err(|error| {
        format!(
            "cannot read the baseline {BASELINE}: {error}; record one with `just bench-baseline`"
        )
    })?;
    Baseline::parse(&text).map_err(|error| format!("{BASELINE} is not a valid baseline: {error}"))
}

// The temporary home.

/// A temporary home directory holding what a hook run needs, deleted when
/// the run ends: a Babylon checkout with a registry, the install record that
/// names it, and a project directory the payload's `cwd` points at.
struct Fixture {
    home: PathBuf,
    /// The recorded payload with the home and project folder filled in.
    payload: PathBuf,
}

impl Fixture {
    fn new() -> Result<Fixture, String> {
        // A fixed place, not `std::env::temp_dir()`: the program reads paths,
        // so a longer or shorter home would shift the instruction count a
        // little, and the baseline would then depend on the machine's
        // `TMPDIR`.
        let home = Path::new("/tmp").join(format!("babylon-bench-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home)
            .map_err(|error| format!("cannot create {}: {error}", home.display()))?;
        // The temporary folder is reached through a symlink on macOS
        // (/var -> /private/var); use the real path, as Babylon does.
        let home = home.canonicalize().map_err(|error| error.to_string())?;
        // From here the guard's `Drop` removes the folder, whatever fails.
        let fixture = Fixture {
            payload: home.join("payload.json"),
            home,
        };
        fixture.populate()?;
        Ok(fixture)
    }

    fn populate(&self) -> Result<(), String> {
        let checkout = self.home.join("Projects/babylon");
        let project = self.home.join("Projects/dragunov");
        for folder in [&checkout, &project] {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            self.git_init(folder)?;
        }
        write(&checkout.join("config/projects.toml"), REGISTRY)?;
        write(
            &self.home.join(".local/state/babylon/install.toml"),
            &format!(
                "checkout = \"{}\"\ninstallation_id = \"bench\"\nversion = \"0.1.0\"\n",
                checkout.display()
            ),
        )?;
        let recorded = fs::read_to_string(PAYLOAD)
            .map_err(|error| format!("cannot read the recorded payload {PAYLOAD}: {error}"))?;
        let payload = recorded
            .replace("{CWD}", &project.display().to_string())
            .replace("{HOME}", &self.home.display().to_string());
        write(&self.payload, &payload)
    }

    fn git_init(&self, folder: &Path) -> Result<(), String> {
        let status = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(folder)
            .args(["init", "--quiet", "--initial-branch=main"])
            .status()
            .map_err(|error| format!("cannot run git: {error}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("git init failed in {}", folder.display()))
        }
    }

    /// Compiles a program that does nothing, with the release profile's
    /// settings, as the reference the hook's time is divided by. It pays
    /// the same cost of starting a process that the hook does, and no more.
    fn build_empty_program(&self) -> Result<PathBuf, String> {
        let source = self.home.join("empty.rs");
        let program = self.home.join("empty");
        write(&source, "fn main() {}\n")?;
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let output = Command::new(rustc)
            .args([
                "--edition=2024",
                "-C",
                "opt-level=3",
                "-C",
                "lto=fat",
                "-C",
                "codegen-units=1",
                "-C",
                "panic=abort",
                "-C",
                "strip=symbols",
                "-o",
            ])
            .arg(&program)
            .arg(&source)
            .output()
            .map_err(|error| format!("cannot run rustc to build the empty reference: {error}"))?;
        if output.status.success() {
            Ok(program)
        } else {
            Err(format!(
                "building the empty reference failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// A run of `program hook` the way Claude Code starts a hook: an empty
    /// environment but for `HOME`, the payload on standard input, and the
    /// answer thrown away.
    fn command(&self, program: &Path) -> Result<Command, String> {
        let payload = File::open(&self.payload).map_err(|error| error.to_string())?;
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("HOME", &self.home)
            .current_dir(&self.home)
            .arg("hook")
            .stdin(Stdio::from(payload));
        Ok(command)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    fs::write(path, contents).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

// Work done.

/// The median instructions and peak memory of [`WORK_RUNS`] runs of
/// `program hook` under `/usr/bin/time -l`.
fn measure_work(fixture: &Fixture, program: &Path) -> Result<Usage, String> {
    let mut instructions = Vec::new();
    let mut memory = Vec::new();
    for _ in 0..WORK_RUNS {
        let mut command = Command::new("/usr/bin/time");
        command.arg("-l").arg(program).arg("hook");
        // `time` takes over the run; give it the same home, directory and
        // standard input.
        let payload = File::open(&fixture.payload).map_err(|error| error.to_string())?;
        command
            .env_clear()
            .env("HOME", &fixture.home)
            .current_dir(&fixture.home)
            .stdin(Stdio::from(payload));
        let output = command
            .output()
            .map_err(|error| format!("cannot run /usr/bin/time: {error}"))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        // A no-op hook exits 0 and prints nothing. Anything else means the
        // run did not take the path being measured.
        let timing_starts_first = stderr
            .lines()
            .next()
            .is_some_and(|line| line.trim_end().ends_with(" sys"));
        if !output.status.success() || !output.stdout.is_empty() || !timing_starts_first {
            return Err(format!(
                "{} hook was not a silent success (exit {:?}), so it is not the no-op path:\nstdout: {}\nstderr: {stderr}",
                program.display(),
                output.status.code(),
                String::from_utf8_lossy(&output.stdout)
            ));
        }
        let usage = gate::parse_time_output(&stderr)?;
        instructions.push(usage.instructions);
        memory.push(usage.peak_memory);
    }
    Ok(Usage {
        instructions: gate::median_u64(&mut instructions),
        peak_memory: gate::median_u64(&mut memory),
    })
}

fn report_work(hook: &Usage, empty: &Usage) {
    println!("Work done (gated; load barely moves these). Median of {WORK_RUNS} runs");
    println!("  instructions   {:>12}   hook", hook.instructions);
    println!(
        "                 {:>12}   an empty program (the cost of starting any process)",
        empty.instructions
    );
    println!(
        "                 {:>12}   the hook's own work, the difference",
        hook.instructions.saturating_sub(empty.instructions)
    );
    println!(
        "  peak memory    {:>12}   bytes ({:.2} MiB), cap {} bytes",
        hook.peak_memory,
        hook.peak_memory as f64 / (1024.0 * 1024.0),
        gate::MEMORY_CAP
    );
}

// Time.

struct Timing {
    /// The hook's median time divided by the empty program's.
    ratio: f64,
    hook_median_ms: f64,
    empty_median_ms: f64,
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    load_average: String,
}

/// Times the hook and the empty program alternately, so that load which
/// comes and goes slows both alike.
fn measure_time(fixture: &Fixture, hook: &Path, empty: &Path) -> Result<Timing, String> {
    let time_once = |program: &Path| -> Result<f64, String> {
        let mut command = fixture.command(program)?;
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let start = Instant::now();
        let status = command.status().map_err(|error| error.to_string())?;
        let elapsed = start.elapsed();
        if !status.success() {
            return Err(format!("{} hook exited with {status}", program.display()));
        }
        Ok(elapsed.as_secs_f64() * 1000.0)
    };

    for _ in 0..WARMUP_PAIRS {
        time_once(hook)?;
        time_once(empty)?;
    }
    let mut hook_ms = Vec::with_capacity(TIMED_PAIRS);
    let mut empty_ms = Vec::with_capacity(TIMED_PAIRS);
    for pair in 0..TIMED_PAIRS {
        // Alternate which goes first, so neither always follows the other.
        if pair % 2 == 0 {
            hook_ms.push(time_once(hook)?);
            empty_ms.push(time_once(empty)?);
        } else {
            empty_ms.push(time_once(empty)?);
            hook_ms.push(time_once(hook)?);
        }
    }
    let load_average = load_average();

    let hook_median_ms = gate::median_f64(&mut hook_ms.clone());
    let empty_median_ms = gate::median_f64(&mut empty_ms.clone());
    hook_ms.sort_unstable_by(f64::total_cmp);
    Ok(Timing {
        ratio: hook_median_ms / empty_median_ms,
        hook_median_ms,
        empty_median_ms,
        p50_ms: gate::percentile(&hook_ms, 50.0),
        p95_ms: gate::percentile(&hook_ms, 95.0),
        p99_ms: gate::percentile(&hook_ms, 99.0),
        load_average,
    })
}

/// The load average (1, 5 and 15 minutes) as macOS reports it, or a note
/// that it could not be read.
fn load_average() -> String {
    Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .trim_matches(['{', '}'])
                .trim()
                .to_string()
        })
        .unwrap_or_else(|| "unavailable".into())
}

fn report_time(timing: &Timing) {
    println!("\nTime. {TIMED_PAIRS} runs each of the hook and an empty program, alternating");
    println!(
        "  time ratio     {:>12.2}   hook / empty program, medians {:.2} ms / {:.2} ms (gated)",
        timing.ratio, timing.hook_median_ms, timing.empty_median_ms
    );
    println!("  Absolute times of the hook, never gated:");
    println!("    p50   {:>8.2} ms", timing.p50_ms);
    println!(
        "    p95   {:>8.2} ms   quiet-machine target {P95_TARGET_MS} ms",
        timing.p95_ms
    );
    println!(
        "    p99   {:>8.2} ms   quiet-machine target {P99_TARGET_MS} ms",
        timing.p99_ms
    );
    println!(
        "    load average (1, 5, 15 minutes) when timing ended: {}",
        timing.load_average
    );
}

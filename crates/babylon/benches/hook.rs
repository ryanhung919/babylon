//! The performance gate for the no-op hook (ADR 0017), run by `just bench`
//! and, for the work-done half, by `just install`.
//!
//! A Cargo *benchmark* with its own `main` (`harness = false` in
//! `Cargo.toml`) instead of the default test harness. It runs the release
//! `babylon` binary it is given against a temporary home laid out as
//! `babylon install` leaves one: the binary copied into a release folder,
//! the stable symlink `~/.local/bin/babylon` leading to it, an install
//! record whose installation identity names that release, a registry, and
//! the registry snapshot an earlier hook wrote. It runs the stable symlink,
//! as Claude Code does, feeding it a recorded `PreToolUse` payload from a
//! project directory, so the hook takes the real in-scope path: it trusts
//! the identity, compares the live registry with the snapshot, writes
//! nothing and decides "allow, no output".
//!
//! Three things are measured, because load on the machine moves them very
//! differently:
//!
//! - **Work done**: instructions executed and peak memory, read from
//!   `/usr/bin/time -l`, over several runs. A busy machine can only add
//!   instructions to a run (interrupts and page faults handled on the
//!   process's behalf), never remove them, so the gate takes the smallest
//!   count of the runs and compares it with the baseline file.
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
use std::time::{Duration, Instant};

// Shared with `benches/statusline.rs`, which uses the parts for the statusline.
#[allow(dead_code)]
mod perf_gate;

use perf_gate::{Baseline, Measured};

/// How many runs the instruction and memory figures come from. The gated
/// figure is the smallest of them: noise only ever adds instructions, and a
/// median of 15 runs was seen jumping by about 6% on a busy machine, which
/// the smallest did not.
const WORK_RUNS: usize = 15;

/// How long to wait before measuring the work again after a failure.
const REMEASURE_WAIT_SECONDS: u64 = 10;

/// Runs of the hook and of the empty program, each, taken alternately.
const TIMED_PAIRS: usize = 300;

/// Pairs run first and thrown away, so the first timed run does not pay for
/// the operating system reading the binaries in.
const WARMUP_PAIRS: usize = 20;

/// The quiet-machine targets, in milliseconds (ADR 0017). Shown, never gated.
const P95_TARGET_MS: f64 = 10.0;
const P99_TARGET_MS: f64 = 20.0;

/// The project the payload's working directory is, and so the project the
/// hook must find for the run to take the in-scope path.
const PROJECT: &str = "dragunov";

/// The recorded payload to feed the hook, and the registry its home holds.
const PAYLOAD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-code/2.1.352/pre-tool-use-bash.json"
);
const REGISTRY: &str = "projects_root = \"~/Projects\"\nignore = []\n";

/// The release the fixture's binary is installed as: a version, a hyphen and
/// a fingerprint, as `babylon install` names one.
const RELEASE: &str = "0.1.0-00000000000be4c4";

/// The installation identity the install record names: the release, a dot
/// and a nonce of sixteen lowercase hexadecimal digits. Only an identity of
/// this shape, naming the release the hook runs from, is trusted, and only
/// then does the hook compare the registry with its snapshot.
const INSTALLATION_ID: &str = "0.1.0-00000000000be4c4.0123456789abcdef";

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

    let fixture = Fixture::new(binary)?;
    // What is measured from here on: the stable symlink, which leads to the
    // copy of `binary` in the release folder.
    let hook = fixture.stable_symlink();
    fixture.check_in_scope(&hook)?;
    fixture.check_snapshot(&hook)?;
    let empty = fixture.build_empty_program()?;
    println!("`babylon hook` performance, {}\n", binary.display());

    // Work done.
    let hook_work = measure_work(&fixture, &hook)?;
    let empty_work = measure_work(&fixture, &empty)?;

    // Time. Not needed for the install gate (work done only).
    let timing = match mode {
        Mode::Work => None,
        Mode::Full | Mode::Record => Some(measure_time(&fixture, &hook, &empty)?),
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
            let verdict = perf_gate::judge_with_remeasure(
                &baseline,
                &measured,
                timing.is_some(),
                || {
                    println!(
                        "\nFirst attempt exceeded the limit; re-measured (after {REMEASURE_WAIT_SECONDS} s, so a passing disturbance can end)"
                    );
                    std::thread::sleep(Duration::from_secs(REMEASURE_WAIT_SECONDS));
                    let again = measure_work(&fixture, &hook)?;
                    println!(
                        "  second attempt: instructions {} (median {}), peak memory {} bytes",
                        again.instructions, again.median_instructions, again.peak_memory
                    );
                    Ok(Measured {
                        instructions: again.instructions,
                        peak_memory: again.peak_memory,
                        time_ratio: measured.time_ratio,
                    })
                },
            )?;
            println!(
                "\nPerformance gate against the committed baseline (a regression beyond 10% fails)"
            );
            let mut passed = true;
            for outcome in &verdict.outcomes {
                let label = if outcome.passed { "pass" } else { "FAIL" };
                println!("  {label}  {:<13} {}", outcome.name, outcome.detail);
                passed &= outcome.passed;
            }
            if passed {
                if verdict.remeasured {
                    println!("\nPerformance gate passed, on the second attempt.");
                } else {
                    println!("\nPerformance gate passed.");
                }
            } else {
                println!(
                    "\nPerformance gate FAILED. Find the regression. If the change is deliberate, record a new\nbaseline with `just bench-baseline` and commit it."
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
/// the run ends: an installed release and its stable symlink, a Babylon
/// checkout with a registry, the install record that names both, and a
/// project directory the payload's `cwd` points at. The registry snapshot
/// is written by the first hook run ([`Fixture::check_snapshot`]).
struct Fixture {
    home: PathBuf,
    /// The recorded payload with the home and project folder filled in.
    payload: PathBuf,
}

impl Fixture {
    /// A fixture with `binary` installed in it.
    fn new(binary: &Path) -> Result<Fixture, String> {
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
        fixture.populate(binary)?;
        Ok(fixture)
    }

    /// `~/.local/bin/babylon`, the stable symlink Claude Code's hook entry
    /// runs.
    fn stable_symlink(&self) -> PathBuf {
        self.home.join(".local/bin/babylon")
    }

    fn populate(&self, binary: &Path) -> Result<(), String> {
        // A copy, as install makes, not a symlink to `target/release`: the
        // release a hook belongs to is the folder its file is in.
        let installed = self
            .home
            .join(".local/share/babylon/releases")
            .join(RELEASE)
            .join("babylon");
        if let Some(folder) = installed.parent() {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        fs::copy(binary, &installed).map_err(|error| {
            format!(
                "cannot copy {} to {}: {error}",
                binary.display(),
                installed.display()
            )
        })?;
        let link = self.stable_symlink();
        if let Some(folder) = link.parent() {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        std::os::unix::fs::symlink(&installed, &link)
            .map_err(|error| format!("cannot create {}: {error}", link.display()))?;

        let checkout = self.home.join("Projects/babylon");
        let project = self.home.join("Projects").join(PROJECT);
        for folder in [&checkout, &project] {
            fs::create_dir_all(folder).map_err(|error| error.to_string())?;
            self.git_init(folder)?;
        }
        write(&checkout.join("config/projects.toml"), REGISTRY)?;
        write(
            &self.home.join(".local/state/babylon/install.toml"),
            &format!(
                "checkout = \"{}\"\ninstallation_id = \"{INSTALLATION_ID}\"\nversion = \"0.1.0\"\n",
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

    /// Fails unless `binary` says the payload's working directory is in the
    /// project [`PROJECT`]. A hook that finds no project returns early, at a
    /// fraction of the cost, so a fixture that quietly fell out of scope
    /// would make the performance gate measure the wrong path.
    fn check_in_scope(&self, binary: &Path) -> Result<(), String> {
        let folder = self.home.join("Projects").join(PROJECT);
        let output = Command::new(binary)
            .env_clear()
            .env("HOME", &self.home)
            .current_dir(&self.home)
            .arg("why")
            .arg(&folder)
            .output()
            .map_err(|error| format!("cannot run {} why: {error}", binary.display()))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let expected = format!("project: {PROJECT}");
        if output.status.success() && stdout.lines().any(|line| line == expected) {
            return Ok(());
        }
        Err(format!(
            "the benchmark's fixture is not in scope, so the hook would take the cheaper \
             out-of-scope path and the performance gate would measure the wrong thing. \
             `babylon why {}` should report `{expected}` and said (exit {:?}):\n{stdout}{}",
            folder.display(),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ))
    }

    /// Runs the hook once, as a hook earlier in the day would have, then
    /// fails unless the registry snapshot exists and carries
    /// [`INSTALLATION_ID`]. Every installed hook compares the live registry
    /// with that snapshot; a hook that does not trust the install record's
    /// identity skips the comparison, so a fixture whose identity no hook
    /// would trust makes the performance gate measure a cheaper path than
    /// the real one. With the snapshot in place, the runs measured compare
    /// it and write nothing.
    fn check_snapshot(&self, hook: &Path) -> Result<(), String> {
        let output = self
            .command(hook)?
            .output()
            .map_err(|error| format!("cannot run {} hook: {error}", hook.display()))?;
        if !output.status.success() || !output.stdout.is_empty() {
            return Err(format!(
                "the first hook run was not a silent success (exit {:?}):\nstdout: {}\nstderr: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let snapshot = self
            .home
            .join(".local/state/babylon/registry-snapshot.toml");
        let expected = format!("# installation: {INSTALLATION_ID}");
        match fs::read_to_string(&snapshot) {
            Ok(text) if text.lines().any(|line| line == expected) => Ok(()),
            Ok(text) => Err(format!(
                "the benchmark's fixture has a registry snapshot {} that does not carry the \
                 installation identity `{INSTALLATION_ID}`, so the hook would not compare the \
                 registry with it and the performance gate would measure the wrong thing. It \
                 holds:\n{text}",
                snapshot.display()
            )),
            Err(error) => Err(format!(
                "the benchmark's fixture has no registry snapshot after a hook ran ({} cannot be \
                 read: {error}), so the hook did not trust the installation identity \
                 `{INSTALLATION_ID}` and the performance gate would measure the wrong thing",
                snapshot.display()
            )),
        }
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

/// What [`WORK_RUNS`] runs of a program used.
struct Work {
    /// The smallest instruction count of the runs: the figure that is gated.
    instructions: u64,
    /// The median instruction count of the same runs, printed beside it to
    /// show how much noise the smallest avoids. Never gated.
    median_instructions: u64,
    /// The smallest peak memory of the runs, in bytes.
    peak_memory: u64,
}

/// Runs `program hook` [`WORK_RUNS`] times under `/usr/bin/time -l`.
fn measure_work(fixture: &Fixture, program: &Path) -> Result<Work, String> {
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
        let usage = perf_gate::parse_time_output(&stderr)?;
        instructions.push(usage.instructions);
        memory.push(usage.peak_memory);
    }
    Ok(Work {
        instructions: *instructions.iter().min().expect("at least one run"),
        median_instructions: perf_gate::median_u64(&mut instructions),
        peak_memory: *memory.iter().min().expect("at least one run"),
    })
}

fn report_work(hook: &Work, empty: &Work) {
    println!(
        "Work done (gated). The smallest of {WORK_RUNS} runs: other programs can add instructions to a run, never remove them"
    );
    println!(
        "  instructions   {:>12}   hook, smallest run (gated); median of the runs {}",
        hook.instructions, hook.median_instructions
    );
    println!(
        "                 {:>12}   an empty program, smallest run (the cost of starting any process)",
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
        perf_gate::MEMORY_CAP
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

    let hook_median_ms = perf_gate::median_f64(&mut hook_ms.clone());
    let empty_median_ms = perf_gate::median_f64(&mut empty_ms.clone());
    hook_ms.sort_unstable_by(f64::total_cmp);
    Ok(Timing {
        ratio: hook_median_ms / empty_median_ms,
        hook_median_ms,
        empty_median_ms,
        p50_ms: perf_gate::percentile(&hook_ms, 50.0),
        p95_ms: perf_gate::percentile(&hook_ms, 95.0),
        p99_ms: perf_gate::percentile(&hook_ms, 99.0),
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

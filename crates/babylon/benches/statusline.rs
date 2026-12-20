//! The performance gate for the statusline (ADR 0017, ADR 0020), run by
//! `just bench` and, for the work-done half, by `just install`.
//!
//! A Cargo *benchmark* with its own `main` (`harness = false` in
//! `Cargo.toml`), like `benches/hook.rs`. It runs the release `statusline`
//! binary it is given in a temporary home, the way each provider starts it:
//! an empty environment but for `HOME`, and no `TZ`, so the local time zone
//! is looked up as on the owner's machine (`/etc/localtime`).
//!
//! Two cases are measured:
//!
//! - **A Claude Code render:** one `statusline claude` process with Claude
//!   Code's recorded full payload on standard input and `COLUMNS=120`. Its
//!   output must name the payload's model.
//! - **A Codex read:** one `resources/read` of the footer. A
//!   `statusline codex` process lives as long as the Codex session and
//!   serves a read about once a second, so its start is not what a read
//!   costs. Two processes are measured: one given the handshake and the tool
//!   listing alone, and one given the same and then [`READS`] reads of
//!   Codex's recorded full snapshot. A read costs the difference in
//!   instructions, shared out among the reads. Its peak memory is that of
//!   the process after the reads. The snapshot's working directory is a
//!   checkout in the temporary home, so each read looks at git's files as in
//!   a real thread.
//!
//! Each case is gated on work done alone, instructions executed and peak
//! memory, against `benches/statusline-baseline.toml`: the smallest of
//! several runs under `/usr/bin/time -l` may grow by 10%, and peak memory
//! never past 10 MB. Wall-clock time is measured and printed with the load
//! average, never gated.
//!
//! Usage (the `justfile` supplies this):
//!
//! ```text
//! cargo bench -p babylon --bench statusline -- <full|work|record> --binary <path>
//! ```
//!
//! `full` gates the work and prints the times, `work` gates the work only,
//! and `record` measures everything and rewrites the baseline file.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, ExitCode, Output, Stdio};
use std::time::{Duration, Instant};

// Shared with `benches/hook.rs`, which uses the parts for the hook.
#[allow(dead_code)]
mod perf_gate;

use perf_gate::{StatuslineBaseline, Usage, WorkBaseline};
use serde_json::{Value, json};

/// How many runs each instruction and memory figure comes from. The gated
/// figure is the smallest of them: noise only ever adds instructions.
const WORK_RUNS: usize = 15;

/// How many reads the Codex process serves in the run the cost of a read
/// is taken from.
const READS: u64 = 200;

/// How long to wait before measuring the work again after a failure.
const REMEASURE_WAIT_SECONDS: u64 = 10;

/// Claude Code renders, and Codex reads, timed.
const TIMED_RUNS: usize = 300;

/// Runs and reads made first and thrown away, so the first timed one does
/// not pay for the operating system reading the binary in.
const WARMUP_RUNS: usize = 20;

/// The quiet-machine targets, in milliseconds (`docs/statusline.md`, ADR
/// 0017). Shown, never gated.
const P95_TARGET_MS: f64 = 10.0;
const P99_TARGET_MS: f64 = 20.0;

/// The width of the terminal Claude Code reports to the statusline.
const COLUMNS: &str = "120";

/// The payload and snapshot recorded from each provider, the full ones,
/// from the statusline's own fixtures.
const CLAUDE_FULL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../statusline/tests/fixtures/claude-code/2.1.353/full.json"
));
const CODEX_FULL: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../statusline/tests/fixtures/codex/0.179.0/full.json"
));

/// The resource Codex reads for the footer (`docs/statusline.md`).
const FOOTER: &str = "ui://babylon-statusline/footer";

/// The requests Codex sends before reading that are answered: discovery,
/// `initialize` and the tool listing. The `initialized` notification
/// between them gets no reply.
const HANDSHAKE_REPLIES: u64 = 3;

/// The committed baseline file.
const BASELINE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/benches/statusline-baseline.toml"
);

enum Mode {
    /// Work gated, times printed.
    Full,
    /// Work only, gated.
    Work,
    /// Everything, then rewrite the baseline.
    Record,
}

fn main() -> ExitCode {
    let (mode, binary) = match parse_args() {
        Ok(parsed) => parsed,
        Err(usage) => {
            eprintln!("bench: {usage}");
            eprintln!(
                "usage: statusline <full|work|record> --binary <path to the release statusline>"
            );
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
    println!("`statusline` performance, {}\n", binary.display());

    let claude = fixture.measure_claude()?;
    let codex = fixture.measure_codex()?;
    report_work(&claude, &codex);

    if matches!(mode, Mode::Full | Mode::Record) {
        let claude_ms = fixture.time_claude()?;
        let codex_ms = fixture.time_codex()?;
        report_time(&claude_ms, &codex_ms, &perf_gate::load_average());
    }

    let Some(baseline) = baseline else {
        let recorded = StatuslineBaseline {
            claude: claude.gated(),
            codex: codex.gated(),
        };
        fs::write(BASELINE, recorded.render())
            .map_err(|error| format!("cannot write {BASELINE}: {error}"))?;
        println!(
            "\nBaseline written to {BASELINE}\nReview it and commit it: the baseline changes only by a deliberate commit."
        );
        return Ok(true);
    };

    let remeasured = |case: &str| {
        println!(
            "\n{case}: the first attempt exceeded the limit; re-measured (after {REMEASURE_WAIT_SECONDS} s, so a passing disturbance can end)"
        );
        std::thread::sleep(Duration::from_secs(REMEASURE_WAIT_SECONDS));
    };
    let claude_verdict =
        perf_gate::judge_work_with_remeasure(&baseline.claude, &claude.usage(), || {
            remeasured("Claude Code render");
            Ok(fixture.measure_claude()?.usage())
        })?;
    let codex_verdict =
        perf_gate::judge_work_with_remeasure(&baseline.codex, &codex.usage(), || {
            remeasured("Codex read");
            Ok(fixture.measure_codex()?.usage())
        })?;

    println!("\nPerformance gate against the committed baseline (a regression beyond 10% fails)");
    let mut passed = true;
    for (case, verdict) in [
        ("Claude Code render", &claude_verdict),
        ("Codex read", &codex_verdict),
    ] {
        let attempt = if verdict.remeasured {
            ", on the second attempt"
        } else {
            ""
        };
        println!("  {case}{attempt}");
        for outcome in &verdict.outcomes {
            let label = if outcome.passed { "pass" } else { "FAIL" };
            println!("    {label}  {:<13} {}", outcome.name, outcome.detail);
            passed &= outcome.passed;
        }
    }
    if passed {
        println!("\nPerformance gate passed.");
    } else {
        println!(
            "\nPerformance gate FAILED. Find the regression. If the change is deliberate, record a new\nbaseline with `just bench-baseline` and commit it."
        );
    }
    Ok(passed)
}

fn read_baseline() -> Result<StatuslineBaseline, String> {
    let text = fs::read_to_string(BASELINE).map_err(|error| {
        format!(
            "cannot read the baseline {BASELINE}: {error}; record one with `just bench-baseline`"
        )
    })?;
    StatuslineBaseline::parse(&text)
        .map_err(|error| format!("{BASELINE} is not a valid baseline: {error}"))
}

// The temporary home.

/// A temporary home directory, deleted when the run ends, holding a
/// checkout for the Codex snapshot's working directory and the input each
/// case is given.
struct Fixture {
    home: PathBuf,
    /// The `statusline` binary measured.
    binary: PathBuf,
    /// Claude Code's full payload.
    claude_payload: PathBuf,
    /// What Codex sends before its first read.
    codex_handshake: PathBuf,
    /// The handshake, then [`READS`] reads of the footer.
    codex_reads: PathBuf,
    /// One read request, without its ID, for the timed reads.
    read_params: Value,
    /// The model each provider's fixture names, which a render must show.
    claude_model: String,
    codex_model: String,
}

impl Fixture {
    fn new(binary: &Path) -> Result<Fixture, String> {
        // A fixed place, not `std::env::temp_dir()`: the snapshot carries a
        // path under it, so a longer or shorter home would shift the
        // instruction count a little with the machine's `TMPDIR`.
        let home =
            Path::new("/tmp").join(format!("babylon-statusline-bench-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home)
            .map_err(|error| format!("cannot create {}: {error}", home.display()))?;
        // /tmp is a symlink on macOS (to /private/tmp); use the real path.
        let home = home.canonicalize().map_err(|error| error.to_string())?;

        // A checkout written by hand, as git leaves one, for the snapshot's
        // working directory.
        let checkout = home.join("Projects/Tower");
        let mut snapshot: Value =
            serde_json::from_str(CODEX_FULL).map_err(|error| error.to_string())?;
        snapshot["thread"]["workspace"]["cwd"] = checkout.display().to_string().into();
        let read_params = json!({
            "uri": FOOTER,
            "_meta": {"com.openai/codex-statusline-state": snapshot}
        });

        // From here the guard's `Drop` removes the folder, whatever fails.
        let fixture = Fixture {
            binary: binary.to_path_buf(),
            claude_payload: home.join("claude-full.json"),
            codex_handshake: home.join("codex-handshake.jsonl"),
            codex_reads: home.join("codex-reads.jsonl"),
            read_params,
            claude_model: model_of(CLAUDE_FULL, &["model", "display_name"])?,
            codex_model: model_of(CODEX_FULL, &["thread", "model", "display_name"])?,
            home,
        };
        write(&checkout.join(".git/HEAD"), "ref: refs/heads/main\n")?;
        write(&fixture.claude_payload, CLAUDE_FULL)?;
        let handshake = handshake_lines();
        write(&fixture.codex_handshake, &handshake)?;
        let reads: String = (0..READS)
            .map(|n| format!("{}\n", fixture.read_request(HANDSHAKE_REPLIES + n)))
            .collect();
        write(&fixture.codex_reads, &format!("{handshake}{reads}"))?;
        Ok(fixture)
    }

    /// A read of the footer with the snapshot, as request `id`.
    fn read_request(&self, id: u64) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "method": "resources/read", "params": self.read_params})
    }

    /// `statusline <provider>` as the provider starts it: an empty
    /// environment but for `HOME` (and, for Claude Code, the width), run
    /// under `/usr/bin/time -l` when `under_time` is set.
    fn command(&self, provider: &str, under_time: bool) -> Command {
        let mut command = if under_time {
            let mut time = Command::new("/usr/bin/time");
            time.arg("-l").arg(&self.binary);
            time
        } else {
            Command::new(&self.binary)
        };
        command
            .arg(provider)
            .env_clear()
            .env("HOME", &self.home)
            .current_dir(&self.home);
        if provider == "claude" {
            command.env("COLUMNS", COLUMNS);
        }
        command
    }

    /// [`WORK_RUNS`] renders of the full payload.
    fn measure_claude(&self) -> Result<Work, String> {
        self.measure_work(|| {
            let output = self.run_on("claude", &self.claude_payload)?;
            let stdout = String::from_utf8_lossy(&output.stdout);
            if !stdout.contains(&self.claude_model) {
                return Err(format!(
                    "statusline claude printed `{stdout}`, which does not name the payload's \
                     model `{}`, so it did not render the path being measured",
                    self.claude_model
                ));
            }
            Ok(output)
        })
    }

    /// [`WORK_RUNS`] runs each of a Codex server given the handshake alone
    /// and one given the handshake and [`READS`] reads.
    fn measure_codex(&self) -> Result<CodexWork, String> {
        let handshake = self.measure_work(|| self.serve(&self.codex_handshake, 0))?;
        let reads = self.measure_work(|| self.serve(&self.codex_reads, READS))?;
        Ok(CodexWork { handshake, reads })
    }

    /// One `statusline codex` server given `input`, checked to have
    /// answered the handshake and `reads` reads, each naming the model.
    fn serve(&self, input: &Path, reads: u64) -> Result<Output, String> {
        let output = self.run_on("codex", input)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let replies: Vec<&str> = stdout.lines().collect();
        let expected = HANDSHAKE_REPLIES + reads;
        if replies.len() as u64 != expected {
            return Err(format!(
                "statusline codex gave {} replies to {expected} requests:\n{stdout}",
                replies.len()
            ));
        }
        for reply in &replies[HANDSHAKE_REPLIES as usize..] {
            check_read(reply, &self.codex_model)?;
        }
        Ok(output)
    }

    /// One run of `statusline <provider>` under `/usr/bin/time -l` with
    /// `input` on standard input, which must exit with status 0.
    fn run_on(&self, provider: &str, input: &Path) -> Result<Output, String> {
        let input = File::open(input).map_err(|error| error.to_string())?;
        let output = self
            .command(provider, true)
            .stdin(Stdio::from(input))
            .output()
            .map_err(|error| format!("cannot run /usr/bin/time: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "statusline {provider} exited with {}:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(output)
    }

    /// Runs `once` [`WORK_RUNS`] times and reads each run's counters.
    fn measure_work(&self, once: impl Fn() -> Result<Output, String>) -> Result<Work, String> {
        let mut instructions = Vec::new();
        let mut memory = Vec::new();
        for _ in 0..WORK_RUNS {
            let output = once()?;
            let usage = perf_gate::parse_time_output(&String::from_utf8_lossy(&output.stderr))?;
            instructions.push(usage.instructions);
            memory.push(usage.peak_memory);
        }
        Ok(Work {
            instructions: *instructions.iter().min().expect("at least one run"),
            median_instructions: perf_gate::median_u64(&mut instructions),
            peak_memory: *memory.iter().min().expect("at least one run"),
        })
    }

    /// The wall-clock time of [`TIMED_RUNS`] Claude Code renders, each its
    /// own process, sorted, in milliseconds.
    fn time_claude(&self) -> Result<Vec<f64>, String> {
        let once = || -> Result<f64, String> {
            let payload = File::open(&self.claude_payload).map_err(|error| error.to_string())?;
            let mut command = self.command("claude", false);
            command
                .stdin(Stdio::from(payload))
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let start = Instant::now();
            let status = command.status().map_err(|error| error.to_string())?;
            let elapsed = start.elapsed();
            if !status.success() {
                return Err(format!("statusline claude exited with {status}"));
            }
            Ok(elapsed.as_secs_f64() * 1000.0)
        };
        for _ in 0..WARMUP_RUNS {
            once()?;
        }
        let mut times = (0..TIMED_RUNS)
            .map(|_| once())
            .collect::<Result<Vec<_>, _>>()?;
        times.sort_unstable_by(f64::total_cmp);
        Ok(times)
    }

    /// The wall-clock time of [`TIMED_RUNS`] reads served by one
    /// `statusline codex` process over pipes, as Codex talks to it: from
    /// writing the request to reading the whole reply. Sorted, in
    /// milliseconds.
    fn time_codex(&self) -> Result<Vec<f64>, String> {
        let mut child = self
            .command("codex", false)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start statusline codex: {error}"))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("statusline codex was started without pipes".into());
        };
        // Closing standard input, which `time_reads` does as it returns,
        // ends the server.
        let times = self.time_reads(input, BufReader::new(output));
        if times.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|error| error.to_string())?;
        let times = times?;
        if !status.success() {
            return Err(format!("statusline codex exited with {status}"));
        }
        Ok(times)
    }

    /// Talks to a `statusline codex` server through its standard input and
    /// output: the handshake, then [`WARMUP_RUNS`] reads thrown away and
    /// [`TIMED_RUNS`] reads timed.
    fn time_reads(
        &self,
        mut input: ChildStdin,
        mut output: BufReader<ChildStdout>,
    ) -> Result<Vec<f64>, String> {
        // A request answered with one reply, or a notification answered
        // with none.
        let mut send = |message: &str, answered: bool| -> Result<String, String> {
            input
                .write_all(format!("{message}\n").as_bytes())
                .and_then(|()| input.flush())
                .map_err(|error| format!("cannot write to statusline codex: {error}"))?;
            let mut reply = String::new();
            if answered {
                match output.read_line(&mut reply) {
                    Ok(0) => return Err("statusline codex closed its output".into()),
                    Ok(_) => {}
                    Err(error) => {
                        return Err(format!("cannot read from statusline codex: {error}"));
                    }
                }
            }
            Ok(reply)
        };
        for message in handshake_lines().lines() {
            send(message, message.contains("\"id\""))?;
        }
        let mut times = Vec::with_capacity(TIMED_RUNS);
        for n in 0..(WARMUP_RUNS + TIMED_RUNS) {
            let request = self.read_request(HANDSHAKE_REPLIES + n as u64).to_string();
            let start = Instant::now();
            let reply = send(&request, true)?;
            let elapsed = start.elapsed();
            check_read(&reply, &self.codex_model)?;
            if n >= WARMUP_RUNS {
                times.push(elapsed.as_secs_f64() * 1000.0);
            }
        }
        times.sort_unstable_by(f64::total_cmp);
        Ok(times)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

/// What Codex sends a statusline server before its first read, one JSON-RPC
/// message per line: discovery, the handshake and the tool listing.
fn handshake_lines() -> String {
    [
        json!({"jsonrpc": "2.0", "id": 0, "method": "server/discover", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "codex-mcp-client", "version": "0.179.0"}
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    ]
    .iter()
    .map(|message| format!("{message}\n"))
    .collect()
}

/// Fails unless `reply` is a read's result naming `model`: a reply that
/// does not is an error or a placeholder, not the path being measured.
fn check_read(reply: &str, model: &str) -> Result<(), String> {
    let parsed: Option<Value> = serde_json::from_str(reply).ok();
    let text = parsed
        .as_ref()
        .and_then(|reply| reply["result"]["contents"][0]["text"].as_str());
    match text {
        Some(text) if text.contains(model) => Ok(()),
        _ => Err(format!(
            "statusline codex answered a read with `{}`, which is not a tree naming the \
             snapshot's model `{model}`, so it did not render the path being measured",
            reply.trim_end()
        )),
    }
}

/// The model's display name at `path` in a recorded fixture.
fn model_of(fixture: &str, path: &[&str]) -> Result<String, String> {
    let value: Value = serde_json::from_str(fixture).map_err(|error| error.to_string())?;
    path.iter()
        .fold(&value, |value, key| &value[key])
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("the fixture names no model at {}", path.join(".")))
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    fs::write(path, contents).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

// Work done.

/// What [`WORK_RUNS`] runs of a process used.
struct Work {
    /// The smallest instruction count of the runs.
    instructions: u64,
    /// The median of the same runs, printed beside it to show how much
    /// noise the smallest avoids. Never gated.
    median_instructions: u64,
    /// The smallest peak memory of the runs, in bytes.
    peak_memory: u64,
}

impl Work {
    fn usage(&self) -> Usage {
        Usage {
            instructions: self.instructions,
            peak_memory: self.peak_memory,
        }
    }

    fn gated(&self) -> WorkBaseline {
        WorkBaseline {
            instructions: self.instructions,
            peak_memory: self.peak_memory,
        }
    }
}

/// The two Codex servers measured: one that served the handshake alone and
/// one that also served [`READS`] reads.
struct CodexWork {
    handshake: Work,
    reads: Work,
}

impl CodexWork {
    /// What is gated: the instructions of one read, and the peak memory of
    /// the process after many.
    fn usage(&self) -> Usage {
        Usage {
            instructions: perf_gate::per_read(
                self.reads.instructions,
                self.handshake.instructions,
                READS,
            ),
            peak_memory: self.reads.peak_memory,
        }
    }

    fn gated(&self) -> WorkBaseline {
        let usage = self.usage();
        WorkBaseline {
            instructions: usage.instructions,
            peak_memory: usage.peak_memory,
        }
    }
}

fn report_work(claude: &Work, codex: &CodexWork) {
    println!(
        "Work done (gated). The smallest of {WORK_RUNS} runs: other programs can add instructions to a run, never remove them"
    );
    println!("  Claude Code render, one process on the full payload");
    println!(
        "    instructions   {:>12}   (gated); median of the runs {}",
        claude.instructions, claude.median_instructions
    );
    report_memory(claude.peak_memory);
    let read = codex.usage();
    println!("  Codex read, the full snapshot");
    println!(
        "    instructions   {:>12}   one read (gated): the difference between the two below, / {READS}",
        read.instructions
    );
    println!(
        "                   {:>12}   a server given the handshake and {READS} reads; median {}",
        codex.reads.instructions, codex.reads.median_instructions
    );
    println!(
        "                   {:>12}   a server given the handshake alone; median {}",
        codex.handshake.instructions, codex.handshake.median_instructions
    );
    report_memory(read.peak_memory);
}

fn report_memory(bytes: u64) {
    println!(
        "    peak memory    {:>12}   bytes ({:.2} MiB), cap {} bytes (gated)",
        bytes,
        bytes as f64 / (1024.0 * 1024.0),
        perf_gate::MEMORY_CAP
    );
}

// Time.

fn report_time(claude_ms: &[f64], codex_ms: &[f64], load_average: &str) {
    println!(
        "\nTime, never gated. Quiet-machine targets: p95 {P95_TARGET_MS} ms, p99 {P99_TARGET_MS} ms"
    );
    for (case, sorted) in [
        (
            format!("Claude Code render, {TIMED_RUNS} processes"),
            claude_ms,
        ),
        (
            format!("Codex read, {TIMED_RUNS} reads served by one process"),
            codex_ms,
        ),
    ] {
        println!("  {case}");
        for p in [50.0, 95.0, 99.0] {
            println!("    p{p:<3} {:>8.2} ms", perf_gate::percentile(sorted, p));
        }
    }
    println!("  load average (1, 5, 15 minutes) when timing ended: {load_average}");
}

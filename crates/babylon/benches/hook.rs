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
//! as each provider does, feeding it that provider's recorded `PreToolUse`
//! payload from a project directory, so the hook takes the real in-scope
//! path: it trusts the identity, compares the live registry with the
//! snapshot, finds the project's instructions and that the agent has them,
//! writes nothing and decides "allow, no output". There is one such
//! case per provider: `babylon hook claude` with Claude Code's payload, and
//! `babylon hook codex` with Codex's. A second one per provider has the same
//! payload with a line that starts a project in a folder it makes, run in the
//! projects root: the one line that command policy reads twice, and refuses.
//!
//! Three things are measured, because load on the machine moves them very
//! differently:
//!
//! - **Work done**: instructions executed and peak memory, read from
//!   `/usr/bin/time -l`, over several runs. A busy machine can only add
//!   instructions to a run (interrupts and page faults handled on the
//!   process's behalf), never remove them, so the gate takes the smallest
//!   count of the runs and compares it with the baseline file.
//!   Each case has its own baseline.
//! - **Relative time**: the hook and an empty program are run alternately,
//!   so load slows both alike, and the ratio of their median times is gated.
//!   Claude Code's case only: what the two cases share is starting the
//!   process and reading the registry, which this already times.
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
use std::process::{Command, ExitCode, Output, Stdio};
use std::time::Instant;

// Shared with `benches/statusline.rs`, which uses the parts for the statusline.
#[allow(dead_code)]
mod perf_gate;

use perf_gate::deadline::{RUN_DEADLINE, output_within, status_within};
use perf_gate::harness::{
    self, Mode, P95_TARGET_MS, P99_TARGET_MS, REMEASURE_WAIT_SECONDS, WORK_RUNS, Work, write,
};
use perf_gate::{Baseline, HookBaseline, Measured, Usage, Verdict, WorkBaseline};

/// Runs of the hook and of the empty program, each, taken alternately.
const TIMED_PAIRS: usize = 300;

/// Pairs run first and thrown away, so the first timed run does not pay for
/// the operating system reading the binaries in.
const WARMUP_PAIRS: usize = 20;

/// The project the payload's working directory is, and so the project the
/// hook must find for the run to take the in-scope path.
const PROJECT: &str = "dragunov";

/// The recorded payloads to feed the hook, one per provider, and the
/// registry its home holds.
const CLAUDE_PAYLOAD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-code/2.1.352/pre-tool-use-bash.json"
);
const CODEX_PAYLOAD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/codex/0.179.0/pre-tool-use-bash.json"
);
/// The command in both payloads, and the line a redirected case has instead,
/// with what the refusal of that names.
const RECORDED: &str = "\"command\":\"echo hi\"";
const REDIRECTED: &str = "\"command\":\"mkdir idea && cd idea && uv init\"";
const NAMED: &str = "babylon init idea --python";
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

fn main() -> ExitCode {
    harness::main("hook", "babylon", run)
}

/// Which provider a hook run answers, as the provider runs it, and what.
#[derive(Clone, Copy)]
enum Case {
    /// `babylon hook claude`, the command Claude Code's hook entries run.
    Claude,
    /// `babylon hook codex`, the command Codex's hook entries run.
    Codex,
    /// The same two, refusing [`REDIRECTED`].
    ClaudeRedirect,
    CodexRedirect,
}

impl Case {
    const ALL: [Case; 4] = [
        Case::Claude,
        Case::Codex,
        Case::ClaudeRedirect,
        Case::CodexRedirect,
    ];

    /// The arguments the provider's hook entry passes.
    fn args(self) -> &'static [&'static str] {
        match self {
            Case::Claude | Case::ClaudeRedirect => &["hook", "claude"],
            Case::Codex | Case::CodexRedirect => &["hook", "codex"],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Case::Claude => "Claude Code hook",
            Case::Codex => "Codex hook",
            Case::ClaudeRedirect => "Claude Code hook, redirecting",
            Case::CodexRedirect => "Codex hook, redirecting",
        }
    }

    fn is_redirect(self) -> bool {
        matches!(self, Case::ClaudeRedirect | Case::CodexRedirect)
    }

    /// Whether `output`, with what `/usr/bin/time` adds to it, is the answer
    /// that is measured: silence, or the refusal that names `babylon init`.
    fn is_answered_by(self, output: &Output) -> bool {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first = stderr.lines().next().unwrap_or_default();
        let (code, is_first) = if self.is_redirect() {
            (2, first.contains(NAMED))
        } else {
            (0, first.trim_end().ends_with(" sys"))
        };
        output.status.code() == Some(code) && output.stdout.is_empty() && is_first
    }
}

/// Takes the measurements and reports. `Ok(true)` means the gate passed.
fn run(mode: &Mode, binary: &Path) -> Result<bool, String> {
    let baseline = harness::start(mode, binary, BASELINE, HookBaseline::parse)?;

    let fixture = Fixture::new(binary)?;
    // What is measured from here on: the stable symlink, which leads to the
    // copy of `binary` in the release folder.
    let hook = fixture.stable_symlink();
    fixture.check_in_scope(&hook)?;
    fixture.deliver(&hook)?;
    fixture.check_snapshot(&hook)?;
    let empty = fixture.build_empty_program()?;
    println!("`babylon hook` performance, {}\n", binary.display());

    // Work done.
    let hook_work = measure_work(&fixture, &hook, Case::Claude)?;
    let codex_work = measure_work(&fixture, &hook, Case::Codex)?;
    let claude_redirect = measure_work(&fixture, &hook, Case::ClaudeRedirect)?;
    let codex_redirect = measure_work(&fixture, &hook, Case::CodexRedirect)?;
    let empty_work = measure_work(&fixture, &empty, Case::Claude)?;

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

    report_work(&hook_work, &codex_work, &empty_work);
    report_redirects(&claude_redirect, &codex_redirect);
    if let Some(timing) = &timing {
        report_time(timing);
    }

    match baseline {
        None => {
            let recorded = HookBaseline {
                claude: Baseline {
                    instructions: measured.instructions,
                    peak_memory: measured.peak_memory,
                    time_ratio: measured.time_ratio,
                },
                codex: gated(codex_work.usage()),
                claude_redirect: gated(claude_redirect.usage()),
                codex_redirect: gated(codex_redirect.usage()),
            };
            harness::record(BASELINE, &recorded.render())?;
            Ok(true)
        }
        Some(baseline) => {
            let remeasured = |case: Case| {
                println!(
                    "\n{}: the first attempt exceeded the limit; re-measured (after {REMEASURE_WAIT_SECONDS} s, so a passing disturbance can end)",
                    case.label()
                );
                harness::wait_to_remeasure();
            };
            let claude_verdict = perf_gate::judge_with_remeasure(
                &baseline.claude,
                &measured,
                timing.is_some(),
                || {
                    remeasured(Case::Claude);
                    let again = measure_work(&fixture, &hook, Case::Claude)?;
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
            let judge = |case: Case, baseline: &WorkBaseline, work: &Work| {
                let again = || {
                    remeasured(case);
                    Ok(measure_work(&fixture, &hook, case)?.usage())
                };
                perf_gate::judge_work_with_remeasure(baseline, &work.usage(), again)
                    .map(|verdict| (case, verdict))
            };
            let (claude, codex) = (&baseline.claude_redirect, &baseline.codex_redirect);
            let verdicts = [
                (Case::Claude, claude_verdict),
                judge(Case::Codex, &baseline.codex, &codex_work)?,
                judge(Case::ClaudeRedirect, claude, &claude_redirect)?,
                judge(Case::CodexRedirect, codex, &codex_redirect)?,
            ];
            let passed = report_verdicts(&verdicts);
            harness::report_result(passed, false);
            Ok(passed)
        }
    }
}

// The temporary home.

/// A temporary home directory holding what a hook run needs, deleted when
/// the run ends: an installed release and its stable symlink, a Babylon
/// checkout with a registry, the install record that names both, and a
/// project directory the payloads' `cwd` points at. The registry snapshot
/// is written by the first hook run ([`Fixture::check_snapshot`]).
struct Fixture {
    home: PathBuf,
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
        let fixture = Fixture { home };
        fixture.populate(binary)?;
        Ok(fixture)
    }

    /// `~/.local/bin/babylon`, the stable symlink every provider's hook
    /// entry runs.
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
        for name in ["CLAUDE.md", "AGENTS.md"] {
            write(
                &project.join(name),
                &"One rule of the project.\n".repeat(100),
            )?;
        }
        write(
            &self.home.join(".local/state/babylon/install.toml"),
            &format!(
                "checkout = \"{}\"\ninstallation_id = \"{INSTALLATION_ID}\"\nversion = \"0.1.0\"\n",
                checkout.display()
            ),
        )?;
        for case in Case::ALL {
            let recorded = match case {
                Case::Claude | Case::ClaudeRedirect => CLAUDE_PAYLOAD,
                Case::Codex | Case::CodexRedirect => CODEX_PAYLOAD,
            };
            let mut text = fs::read_to_string(recorded)
                .map_err(|error| format!("cannot read the recorded payload {recorded}: {error}"))?;
            let mut cwd = project.as_path();
            if case.is_redirect() {
                // [`Case::is_answered_by`] tells whether it was there.
                text = text.replace(RECORDED, REDIRECTED);
                cwd = project.parent().ok_or("the project has no parent folder")?;
            }
            let payload = text
                .replace("{CWD}", &cwd.display().to_string())
                .replace("{HOME}", &self.home.display().to_string());
            write(&self.payload(case), &payload)?;
        }
        Ok(())
    }

    /// The file with the payload `case`'s provider gives the hook: the
    /// recorded one with the home and the folder filled in.
    fn payload(&self, case: Case) -> PathBuf {
        self.home.join(format!("{}.json", case.label()))
    }

    /// Fails unless `binary` says the payload's working directory is in the
    /// project [`PROJECT`]. A hook that finds no project returns early, at a
    /// fraction of the cost, so a fixture that quietly fell out of scope
    /// would make the performance gate measure the wrong path.
    fn check_in_scope(&self, binary: &Path) -> Result<(), String> {
        let folder = self.home.join("Projects").join(PROJECT);
        let output = output_within(
            Command::new(binary)
                .env_clear()
                .env("HOME", &self.home)
                .current_dir(&self.home)
                .arg("why")
                .arg(&folder),
            RUN_DEADLINE,
        )?;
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

    /// Has each provider's agent given the project's instructions, as an
    /// earlier call would have: a first call gets them attached, and a
    /// response boundary follows. The next call is the proof that they were
    /// delivered. Fails unless the call after that is let through in
    /// silence, so what is measured is a call in a project whose
    /// instructions the agent has: every call but the first few.
    fn deliver(&self, hook: &Path) -> Result<(), String> {
        for case in [Case::Claude, Case::Codex] {
            // Whether a hook run says what the call must be told.
            let run = |payload: &Path, tells: bool| {
                let mut command = Command::new(hook);
                command
                    .args(case.args())
                    .env_clear()
                    .env("HOME", &self.home)
                    .stdin(File::open(payload).map_err(|error| error.to_string())?);
                let output = output_within(&mut command, RUN_DEADLINE)?;
                if output.status.success() && output.stdout.is_empty() != tells {
                    return Ok(());
                }
                Err(format!(
                    "{}: a hook run to give the instructions ended with {:?} and wrote `{}`: {}",
                    case.label(),
                    output.status.code(),
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ))
            };
            let boundary = self.home.join("boundary.json");
            let event = match case {
                Case::Claude | Case::ClaudeRedirect => "PostToolBatch",
                Case::Codex | Case::CodexRedirect => "PreModelRequest",
            };
            let session = "00000000-0000-0000-0000-000000000000";
            write(
                &boundary,
                &format!(
                    "{{\"session_id\":\"{session}\",\"cwd\":\"/\",\
                     \"hook_event_name\":\"{event}\",\"kind\":\"sampling\"}}"
                ),
            )?;
            run(&self.payload(case), true)?;
            run(&boundary, false)?;
            run(&self.payload(case), false)?;
            run(&self.payload(case), false)?;
        }
        Ok(())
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
        let output = output_within(&mut self.command(hook, Case::Claude)?, RUN_DEADLINE)?;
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
        let mut git = Command::new("git");
        git.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(folder)
            .args(["init", "--quiet", "--initial-branch=main"])
            .stdin(Stdio::null());
        let status = status_within(&mut git, RUN_DEADLINE)?;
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
        let output = output_within(
            Command::new(rustc)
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
                .arg(&source),
            RUN_DEADLINE,
        )
        .map_err(|problem| format!("building the empty reference failed: {problem}"))?;
        if output.status.success() {
            Ok(program)
        } else {
            Err(format!(
                "building the empty reference failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            ))
        }
    }

    /// A run of `program` the way `case`'s provider starts a hook: an empty
    /// environment but for `HOME`, the provider's arguments, its payload on
    /// standard input, and the answer thrown away.
    fn command(&self, program: &Path, case: Case) -> Result<Command, String> {
        let payload = File::open(self.payload(case)).map_err(|error| error.to_string())?;
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("HOME", &self.home)
            .current_dir(&self.home)
            .args(case.args())
            .stdin(Stdio::from(payload));
        Ok(command)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

// Work done.

/// Runs `program` as `case`'s provider runs a hook, [`WORK_RUNS`] times
/// under `/usr/bin/time -l`.
fn measure_work(fixture: &Fixture, program: &Path, case: Case) -> Result<Work, String> {
    Work::of_runs(|| {
        let mut command = Command::new("/usr/bin/time");
        command.arg("-l").arg(program).args(case.args());
        // `time` takes over the run; give it the same home, directory and
        // standard input.
        let payload = File::open(fixture.payload(case)).map_err(|error| error.to_string())?;
        command
            .env_clear()
            .env("HOME", &fixture.home)
            .current_dir(&fixture.home)
            .stdin(Stdio::from(payload));
        let output = output_within(&mut command, RUN_DEADLINE)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        // Anything else means the run did not take the path being measured.
        // The empty program takes a no-op hook's payload and says as much.
        if !case.is_answered_by(&output) {
            return Err(format!(
                "{} {} did not answer as expected (exit {:?}), so it is not the path to measure:\nstdout: {}\nstderr: {stderr}",
                program.display(),
                case.args().join(" "),
                output.status.code(),
                String::from_utf8_lossy(&output.stdout)
            ));
        }
        perf_gate::parse_time_output(&stderr)
    })
}

/// One case's baseline from what it measured.
fn gated(usage: Usage) -> WorkBaseline {
    WorkBaseline {
        instructions: usage.instructions,
        peak_memory: usage.peak_memory,
    }
}

fn report_work(hook: &Work, codex: &Work, empty: &Work) {
    println!(
        "Work done (gated). The smallest of {WORK_RUNS} runs: other programs can add instructions to a run, never remove them"
    );
    println!(
        "  instructions   {:>12}   `hook claude`, smallest run (gated); median of the runs {}",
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
        "                 {:>12}   `hook codex`, smallest run (gated); median of the runs {}",
        codex.instructions, codex.median_instructions
    );
    for (case, work) in [("`hook claude`", hook), ("`hook codex`", codex)] {
        println!(
            "  peak memory    {:>12}   bytes ({:.2} MiB), {case}, cap {} bytes",
            work.peak_memory,
            work.peak_memory as f64 / (1024.0 * 1024.0),
            perf_gate::MEMORY_CAP
        );
    }
}

fn report_redirects(claude: &Work, codex: &Work) {
    for (case, work) in [(Case::ClaudeRedirect, claude), (Case::CodexRedirect, codex)] {
        println!(
            "  {}: instructions {} (median {}), peak memory {} bytes",
            case.label(),
            work.instructions,
            work.median_instructions,
            work.peak_memory
        );
    }
}

/// Prints each case's checks, and says whether all of them passed.
fn report_verdicts(verdicts: &[(Case, Verdict)]) -> bool {
    println!("\nPerformance gate against the committed baseline (a regression beyond 10% fails)");
    let mut passed = true;
    for (case, verdict) in verdicts {
        let attempt = if verdict.remeasured {
            ", on the second attempt"
        } else {
            ""
        };
        println!("  {}{attempt}", case.label());
        for outcome in &verdict.outcomes {
            let label = if outcome.passed { "pass" } else { "FAIL" };
            println!("    {label}  {:<13} {}", outcome.name, outcome.detail);
            passed &= outcome.passed;
        }
    }
    passed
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
        let mut command = fixture.command(program, Case::Claude)?;
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let start = Instant::now();
        let status = status_within(&mut command, RUN_DEADLINE)?;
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
    let load_average = perf_gate::load_average();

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

//! The performance gate's decisions (ADR 0017), apart from taking the
//! measurements: reading `/usr/bin/time -l`, the percentiles, the committed
//! baseline files and the pass-or-fail rule; and the load average both
//! harnesses print beside their times. What the two harnesses do alike
//! around their measurements is in [`harness`]; running the measured
//! program with a deadline, in [`deadline`].
//!
//! This file is a module of three programs: the harnesses `benches/hook.rs`
//! and `benches/statusline.rs`, and `tests/perf_gate.rs`, which tests it with
//! numbers written out by hand. A module in a folder, `perf_gate/mod.rs`, because Cargo would treat a plain
//! `benches/perf_gate.rs` as a benchmark of its own. Named `perf_gate`, not
//! `gate`, because the glossary's "gate" is the first-touch instruction
//! decision.

use std::process::Command;

use serde::Deserialize;

pub mod deadline;
pub mod harness;

/// A measure may grow this much over the baseline before the performance gate fails:
/// 10%, written as a fraction of 100 so the check stays in whole numbers.
const REGRESSION_PERCENT: u64 = 10;

/// Peak memory may never exceed this, whatever the baseline says: 10 MB, read
/// literally as 10,000,000 bytes.
pub const MEMORY_CAP: u64 = 10_000_000;

/// How far the time ratio may grow over the baseline's: the same 10% as the
/// work measures. The ratio is of two timings taken in the same run, so load
/// slows both alike. Across 13 runs, 5 of them under heavy artificial load,
/// it stayed between 1.14 and 1.18, well inside 10% of the baseline.
pub const TIME_RATIO_TOLERANCE: f64 = 0.10;

/// What one run of a program used.
#[derive(Debug, PartialEq)]
pub struct Usage {
    /// CPU instructions the process executed.
    pub instructions: u64,
    /// The most memory the process held at once, in bytes.
    pub peak_memory: u64,
}

/// Reads the two counters out of what `/usr/bin/time -l` wrote.
///
/// macOS's `time -l` prints one line per counter, the number first:
/// `16424301  instructions retired` and `1130832  peak memory footprint`.
/// They come from the kernel's per-process accounting (`ri_instructions` and
/// `ri_lifetime_max_phys_footprint` in `<sys/resource.h>`), need no
/// privileges, and are barely moved by other programs running.
pub fn parse_time_output(text: &str) -> Result<Usage, String> {
    let counter = |label: &str| -> Result<u64, String> {
        text.lines()
            .find_map(|line| {
                let line = line.trim();
                let number = line.strip_suffix(label)?.trim();
                number.parse::<u64>().ok()
            })
            .ok_or_else(|| format!("`/usr/bin/time -l` printed no `{label}` line:\n{text}"))
    };
    Ok(Usage {
        instructions: counter("instructions retired")?,
        peak_memory: counter("peak memory footprint")?,
    })
}

/// The value at percentile `p` (0 to 100) of `sorted`, by nearest rank: the
/// smallest sample that at least `p` percent of the samples do not exceed.
/// `sorted` must be in ascending order and not empty.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

/// The median of `values`, which must not be empty. For an even count, the
/// upper of the two middle values.
pub fn median_u64(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    values[values.len() / 2]
}

/// The median of `values`, which must not be empty (see [`median_u64`]).
pub fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values[values.len() / 2]
}

/// Claude Code's hook run in the committed baseline: what a no-op hook
/// measured when it was last deliberately recorded (`just bench-baseline`).
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    /// Instructions executed by one hook run.
    pub instructions: u64,
    /// Peak memory of one hook run, in bytes.
    pub peak_memory: u64,
    /// The hook's median time divided by an empty program's.
    pub time_ratio: f64,
}

/// The committed hook baseline (ADR 0017), two cases per provider. Of the
/// no-op runs, Claude Code's is gated on work done and the time ratio, and
/// Codex's on work done alone, as `just install` gates both. The redirected
/// ones are gated on work done.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HookBaseline {
    /// One `babylon hook claude` answering Claude Code's recorded `PreToolUse`.
    pub claude: Baseline,
    /// One `babylon hook codex` answering Codex's recorded `PreToolUse`.
    pub codex: WorkBaseline,
    /// One `babylon hook claude` refusing a line that starts a project.
    pub claude_redirect: WorkBaseline,
    /// One `babylon hook codex` refusing the same line.
    pub codex_redirect: WorkBaseline,
}

impl HookBaseline {
    /// Reads a hook baseline file's text.
    pub fn parse(text: &str) -> Result<HookBaseline, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    /// The hook baseline file's text.
    pub fn render(&self) -> String {
        format!(
            "# The performance baseline for a no-op hook (ADR 0017).\n\
             # Written by `just bench-baseline`; change it only by running that\n\
             # recipe and committing the result, so a change shows up in review.\n\
             # Instructions and peak memory are measured with `/usr/bin/time -l`,\n\
             # the smallest of several runs.\n\
             \n\
             # One `babylon hook claude` answering Claude Code's recorded `PreToolUse`:\n\
             # CPU instructions, peak memory in bytes, and its median run time\n\
             # divided by an empty program's, from runs interleaved in one session.\n\
             [claude]\n\
             instructions = {}\n\
             peak_memory = {}\n\
             time_ratio = {:.3}\n\
             \n\
             # One `babylon hook codex` answering Codex's recorded `PreToolUse`:\n\
             # CPU instructions, and peak memory in bytes.\n\
             [codex]\n\
             instructions = {}\n\
             peak_memory = {}\n\
             \n\
             # Each provider's hook refusing `mkdir idea && cd idea && uv init`, a line\n\
             # that is read twice, with the `babylon init` command to run.\n\
             [claude_redirect]\n\
             instructions = {}\n\
             peak_memory = {}\n\
             \n\
             [codex_redirect]\n\
             instructions = {}\n\
             peak_memory = {}\n",
            self.claude.instructions,
            self.claude.peak_memory,
            self.claude.time_ratio,
            self.codex.instructions,
            self.codex.peak_memory,
            self.claude_redirect.instructions,
            self.claude_redirect.peak_memory,
            self.codex_redirect.instructions,
            self.codex_redirect.peak_memory
        )
    }
}

/// What one run measured.
#[derive(Debug)]
pub struct Measured {
    pub instructions: u64,
    pub peak_memory: u64,
    pub time_ratio: f64,
}

/// One performance-gate check and whether it passed.
#[derive(Debug)]
pub struct Outcome {
    pub name: &'static str,
    pub passed: bool,
    /// The measurement, the limit and the baseline, in words, for the report.
    pub detail: String,
}

/// Judges a run against the baseline. The time ratio is judged only when
/// `with_time` is set: `just install` gates on work done alone, so that
/// installing during heavy load does not fail at random.
pub fn judge(baseline: &Baseline, measured: &Measured, with_time: bool) -> Vec<Outcome> {
    let mut outcomes = judge_work(
        &WorkBaseline {
            instructions: baseline.instructions,
            peak_memory: baseline.peak_memory,
        },
        &Usage {
            instructions: measured.instructions,
            peak_memory: measured.peak_memory,
        },
    );
    if with_time {
        let ratio_limit = baseline.time_ratio * (1.0 + TIME_RATIO_TOLERANCE);
        outcomes.push(Outcome {
            name: "time ratio",
            passed: measured.time_ratio <= ratio_limit,
            detail: format!(
                "{:.2} measured, {:.2} allowed (baseline {:.2} + {}%)",
                measured.time_ratio,
                ratio_limit,
                baseline.time_ratio,
                (TIME_RATIO_TOLERANCE * 100.0).round()
            ),
        });
    }
    outcomes
}

/// Judges work done alone, instructions and peak memory, against a
/// baseline: each may grow by 10%, and peak memory never past
/// [`MEMORY_CAP`].
pub fn judge_work(baseline: &WorkBaseline, measured: &Usage) -> Vec<Outcome> {
    let limit = |base: u64| base + base * REGRESSION_PERCENT / 100;
    // Whole-number arithmetic, so the limit is exact: 10% of 1_000_000 is
    // 100_000. The fraction of a unit is dropped, which rounds the limit down.
    let instructions_limit = limit(baseline.instructions);
    let memory_limit = limit(baseline.peak_memory).min(MEMORY_CAP);

    vec![
        Outcome {
            name: "instructions",
            passed: measured.instructions <= instructions_limit,
            detail: format!(
                "{} measured, {} allowed (baseline {} + {}%)",
                measured.instructions,
                instructions_limit,
                baseline.instructions,
                REGRESSION_PERCENT
            ),
        },
        Outcome {
            name: "peak memory",
            passed: measured.peak_memory <= memory_limit,
            detail: format!(
                "{} bytes measured, {} allowed (baseline {} + {}%, at most {} for the cap)",
                measured.peak_memory,
                memory_limit,
                baseline.peak_memory,
                REGRESSION_PERCENT,
                MEMORY_CAP
            ),
        },
    ]
}

/// The outcomes of a run, and whether the work measures were taken again.
#[derive(Debug)]
pub struct Verdict {
    pub outcomes: Vec<Outcome>,
    /// The first measurement failed an instructions or memory check, so
    /// `outcomes` come from a second one.
    pub remeasured: bool,
}

/// [`judge`], but a failing instructions or peak-memory check is measured
/// once more, from scratch, by calling `remeasure`: a busy machine can
/// disturb a run for a while, while a real regression fails again. The
/// second measurement decides those two checks. The time ratio is never
/// measured again: its outcome always comes from `first`. `remeasure` is
/// not called when the first measurement passes the work checks.
pub fn judge_with_remeasure(
    baseline: &Baseline,
    first: &Measured,
    with_time: bool,
    remeasure: impl FnOnce() -> Result<Measured, String>,
) -> Result<Verdict, String> {
    let outcomes = judge(baseline, first, with_time);
    let work_failed = outcomes
        .iter()
        .any(|outcome| !outcome.passed && outcome.name != "time ratio");
    if !work_failed {
        return Ok(Verdict {
            outcomes,
            remeasured: false,
        });
    }
    let second = remeasure()?;
    let again = Measured {
        time_ratio: first.time_ratio,
        ..second
    };
    Ok(Verdict {
        outcomes: judge(baseline, &again, with_time),
        remeasured: true,
    })
}

/// [`judge_work`], with a failure measured once more from scratch by
/// calling `remeasure`, as [`judge_with_remeasure`] does for the hook: the
/// second measurement decides.
pub fn judge_work_with_remeasure(
    baseline: &WorkBaseline,
    first: &Usage,
    remeasure: impl FnOnce() -> Result<Usage, String>,
) -> Result<Verdict, String> {
    let outcomes = judge_work(baseline, first);
    if outcomes.iter().all(|outcome| outcome.passed) {
        return Ok(Verdict {
            outcomes,
            remeasured: false,
        });
    }
    let second = remeasure()?;
    Ok(Verdict {
        outcomes: judge_work(baseline, &second),
        remeasured: true,
    })
}

/// The instructions one Codex read costs: what a process that served
/// `reads` reads executed beyond one that served none, shared out among
/// them. The fraction of an instruction is dropped. Noise that makes the
/// process with no reads the dearer one charges a read nothing.
pub fn per_read(many: u64, none: u64, reads: u64) -> u64 {
    many.saturating_sub(none) / reads
}

/// One case's baseline gated on work done alone, without a time ratio: a
/// statusline case, or Codex's hook run.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkBaseline {
    pub instructions: u64,
    pub peak_memory: u64,
}

/// The committed statusline baseline (ADR 0017, 0020): a Claude Code
/// render, and a Codex read.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatuslineBaseline {
    /// One `statusline claude` process rendering the full payload.
    pub claude: WorkBaseline,
    /// One `resources/read` of a `statusline codex` process: its
    /// instructions per read, and the peak memory of a process after many.
    pub codex: WorkBaseline,
}

impl StatuslineBaseline {
    /// Reads a statusline baseline file's text.
    pub fn parse(text: &str) -> Result<StatuslineBaseline, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    /// The statusline baseline file's text.
    pub fn render(&self) -> String {
        format!(
            "# The performance baseline for the statusline (ADR 0017, ADR 0020).\n\
             # Written by `just bench-baseline`; change it only by running that\n\
             # recipe and committing the result, so a change shows up in review.\n\
             # Measured with `/usr/bin/time -l`, the smallest of several runs.\n\
             \n\
             # One `statusline claude` rendering the recorded full payload:\n\
             # CPU instructions, and peak memory in bytes.\n\
             [claude]\n\
             instructions = {}\n\
             peak_memory = {}\n\
             \n\
             # One `resources/read` of `statusline codex` with the recorded full\n\
             # snapshot: the instructions a process serving many reads executes\n\
             # beyond one serving none, per read, and the peak memory in bytes of\n\
             # the process after many reads.\n\
             [codex]\n\
             instructions = {}\n\
             peak_memory = {}\n",
            self.claude.instructions,
            self.claude.peak_memory,
            self.codex.instructions,
            self.codex.peak_memory
        )
    }
}

/// The load average (1, 5 and 15 minutes) as macOS reports it, or a note
/// that it could not be read.
pub fn load_average() -> String {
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

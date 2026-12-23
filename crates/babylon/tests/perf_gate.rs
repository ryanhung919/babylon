//! The performance gate's decisions (ADR 0017): how the measurements are
//! read, and when a measurement passes or fails against the committed
//! baseline.
//!
//! The harnesses that take the measurements are `benches/hook.rs` and
//! `benches/statusline.rs`; they need a release build and a quiet-enough
//! machine, so they are not part of `just check`. What it decides is pure arithmetic on numbers, and that is tested
//! here with numbers written out by hand.

// The performance gate's logic lives in a file both this test and the harness include.
// Each of them uses only part of it, hence the `allow`.
#[allow(dead_code)]
#[path = "../benches/perf_gate/mod.rs"]
mod perf_gate;

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use perf_gate::deadline::{Server, output_within, status_within};
use perf_gate::{
    Baseline, HookBaseline, MEMORY_CAP, Measured, Outcome, StatuslineBaseline, Usage, WorkBaseline,
    parse_time_output, percentile,
};

/// What `/usr/bin/time -l` printed on this machine for a short command, with
/// a line of the command's own output above it.
const TIME_OUTPUT: &str = "\
babylon says nothing here
        0.00 real         0.00 user         0.00 sys
           1130832  maximum resident set size
                 0  average shared memory size
               198  page reclaims
                 8  involuntary context switches
          16424301  instructions retired
           4032385  cycles elapsed
           1130832  peak memory footprint
";

fn baseline() -> Baseline {
    Baseline {
        instructions: 1_000_000,
        peak_memory: 2_000_000,
        time_ratio: 2.0,
    }
}

fn measured(instructions: u64, peak_memory: u64, time_ratio: f64) -> Measured {
    Measured {
        instructions,
        peak_memory,
        time_ratio,
    }
}

/// The names of the checks that failed.
fn failed(outcomes: &[Outcome]) -> Vec<&str> {
    outcomes
        .iter()
        .filter(|outcome| !outcome.passed)
        .map(|outcome| outcome.name)
        .collect()
}

// Reading `/usr/bin/time -l`.

#[test]
fn reads_instructions_and_peak_memory_from_time_output() {
    let usage = parse_time_output(TIME_OUTPUT).expect("parses");
    assert_eq!(usage.instructions, 16_424_301);
    assert_eq!(usage.peak_memory, 1_130_832);
}

#[test]
fn time_output_without_the_counters_is_an_error() {
    // `time` without `-l`, or a platform that does not report them.
    let error = parse_time_output("        0.00 real         0.00 user         0.00 sys\n")
        .expect_err("no counters");
    assert!(error.contains("instructions retired"), "{error}");
}

// Percentiles.

#[test]
fn percentile_is_the_nearest_rank() {
    // Twenty samples, 1 to 20. The 95th percentile is the 19th by nearest
    // rank (ceil(0.95 * 20) = 19), the 99th the 20th.
    let samples: Vec<f64> = (1..=20).map(f64::from).collect();
    assert_eq!(percentile(&samples, 95.0), 19.0);
    assert_eq!(percentile(&samples, 99.0), 20.0);
    assert_eq!(percentile(&samples, 50.0), 10.0);
}

// The performance gate.

#[test]
fn a_measurement_equal_to_the_baseline_passes_everything() {
    let outcomes = perf_gate::judge(&baseline(), &measured(1_000_000, 2_000_000, 2.0), true);
    assert_eq!(failed(&outcomes), Vec::<&str>::new());
    assert_eq!(outcomes.len(), 3);
}

#[test]
fn instructions_may_grow_by_exactly_ten_percent_and_no_more() {
    let at_limit = perf_gate::judge(&baseline(), &measured(1_100_000, 2_000_000, 2.0), true);
    assert_eq!(failed(&at_limit), Vec::<&str>::new());

    let over = perf_gate::judge(&baseline(), &measured(1_100_001, 2_000_000, 2.0), true);
    assert_eq!(failed(&over), vec!["instructions"]);
}

#[test]
fn peak_memory_may_grow_by_exactly_ten_percent_and_no_more() {
    let at_limit = perf_gate::judge(&baseline(), &measured(1_000_000, 2_200_000, 2.0), true);
    assert_eq!(failed(&at_limit), Vec::<&str>::new());

    let over = perf_gate::judge(&baseline(), &measured(1_000_000, 2_200_001, 2.0), true);
    assert_eq!(failed(&over), vec!["peak memory"]);
}

#[test]
fn peak_memory_has_an_absolute_cap_of_ten_million_bytes() {
    // A baseline already near the cap: growth within 10% still fails past it.
    let near_cap = Baseline {
        peak_memory: MEMORY_CAP - 100,
        ..baseline()
    };
    let within_growth_but_over_cap =
        perf_gate::judge(&near_cap, &measured(1_000_000, MEMORY_CAP + 1, 2.0), true);
    assert_eq!(failed(&within_growth_but_over_cap), vec!["peak memory"]);

    let at_cap = perf_gate::judge(&near_cap, &measured(1_000_000, MEMORY_CAP, 2.0), true);
    assert_eq!(failed(&at_cap), Vec::<&str>::new());
    assert_eq!(MEMORY_CAP, 10_000_000);
}

#[test]
fn the_time_ratio_is_gated_only_when_time_is_asked_for() {
    let slow = measured(1_000_000, 2_000_000, 3.0);

    let with_time = perf_gate::judge(&baseline(), &slow, true);
    assert_eq!(failed(&with_time), vec!["time ratio"]);

    // `just install` gates on work done only (ADR 0017).
    let without_time = perf_gate::judge(&baseline(), &slow, false);
    assert_eq!(failed(&without_time), Vec::<&str>::new());
    assert_eq!(without_time.len(), 2);
}

#[test]
fn the_time_ratio_may_grow_by_ten_percent_and_no_more() {
    // The baseline's ratio is 2.0, so 10% more is 2.2.
    let at_limit = perf_gate::judge(&baseline(), &measured(1_000_000, 2_000_000, 2.2), true);
    assert_eq!(failed(&at_limit), Vec::<&str>::new());

    let over = perf_gate::judge(&baseline(), &measured(1_000_000, 2_000_000, 2.21), true);
    assert_eq!(failed(&over), vec!["time ratio"]);
}

#[test]
fn faster_than_the_baseline_passes() {
    let outcomes = perf_gate::judge(&baseline(), &measured(500_000, 1_000_000, 1.0), true);
    assert_eq!(failed(&outcomes), Vec::<&str>::new());
}

#[test]
fn every_failure_is_reported_not_only_the_first() {
    let outcomes = perf_gate::judge(&baseline(), &measured(2_000_000, 4_000_000, 4.0), true);
    assert_eq!(
        failed(&outcomes),
        vec!["instructions", "peak memory", "time ratio"]
    );
}

// The re-measure: a failing work check is measured once more.

/// Judges `first`, with `second` as the answer to a re-measure, and says how
/// many times the re-measure was asked for.
fn with_remeasure(first: Measured, second: Measured) -> (perf_gate::Verdict, usize) {
    let asked = Cell::new(0);
    let verdict = perf_gate::judge_with_remeasure(&baseline(), &first, true, || {
        asked.set(asked.get() + 1);
        Ok(second)
    })
    .expect("no error");
    (verdict, asked.get())
}

#[test]
fn a_passing_first_measurement_is_not_measured_again() {
    let (verdict, asked) = with_remeasure(
        measured(1_000_000, 2_000_000, 2.0),
        measured(9_000_000, 9_000_000, 2.0),
    );
    assert_eq!(asked, 0);
    assert!(!verdict.remeasured);
    assert_eq!(failed(&verdict.outcomes), Vec::<&str>::new());
}

#[test]
fn a_failure_that_does_not_repeat_passes_and_says_it_was_measured_again() {
    // Instructions 10% and one over the first time, the baseline's own the
    // second time.
    let (verdict, asked) = with_remeasure(
        measured(1_100_001, 2_000_000, 2.0),
        measured(1_000_000, 2_000_000, 2.0),
    );
    assert_eq!(asked, 1);
    assert!(verdict.remeasured);
    assert_eq!(failed(&verdict.outcomes), Vec::<&str>::new());
}

#[test]
fn a_failure_that_repeats_fails() {
    let (verdict, asked) = with_remeasure(
        measured(1_000_000, 2_200_001, 2.0),
        measured(1_000_000, 2_300_000, 2.0),
    );
    assert_eq!(asked, 1);
    assert!(verdict.remeasured);
    assert_eq!(failed(&verdict.outcomes), vec!["peak memory"]);
}

#[test]
fn the_time_ratio_is_not_measured_again() {
    // Only the time ratio fails: nothing to re-measure, and the ratio stands.
    let (verdict, asked) = with_remeasure(
        measured(1_000_000, 2_000_000, 3.0),
        measured(1_000_000, 2_000_000, 1.0),
    );
    assert_eq!(asked, 0);
    assert!(!verdict.remeasured);
    assert_eq!(failed(&verdict.outcomes), vec!["time ratio"]);

    // Work fails the first time and passes the second, with the ratio still
    // over: the ratio from the first measurement is the one judged.
    let (verdict, asked) = with_remeasure(
        measured(2_000_000, 2_000_000, 3.0),
        measured(1_000_000, 2_000_000, 1.0),
    );
    assert_eq!(asked, 1);
    assert_eq!(failed(&verdict.outcomes), vec!["time ratio"]);
}

#[test]
fn an_error_while_measuring_again_is_an_error() {
    let result = perf_gate::judge_with_remeasure(
        &baseline(),
        &measured(2_000_000, 2_000_000, 2.0),
        false,
        || Err("could not run".to_string()),
    );
    assert_eq!(result.expect_err("an error"), "could not run");
}

// The baseline file.

/// A hook baseline: Claude Code's run, gated on work and time, Codex's, on
/// work alone, and each provider's redirected one.
fn hook_baseline() -> HookBaseline {
    HookBaseline {
        claude: Baseline {
            instructions: 16_400_000,
            peak_memory: 1_131_000,
            time_ratio: 1.5,
        },
        codex: WorkBaseline {
            instructions: 17_000_000,
            peak_memory: 1_200_000,
        },
        claude_redirect: WorkBaseline {
            instructions: 18_000_000,
            peak_memory: 1_300_000,
        },
        codex_redirect: WorkBaseline {
            instructions: 19_000_000,
            peak_memory: 1_400_000,
        },
    }
}

#[test]
fn the_baseline_is_read_from_toml() {
    let text = "[claude]\ninstructions = 16400000\npeak_memory = 1131000\ntime_ratio = 1.5\n\n\
                [codex]\ninstructions = 17000000\npeak_memory = 1200000\n\n\
                [claude_redirect]\ninstructions = 18000000\npeak_memory = 1300000\n\n\
                [codex_redirect]\ninstructions = 19000000\npeak_memory = 1400000\n";
    assert_eq!(HookBaseline::parse(text).expect("parses"), hook_baseline());
}

#[test]
fn a_written_baseline_reads_back_the_same() {
    let text = hook_baseline().render();
    assert!(text.starts_with('#'), "the file explains itself:\n{text}");
    assert_eq!(HookBaseline::parse(&text).expect("parses"), hook_baseline());
}

#[test]
fn a_baseline_missing_a_case_or_a_field_or_with_an_unknown_one_is_an_error() {
    let claude = "[claude]\ninstructions = 1\npeak_memory = 2\ntime_ratio = 1.0\n";
    let work = |name: &str| format!("[{name}]\ninstructions = 1\npeak_memory = 2\n");
    let (for_claude, for_codex) = (work("claude_redirect"), work("codex_redirect"));
    let redirects = format!("{for_claude}{for_codex}");
    let codex = &format!("{redirects}{}", work("codex"));
    assert!(HookBaseline::parse(&format!("{claude}{codex}")).is_ok());
    // A case missing.
    assert!(HookBaseline::parse(claude).is_err());
    assert!(HookBaseline::parse(codex).is_err());
    assert!(HookBaseline::parse(&format!("{claude}{redirects}")).is_err());
    for redirect in [for_claude, for_codex] {
        let codex = work("codex");
        assert!(HookBaseline::parse(&format!("{claude}{codex}{redirect}")).is_err());
    }
    // Claude Code's run without its time ratio.
    assert!(
        HookBaseline::parse(&format!(
            "[claude]\ninstructions = 1\npeak_memory = 2\n{codex}"
        ))
        .is_err()
    );
    // A field neither case has, and a time ratio for Codex's, which is not
    // gated on time.
    assert!(HookBaseline::parse(&format!("{claude}extra = 3\n{codex}")).is_err());
    assert!(HookBaseline::parse(&format!("{claude}{codex}time_ratio = 1.0\n")).is_err());
    // The flat file of a single case, from before Codex had a run.
    assert!(HookBaseline::parse("instructions = 1\npeak_memory = 2\ntime_ratio = 1.0\n").is_err());
    assert!(HookBaseline::parse("not toml at all").is_err());
}

// The statusline (ADR 0020): a Claude Code render and a Codex read, each
// gated on work done alone.

fn work(instructions: u64, peak_memory: u64) -> Usage {
    Usage {
        instructions,
        peak_memory,
    }
}

fn statusline_baseline() -> StatuslineBaseline {
    StatuslineBaseline {
        claude: WorkBaseline {
            instructions: 30_000_000,
            peak_memory: 2_000_000,
        },
        codex: WorkBaseline {
            instructions: 400_000,
            peak_memory: 3_000_000,
        },
    }
}

#[test]
fn a_codex_read_costs_the_difference_between_many_reads_and_none_shared_out() {
    // 200 reads cost 4,000,000 instructions over a process that served none.
    assert_eq!(perf_gate::per_read(5_000_000, 1_000_000, 200), 20_000);
    // A fraction of an instruction is dropped.
    assert_eq!(perf_gate::per_read(1_000_301, 1_000_000, 100), 3);
    // Noise can make the process with no reads the dearer one: no read is
    // then charged anything, rather than wrapping round.
    assert_eq!(perf_gate::per_read(1_000_000, 1_000_050, 100), 0);
}

#[test]
fn a_statusline_case_may_grow_by_ten_percent_and_no_more() {
    let baseline = &statusline_baseline().codex;
    assert_eq!(
        failed(&perf_gate::judge_work(baseline, &work(440_000, 3_300_000))),
        Vec::<&str>::new()
    );
    assert_eq!(
        failed(&perf_gate::judge_work(baseline, &work(440_001, 3_300_000))),
        vec!["instructions"]
    );
    assert_eq!(
        failed(&perf_gate::judge_work(baseline, &work(440_000, 3_300_001))),
        vec!["peak memory"]
    );
}

#[test]
fn a_statusline_case_has_the_same_memory_cap_of_ten_million_bytes() {
    let baseline = WorkBaseline {
        instructions: 1_000_000,
        peak_memory: 9_500_000,
    };
    assert_eq!(
        failed(&perf_gate::judge_work(
            &baseline,
            &work(1_000_000, MEMORY_CAP)
        )),
        Vec::<&str>::new()
    );
    assert_eq!(
        failed(&perf_gate::judge_work(
            &baseline,
            &work(1_000_000, MEMORY_CAP + 1)
        )),
        vec!["peak memory"]
    );
}

#[test]
fn a_statusline_case_that_fails_once_is_measured_again_and_the_second_decides() {
    let baseline = &statusline_baseline().claude;
    let asked = Cell::new(0);
    let verdict =
        perf_gate::judge_work_with_remeasure(baseline, &work(40_000_000, 2_000_000), || {
            asked.set(asked.get() + 1);
            Ok(work(30_000_000, 2_000_000))
        })
        .expect("judged");
    assert_eq!(asked.get(), 1);
    assert!(verdict.remeasured);
    assert_eq!(failed(&verdict.outcomes), Vec::<&str>::new());

    let verdict =
        perf_gate::judge_work_with_remeasure(baseline, &work(30_000_000, 2_000_000), || {
            panic!("a passing case is not measured again")
        })
        .expect("judged");
    assert!(!verdict.remeasured);
}

#[test]
fn the_statusline_baseline_is_read_from_toml() {
    let text = "[claude]\ninstructions = 30000000\npeak_memory = 2000000\n\n\
                [codex]\ninstructions = 400000\npeak_memory = 3000000\n";
    assert_eq!(
        StatuslineBaseline::parse(text).expect("parses"),
        statusline_baseline()
    );
}

#[test]
fn a_written_statusline_baseline_reads_back_the_same() {
    let text = statusline_baseline().render();
    assert!(text.starts_with('#'), "the file explains itself:\n{text}");
    assert_eq!(
        StatuslineBaseline::parse(&text).expect("parses"),
        statusline_baseline()
    );
}

#[test]
fn a_statusline_baseline_missing_a_case_or_with_an_unknown_field_is_an_error() {
    assert!(StatuslineBaseline::parse("[claude]\ninstructions = 1\npeak_memory = 2\n").is_err());
    assert!(
        StatuslineBaseline::parse(
            "[claude]\ninstructions = 1\npeak_memory = 2\ntime_ratio = 1.0\n\
             [codex]\ninstructions = 1\npeak_memory = 2\n"
        )
        .is_err()
    );
}

// What the two benchmark programs share around their measurements.

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

#[test]
fn a_benchmark_program_is_told_what_to_run_and_which_binary_in_either_order() {
    use perf_gate::harness::{Mode, parse_args};
    use std::path::PathBuf;

    assert_eq!(
        parse_args(args(&["work", "--binary", "target/release/babylon"])),
        Ok((Mode::Work, PathBuf::from("target/release/babylon")))
    );
    // `cargo bench` adds `--bench` of its own.
    assert_eq!(
        parse_args(args(&["--binary", "/b", "full", "--bench"])),
        Ok((Mode::Full, PathBuf::from("/b")))
    );
    assert_eq!(
        parse_args(args(&["record", "--binary", "/b"])),
        Ok((Mode::Record, PathBuf::from("/b")))
    );
    assert_eq!(
        parse_args(args(&["--binary", "/b"])),
        Err("say what to run: full, work or record".to_string())
    );
    assert_eq!(
        parse_args(args(&["full"])),
        Err("--binary <path> is required".to_string())
    );
    assert_eq!(
        parse_args(args(&["full", "--binary"])),
        Err("--binary needs a path".to_string())
    );
    assert_eq!(
        parse_args(args(&["full", "--fast"])),
        Err("unknown argument `--fast`".to_string())
    );
}

#[test]
fn the_work_of_several_runs_is_the_smallest_of_each_figure_beside_the_median() {
    use perf_gate::harness::{WORK_RUNS, Work};

    // Run n of 15 uses 1000 + n instructions and 5000 - n bytes: the
    // smallest are run 1's 1001 and run 15's 4985, the median run 8's 1008.
    let mut run = 0;
    let work = Work::of_runs(|| {
        run += 1;
        Ok(Usage {
            instructions: 1000 + run,
            peak_memory: 5000 - run,
        })
    });

    assert_eq!(WORK_RUNS, 15);
    assert_eq!(
        work,
        Ok(Work {
            instructions: 1001,
            median_instructions: 1008,
            peak_memory: 4985,
        })
    );
    // One run that cannot be measured fails the lot.
    assert_eq!(
        Work::of_runs(|| Err("no counters".to_string())),
        Err("no counters".to_string())
    );
}

#[test]
fn a_run_starts_by_reading_the_baseline_unless_it_records_one() {
    use perf_gate::harness::{Mode, start};

    // This test's own source stands in for the binary: a file that exists.
    let binary = Path::new(file!());
    let binary = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(binary);
    let committed = concat!(env!("CARGO_MANIFEST_DIR"), "/benches/baseline.toml");

    assert!(matches!(
        start(&Mode::Work, &binary, committed, HookBaseline::parse),
        Ok(Some(_))
    ));
    assert_eq!(
        start(
            &Mode::Record,
            &binary,
            "/nowhere/baseline.toml",
            HookBaseline::parse
        ),
        Ok(None)
    );
    let missing = start(
        &Mode::Full,
        &binary,
        "/nowhere/baseline.toml",
        HookBaseline::parse,
    );
    assert!(
        missing.as_ref().is_err_and(|error| error
            .starts_with("cannot read the baseline /nowhere/baseline.toml: ")
            && error.ends_with("; record one with `just bench-baseline`")),
        "{missing:?}"
    );
    assert_eq!(
        start(&Mode::Full, &binary, committed, |_| Err::<HookBaseline, _>(
            "bad".to_string()
        )),
        Err(format!("{committed} is not a valid baseline: bad"))
    );
    assert_eq!(
        start(
            &Mode::Record,
            Path::new("/nowhere/babylon"),
            committed,
            HookBaseline::parse
        ),
        Err("/nowhere/babylon does not exist; build it with `cargo build --release`".to_string())
    );
}

// Running the measured program with a deadline.

/// `sh -c script`.
fn shell(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    command
}

#[test]
fn a_server_that_answers_each_line_as_it_comes_is_answered_and_ends() {
    let mut server = Server::start(&mut shell(
        "while read -r line; do echo \"got $line\"; done",
    ))
    .expect("the server starts");
    let deadline = Duration::from_secs(20);

    assert_eq!(server.ask("one", deadline), Ok("got one".to_string()));
    assert_eq!(server.ask("two", deadline), Ok("got two".to_string()));
    assert!(server.finish(deadline).is_ok_and(|status| status.success()));
}

/// A server that keeps its replies until its input ends answers nothing
/// while it is waited for; the wait ends at the deadline.
#[test]
fn a_server_that_answers_only_when_its_input_ends_fails_at_the_deadline() {
    let mut server = Server::start(&mut shell("while read -r line; do :; done; echo late"))
        .expect("the server starts");
    let started = Instant::now();

    let reply = server.ask("one", Duration::from_millis(300));

    assert_eq!(
        reply,
        Err("it did not answer within 0.3 seconds".to_string())
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_server_that_does_not_end_when_its_input_ends_fails_at_the_deadline() {
    let mut server = Server::start(&mut shell(
        "while read -r line; do :; done; while :; do :; done",
    ))
    .expect("the server starts");
    let started = Instant::now();

    let ended = server.finish(Duration::from_millis(300));

    assert_eq!(
        ended,
        Err("it did not end within 0.3 seconds once its input ended".to_string())
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_program_run_to_its_end_gives_its_output() {
    let output = output_within(
        &mut shell("echo out; echo err >&2"),
        Duration::from_secs(20),
    )
    .expect("it ends");

    assert!(output.status.success());
    assert_eq!(
        (&output.stdout[..], &output.stderr[..]),
        (&b"out\n"[..], &b"err\n"[..])
    );
}

/// A run whose wall-clock time is taken gives its exit status, and one
/// that hangs is stopped at the deadline, not waited for for ever.
#[test]
fn a_timed_run_gives_its_exit_status_and_one_that_hangs_is_stopped_at_the_deadline() {
    let ended = status_within(&mut shell("exit 3"), Duration::from_secs(20)).expect("it ends");
    assert_eq!(ended.code(), Some(3));

    let started = Instant::now();
    let hung = status_within(
        shell("while :; do :; done").stdout(Stdio::null()),
        Duration::from_millis(300),
    );

    assert!(
        hung.as_ref()
            .is_err_and(|error| error.ends_with("did not end within 0.3 seconds")),
        "{hung:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

/// A program that hangs under another, as the statusline under
/// `/usr/bin/time`, is stopped at the deadline, the one under it too.
#[test]
fn a_program_that_hangs_is_stopped_at_the_deadline_with_the_one_it_started() {
    let pid_file = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("perf-gate-hang-{}", std::process::id()));
    let _ = fs::remove_file(&pid_file);
    let started = Instant::now();

    let output = output_within(
        &mut shell(&format!(
            "/bin/sh -c 'echo $$ > {}; while :; do :; done'; echo never",
            pid_file.display()
        )),
        // Long enough for the program under it to start on a busy machine.
        Duration::from_secs(2),
    );

    assert!(
        output
            .as_ref()
            .is_err_and(|error| error.ends_with("did not end within 2 seconds")),
        "{output:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid = fs::read_to_string(&pid_file).expect("the program under it started");
    let _ = fs::remove_file(&pid_file);
    // Signal 0 only asks whether the process is there. A killed process
    // can linger a moment until its new parent collects it.
    let gone = (0..100).any(|_| {
        let there = Command::new("/bin/kill")
            .args(["-s", "0", pid.trim()])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if there {
            thread::sleep(Duration::from_millis(20));
        }
        !there
    });
    assert!(
        gone,
        "the program under it, {}, is still running",
        pid.trim()
    );
}

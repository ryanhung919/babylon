# The performance gate

Claude Code and Codex run `babylon hook` before every tool call, so its cost is paid thousands of times a day. [ADR 0017](adr/0017-performance-gated-on-load-independent-measures.md) sets budgets for it, and `just bench` checks them. The machine is often busy running several agents at once, so a plain "must take under 10 ms" check would fail at random. Instead the performance gate uses measures that load barely moves, and prints the wall-clock times without judging them.

What is measured: the release `babylon hook claude`, fed a recorded Claude Code `PreToolUse` payload (`crates/babylon/tests/fixtures/claude-code/2.1.352/pre-tool-use-bash.json`) from a project directory, in a temporary home laid out as `babylon install` leaves one: the binary copied into a release folder, run through the stable symlink `~/.local/bin/babylon`, an install record whose installation identity names that release, a registry, and the registry snapshot a first hook run wrote. That is the real path an installed hook takes when it is in scope: it trusts the identity, compares the registry with the snapshot, writes nothing and decides "allow, nothing to say". The same run is measured a second time as Codex makes it: `babylon hook codex`, fed Codex's recorded `PreToolUse` (`crates/babylon/tests/fixtures/codex/0.179.0/pre-tool-use-bash.json`) from the same project directory. Each provider's run has its own baseline, and Codex's is gated on instructions and peak memory only. A second run per provider has the same payload with `mkdir idea && cd idea && uv init`, run in the projects root: the one kind of line that command policy reads twice, which it refuses with the `babylon init` command to run. It has a baseline of its own and is gated on instructions and peak memory. The benchmark refuses to measure if the fixture falls out of scope or the snapshot does not carry the installation identity, since either would measure a cheaper path. The benchmark program is `crates/babylon/benches/hook.rs`, and the pass-or-fail rules are in `crates/babylon/benches/perf_gate/mod.rs`, with tests in `crates/babylon/tests/perf_gate.rs`.

## Reading the benchmark output

```text
Work done (gated). The smallest of 15 runs: other programs can add instructions to a run, never remove them
  instructions       19454620   `hook claude`, smallest run (gated); median of the runs 19595035
                     12616143   an empty program, smallest run (the cost of starting any process)
                      6838477   the hook's own work, the difference
                     19424785   `hook codex`, smallest run (gated); median of the runs 19572340
  peak memory         1179984   bytes (1.13 MiB), `hook claude`, cap 10000000 bytes
  peak memory         1179984   bytes (1.13 MiB), `hook codex`, cap 10000000 bytes
  Claude Code hook, redirecting: instructions 18710825 (median 18794662), peak memory 1196368 bytes
  Codex hook, redirecting: instructions 18714300 (median 18805679), peak memory 1179960 bytes

Time. 300 runs each of the hook and an empty program, alternating
  time ratio             1.25   hook / empty program, medians 1.87 ms / 1.49 ms (gated)
  Absolute times of the hook, never gated:
    p50       1.87 ms
    p95       1.91 ms   quiet-machine target 10 ms
    p99       1.95 ms   quiet-machine target 20 ms
    load average (1, 5, 15 minutes) when timing ended: 2.93 3.37 16.66

Performance gate against the committed baseline (a regression beyond 10% fails)
  Claude Code hook
    pass  instructions  ...
    pass  peak memory   ...
    pass  time ratio    ...
  Codex hook
    pass  instructions  ...
    pass  peak memory   ...
  Claude Code hook, redirecting
    pass  instructions  ...
    pass  peak memory   ...
  Codex hook, redirecting
    pass  instructions  ...
    pass  peak memory   ...
```

- **Instructions** are how many CPU instructions the process executed, counted by the operating system and read from `/usr/bin/time -l` (which needs no special privileges). Load does not change how many instructions *this* program needs, but a busy machine can add some to a run (interrupts and page faults handled on the process's behalf). It can only add, never remove, so the performance gate uses the *smallest* of 15 runs, and the output prints the median of the same runs beside it to show how much noise that avoids. The count includes the cost of starting any process at all, so the output also shows an empty program's count and the difference, which is the hook's own work. The performance gate limits the *whole* count, as ADR 0017 says, so it is a coarse check: the hook's own work is about a third of it, and the whole count only crosses 10% when that work has grown by more than a quarter.
- **Peak memory** is the most memory the process held at once (macOS calls it the *peak memory footprint*). It must stay within 10% of the baseline and under an absolute cap of 10 MB (10,000,000 bytes).
- **Time ratio** is the hook's median run time divided by an empty program's, for Claude Code's run only. The two are run alternately, hook, empty, empty, hook, and so on, so when the machine gets busy it slows both, and the ratio holds. It must stay within 10% of the baseline's.
- **p50, p95 and p99** are the hook's median, 95th-percentile and 99th-percentile times: the time that 50%, 95% and 99% of runs finished within. They are printed with the load average and never fail the run, because on a busy machine they say more about the machine than about Babylon. Read them against the targets (p95 at most 10 ms, p99 at most 20 ms) only when the load average is low; when it is high, expect them to be several times slower than on a quiet machine. The *load average* is the average number of programs waiting for a CPU over the last 1, 5 and 15 minutes: above the number of CPU cores (8 here), the machine is busy.
- **The performance gate** is the last block, with two groups per provider: one for the no-op run, one for the line that is redirected. Each line is `pass` or `FAIL` with what was measured and what was allowed. A failing run exits with status 1 and says what to do.

**Known costs.** Part of the hook's cost is not its own work but the cost of starting the program. Since activation and rollback (the install self-test, in `crates/babylon/src/self_test.rs`), the `babylon` binary uses Rust's `std::process::Command` to start other programs. Linking it makes macOS's dynamic loader bind about 26 more system functions every time the program starts, hook runs included, though a hook never starts another program. That costs about 1.5 million instructions, about 0.1 ms, measured as the rise from 15.8 to 17.3 million instructions and from a time ratio of 1.18 to 1.25. The baseline recorded then, 17.5 million, also counts the comparison of the registry with its snapshot that every installed hook makes, about 0.2 million more, which the benchmark's fixture measures since it took the shape install leaves. The start-up cost was accepted and recorded in the baseline: avoiding it would need `unsafe` code or a separate hook binary, and `babylon doctor` must start programs anyway. Ticket #19's health checks then grew the binary from about 819 KB to 918 KB, and the fixes after its review to about 935 KB. Loading the larger binary at start costs about 0.55 million instructions on every hook start. `babylon --version` alone shows the same rise, and no health work runs on the `PreToolUse` path. That cost was accepted too, and the baseline was re-recorded at 18.1 million. The absolute quiet-machine targets still hold with a wide margin: p95 1.91 ms against 10 ms, and p99 1.95 ms against 20 ms, at a load average of about 3. Codex's run was first recorded later, at 18.36 million, in a session where Claude Code's measured 18.29 million against its committed 18.06: the two runs differ by about 0.07 million, and Claude Code's baseline was kept as it was.

The *baseline* is `crates/babylon/benches/baseline.toml`: the numbers a no-op hook measured when it was last recorded, under `[claude]` and `[codex]`, one table per provider. The redirected runs are under `[claude_redirect]` and `[codex_redirect]`. It changes only through `just bench-baseline`, so a change to it is a deliberate commit that a reviewer sees. Run that recipe when the hook has genuinely become more expensive for a reason you accept, not to make a failing performance gate pass.

A busy machine can disturb a run for a while, so a failing instructions or peak-memory check is measured once more, from scratch, after a 10 second wait, and the performance gate fails only if the second attempt fails too. When that happens the output says which provider's run `exceeded the limit; re-measured`, and the heading line of that provider's group in the verdict ends `, on the second attempt`. A real regression fails both attempts. The time ratio is never re-measured.

`just install` runs only the instructions-and-memory half of the performance gate (`work` in the benchmark program), so installing while other agents are working does not fail on timing.

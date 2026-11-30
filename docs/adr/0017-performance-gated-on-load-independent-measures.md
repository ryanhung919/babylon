---
status: accepted
---
# Performance is gated on load-independent measures, not on wall-clock time

The development machine runs many agents at once, and its load average was 85 when this was decided, so a fixed millisecond threshold would fail at random. Budgets are therefore enforced on measures that load barely moves, and wall-clock time is reported without gating.

- **Work done.** macOS reports instructions executed and peak memory per process. `just bench` compares both against a baseline file committed in the repository and fails on a regression beyond 10%. Peak memory also has an absolute cap of 10 MB.
- **Relative time.** Each run interleaves the hook with an empty reference binary and gates on the ratio, because load slows both alike. The ratio is set from the first measurements.
- **Absolute time is reported, not gated.** The targets are p95 at or below 10 ms and p99 at or below 20 ms for a no-op hook and a statusline render on a quiet machine, printed with the load average at the time. First-touch cost is measured separately and has no target until there is data.

## Consequences

- `babylon install` checks only the work-done gate before activating a binary, so installing during heavy agent work does not fail spuriously.
- The baseline file changes only by a deliberate commit, which makes a performance regression visible in review.
- The gates are specific to macOS on Apple Silicon, the only supported platform.

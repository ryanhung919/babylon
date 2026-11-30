# Statusline specification

`statusline` renders two lines under Claude Code's prompt from the JSON telemetry Claude Code passes on stdin. It is a separate executable from `babylon`, shares no code or configuration with the harness, and leaves Claude Code's native footer untouched.

## Layout

```
Opus 5.5 │ High │ dragunov │ research-engine
ctx 73% │ 5h 62% · Tue 03:00 │ 7d 14% · Tue 18:00 │ cache 42m
```

- `│` separates groups. `·` separates a quota from its reset time.
- Every percentage is remaining capacity, never consumed capacity.
- One font size and weight throughout: no bold, backgrounds, icons, Powerline segments or progress bars.

## Segments

| Segment | Source field | Rendering |
|---|---|---|
| Model | `model.display_name` | Verbatim. |
| Effort | `effort.level` | Session level, capitalised (`High`). Subagent and skill effort is never shown. |
| Repository | `workspace.repo.name` | Verbatim. Falls back to the last component of `workspace.project_dir`. |
| Worktree | `workspace.git_worktree` | Shown only when present, which is only inside a linked worktree. The main checkout shows the repository alone. |
| `ctx` | `context_window.remaining_percentage` | Rounded down to a whole percent. |
| `5h` | `rate_limits.five_hour` | `100 - used_percentage`, rounded down, then `·` and the reset time from `resets_at`. |
| `7d` | `rate_limits.seven_day` | As `5h`. |
| `cache` | `prompt_cache.expires_at` | Minutes until the prompt cache goes cold, rounded up, two digits (`42m`, `01m`). `00m` only when the cache has expired. |

Reset times are absolute, in the system's local timezone, as an English three-letter weekday and 24-hour time (`Tue 03:00`). They come from telemetry and are never assumed from a fixed schedule. No countdowns.

## Colour

Three colours, emitted as the terminal's own palette so the theme decides the hue: default foreground, ANSI yellow (warning) and ANSI red (critical). No hex values and no colour configuration. Only the value token is coloured (`62%`, `42m`); labels, separators and reset times stay default.

| Value | Default | Yellow | Red |
|---|---|---|---|
| `ctx`, `5h`, `7d` remaining | above 25% | 25% or below | 10% or below |
| `cache` | above 10 minutes | 1 to 10 minutes | expired |

A session on a 5-minute cache TTL therefore always shows yellow or red.

## Missing and stale telemetry

A missing value is never shown as zero.

- **Line 2 keeps its four groups.** An absent value renders as `—` (`5h —`), so the layout does not shift. An absent reset time is dropped along with its `·`.
- **Line 1 omits absent segments.**
- **A quota whose `resets_at` has passed is stale.** It renders as `—` with no reset time until new telemetry arrives.
- **A cache with no expiry reported** renders as `cache —`.
- **Malformed or empty input** renders line 1 as `—` and line 2 as four placeholder groups. The exit status is always 0.

## Narrow terminals

Width comes from the `COLUMNS` environment variable. When line 2 does not fit, parts are dropped in this order: the `7d` reset time, the `5h` reset time, then the `cache` group. When line 1 does not fit, the effort segment is dropped, then the model. Nothing wraps and no token is cut. If `COLUMNS` is absent, both lines render in full.

## Refresh

Claude Code re-runs the command on its own events, including when a `resets_at` or `expires_at` passes. `refreshInterval` is set to 60 seconds so the cache countdown advances while the session is idle.

## Constraints

- One short-lived process per render: no daemon, polling, subprocess, network request, async runtime or LLM call.
- Reads stdin and environment variables only. No configuration file, state file, registry, transcript or credential is read, and nothing is written.
- The payload is parsed once, in one Claude-specific function that produces the values the renderer uses, so another provider's telemetry can be added without touching rendering. Unknown fields are ignored.
- Control characters and escape sequences in payload strings are stripped before output, so telemetry cannot inject terminal sequences.
- Raw telemetry is never logged.
- A statusline failure never blocks the session.

## Performance budgets

Candidate targets, measured on the release ARM64 binary on the development machine with realistic payloads, cold and warm, and with concurrent sessions:

- Render p95 at or below 10 ms.
- Peak resident memory at or below 10 MB.

## Installation

`babylon install` points the `statusLine` setting at the stable `statusline` path and sets `refreshInterval`. It replaces the existing statusline only with explicit authorization and saves the original for uninstall (ADR 0008).

## Not shown

- **Cost.** No API-equivalent cost, cache rebuild cost or pricing table. Subscription usage is represented by the quota groups alone.
- **Branch** in the main checkout.
- **Other providers.** Only Claude Code is supported.

## Verified on Claude Code 2.1.332

- Every source field above was observed in a real payload. `rate_limits.*` carries `used_percentage` and `resets_at` in epoch seconds; `prompt_cache` carries `ttl` and `expires_at` in epoch seconds.
- The first payload of a session has no `rate_limits` or `prompt_cache`, and `context_window.remaining_percentage` is null.
- `workspace.git_worktree` is the worktree's name and is absent in the main checkout.
- `workspace.repo.name` is taken from the remote, so it can differ from the directory name.
- `COLUMNS` and `LINES` are set when the terminal has a size. Standard input and output are not a terminal.
- The VS Code terminal palette maps ANSI yellow to `#e8c96b` and ANSI red to `#d47563`. Ghostty's `Claude Dark` palette has not been inspected.

## Acceptance tests

Golden-output tests over payload fixtures, with expected output written by hand:

- A full payload, a first-of-session payload, and a linked-worktree payload.
- Threshold edges: 26, 25, 11 and 10 percent remaining; cache at 601, 600, 1 and 0 seconds.
- A quota whose reset time has passed.
- Each narrow-width step for both lines, and `COLUMNS` absent.
- Malformed JSON, empty input, unknown fields, and strings containing escape sequences.

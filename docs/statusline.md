# Statusline specification

`statusline` shows the same two lines in every supported provider, Claude Code and Codex, from the telemetry that provider supplies. It is a separate executable from `babylon` and does not depend on it; both use the small `babylon-core` library (ADR 0020). What is shown and every rule for showing it are shared; each provider has a thin adapter that reads its telemetry, speaks its transport and writes its output medium.

| Provider | Command | Transport | Output |
|---|---|---|---|
| Claude Code | `statusline claude` | Run once per render, payload on stdin | ANSI text, two lines |
| Codex | `statusline codex` | stdio MCP server, one `resources/read` per refresh, snapshot in the request | JSON UI tree |

## Layout

```
Opus 5.5 │ High │ dragunov │ research-engine
ctx 73% │ 5h 62% · Tue 03:00 │ 7d 14% · Tue 18:00 │ cache 42m
```

- `│` separates groups. `·` separates a quota from its reset time.
- Every percentage is remaining capacity, never consumed capacity.
- One font size and weight throughout: no bold, backgrounds, icons, Powerline segments or progress bars.

## Segments

| Segment | Rendering |
|---|---|
| Model | Verbatim. |
| Effort | Session level, first letter capitalised (`High`). Subagent and skill effort is never shown. |
| Repository | Verbatim. |
| Worktree | Shown only inside a linked worktree. The main checkout shows the repository alone. |
| `ctx` | Remaining context, rounded down to a whole percent. |
| `5h` | Remaining five-hour allowance, `100 - used`, rounded down and never below 0, then `·` and the reset time. |
| `7d` | As `5h`, for the seven-day allowance. |
| `cache` | Minutes until the prompt cache goes cold, rounded up, two digits (`42m`, `01m`). `00m` only when the cache has expired. |

Reset times are absolute, in the system's local timezone, as an English three-letter weekday and 24-hour time (`Tue 03:00`). They come from telemetry and are never assumed from a fixed schedule. No countdowns.

### Sources

| Segment | Claude Code payload | Codex snapshot (`com.openai/codex-statusline-state`) |
|---|---|---|
| Model | `model.display_name` | `thread.model.display_name` |
| Effort | `effort.level` | `thread.model.reasoning_level` |
| Repository | `workspace.repo.name`, else the last component of `workspace.project_dir` | Read from the git files of `thread.workspace.cwd`: the same name Claude Code shows for that checkout |
| Worktree | `workspace.git_worktree` | Read from the git files of `thread.workspace.cwd`: the same name Claude Code shows for that worktree |
| `ctx` | `context_window.remaining_percentage` | `100 - thread.usage.context.used_percentage` |
| `5h` | `rate_limits.five_hour`: `used_percentage`, `resets_at` | The `account.rate_limits` window whose `window_minutes` is 300: `used_percent`, `resets_at` |
| `7d` | `rate_limits.seven_day` | The window whose `window_minutes` is 10080 |
| `cache` | `prompt_cache.expires_at` | Not reported: the group is not shown |

## Colour

Three colours, taken from the terminal's own palette so the theme decides the hue: default foreground, yellow (warning) and red (critical). No hex values and no colour configuration. Only the value token is coloured (`62%`, `42m`); labels, separators and reset times stay default.

| Value | Default | Yellow | Red |
|---|---|---|---|
| `ctx`, `5h`, `7d` remaining | above 25% | 25% or below | 10% or below |
| `cache` | above 10 minutes | 1 to 10 minutes | expired |

A session on a 5-minute cache TTL therefore always shows yellow or red.

- **Claude Code:** ANSI yellow and ANSI red escape sequences.
- **Codex:** a `text` element with `color` `yellow` or `red`; a default value has no `color`.

## Missing and stale telemetry

A missing value is never shown as zero.

- **Line 2 keeps every group its provider reports.** An absent value renders as `—` (`5h —`), so the layout does not shift. An absent reset time is dropped along with its `·`. A group the provider never reports (Codex's `cache`) is not shown at all.
- **Line 1 omits absent segments.**
- **A quota whose reset time has passed is stale.** It renders as `—` with no reset time until new telemetry arrives.
- **A cache with no expiry reported** renders as `cache —` (Claude Code).
- **Malformed or empty input** renders line 1 as `—` and line 2 as its provider's placeholder groups. Claude Code: the exit status is always 0. Codex: the read is still answered with a valid tree; Codex stops reading a provider after an invalid response.

## Narrow terminals

- **Claude Code:** width comes from the `COLUMNS` environment variable. When line 2 does not fit, parts are dropped in this order: the `7d` reset time, the `5h` reset time, then the `cache` group. When line 1 does not fit, the effort segment is dropped, then the model. Nothing wraps and no token is cut. If `COLUMNS` is absent, both lines render in full.
- **Codex:** the snapshot carries no width, so nothing is dropped; Codex lays the tree out in its footer. Each group is one element, so Codex never breaks inside a group.

## Refresh

- **Claude Code** re-runs the command on its own events, including when a `resets_at` or `expires_at` passes. `refreshInterval` is set to 60 seconds so the cache countdown advances while the session is idle.
- **Codex** reads again 300 ms after the snapshot changes and one second after each read completes. Each read takes the time of that read.

## Constraints

- No daemon of Babylon's own, polling, subprocess, network request, async runtime or LLM call.
- **Claude Code:** one short-lived process per render.
- **Codex:** one process for as long as Codex keeps the connection. It blocks on standard input between reads, starts no thread or timer, and exits when standard input closes.
- Reads only its input, environment variables and the system's timezone setting; the Codex adapter also reads the git files of the snapshot's working directory. No configuration file, state file, registry, transcript or credential is read, and nothing is written.
- Each provider's telemetry is parsed in one adapter that produces the readout the shared rules use. Unknown fields are ignored. Adding a provider does not touch the rules (ADR 0020).
- Control characters and escape sequences in telemetry strings are stripped before output, so telemetry cannot inject terminal sequences.
- Raw telemetry is never logged.
- A statusline failure never blocks the session.
- Codex: only elements and properties of UI extensions version 1 are used (`row`, `col`, `text` and its `color`), so the tree is valid on every client that reads providers.

## Performance budgets

Measured on the release ARM64 binary on the development machine with realistic telemetry, gated as in ADR 0017:

- Claude Code: a render, p95 at or below 10 ms.
- Codex: a read, p95 at or below 10 ms.
- Peak resident memory at or below 10 MB for both, the Codex process measured after many reads.

## Installation

`babylon install` registers the statusline with each provider installed on the machine and skips the others (ADR 0008, ADR 0020).

- **Claude Code:** the `statusLine` setting points at `~/.local/bin/statusline claude`, with `refreshInterval` 60.
- **Codex:** an MCP server entry `babylon-statusline` running `~/.local/bin/statusline codex`, and `tui.status_line_provider` set to `{ server = "babylon-statusline", tool = "statusline" }`.

In both, a statusline that is not Babylon's is replaced only with `--replace-statusline`. The original value is saved once and survives repeated installs and upgrades. Uninstall restores it only if the current value is still Babylon's, so a statusline the owner configured later is never overwritten.

## Not shown

- **Cost.** No API-equivalent cost, cache rebuild cost or pricing table. Subscription usage is represented by the quota groups alone.
- **Branch** in the main checkout.
- **Providers other than Claude Code and Codex.** A later one is an adapter, a fixture set and a registration (ADR 0020).

## Verified on Claude Code 2.1.332

- Every Claude Code source field above was observed in a real payload. `rate_limits.*` carries `used_percentage` and `resets_at` in epoch seconds; `prompt_cache` carries `ttl` and `expires_at` in epoch seconds.
- The first payload of a session has no `rate_limits` or `prompt_cache`, and `context_window.remaining_percentage` is null.
- `workspace.git_worktree` is the worktree's name and is absent in the main checkout.
- `workspace.repo.name` is taken from the remote, so it can differ from the directory name.
- `COLUMNS` and `LINES` are set when the terminal has a size. Standard input and output are not a terminal.
- The VS Code terminal palette maps ANSI yellow to `#e8c96b` and ANSI red to `#d47563`. Ghostty's `Claude Dark` palette has not been inspected.

## Codex 0.179.0: read from the source, not yet observed

Taken from the bundled `create-statusline` skill and the TUI source at tag `rust-v0.179.0`. The live verification ticket of epic 2 confirms or corrects each line before the Codex adapter is built.

- A provider is a stdio MCP server configured in the user's `config.toml`. One tool advertises `_meta["openai/ui"].entrypoints` with `{"type": "statusline", "resourceUri": …}`; Codex reads that URI with `resources/read` and expects exactly one `application/json` text resource holding the tree. A `null` tree clears the footer.
- The snapshot is in `params._meta["com.openai/codex-statusline-state"]`. `account.rate_limits` is a list of limits, each with a primary and a secondary window carrying `used_percent` (which can exceed 100), `window_minutes` and `resets_at` in epoch seconds. Optional account and usage fields may be absent.
- The selection is saved as `tui.status_line_provider = { server = …, tool = … }`, or `"default"` for Codex's own footer.
- Codex reads on the displayed thread's MCP connection. Each read has a 5-second deadline; an invalid response or a transport failure stops reading until the provider is selected again.
- Limits: 64 KiB of tree JSON, 16 KiB of text, 256 nodes, depth 16. `app.ui_extensions_version` is absent on clients before version 1.

To verify live: which limit in `account.rate_limits` is the Codex allowance; how many provider processes Codex starts (per thread, per subagent) and when it ends them; whether the model sees the provider's tool, and whether hiding it from the model keeps the provider selectable; how Codex lays out a line wider than the footer; and whether a worktree name read from the git files matches `workspace.git_worktree` for the same worktree.

## Acceptance tests

Golden-output tests over fixtures captured from each provider, with expected output written by hand:

- Claude Code: a full payload, a first-of-session payload, and a linked-worktree payload.
- Codex: a full snapshot, a first-of-thread snapshot, and a linked-worktree snapshot.
- Threshold edges: 26, 25, 11 and 10 percent remaining; cache at 601, 600, 1 and 0 seconds; a quota more than 100% used.
- A quota whose reset time has passed.
- Each narrow-width step for both lines, and `COLUMNS` absent (Claude Code).
- Malformed JSON, empty input, unknown fields, and strings containing escape sequences, for each provider.
- Codex at the process level: the MCP handshake, `tools/list`, `resources/read`, an unknown method, and exit when standard input closes.

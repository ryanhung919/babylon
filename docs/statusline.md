# Statusline specification

`statusline` shows the same two lines in every supported provider, Claude Code and Codex, from the telemetry that provider supplies. It is a separate executable from `babylon` and does not depend on it; both use the small `babylon-shared` library (ADR 0020). What is shown and every rule for showing it are shared; each provider has a thin adapter that reads its telemetry, speaks its transport and writes its output medium.

| Provider | Command | Transport | Output |
|---|---|---|---|
| Claude Code | `statusline claude` | Run once per render, payload on stdin | ANSI text, two lines |
| Codex | `statusline codex` | stdio MCP server, one `resources/read` per refresh, snapshot in the request | JSON UI tree |

## Layout

```
Opus 5.5 │ High │ dragunov │ research-engine
ctx 73% │ 82% 2h 2m · Tue 03:00 │ 57% 3d 4h · Thu 18:00 │ cache 42m
```

The two quota groups are unlabelled, in the form Orca's usage bar uses, and always in the same order: the five-hour allowance, then the seven-day allowance. Their position is their label, so they are always shown. Unlike Orca's bar, which polls the account's usage every ten minutes or more, they are current as of the last reply.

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
| Five-hour quota | No label. Remaining allowance, `100 - used`, rounded down and never below 0; then the time left until its reset; then `·` and the reset time. |
| Seven-day quota | As the five-hour quota, for the seven-day allowance. |
| `cache` | Minutes until the prompt cache goes cold, rounded up, two digits (`42m`, `01m`). `00m` only when the cache has expired. |

Reset times are absolute, in the system's local timezone at that moment, as an English three-letter weekday and 24-hour time (`Tue 03:00`). They come from telemetry and are never assumed from a fixed schedule. The time left until a reset is rounded down, in its two largest units without padding: `3d 4h`, `2h 2m`, `42m`, `0m`.

### Sources

| Segment | Claude Code payload | Codex snapshot (`com.openai/codex-statusline-state`) |
|---|---|---|
| Model | `model.display_name` | `thread.model.display_name` |
| Effort | `effort.level` | `thread.model.reasoning_level` |
| Repository | `workspace.repo.name`, else the last component of `workspace.project_dir` | Read from the git files of `thread.workspace.cwd`: the same name Claude Code shows for that checkout |
| Worktree | `workspace.git_worktree` | Read from the git files of `thread.workspace.cwd`: the name of the worktree's folder under the repository's `worktrees/`, as Claude Code reports it |
| `ctx` | `context_window.remaining_percentage` | `100 - thread.usage.context.used_percentage`; `usage.context` is `{}` before the first turn |
| Quota, five-hour | `rate_limits.five_hour`: `used_percentage`, `resets_at` | In the `account.rate_limits` entry whose `limit_id` is `codex`, the window whose `window_minutes` is 300: `used_percent`, `resets_at` |
| Quota, seven-day | `rate_limits.seven_day` | In the same entry, the window whose `window_minutes` is 10080 |
| `cache` | `prompt_cache.expires_at` | Not reported: the group is not shown |

The repository's name comes from the `url` of its `origin` remote, in any header form git reads (`[remote "origin"]`, a value on the header's own line, `[remote.origin]` with the remote's name in any case), else from the main checkout's folder. Only the first 64 KiB of the git `config` is read, and a line cut by that limit is not, so a long file still names its repository and a cut-off URL never gives a wrong name. A `thread.workspace.cwd` that is not an absolute path names nothing, since it would be read against the server's own folder. Claude Code's `repo.name` counts as absent when it is empty or holds only control characters.

## Colour

Three colours, taken from the terminal's own palette so the theme decides the hue: default foreground, yellow (warning) and red (critical). No hex values and no colour configuration. Only the value token is coloured (`62%`, `42m`); labels, separators and reset times stay default.

| Value | Default | Yellow | Red |
|---|---|---|---|
| `ctx` and quota remaining | above 25% | 25% or below | 10% or below |
| `cache` | above 10 minutes | 1 to 10 minutes | expired |

A session on a 5-minute cache TTL therefore always shows yellow or red.

- **Claude Code:** ANSI yellow and ANSI red escape sequences.
- **Codex:** a `text` element with `color` `yellow` or `red`; a default value has no `color`.

## Missing and stale telemetry

A missing value is never shown as zero.

- **Line 2 keeps every group its provider reports, in its place.** An absent value renders as `—` (`ctx —`, or `—` for a quota), so the layout does not shift and an unlabelled quota is never mistaken for the other. An absent reset time drops both the time left and the `·` reset time. A group the provider never reports (Codex's `cache`) is not shown at all.
- **Line 1 omits absent segments.**
- **A quota whose reset time has passed is stale.** It renders as `—` with no reset time until new telemetry arrives.
- **A cache with no expiry reported** renders as `cache —` (Claude Code).
- **Malformed or empty input** renders line 1 as `—` and line 2 as its provider's placeholder groups (`ctx — │ — │ — │ cache —`; Codex `ctx — │ — │ —`). Claude Code: the exit status is always 0. Codex: the read is still answered with a valid tree; Codex stops reading a provider after an invalid response.

## Narrow terminals

- **Claude Code:** width comes from the `COLUMNS` environment variable. When line 2 does not fit, parts are dropped in this order: the seven-day reset time with its `·`, the five-hour reset time with its `·`, the seven-day time left, the five-hour time left, then the `cache` group. The quota values themselves are never dropped, so the two stay in place. When line 1 does not fit, the effort segment is dropped, then the model. Nothing wraps and no token is cut. If `COLUMNS` is absent, both lines render in full.
- **Codex:** the snapshot carries no width, so nothing is dropped. Each line is a row that does not wrap; Codex cuts a row wider than its footer at the right end with an ellipsis, even inside a token, so the end of each line goes first.

## Refresh

- **Claude Code** re-runs the command on its own events, including when a `resets_at` or `expires_at` passes. `refreshInterval` is set to 60 seconds so the cache countdown and the time left to a reset advance while the session is idle.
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
- Codex: only elements and properties of UI extensions version 1 are used (`col` and `row` with `gap`, `row` with `wrap: "nowrap"`, `text` and its `color`, a coloured value being a `text` inside its group's `text`), so the tree is valid on every client that reads providers. A tree whose text would pass Codex's 16 KiB limit is replaced by the placeholder tree, since Codex stops reading a provider after an invalid response.

## Performance budgets

Measured on the release ARM64 binary on the development machine with realistic telemetry. `just bench` gates instructions and peak memory as in ADR 0017; wall-clock time is reported with the load average and not gated:

- Claude Code: a render, p95 at or below 10 ms.
- Codex: a read, p95 at or below 10 ms.
- Peak resident memory at or below 10 MB for both, the Codex process measured after many reads.

## Installation

`babylon install` registers the statusline with each provider installed on the machine and skips the others (ADR 0008, ADR 0020).

- **Claude Code:** the `statusLine` setting points at `~/.local/bin/statusline claude`, with `refreshInterval` 60.
- **Codex:** an MCP server entry `babylon-statusline` running `~/.local/bin/statusline codex`, and `tui.status_line_provider` set to `{ server = "babylon-statusline", tool = "statusline" }`.

The Codex entry holds the full path of `~/.local/bin/statusline`, since Codex starts it without a shell and does not read `~`. Babylon writes only `~/.codex/config.toml`; Orca copies it into its own Codex homes (see "Observed on Codex 0.179.0").

In both, options the owner adds, such as `padding` or an approval of Codex's tool, are kept. A statusline that is not Babylon's is replaced only with `--replace-statusline`, and the original value is saved first. It survives repeated installs and upgrades; an install that finds the setting empty clears it, so a copy left by a killed run never comes back. When the owner's Codex selection is kept, install adds no server entry and takes out one an earlier install left, so nothing runs for a statusline that is not shown. Uninstall restores the original only if the current value is still Babylon's, so a statusline the owner configured later is never overwritten, and then deletes the saved copy. It also takes out a Codex selection naming `babylon-statusline` whose server entry is gone. Uninstall finishes past a Codex configuration it cannot read, or one that names `babylon-statusline` but is not valid TOML after a second's wait, with a warning naming what to delete by hand; one it cannot parse that does not name Babylon's server holds nothing of Babylon's and is passed over. A Codex configuration it can read that holds Babylon's entries but cannot be rewritten stops uninstall before its first change.

## Not shown

- **Cost.** No API-equivalent cost, cache rebuild cost or pricing table. Subscription usage is represented by the quota groups alone.
- **Branch** in the main checkout.
- **Providers other than Claude Code and Codex.** A later one is an adapter, a fixture set and a registration (ADR 0020).

## Verified on Claude Code 2.1.353

Fixtures: `crates/statusline/tests/fixtures/claude-code/2.1.353/`.

- Every Claude Code source field above was observed in a real payload. `rate_limits.*` carries `used_percentage` and `resets_at` in epoch seconds; `prompt_cache` carries `ttl` (a string such as `"1h"`) and `expires_at` in epoch seconds, among other fields.
- The first payload of a session has no `rate_limits` or `prompt_cache`, and `context_window.remaining_percentage` is null. `rate_limits` can arrive one payload before `prompt_cache` and the context figure.
- `workspace.git_worktree` is git's name for the worktree, the folder under the repository's `.git/worktrees/`, which can differ from the worktree's own folder name. It is absent in the main checkout.
- `workspace.repo.name` is taken from the remote, so it can differ from the directory name.
- `COLUMNS` and `LINES` are set when the terminal has a size. Standard input and output are not a terminal.
- ANSI yellow is `#e8c96b` and ANSI red `#d47563` in both the VS Code terminal palette and Ghostty's `Claude Dark` theme (its `palette = 3` and `palette = 1`).

## Observed on Codex 0.179.0

Fixtures: `crates/statusline/tests/fixtures/codex/0.179.0/`. Also read from the bundled `create-statusline` skill and the TUI source at tag `rust-v0.179.0`.

- A provider is a stdio MCP server in the user's configuration. One tool advertises `_meta["openai/ui"].entrypoints` with `{"type": "statusline", "resourceUri": …}`; Codex reads that URI with `resources/read` and expects exactly one `application/json` text resource holding the tree. A `null` tree clears the footer.
- Codex's first request to a server is `server/discover`, before `initialize`. Answering it with "method not found" works.
- The snapshot is in `params._meta["com.openai/codex-statusline-state"]`. `account.rate_limits` held one entry, `limit_id` `codex`, whose primary window is 300 minutes and secondary 10080; `used_percent` is a float and reached `100.0` at the usage limit. `thread.usage.context` is `{}` until a turn completes, then holds `context_window_size`, `used_tokens` and `used_percentage` (a whole number in the fixture). `app.ui_extensions_version` is 1.
- `tui.status_line_provider = { server = …, tool = … }` selects the provider from configuration, without the picker.
- One Codex TUI started two provider processes: one only listed tools, the other served the reads, about one a second. Both ended when Codex exited. A subagent thread started no further provider process.
- Orca starts Codex with `CODEX_HOME` set to a folder of its own per account (`~/Library/Application Support/orca/codex-accounts/<id>/home`). Each time Orca opens a Codex session it copies `~/.codex/config.toml` into that folder, `[tui]` and every `[mcp_servers.*]` included, so Babylon's entries in `~/.codex` reach Codex in Orca from the next session it opens. Babylon does not edit Orca's folders, which Orca rebuilds.
- The model sees the server as one line in its deferred tool namespaces (`- mcp__<server>`), with the server's `instructions` if it gives any; the tool's schema loads only if the model searches for it. Hiding the tool with `disabled_tools` also makes the provider unavailable, so the tool stays visible and the server gives no instructions.
- A `row` with `wrap: "nowrap"` wider than the footer is cut at the right with an ellipsis, inside a token.
- Each read has a 5-second deadline; an invalid response or a transport failure stops reading until the provider is selected again. Limits: 64 KiB of tree JSON, 16 KiB of text, 256 nodes, depth 16.

## Acceptance tests

Golden-output tests over fixtures captured from each provider, with expected output written by hand:

- Claude Code: a full payload, a first-of-session payload, and a linked-worktree payload.
- Codex: a full snapshot, a first-of-thread snapshot, and a linked-worktree snapshot.
- Codex at the process level also answers `server/discover` with "method not found" and keeps serving.
- Threshold edges: 26, 25, 11 and 10 percent remaining, for `ctx` and for each quota; cache at 601, 600, 1 and 0 seconds; a quota more than 100% used.
- Time left: days, hours and minutes, each unit boundary, and under a minute.
- A quota whose reset time has passed.
- Each narrow-width step for both lines, and `COLUMNS` absent (Claude Code).
- Malformed JSON, empty input, unknown fields, and strings containing escape sequences, for each provider.
- Codex at the process level: the MCP handshake, `tools/list`, `resources/read`, an unknown method, and exit when standard input closes.

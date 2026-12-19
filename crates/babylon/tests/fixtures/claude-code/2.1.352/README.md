# Claude Code 2.1.352 hook payloads

Contract fixtures: the exact standard input Claude Code 2.1.352 gave a hook,
one file per event and tool kind. `tests/hook.rs` replays them against the
built binary. They were recorded, not written by hand.

## How they were recorded

On 2026-12-18, two headless sessions (`claude -p`, model Haiku) ran in an
empty scratch folder with a temporary settings file whose `PreToolUse`
(matcher `*`) and `SessionStart` hooks copied their standard input to a log
file. User settings were not loaded (`--setting-sources project`), MCP
servers came only from a temporary config holding a one-tool test server
named `fixture` (`--strict-mcp-config`), and nothing was saved
(`--no-session-persistence`). The first session called Read, Write, Edit,
Glob, Grep, NotebookEdit, Bash and `mcp__fixture__ping`; the second called
WebFetch, which stands for a tool Babylon does not know.

## What was changed

Only personal or random values, and only by text replacement, so key order,
spacing and the trailing newline are Claude's own:

- the scratch working folder became `{CWD}`, in `cwd` and in path arguments;
- `transcript_path` became `{HOME}/.claude/projects/-fixture/<zero UUID>.jsonl`;
- session and prompt IDs became the zero UUID, and tool-use IDs
  `toolu_00000000000000000000000000`.

Tests replace `{CWD}` and `{HOME}` with folders in their temporary home.

## Files

| File | Event | Tool |
| --- | --- | --- |
| `session-start.json` | `SessionStart` (`source: startup`) | |
| `pre-tool-use-read.json` | `PreToolUse` | `Read` (`file_path`) |
| `pre-tool-use-write.json` | `PreToolUse` | `Write` (`file_path`, `content`) |
| `pre-tool-use-edit.json` | `PreToolUse` | `Edit` (`file_path`) |
| `pre-tool-use-notebook-edit.json` | `PreToolUse` | `NotebookEdit` (`notebook_path`) |
| `pre-tool-use-glob.json` | `PreToolUse` | `Glob` (`path`, optional) |
| `pre-tool-use-grep.json` | `PreToolUse` | `Grep` (`path`, optional) |
| `pre-tool-use-bash.json` | `PreToolUse` | `Bash` (`command`) |
| `pre-tool-use-mcp.json` | `PreToolUse` | `mcp__fixture__ping` |
| `pre-tool-use-unknown-tool.json` | `PreToolUse` | `WebFetch` |

## Observed facts

- The `SessionStart` payload carries no Claude Code version, and on this
  start no `model` either: only `session_id`, `transcript_path`, `cwd`,
  `hook_event_name` and `source`. No other payload carries the version.
  The Claude Code version check therefore reads the version from the
  `~/.local/bin/claude` symlink, or for `babylon doctor` from
  `claude --version`, and compares it with the upkeep record (ADR 0019).
- `PreToolUse` payloads carry `model`, `permission_mode`, `effort`,
  `context_window`, `prompt_id` and `tool_use_id` besides the documented
  fields. An MCP call adds `mcp_server` (`name`, `source`).
- Claude sends each payload as one line of compact JSON ending in a newline.

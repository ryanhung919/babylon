# Codex 0.179.0 hook payloads

Contract fixtures: the exact standard input Codex 0.179.0 gave a hook, one
file per event and tool kind. `tests/hook/` replays them against the built
binary and the self-test runs a candidate on them. They were recorded, not
written by hand.

## How they were recorded

On 2026-12-21, one headless session (`codex exec --skip-git-repo-check -s
workspace-write --json`, model `gpt-6.3-astra`, reasoning effort low) ran in
a scratch git repository holding a `README.md`, with a scratch `CODEX_HOME`
whose `hooks.json` registered a `SessionStart` hook and a `PreToolUse` hook
for every tool. Each hook copied its standard input to a log file and wrote
nothing to standard output. Both entries were trusted through records in the
scratch `config.toml`. The prompt asked the agent to run `echo hi`, read
`README.md`, and add a file `notes.txt` with its `apply_patch` tool.
`docs/hooks.md` ("Observed on Codex 0.179.0") has what else was seen then.

## What was changed

Only scratch paths and random IDs, and only by text replacement, so key
order, spacing and the missing trailing newline are Codex's own:

- the scratch working folder became `{CWD}`;
- the scratch `CODEX_HOME` became `{HOME}/.codex`, in `transcript_path`;
- the session and turn IDs became the zero UUID, in `transcript_path` too,
  and tool-use IDs `exec-` followed by the zero UUID.

The files were also renamed to follow Claude Code's fixtures. Tests replace
`{CWD}` and `{HOME}` with folders in their temporary home.

## Files

| File | Event | Tool |
| --- | --- | --- |
| `session-start.json` | `SessionStart` (`source: startup`) | |
| `pre-tool-use-bash.json` | `PreToolUse` | `Bash` (`echo hi`) |
| `pre-tool-use-bash-read.json` | `PreToolUse` | `Bash` (`cat README.md`: reading a file) |
| `pre-tool-use-apply-patch.json` | `PreToolUse` | `apply_patch` (adds `notes.txt`) |

Not recorded: an MCP tool call and a subagent's tool call.

## Observed facts

- Codex sends each payload as one line of compact JSON with no trailing
  newline.
- Every payload carries `model` and `permission_mode`; `PreToolUse` adds
  `turn_id` and `tool_use_id`, and an `apply_patch` call adds
  `tool_target_is_remote`. No payload carries Codex's version.
- Codex has no tool for reading a file: `cat README.md` arrives as `Bash`.
- A patch's `tool_input` is `{"command": "<the patch text>"}`. The files it
  touches are named only inside that text, here `*** Add File: notes.txt`,
  relative to `cwd`.

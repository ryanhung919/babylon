# Hooks: what each provider's contract is

`babylon hook` answers every hook Babylon registers, in every provider (ADR 0021). This page holds what each provider was seen to do, so an adapter is written from facts. A line marked **source** was read in the provider's source and not seen live.

| | Claude Code | Codex |
| --- | --- | --- |
| Command | `~/.local/bin/babylon hook claude` (`~/.local/bin/babylon hook`, the former command, in settings an older release wrote: still answered, still Babylon's, rewritten by install) | `~/.local/bin/babylon hook codex` |
| Registered in | `~/.claude/settings.json`, under `hooks` | `~/.codex/hooks.json`, under `hooks` |
| Runs the command through | `sh -c` | the owner's shell with `-c` (`/bin/zsh -c`); `~` expands |
| Payload | one JSON object on standard input, ending in a newline | one JSON object, no trailing newline |
| No objection | exit status 0, nothing written | the same |
| Block, with a reason for the agent | exit status 2, reason on standard error | the same |
| A hook that fails blocks the call | `"onFailure": "block"` on the entry | the same key, the same value |
| Context for the model at session start | `hookSpecificOutput.additionalContext` | the same JSON (**source**), or plain text on standard output |
| Runs only once the owner approved it | no | yes: see "Trust" |
| Version in a payload | no | no |
| Fixtures | `crates/babylon/tests/fixtures/claude-code/` | `crates/babylon/tests/fixtures/codex/` |

## Exit status 2 on an event that guards nothing

On some lifecycle events exit status 2 makes the provider act, so Babylon's entry there exits 0 with nothing written, also for a payload cut short after it named the event (no entry is registered on `SubagentStop` or `PreCompact`):

| Event | Claude Code (its hooks reference) | Codex 0.179.0 (**source**) |
| --- | --- | --- |
| Response boundary | `PostToolBatch`: ends the turn before the next model call | `PreModelRequest`: the run is marked failed, nothing else |
| `Stop`, `SubagentStop` | the agent goes on working, up to eight times in a row | the agent goes on working, with standard error as its prompt |
| `PreCompact` | does not compact | nothing |

Any other failing exit status does nothing on these events, unless the entry carries `"onFailure": "block"`, which on Codex's `Stop` also sends the agent back to work.

Cut short means that the input ends before its JSON does, and that `hook_event_name` came whole before that and stands exactly once in the raw bytes: at any depth, inside text too, and in any spelling JSON allows for it (`\u0068ook_event_name`). Any other payload that is not one JSON object exits 2, whatever event it seems to name, because it may be a tool call's (ADR 0005): with other damage, text from inside a tool's input can look like the event's name, and the call's real name is then a second one. Two limits follow:

- A tool call damaged both ways, so that text from its input reads as the event's name and the input ends before its real name, cannot be told from a silent event cut short. It exits 0, and the call is not blocked.
- A silent event cut short whose own text holds `hook_event_name`, such as a `Stop` whose last message quotes it, exits 2, and the provider then acts as the table says.

## What a hook cannot see

A hook is told nothing of how its provider was launched, so Babylon computes each chain from the configuration files alone. Configuration given any other way is invisible to it, and a chain Babylon computes can then differ from the one the provider loads:

- Claude Code: a `--settings` file given at launch, which can set the Project instructions setting and `claudeMdExcludes` for one session; managed settings an MDM profile or the server delivers.
- Codex: a value given at launch with `-c`; a profile chosen at launch with `--profile` (a `profile` key in the system or user `config.toml` is read); the macOS managed preferences and the enterprise bundle.

An agent is not told either when an instruction file it holds was deleted, or was put back to a version it already holds. It learns that at its next context epoch.

A hook is not told either what the provider did with its answer. When several `PreToolUse` hooks block one call, Codex 0.179.0 gives the model the reason of the first in configured order only (`codex-rs/hooks/src/events/pre_tool_use.rs`, `run`; **source**, not observed). Babylon's group is the last of its event in `~/.codex/hooks.json`, so when another of the owner's hooks there blocks the same call, the model sees that hook's reason and not the chain Babylon's refusal of a file write held. Babylon then counts the chain as delivered at the agent's next tool call or stop after the response boundary, although the model did not see it. It is delivered again in the agent's next context epoch, or when a file of it changes.

Nor is it told that its answer was thrown away because the owner interrupted. Babylon records what it emitted once its answer is written, and an answer the provider then discards never reaches the model. So each emission keeps a receipt, which the boundary that answers its call names too:

- Claude Code: the call's `tool_use_id`. `PostToolBatch` lists every call of its batch in `tool_calls` (its hooks reference; that refused calls are in the list, beside allowed ones or alone, was seen live on 2.1.355). An interrupted batch makes no such event, as it sends no next request.
- Codex: the `turn_id`, which a call shares with the model requests of its turn, and which the next prompt changes (`codex-rs/core/src/hook_runtime.rs:249`, `codex-rs/core/src/hook_runtime/sampling.rs:91`; **source**).

A boundary that names receipts and not this one ends the emission, and the chain is given again. Five limits remain:

- An interrupt can also discard nothing: the call was answered, and a sibling was still running. The model then gets the chain twice. On Claude Code the first change after any interrupt is refused with the reminder, and the chain comes with the one after it, because no boundary came in between.
- A version is given up as lost once in an epoch. After that any boundary confirms it: otherwise a provider that stopped naming its calls would have every change refused for ever. So a second interrupt at the same instant, on the same version in the same epoch, is missed.
- A payload that does not say its receipts (no `tool_use_id` or `turn_id`; a `tool_calls` that is missing, empty or not readable) names none, and any later boundary confirms, as if there were no receipts.
- A boundary hook that fails or times out leaves the chain unconfirmed. On Claude Code that can cost two more refusals: one with the reminder, and one with the chain again, because the next boundary names other calls.
- A hook killed after it recorded its answer and before it exits has recorded an answer the provider may not have taken, and the next boundary can confirm it.

## The gate, observed on Claude Code 2.1.355

Recorded on 2026-12-22 with `claude -p` sessions started outside every project, against the installed hook:

- A first shell command ran, the model quoted the instructions that came with its result, and a write in its next response passed with no refusal.
- A first write was refused with the instructions, and its retry passed.
- A second shell command in the same project brought nothing.
- After `/compact` in the same session, the next shell command there brought the instructions again.

## The gate, observed on Codex 0.180.0

Recorded on 2026-12-26 with `codex exec` sessions started outside every project, against the installed hook and the owner's own `~/.codex`:

- A first shell command ran, the model quoted the instructions that came with its result, and a patch in its next response passed with no refusal.
- A first patch was refused with the instructions, and its retry passed.
- A second shell command in the same project brought nothing.
- After an automatic compaction inside one session (`model_auto_compact_token_limit` set low), the next shell command there brought the instructions again.
- After `codex exec resume` without a compaction they came once more too: every resume begins a new epoch (ADR 0006, "As built").
- The model called its tools from inside a script, through one tool named `exec`. The hook still saw each inner call under its own name. A shell command and a patch in one script are one response: the shell command ran with the instructions, and the patch was refused until the next response.
- Each session warned `clamping SessionEnd hook timeout to 3s`: Codex allows that event less than the 5 seconds Babylon's entry asks for. Nothing else came of it.

## Observed on Codex 0.179.0

What Codex does with repository instructions, and what its other hook events let the resolver see and say, is in [`codex-resolver-facts.md`](codex-resolver-facts.md).

Recorded on 2026-12-21 with `codex exec` in scratch `CODEX_HOME` folders, and read in the source at tag `rust-v0.179.0`.

### Where hooks are read

- `hooks.json` in `CODEX_HOME` (default `~/.codex`), `[hooks]` in the same folder's `config.toml`, `.codex/hooks.json` in a trusted project, plugins, and managed files under `/etc/codex`. All are merged; the same command in two places runs twice. (**source**)
- `hooks.json` is `{"description"?: …, "hooks": {…}}`. Any other top-level key makes Codex drop the whole file with a warning. (**source**)
- An event holds a list of groups, `{"matcher"?: …, "hooks": [handler]}`. A command handler takes `type`, `command`, `timeout` (seconds, default 600), `async`, `statusMessage`, `onFailure` (`continue`, the default, or `block`), `includeWorkspaceRoots` and `additionalContextLimit`. `onFailure` is in the source and the installed binary and absent from the published documentation.
- A matcher that is absent, empty or `*` matches everything. One made only of letters, digits, `_` and `|` is an exact match on one of its alternatives. Anything else is an unanchored regular expression. For `PreToolUse` it is matched against the tool name. (**source**)
- All matching hooks of one event start together; one cannot stop another from starting. (**source**)
- `[features] hooks = false` turns every hook off.

### Payloads

- `SessionStart`: `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `model`, `permission_mode`, `source`. `source` is `startup`, `resume`, `clear`, `compact` or `fork` (only `startup` was seen live).
- `PreToolUse`: `session_id`, `turn_id`, `transcript_path`, `cwd`, `hook_event_name`, `model`, `permission_mode`, `tool_name`, `tool_input`, `tool_use_id`; an `apply_patch` call adds `tool_target_is_remote`. `cwd` is the call's own working directory.
- A shell command is `tool_name` `Bash` with `tool_input` `{"command": "…"}`. Codex has no tool for reading or searching files: `cat README.md` arrives as `Bash`.
- A patch is `tool_name` `apply_patch` with `tool_input` `{"command": "<the patch text>"}`. The files it touches are named only inside that text, on lines starting `*** Add File: `, `*** Update File: `, `*** Delete File: ` and `*** Move to: `, relative to `cwd` or absolute.
- An MCP tool is `mcp__<server>__<tool>`; any other tool has its plain name (`update_plan`, `spawn_agent`). (**source**)
- A subagent's tool call carries its parent's `session_id`, plus `agent_id` and `agent_type`. A subagent fires `SubagentStart`, not `SessionStart`. (**source**)
- Web search and other hosted tools fire no hook. Codex's documentation says tool hooks are "a useful guardrail, not a complete enforcement boundary".

### What blocks a call

Seen live, with a hook whose entry is trusted:

| The hook | Default | With `"onFailure": "block"` |
| --- | --- | --- |
| exits 0, writes nothing | runs | runs |
| exits 0, writes plain text | runs | runs |
| exits 2 with a reason on standard error | blocked | blocked |
| writes `permissionDecision: "deny"` with a reason | blocked | blocked |
| exits 1 | runs | blocked |
| is killed by a signal | runs | blocked |
| runs past its timeout | runs | blocked |
| is not found | runs | blocked |
| exits 2 with nothing on standard error | runs | blocked |
| exits 0 with malformed JSON (`{not json`) | runs | blocked |
| exits 0 with JSON of another shape | runs | blocked |

- The agent reads `Command blocked by PreToolUse hook: <reason>`. For a failure blocked by `onFailure` the reason is always `PreToolUse hook failed. This hook is configured to block continuation on failure`: what the hook wrote is not passed on.
- Codex reads a hook's JSON strictly: an unknown key anywhere makes it a failure.
- Unlike Claude Code (ADR 0005), malformed JSON with exit status 0 is blocked. Plain text that does not start with `{` or `[` counts as success under both settings, so Babylon never writes any.
- A `SessionStart` hook that exits 1 does not stop the session. With `"onFailure": "block"` it would (**source**), so Babylon sets it on enforcement entries only.
- Plain text a `SessionStart` hook writes reaches the model as a developer message.

### Trust

- Codex runs a hook entry only when `~/.codex/config.toml` holds a trust record for it: `[hooks.state."<path of hooks.json>:<event in snake_case>:<group index>:<handler index>"]` with `trusted_hash`. Without one the entry is skipped and the call runs. `codex exec` prints nothing about it, even for an entry with `"onFailure": "block"`.
- The hash covers the entry as written (event, matcher, command, timeout, `onFailure` and so on), not the program it runs. Changing any of them makes the entry `modified`; moving it to another position makes it `untrusted`, and the record left behind then belongs to whatever sits there. Neither runs. A group added after it changes nothing.
- The owner grants trust in Codex's terminal UI: a dialog at start when any entry is not trusted ("Review hooks", "Trust all and continue", "Continue without trusting"), or `/hooks`.
- `enabled = false` in the record turns a trusted entry off.
- Codex itself reports each entry's key, hash and status (`untrusted`, `trusted`, `modified`, `managed`) without calling a model: `codex app-server` over standard input and output, `initialize`, `initialized`, then `hooks/list` with `{"cwds": [<folder>]}`.
- `--dangerously-bypass-hook-trust` runs untrusted entries for one invocation.

### What Babylon does about trust

- `babylon install` writes its five entries into `~/.codex/hooks.json`, each as the last group of its event, so no other entry's position, and so no other entry's trust, changes. It writes no trust record. When it added or changed an entry, its report says so, in the same words each time: until the owner approves the entries, Codex may run without Babylon, or may refuse file changes in projects, depending on which entries it already trusts. Install does not say which, because the approvals that count can stand where it does not look: in another `CODEX_HOME`, or in a profile's file. With no approved `PreToolUse` entry Codex runs without Babylon. With one approved before and an unapproved `PreModelRequest` entry, as after an upgrade from a release that did not register it, the gate runs and never gets its proof of delivery, so Babylon refuses Codex's file changes in every project whose instructions Codex did not load itself when the session started. The report then says what to do: run `CODEX_HOME=~/.codex codex` and choose "Trust all and continue" if it asks.
- The `codex-hooks` health check reads the two files, at session start in every provider's session and in `babylon doctor`. It fails for a managed hook entry that is missing, repeated or written another way, a `hooks.json` that cannot be read or has a top-level key Codex drops the file for, an entry with no trust record at its position or with `enabled = false`, and `[features] hooks = false`. It computes no hash, so a record left at the position of an entry that has since changed passes.
- `babylon doctor` then asks Codex itself, once the files give nothing to report: it starts `codex app-server` with `CODEX_HOME` naming `~/.codex`, in that folder, sends `initialize` (id 1), waits for the answer, sends `initialized` and `hooks/list` with `{"cwds": ["<the folder>"]}` (id 2), and reads `result.data[0].hooks[]`. Of each entry whose `command` is exactly Babylon's managed command it reads `eventName` (`preToolUse`, `sessionStart`, `sessionEnd`, `preModelRequest`, `stop`), `trustStatus`, `enabled` and `sourcePath`. The check fails for an event of the hook table with no such entry, and for any such entry that is not `trusted` or not enabled, which is how `modified` is caught. Lines that are not the answer (notifications, requests to the client) are passed over.
- With `CODEX_HOME` naming another folder, `doctor` asks again with that folder, after `~/.codex` passed. Babylon never writes there.
- One deadline of 10 seconds covers the exchange with one `codex app-server`, at most 1 MiB of what it prints is read, and it is killed and waited for whatever happens. A `codex` that is not on `PATH`, cannot be started, ends early, answers with an error or in another shape, or runs out of either limit is one problem that starts "could not ask Codex".
- Session start never starts `codex`. Upkeep asks it the same question about `~/.codex` each time it starts, and records the answer in the upkeep record with the modification times of `hooks.json` and `config.toml` just before it asked. Session start reads that answer: once the files give nothing to report, it reports a recorded answer that is not "trusted", unless either file has changed since. A recorded "could not ask" is silent there.

### Orca

Read from Orca 1.4.316's files, and the last point from Orca's code on 2026-12-22; none of it was observed in an Orca session.

- Orca starts Codex with `CODEX_HOME` set to a folder of its own per account. That folder's `hooks.json` holds the handlers of `~/.codex/hooks.json` in another order, written when the source changed, not at every session.
- Its `config.toml` holds the same trust records under that folder's own path, so trust is carried over. Orca's code computes a hash itself when none is stored, without `onFailure`. Whether an entry with `"onFailure": "block"` stays trusted in an Orca session is **not verified**.
- When Orca rebuilds an account's folder, it copies every event of `~/.codex/hooks.json` and the trust recorded in `~/.codex/config.toml`. An approval given inside an Orca session is saved only in that account's folder. So approve once with `CODEX_HOME=~/.codex codex`, then open a new session in Orca.

### Running Codex headless

```
cd <folder> && CODEX_HOME=<scratch home> codex exec --skip-git-repo-check -s workspace-write --json "<prompt>" < /dev/null
```

- Without `< /dev/null` it waits for more input.
- The scratch home's `auth.json` is a symlink to the real one. A copy would hold a refresh token that, once used, signs the real one out.
- `model_reasoning_effort = "low"` in the scratch `config.toml` keeps a session cheap.
- With `--json` it prints one JSON event per line on standard output (`thread.started`, `turn.started`, `item.started`, `item.completed`, `turn.completed` with the tokens used, `error`). Hooks are not among them: what a hook gave the model, and the reason a call was blocked, are read from the session file Codex keeps under `sessions/` in `CODEX_HOME`, `rollout-<date>-<thread id>.jsonl`. Its `session_meta` entry names the version (`cli_version`); a hook's context is a `developer` message whose `content_item_kinds` holds `hooks.additional_context`; a blocked call's output holds `Command blocked by PreToolUse hook: <reason>`.
- Signed out (a `CODEX_HOME` with no `auth.json`), it exits 1 at once, prints nothing on standard output, and its standard error ends `Error: Not logged in. Run \`codex login\` or set CODEX_API_KEY.`
- With no connection (every connection refused by a proxy), it never ends by itself. It prints `{"type":"error","message":"Reconnecting... 2/5 (stream disconnected before completion: Connection refused (os error 61))"}` up to `5/5`, a warning that it falls back from WebSockets to HTTPS, then `{"type":"error","message":"Reconnecting... waiting for network (Connection failed: error sending request)"}` about every half minute; it was stopped after 400 seconds.
- At a usage limit it exits 1 after an `error` event and `{"type":"turn.failed","error":{"message":"You’ve hit your usage limit. … try again at Dec 27th, 2026 11:41 AM."}}`, with a curly apostrophe.
- The live suite counts these three endings as Codex getting no answer (`UNREACHABLE`); they are configured in `crates/babylon/tests/live/no-answer.toml`.
- With a scratch `HOME` as well as a scratch `CODEX_HOME`, it signs in through the `auth.json` symlink and reads nothing of the owner's (such as skills in `~/.agents/skills`); the managed command's `~` is then the scratch home.

A trust record is keyed by position, so taking a group out of an event's list moves every group after it up one place and Codex asks for those entries' approval again. Babylon's group is written last so that install moves nothing; uninstall, or the repair of a duplicate, moves only what another program added after it.

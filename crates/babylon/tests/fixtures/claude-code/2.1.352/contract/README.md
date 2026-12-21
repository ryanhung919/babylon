# Claude Code 2.1.352 payloads for the resolver contract

The payloads of the events the resolver contract names (ADR 0022) that
Babylon reads but does not register yet: one file per event, and one for a
subagent where a subagent's payload differs. The contract suite,
`crates/babylon/src/provider/contract.rs`, reads them through the adapter.
They are not in `RECORDED`, so the self-test does not run them, and
`tests/hook/` checks that each is answered with silence.

None was recorded live: Babylon registers none of these events, and no
session was run for them. Each was written from Claude Code's hooks
reference (`code.claude.com/docs/en/hooks`, read on 2026-12-22), with the
common fields `session_id`, `transcript_path`, `cwd` and `hook_event_name`.
A subagent's payload adds its own `agent_id` and `agent_type`, as ADR 0002
verified on 2.1.332 for a subagent's events.

Values are anonymised as in the recorded payloads beside this folder: the
working folder is `{CWD}`, the home `{HOME}`, the session ID the zero UUID,
and the subagent's ID `00000000-0000-0000-0000-000000000001`. Each file is
one line of compact JSON ending in a newline, as Claude sends a payload.

| File | Event | Source |
| --- | --- | --- |
| `subagent-start.json` | `SubagentStart`: `agent_id`, `agent_type` | the docs |
| `post-tool-batch.json` | `PostToolBatch`: `tool_calls[]` | the docs |
| `stop.json` | `Stop`: `stop_hook_active`, `last_assistant_message`, `background_tasks`, `session_crons` | the docs |
| `subagent-stop.json` | `SubagentStop`: `stop_hook_active`, `agent_id`, `agent_type`, `agent_transcript_path`, `last_assistant_message` | the docs |
| `pre-compact.json` | `PreCompact` (`trigger: manual`): `trigger`, `custom_instructions` | the docs |
| `pre-compact-subagent.json` | `PreCompact` (`trigger: auto`) in a subagent | the docs, with ADR 0002 |
| `post-compact.json` | `PostCompact` (`trigger: manual`): `trigger`, `compact_summary` | the docs |
| `post-compact-subagent.json` | `PostCompact` (`trigger: auto`) in a subagent | the docs, with ADR 0002 |
| `session-end.json` | `SessionEnd` (`reason: other`) | the docs |

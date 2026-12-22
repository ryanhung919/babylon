# Codex 0.179.0 payloads for the resolver contract

The payloads of the events the resolver contract names (ADR 0022) that
Babylon reads but did not register when they were written: one file per event, and one for a
subagent where a subagent's payload differs. The contract suite,
`crates/babylon/src/provider/contract.rs`, reads them through the adapter.
They are not in `RECORDED`, so the self-test does not run them, and
`tests/hook/` checks that each is answered with silence.

`pre-model-request.json` was recorded live: on 2026-12-21, a headless
`codex exec` session with a scratch `CODEX_HOME` whose `hooks.json`
registered a `PreModelRequest` hook that copied its standard input to a log
file. Every other file was written from Codex's source at `rust-v0.179.0`:
the input structs in `codex-rs/hooks/src/schema.rs` and
`codex-rs/hooks/src/events/model_request.rs`, with their fields in the order
they are declared, since Codex writes a struct's fields in that order. A
field the struct leaves out when it is empty (`agent_id` for the main
agent, `workspace_roots`) is left out.

Values are anonymised as in the recorded payloads beside this folder: the
working folder is `{CWD}`, the scratch `CODEX_HOME` `{HOME}/.codex`, the
session, thread, turn and request IDs the zero UUID, and the subagent's ID
`00000000-0000-0000-0000-000000000001`. Each file is one line of compact
JSON with no trailing newline, as Codex sends a payload.

| File | Event | Source |
| --- | --- | --- |
| `subagent-start.json` | `SubagentStart`: `agent_id`, `agent_type` | `schema.rs:579-595` |
| `pre-model-request.json` | `PreModelRequest` (`kind: sampling`, `attempt_number: 1`) | live |
| `pre-model-request-retry.json` | the same request retried: the same `request_id`, `attempt_number: 2` | `model_request.rs:118-143`, from the live payload |
| `pre-model-request-compaction.json` | `PreModelRequest` (`kind: foreground_compaction`) | `model_request.rs:22-36`, `:110-116`, from the live payload |
| `stop.json` | `Stop`: no `agent_id` | `schema.rs:618-637` |
| `subagent-stop.json` | `SubagentStop`: `agent_id`, `agent_type` | `schema.rs:639-661` |
| `pre-compact.json` | `PreCompact` (`trigger: manual`), main agent | `schema.rs:377-394` |
| `pre-compact-subagent.json` | `PreCompact` (`trigger: auto`) with `agent_id` | `schema.rs:377-394` |
| `post-compact.json` | `PostCompact` (`trigger: manual`), main agent | `schema.rs:396-415` |
| `post-compact-subagent.json` | `PostCompact` (`trigger: auto`) with `agent_id` | `schema.rs:396-415` |
| `session-end.json` | `SessionEnd` (`reason: other`): no `agent_id` | `schema.rs:545-556` |

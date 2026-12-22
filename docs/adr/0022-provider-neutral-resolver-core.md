---
status: accepted
---
# The resolver core is provider-neutral: adapters translate and declare, one core decides

Epic 3 is built for Claude Code and Codex from its first ticket. **The core never needs to know whether an event came from Claude Code or Codex.** It decides from three inputs:

- Babylon's own events;
- the capabilities the adapter declares;
- the adapter's description of its provider's discovery dialect.

Adapters never discover instructions, hash them or govern delivery. This replaces ADR 0011's "one discovery function per provider". Each provider supplies data, and one engine reads it, so a fix to discovery, hashing or delivery is made once and holds for every provider. The facts behind the Codex values are in `docs/codex-resolver-facts.md`, read in Codex's source at `rust-v0.179.0`.

## Ownership

- **The core**, under `crates/babylon/src/resolver/`, names no provider and never uses the `Provider` type. `just lint` fails on a core line that names one. It owns:
  - the discovery engine: the walk, candidate selection, imports, rules, exclusions, symlinks, worktrees, repository identity and content hashing;
  - the gate;
  - emission and delivery;
  - per-agent state;
  - context epochs;
  - native-held credit;
  - delivery limits (delivery in parts, the epoch notice, supersession notices and the chain header are not built: the "As built" parts of ADRs 0002, 0003 and 0006);
  - `babylon why`.
- **An adapter**, under `provider/<name>/` and reached only through `Provider` (ADR 0021), owns:
  - its hook table, which is what install registers;
  - reading each payload into a neutral event;
  - writing each neutral decision in the provider's format;
  - reading the provider's own configuration into its dialect description's parameters;
  - declaring its capabilities and its dialect description, as data, each value with a comment naming its source.

## What crosses the seam

- **Events.** Each event carries the agent's identity `(namespace, session id, agent id | main)`, where the namespace is the adapter's provider name, used as an opaque string. It also carries the working directory and one kind:
  - session started, with its source: startup, resume, clear, compact or fork;
  - subagent started;
  - tool about to run;
  - response boundary;
  - response finished;
  - compaction starting;
  - compaction finished;
  - session ended.
- **Tool classes.** The gate looks at the class and never at the tool's name (ADR 0001):
  - a structured read of one path;
  - a structured search under a root;
  - a write naming paths;
  - a shell command;
  - an MCP tool;
  - any other tool.
- **Decisions:**
  - allow silently;
  - allow with context;
  - refuse with text;
  - a notice.
- **Which decisions an event can carry** is part of the adapter's capabilities. The core never asks for a decision the event cannot carry. If an adapter is asked anyway, it fails as `hook::fail` does: an enforcement event blocks, and a lifecycle event is silent.
- **Registration and translation are separate.** An adapter can read an event it does not register. Its hook table still lists only what install writes, and each registration is added by the ticket that first needs the event. On Codex each new entry needs the owner's trust approval (ADR 0021).

## Capabilities

| Capability | Claude Code | Codex 0.179.0 |
| --- | --- | --- |
| Intercepts a tool before it runs | yes | yes, except hosted tools |
| Attaches context to an allowed tool call | yes, read beside the result | yes, read with the call's output |
| Refusal text reaches the model | yes | yes, as the call's output |
| Context channel limit | 10,000 characters | 10,000 bytes (the default `additionalContextLimit` of 2,500 tokens, at 4 bytes each); Babylon's entry does not raise it, because changing the entry would cost the owner a re-approval |
| Refusal channel limit | 9,000 characters for the reason, not verified: no cap on a blocking hook's standard error is documented, so it is the context channel's 10,000 less 1,000 left for Claude Code's wrapper (`PreToolUse:<tool> hook error: [<command>]: `) and Babylon's `babylon hook: ` prefix | 11,000 bytes for the reason: the call's output is cut as a whole at 12,000 bytes for a model Codex does not know, and 1,000 bytes are left for Codex's wrapper and Babylon's `babylon hook: ` prefix; bundled models allow more |
| Structured read and search tools | yes | none |
| Subagent identity | `agent_id` | `agent_id`; `session_id` is the root's |
| Session start sources | startup, resume, clear, compact, fork | the same for the main agent; a subagent gets `SubagentStart` only |
| Compaction signals | `PreCompact`, `PostCompact` | `PreCompact` and `PostCompact`, with `agent_id` for a subagent |
| Compact-sourced start, main agent | yes | yes |
| Compact-sourced start, subagent | no: not verified, so the safe value is declared | no: a subagent gets `SubagentStart` only |
| Response boundary | `PostToolBatch` | `PreModelRequest` with `kind: "sampling"` |
| Reports what it loaded, at runtime | not used (ADR 0007) | no |
| Events that carry a notice | session started, subagent started, response boundary | session started |

An owner who lowers Codex's `tool_output_token_limit` lowers the real refusal limit; Babylon does not read that setting, which is an accepted limit.

## The core's rules over capabilities

- **First touch.** The write class is refused once with the chain. Every other class (a structured read, a structured search, a shell command, an MCP tool, any other tool) is allowed with the chain attached when the tool event can carry context, and refused as a write is when it cannot (ADR 0001).
- **Limits.** A delivery stays within the declared limit of the channel it travels on: a project's missing versions go out whole or not at all, and nothing is ever left for a provider to truncate (ADR 0002).
- **Governed.** A provider is governed only if it intercepts tools, declares a response boundary and its tool event can carry a refusal. The core does not gate a provider that is not governed. It refuses nothing there and claims nothing, rather than refuse every operation forever. Both providers are governed today. A health check for an ungoverned provider is added with the first provider that is not.
- **Degradation.** A missing or uncertain capability degrades towards refusal or re-delivery, never towards silence and never towards credit. Credit nothing when unsure.

## Response boundary on Codex

Codex has no batch event, but it builds the next model request only after every output of the previous response is recorded (`codex-rs/core/src/session/turn.rs:3322-3340`, `:4279-4296`). Its `PreModelRequest` hook fires before each request. So `PreModelRequest` with `kind: "sampling"`, coming after an emission, proves that the request includes the emitted text. The next `PreToolUse` or `Stop` from that agent then proves a response to it, which satisfies ADR 0002's invariant.

- A compaction request (`kind` `foreground_compaction` or `background_compaction`) is not a boundary.
- A retried request keeps its `request_id` and raises `attempt_number`, and is a boundary again: before the retry Codex drains its running tools into history, and the retry sends their outputs with it.
- `PreModelRequest` is an observer hook: Codex ignores its output and rejects `onFailure: block` for it. Recording a boundary needs neither.
- As on Claude Code, a sibling's `PreToolUse` can follow another sibling's `PostToolUse`, so neither event is a boundary.

## Dialect as data

A dialect description gives:

- the candidate file groups in each directory, and whether every name in a group applies or only the first one present;
- how the root is found;
- the import syntax, if any;
- the rule directories and path-scoped rules, if any;
- the exclusion sources;
- the provider's size budget and what it does over it;
- what is native-held: at session start, after compaction, for a subagent and after a clear.

Logic a description cannot express is added to the engine once. It never becomes an adapter function.

| | Claude Code | Codex 0.179.0 |
| --- | --- | --- |
| Candidates | `CLAUDE.md`, `.claude/CLAUDE.md`, `CLAUDE.local.md`; `AGENTS.md` and `.claude/AGENTS.md` per the Project instructions setting | first present of `AGENTS.override.md`, `AGENTS.md`, `project_doc_fallback_filenames` |
| Root | every ancestor within the repository | nearest `project_root_markers` entry (default `.git`, a file or a folder); cwd alone when none |
| Imports, rules | `@` imports; `.claude/rules` with `paths:` | none |
| Exclusions | `claudeMdExcludes` from every settings layer a hook can see (user, project, local, managed), the arrays merged | a project with `trust_level = "untrusted"`; `project_doc_max_bytes = 0` |
| Budget | 4 MiB per file: a file over it is skipped, a version with an import over it is cut | 32 KiB shared, cut deepest first |
| Native-held at start | the chain for the session's cwd | the chain for the session's cwd, held whole |
| After compaction | root `CLAUDE.md`, its imports, unscoped rules | the versions held when the epoch began (Codex re-sends its cached chain) |
| Subagent, clear | nothing until a fixture proves otherwise | the same |

The core credits nothing for the "After compaction" row: what the provider reloads is delivered once more (ADR 0003).

A version the provider cuts or skips under its budget is not held whole, so it is never credited; Babylon still delivers it. Configuration given at launch is invisible to a hook (`docs/hooks.md`, "What a hook cannot see").

## Agent identity at runtime

Real payloads from both providers always carry `session_id`, and `agent_id` for a subagent only. A payload does not say its agent when `session_id` is missing, when either id has the wrong type or is sent twice, or when an id cannot name a file: 1 to 128 visible ASCII characters, with no `/` and no `.` at the start.

- On `PreToolUse` that fails closed, wherever the call is (ADR 0005): without the agent's state the call cannot be decided.
- A lifecycle event is still read, without an agent. A session start still gives its notice, and no state is read or written.
- An `agent_id` that cannot be read never stands for the main agent, whose state is another agent's.
- `source` is no part of the identity. One Babylon cannot read is an unknown way to start, which credits nothing.

## Consequences

- ADR 0011's three seams stand. The dialect seam becomes a description read by one engine, and capability declarations are added to the adapter seam.
- ADR 0001's gate is expressed in tool classes. ADR 0002 gains the Codex promotion rule. ADR 0007's discovery dialects are descriptions, and Codex has one.
- The contract test suite writes each scenario once, in neutral terms, and runs it through every adapter. A difference between providers is an expectation read from a capability, never a branch on the provider.
- Adding a provider means declaring its capabilities and its dialect description, recording its payloads, and passing the contract suite. ADR 0021's checklist is extended to say so.

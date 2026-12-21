# Codex 0.179.0: facts the context resolver rests on

What Codex does natively with repository instructions, and what its hooks let an adapter see and say, as far as epic 3 (#3) needs them to define one provider-neutral core. Read in the source at tag `rust-v0.179.0` (paths under `codex-rs/`), checked against the installed `codex-cli 0.179.0`. A fact marked **live** was seen in a `codex exec` session run by the recipe in `docs/hooks.md`; every other fact is **source**. Only two live sessions were started, on 2026-12-21. Both reached the account's usage limit before any tool call, so the tool path has not been seen live. `docs/hooks.md` already covers registration, trust, block semantics and the `SessionStart`/`PreToolUse` payloads, and this file does not repeat them.

## Summary for the contract

- **Discovery.** Per directory from the root marker (`.git` by default, a file or a folder) down to cwd, the first of `AGENTS.override.md`, `AGENTS.md` and the configured fallbacks is used. Codex has no imports, no path-scoped rules and no per-file exclusions. All files share one 32 KiB budget, and the deepest files are cut or dropped first. Loading happens at session start and again only when cwd, trust or the budget changes. Codex itself never loads lazily: the base prompt tells the model to look for `AGENTS.md` files on its own.
- **Gate.** `PreToolUse` fires before every tool except hosted ones. Allowing a call with `additionalContext` works, and the model reads that text with the call's output. A block is the call's output, prefixed `Command blocked by PreToolUse hook:`. Codex has no structured read tool.
- **Response boundary.** Codex has no `PostToolBatch`. `PreModelRequest` (`kind: "sampling"`) fires before each model request, and the next request is built only after every output of the previous response is in history. So `PreModelRequest` n+1 closes batch n. It is an observer hook: what it prints is ignored, and it cannot block.
- **Lifecycle.** Codex has `PreCompact`, `PostCompact`, `SessionStart` (`startup`, `resume`, `clear`, `compact`, `fork`), `SessionEnd`, `SubagentStart`, `SubagentStop`, `Stop`, `UserPromptSubmit` and `Interrupt`. A subagent gets `SubagentStart` and never a compact-sourced `SessionStart`. `PreCompact` and `PostCompact` carry the subagent's `agent_id`.
- **After compaction.** Codex re-emits the whole cwd `AGENTS.md` chain, not only the root, and the text is its cached snapshot.
- **Caps.** `additionalContext` is cut at 2,500 tokens (about 10,000 bytes) per handler by default. The overflow is spilled to a file and the model gets a preview. A block reason has no hook-level cap, but as a tool output it is middle-truncated at about 48,000 bytes on bundled models, and at 12,000 on an unknown model.

## A. Native instruction discovery

Codex CLI at tag `rust-v0.179.0`. Paths are relative to the repo root. Every bullet was read in source at this checkout; nothing was run. Items that could not be established are listed at the end.

### A1. File names per directory and precedence

- Candidate names per directory, in order: `AGENTS.override.md`, `AGENTS.md`, then each `project_doc_fallback_filenames` entry. `codex-rs/core/src/agents_md.rs:391-415`, constants `:49-51`. **source**
- Fallback entries that are empty, `.`/`..`, or contain `/` or NUL are ignored (on a Windows executor also `\` and `:`); duplicates are dropped. `codex-rs/core/src/agents_md.rs:395-413`. **source**
- `project_doc_fallback_filenames` defaults to an empty list. `codex-rs/config/src/config_toml.rs:86-88`, `:350-352`. **source**
- At most one file per directory: the first candidate whose metadata says "is a file" wins; a directory of that name, or a missing name, falls through to the next candidate. `codex-rs/core/src/agents_md.rs:276-290`, `:328-365`, `:379-389`. **source**
- So `AGENTS.override.md` replaces (not adds to) `AGENTS.md` in the same directory. `codex-rs/core/src/agents_md.rs:278-288`. **source**

### A2. Directories searched

- Root = nearest ancestor of cwd that holds any `project_root_markers` entry. `codex-rs/core/src/agents_md.rs:248-255`, module doc `:10-18`. **source**
- Default marker list is exactly `[".git"]`. `codex-rs/config/src/project_root_markers.rs:5`, `:45-50`. **source**
- `project_root_markers` is read from the merged config with project (`.codex/config.toml`) layers excluded, so a repository cannot move its own root. `codex-rs/core/src/agents_md.rs:226-240`. **source**
- Key unset → default; `[]` → root detection disabled (only cwd is searched); not an array of strings → error, and AGENTS.md discovery falls back to the default with a log warning. `codex-rs/config/src/project_root_markers.rs:16-43`, `codex-rs/core/src/agents_md.rs:233-240`, `:313`. **source**
- Search directories = root down to cwd inclusive, root first; no marker found → cwd only; never above the root. `codex-rs/core/src/agents_md.rs:256-273`, `:10-18`. **source**
- A marker counts when its metadata lookup succeeds; file vs directory is not checked. A linked worktree's `.git` FILE therefore marks the root exactly like a `.git` directory. `codex-rs/file-system/src/find_up.rs:106-116`; batched path `codex-rs/core/src/agents_md.rs:360-362`. **source**
- Non-`NotFound` marker errors are treated as "no marker here" in instruction discovery (`FindUpErrorPolicy::Ignore`). `codex-rs/core/src/agents_md.rs:248-255`, `codex-rs/file-system/src/find_up.rs:111-115`. **source**
- Discovery never reads the main checkout of a linked worktree: it only walks cwd's ancestors up to the first marker and does not parse the `.git` file. `codex-rs/core/src/agents_md.rs:256-273`, `:304-377`. **source**
- Cwd outside any git repo (no marker in any ancestor): only cwd itself is probed. `codex-rs/core/src/agents_md.rs:271-273`, `:367-370`. **source**
- Divergence inside Codex: the config loader's own root finder skips a `.git` DIRECTORY that has no `HEAD`; AGENTS.md discovery has no such check, so the two roots can differ for a stray empty `.git` directory. `codex-rs/config/src/loader/mod.rs:1784-1822` vs `codex-rs/core/src/agents_md.rs:360-362`. **source**
- Contrast (hooks, not instructions): in a linked worktree, project `hooks` declarations are replaced by those of the matching `.codex/` in the main checkout. `codex-rs/config/src/loader/mod.rs:1208-1218`, `:2065-2088`. **source**

### A3. User, managed and config-injected instruction text

- User scope file: `$CODEX_HOME/AGENTS.override.md`, then `$CODEX_HOME/AGENTS.md`; first non-empty (after trim) regular file wins; text is trimmed. `codex-rs/codex-home/src/instructions/mod.rs:41-84`. **source**
- It is re-loaded on every refresh (every step). `codex-rs/core/src/agents_md_manager.rs:105-109`. **source**
- Host-supplied "thread instructions" (`ThreadInstructionsProvider`): capped at 10,000 estimated tokens, rejected (not truncated) when larger. `codex-rs/core/src/agents_md_manager.rs:110-119`, `:203-213`. **source**
- No `/etc/codex` instruction file exists in the loader: the system paths it names are `/etc/codex/config.toml`, `/etc/codex/requirements.toml` and legacy `/etc/codex/managed_config.toml`. `codex-rs/config/src/loader/mod.rs:124`, `:153-174`, `:812`. **source**
- Config layer order, low → high: packaged defaults, macOS managed preferences, system `config.toml`, cloud (enterprise) bundle, user `$CODEX_HOME/config.toml`, selected profile, project `.codex/config.toml` layers (root → cwd), runtime `-c` flags. `codex-rs/config/src/loader/mod.rs:163-177`. **source**
- `instructions` (string): overrides the model's base/system instructions; lowest of three sources. `codex-rs/config/src/config_toml.rs:260-261`, `codex-rs/core/src/config/mod.rs:4578-4580`. **source**
- `model_instructions_file` (path): file content overrides the base instructions; beats `instructions`; loses to a caller-supplied `base_instructions` override. `codex-rs/config/src/config_toml.rs:282-286`, `codex-rs/core/src/config/mod.rs:4571-4580`. **source**
- `base_instructions` is not a `config.toml` key: it is a programmatic override (`ConfigOverrides`). `codex-rs/core/src/config/mod.rs:2940`, `:4578`. **source**
- Base instructions are sent as the request's base-instruction item, separate from the AGENTS.md fragment. `codex-rs/core/src/client.rs:1416-1424`, `codex-rs/core/src/client_common.rs:37`. **source**
- `developer_instructions` (string): rendered as an unwrapped `developer`-role fragment (kind `generic.developer_instructions`) in the initial context of each context window. `codex-rs/config/src/config_toml.rs:263-265`, `codex-rs/core/src/config/mod.rs:4584`, `codex-rs/core/src/session/mod.rs:5838-5845`, `codex-rs/core/src/context/developer_instructions.rs:20-44`. **source**
- `compact_prompt` (string) and `experimental_compact_prompt_file` (path): replace the summarization prompt sent as a `user` message during compaction; the string wins over the file. `codex-rs/config/src/config_toml.rs:288-289`, `:588`, `codex-rs/core/src/config/mod.rs:4559-4566`, `:4677-4684`, `codex-rs/core/src/compact.rs:274-285`. **source**
- `experimental_instructions_file` does not appear in `config_toml.rs` at this tag (grep of the file: no match). `codex-rs/config/src/config_toml.rs:256-292`, `:582-592`. **source**
- Managed scope: `additional_developer_instructions` in requirements (system/cloud/MDM), sent as a `developer` fragment wrapped in `<managed_developer_instructions>…</managed_developer_instructions>`; rejected above 10,000 estimated tokens. `codex-rs/config/src/config_requirements.rs:215-216`, `codex-rs/core/src/context/world_state/managed_developer_instructions.rs:18-56`, `:59-85`, `codex-rs/core/src/session/world_state.rs:666-675`. **source**
- Other text-injecting keys: `auto_review.policy` (guardian prompt), `experimental_realtime_start_instructions`, `features.guardianv3.*.routing_instructions`/`retrieval_instructions`. `codex-rs/config/src/config_toml.rs:614-615`, `:484-487`, `codex-rs/config/src/loader/mod.rs:1426-1438`. **source**
- Which layers may set them: any layer, except that a project `.codex/config.toml` has a fixed denylist removed first. The denylist is `openai_base_url`, `chatgpt_base_url`, `apps_mcp_product_sku`, `responses_api_metadata`, `model_provider`, `model_providers`, `notify`, `profile`, `profiles`, two realtime URLs, `otel`. `codex-rs/config/src/loader/mod.rs:129-146`, `:1386-1403`. **source**
- `instructions`, `developer_instructions`, `model_instructions_file`, `compact_prompt`, `experimental_compact_prompt_file` are NOT on that denylist, so a trusted repository's `.codex/config.toml` can set them (see A8). The guardian `routing_instructions`/`retrieval_instructions` are stripped from project config. `codex-rs/config/src/loader/mod.rs:133-146`, `:1426-1438`. **source**
- Repository-level sources: the project AGENTS.md chain (A1–A2) and, when trusted, project `.codex/config.toml` keys above. User/managed-level sources: `$CODEX_HOME/AGENTS(.override).md`, thread instructions, user/system/cloud/MDM config keys, `additional_developer_instructions`. `codex-rs/core/src/agents_md.rs:419-429`, `codex-rs/config/src/loader/mod.rs:163-177`. **source**

### A4. Size limit

- `project_doc_max_bytes` default = `32 * 1024` = 32,768 bytes. `codex-rs/config/src/config_toml.rs:76`, `:82-84`, `:346-348`; applied at `codex-rs/core/src/config/mod.rs:287`, `:4998`. **source**
- One budget shared by all project files and all environments, consumed root → cwd. `codex-rs/core/src/agents_md.rs:78-88`, `:123-127`, `:164-210`. **source**
- A file larger than the remaining budget is cut at the byte budget (tail dropped), with a Warning event "Loaded only N of M bytes from …". `codex-rs/core/src/agents_md.rs:183-196`. **source**
- Once the budget is 0 the remaining (deeper, more specific) files are skipped with a Warning "Skipped project instructions … starting at …". `codex-rs/core/src/agents_md.rs:167-175`. **source**
- `project_doc_max_bytes = 0` disables project docs entirely. `codex-rs/core/src/agents_md.rs:74-76`. **source**
- The budget covers project files only; user and thread instructions are outside it (a warning is emitted if the combined text exceeds it). `codex-rs/core/src/agents_md_manager.rs:138-148`. **source**
- A file that is empty after trim is not added and consumes no budget; non-UTF-8 bytes are lossily converted; the truncation is a raw byte cut before that conversion. `codex-rs/core/src/agents_md.rs:184-209`. **source**
- Discovery plus reads share one 5-minute deadline across environments. `codex-rs/core/src/agents_md.rs:64-65`, `:107-121`. **source**

### A5. Imports, scoped rules, exclusions, symlinks

- No import/include syntax: file bytes are used verbatim, no `@file` expansion. `codex-rs/core/src/agents_md.rs:178-207`. **source**
- No path-scoped rule mechanism: the only inputs to discovery are cwd, markers and candidate file names. `codex-rs/core/src/agents_md.rs:218-299`. **source**
- No exclusion setting for individual instruction files; the only off-switches are `project_doc_max_bytes = 0` and an untrusted project. `codex-rs/core/src/agents_md.rs:74-76`. **source**
- Symlinks are followed: metadata and read options default to `follow_symlinks: true`. `codex-rs/file-system/src/lib.rs:64-74`, `:90-100`; doc comment `codex-rs/core/src/agents_md.rs:215-216`. **source**
- The local filesystem resolves a symlink to its target's metadata, so a symlinked `AGENTS.md` pointing at a regular file is "a file" and is loaded. `codex-rs/exec-server/src/local_file_system.rs:493-511`, `:1034-1043`. **source**
- A dangling symlink yields `NotFound` and falls through to the next candidate name. `codex-rs/exec-server/src/local_file_system.rs:506-508`, `codex-rs/core/src/agents_md.rs:386`. **source**
- A symlinked directory in the path is walked lexically (parent of the cwd string); nothing canonicalises cwd in discovery. `codex-rs/core/src/agents_md.rs:258-268`, `codex-rs/file-system/src/find_up.rs:87-102`. **source**

### A6. When it is loaded

- Loaded by `AgentsMdManager::refresh` at session init and again when every step context is captured (before each model sampling request). `codex-rs/core/src/session/session.rs:1770-1775`, `codex-rs/core/src/session/mod.rs:4996-5005`. **source**
- Project files are re-read from disk only when the cache key changes: the list of environment selections (environment id + cwd), the active project's trust level, or `project_doc_max_bytes`. `codex-rs/core/src/agents_md_manager.rs:83-103`, `:129-135`. **source**
- So an AGENTS.md edited mid-session is NOT picked up while cwd, trust and budget are unchanged. `codex-rs/core/src/agents_md_manager.rs:120-127`, `:133-135`. **source**
- A turn whose environment cwd differs changes the cache key and triggers full re-discovery for the new cwd. `codex-rs/core/src/agents_md_manager.rs:83-97`. **source**
- The model then receives a NEW fragment prefixed `These AGENTS.md instructions replace all previously provided AGENTS.md instructions.`; if the new cwd has none, `The previously provided AGENTS.md instructions no longer apply.` `codex-rs/core/src/context/world_state/agents_md.rs:11-13`, `:44-80`. **source**
- No update is emitted when the snapshot (directory + full text) equals the previous one. `codex-rs/core/src/context/world_state/agents_md.rs:48-57`. **source**
- Compaction: the replacement history is built from a full render of the world state, with every section treated as previously absent. `codex-rs/core/src/compact.rs:464-471`, `codex-rs/core/src/context/world_state/mod.rs:760-764`. **source**
- So after compaction the whole AGENTS.md fragment (user + thread + full project chain) is re-emitted into the new context window, without the replacement notice. `codex-rs/core/src/context/world_state/agents_md.rs:59-69`, `codex-rs/core/src/session/world_state.rs:335`. **source**
- The text re-emitted at compaction is the step's cached snapshot, not a fresh disk read (same cache rule as above). `codex-rs/core/src/session/world_state.rs:335`, `codex-rs/core/src/agents_md_manager.rs:120-135`. **source**
- Resume: the world-state baseline is rebuilt from persisted rollout records (reset at each compaction record), and the persisted AGENTS.md snapshot holds the directory and full text. `codex-rs/core/src/session/rollout_reconstruction.rs:668-684`, `codex-rs/core/src/context/world_state/agents_md.rs:21-26`. **source**
- Resume therefore re-reads from disk (new manager, empty cache) and emits a replacement fragment only if the text differs from the persisted snapshot. `codex-rs/core/src/agents_md_manager.rs:53-63`, `codex-rs/core/src/context/world_state/mod.rs:772-778`, `codex-rs/core/src/context/world_state/agents_md.rs:55-57`. **source**
- No lazy load by the harness: nothing in discovery takes a tool-call path; only cwd of the selected environments. `codex-rs/core/src/agents_md.rs:68-148`. **source**
- Nested or other-repository AGENTS.md files are left to the model: the base prompt says files from cwd up to the root "are included … and don't need to be re-read. When working in a subdirectory of CWD, or a directory outside the CWD, check for any AGENTS.md files that may be applicable." `codex-rs/protocol/src/prompts/base_instructions/default.md:17-27`. **source**
- No `child_agents_md` / `ChildAgentsMd` feature exists at this tag: zero matches for those strings (and `hierarchical_agents`) in the whole checkout, including `codex-rs/features/src/lib.rs`. `codex-rs/features/src/lib.rs:201-202` (nearest instruction-related flag is `TerminalVisualizationInstructions`). **source**
- Subagents: a child inherits the parent's user and thread instructions (not the project snapshot) and discovers project docs for its own cwd. `codex-rs/core/src/agents_md_manager.rs:185-197`; callers `codex-rs/core/src/agent/control/spawn.rs:595`, `codex-rs/core/src/agent/host/spawn.rs:48`. **source**
- `/new` is described as "start a new chat during a conversation" and `/clear` as "clear the terminal and start a new chat". `codex-rs/tui/src/slash_command.rs:101`, `:110`; dispatch `codex-rs/tui/src/chatwidget/slash_dispatch.rs:342-344`, `:388-390`. **source**

### A7. How it reaches the model

- One `user`-role message fragment: `# AGENTS.md instructions for <dir>\n\n<INSTRUCTIONS>\n<text>\n</INSTRUCTIONS>`, content kind `agents_md.instructions`. `codex-rs/core/src/context/user_instructions.rs:13-41`. **source**
- `<dir>` is the environment cwd of the first project entry, not each file's directory; when there are no project entries (user-only text) the ` for <dir>` part is omitted. `codex-rs/core/src/agents_md.rs:583-596`, `:627-634`. **source**
- Text = user instructions, then thread instructions (joined by blank lines), then `\n\n--- project-doc ---\n\n`, then project files root → cwd joined by `\n\n`. `codex-rs/core/src/agents_md.rs:55`, `:496-529`. **source**
- No per-file path, heading or separator is added between project files. `codex-rs/core/src/agents_md.rs:511-527`. **source**
- Multi-environment variant (two or more environments contribute project files): the outer ` for <dir>` is dropped, the `--- project-doc ---` separator is not used, and each environment's group is preceded once by the line ``for `<environment_id>` with root <cwd>``. `codex-rs/core/src/agents_md.rs:488-494`, `:531-581`, `:583-591`, `:611-625`. **source**
- It is a "world state" section (id `agents_md`), diffed per step and re-rendered in full per context window. `codex-rs/core/src/context/world_state/agents_md.rs:36-80`, `codex-rs/core/src/session/world_state.rs:335`. **source**

### A8. Trust

- `is_untrusted()` is true ONLY for an explicit `trust_level = "untrusted"`; a project with no trust record is neither trusted nor untrusted. `codex-rs/config/src/config_toml.rs:634-648`. **source**
- So project AGENTS.md files ARE loaded for a project with no trust record, and are skipped only when explicitly untrusted. `codex-rs/core/src/agents_md.rs:74-76`. **source**
- `active_project` = the `projects` map entry for the resolved cwd, else for the git repo root; no entry → `trust_level: None`. `codex-rs/core/src/config/mod.rs:3910-3916`, `codex-rs/config/src/config_toml.rs:945-962`. **source**
- Cwd keys win over repo-root keys; each path is tried canonical first, then as spelled; intermediate directories are not consulted here. `codex-rs/config/src/project_trust.rs:16-71`, `:74-97`. **source**
- For a linked worktree the "repo root" is the MAIN repository root (resolved by reading the `.git` file, without running git), so a worktree inherits the main checkout's trust entry. `codex-rs/git-utils/src/trust.rs:12-24`, `:127-160`. **source**
- Project `.codex/config.toml` layers are stricter: enabled only when the decision is `Trusted`; no record → loaded but disabled. `codex-rs/config/src/loader/mod.rs:1188-1206`, `:1975-1976`, `:172-174`. **source**
- Disabled layers are excluded from the effective config. `codex-rs/config/src/state.rs:844-849`, `:924-930`. **source**
- A trusted project config can set `instructions`, `developer_instructions`, `model_instructions_file`, `compact_prompt` (not on the project denylist). `codex-rs/config/src/loader/mod.rs:133-146`, `:1386-1403`. **source**
- Net asymmetry: unrecorded trust → AGENTS.md loads, project config/hooks/exec policies do not. `codex-rs/core/src/agents_md.rs:74-76`, `codex-rs/config/src/loader/mod.rs:1193`. **source**

### A9. Other repository-level instruction sources

- Skills, repo: `<project .codex>/skills` for each project config layer (scope Repo), and `<dir>/.agents/skills` for directories between project root and cwd. `codex-rs/ext/skills/src/host_roots.rs:28-29`, `:136-146`, `:193-245`. **source**
- Skills, user/admin: `$CODEX_HOME/skills`, `$HOME/.agents/skills`, system config folder `skills`, plus plugin skill roots. `codex-rs/ext/skills/src/host_roots.rs:103-113`, `:151-178`. **source**
- Skills reach the model as a catalog listing; the model is told to read `SKILL.md` itself after choosing a skill (full text is not injected at session start). `codex-rs/ext/skills/src/catalog_prompt.rs:3-21`, `:96-116`. **source**
- Exec-policy rules: `*.rules` files in the `rules/` folder of each config layer folder (project `.codex/rules`, `$CODEX_HOME/rules`); disabled (untrusted) project layers are excluded. They are command policy, not instruction text. `codex-rs/core/src/exec_policy.rs:61-62`, `:762-772`, `:966`. **source**
- Project `.codex/config.toml`: repo-level, trusted only; can inject instruction text via the keys in A3. `codex-rs/config/src/loader/mod.rs:1934-2059`. **source**
- Hooks: declared in config layers including trusted project layers (worktrees take them from the main checkout); they can add model context at runtime, not at discovery. `codex-rs/config/src/loader/mod.rs:1193`, `:2065-2088`. **source**

### A. Not established

- Exact wire placement of base instructions per API mode (request `instructions` field vs a prefixed `developer` item); only `codex-rs/core/src/client.rs:1416-1424` was read.
- What `/clear` and `/new` do below the TUI dispatch (`AppEvent::ClearUi`, session checkout picker): whether a new thread/session is created and so whether session-init discovery reruns. Only the command descriptions and dispatch lines were read.
- Fork behaviour for the AGENTS.md fragment (whether a forked thread inherits the parent's world-state baseline or re-emits). Not traced.
- Whether a shell `cd` inside a tool call can change the environment selection cwd (believed no; the selection type was not read).
- Behaviour under a sandboxed (non-full-disk-read) filesystem for symlinks that leave the readable roots (`sandboxed_file_system.rs` not read).
- Whether a trusted project `.codex/config.toml` may set `projects.<path>.trust_level` for other paths (not on the denylist; not traced).
- Project-level prompt files (`.codex/prompts`) and repository-level plugins: not searched; nothing can be said either way.
- Whether `skills.include_instructions = false` or other skill settings change the catalog injection; only the catalog prompt text was read.
- The exact `project root → cwd` range and trust gating for `.agents/skills` (`host_roots.rs:236-300` was not read in full).

## B. Hooks: events, identity, lifecycle

### B1. Events and payloads

- Codex has 14 events: `PreModelRequest`, `PostModelRequest`, `PreToolUse`, `PermissionRequest`, `PostToolUse`, `PreCompact`, `PostCompact`, `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `SubagentStart`, `SubagentStop`, `Stop` and `Interrupt`. None is a `PostToolBatch`. `codex-rs/hooks/src/lib.rs:29-44`, keys `codex-rs/protocol/src/hooks.rs:9-38`.
- The payload structs are all in `codex-rs/hooks/src/schema.rs`:
  - `PreToolUse` `:276-315`.
  - `PermissionRequest` `:317-337`.
  - `PostToolUse` `:339-375`, which adds `tool_response`.
  - `PreCompact` `:377-395` and `PostCompact` `:397-415`, whose `trigger` is `manual` or `auto` `:901-903`.
  - `SessionStart` `:529-543`, with its source enum at `:897-899`.
  - `SessionEnd` `:545-556`, whose `reason` is always `"other"` `:843-845`.
  - `SubagentStart` `:579-595`.
  - `UserPromptSubmit` `:597-616`.
  - `Stop` `:618-637`, which carries `stop_hook_active` and `last_assistant_message`.
  - `SubagentStop` `:639-661`.
  - `Interrupt` `:663-677`.
- The model-request payloads are in `codex-rs/hooks/src/events/model_request.rs:22-36`, `:118-143`. Both carry `kind` (`sampling`, `foreground_compaction` or `background_compaction`), `request_id`, `attempt_number`, `session_id`, `thread_id`, `turn_id`, `cwd`, `transcript_path`, `model`, `hook_event_name`, and `agent_id`/`agent_type` for a subagent. `PostModelRequest` adds `status` (`completed`, `failed` or `cancelled`), `error`, `token_usage` and `response_id`.
- **live:** `SessionStart` (`source: "startup"`) → `UserPromptSubmit` → `PreModelRequest` (`kind: "sampling"`, `attempt_number: 1`) → `PostModelRequest` (`status: "failed"`, at the usage limit). `/private/tmp/claude-501/s/549360835942/scratchpad/live-lifecycle/hook.log` (scratch, not kept).

### B4. Response boundaries

- `PreModelRequest` and `PostModelRequest` fire around each call that opens a model response stream. Each sampling request has one `request_id`, kept across retries while `attempt_number` goes up. `codex-rs/core/src/hook_runtime/sampling.rs:1-3`, `:30-43`, `:57-131`.
- Both are observers. Their standard output is ignored `codex-rs/hooks/src/events/model_request.rs:284-287`. `onFailure: block` is rejected for them, and for `SessionEnd` `codex-rs/hooks/src/engine/discovery.rs:699-715`. Matchers are ignored for `PreModelRequest`, `PostModelRequest`, `UserPromptSubmit`, `Stop` and `Interrupt` `codex-rs/hooks/src/events/common.rs:157-177`.
- `turn_id` names one user turn, which can hold many model requests. Only `request_id` separates one response from the next. The tool-hook payloads carry no `request_id` (B5).

### B6. Working directory and extra fields

- On `PreToolUse` and `PostToolUse`, `cwd` is the tool call's own working directory when the tool gives one and its target is local. Otherwise it is the cwd of the session's local environment, or the turn's. `codex-rs/hooks/src/events/common.rs:24-29`, `codex-rs/hooks/src/events/pre_tool_use.rs:190-214`, `codex-rs/core/src/hook_runtime.rs:247-263`, `:306-312`.
- When Codex intercepts an `apply_patch` issued inside a shell command, the payload adds `parent_tool_use_id` and `workspace_cwd`. A recorded review adds `review_only: true`, and then nothing is executed and `PostToolUse` does not fire. `codex-rs/hooks/src/schema.rs:300-314`.

### B7. Compaction

- `PreCompact` and `PostCompact` fire around manual and automatic compaction, and around the token-budget and audio variants. Their `trigger` is `manual` or `auto`, and they carry the subagent's context (`agent_id`, `agent_type`) when a subagent compacts. `codex-rs/core/src/compact.rs:191`, `:218`, `codex-rs/core/src/compact_token_budget.rs:49`, `:70`, `codex-rs/core/src/hook_runtime.rs:620-650`.
- A successful compaction queues a pending `SessionStart` with source `compact`, which runs with the session's next pending start hooks. `codex-rs/core/src/session/mod.rs:5704-5707`, `codex-rs/core/src/hook_runtime.rs:143-180`.
- For a subagent, a pending `compact` (or `resume` or `clear`) start is dropped. Only `startup` and `fork` become `SubagentStart`. So a subagent's compaction is visible through `PreCompact` and `PostCompact` only. `codex-rs/core/src/hook_runtime.rs:148-173`.
- The replacement history keeps the retained user messages and the summary, then renders the whole world state as new, so the full cwd `AGENTS.md` fragment is re-emitted (A6). `codex-rs/core/src/compact.rs:639-660`, `:753-800`, `codex-rs/core/src/compact.rs:464-471`.

### B8. Clear, resume and fork

- The start source comes from the history the thread starts with:
  - a fork with a parent gives `fork`;
  - a resume, or a "fork" made of supplied history with no parent, gives `resume`;
  - a new history gives `startup`;
  - a cleared history gives `clear`.
  
  `codex-rs/core/src/session/session.rs:2389-2400`.
- `session_id` is the agent control's identity. `codex-rs/core/src/session/session.rs:739-741`, `codex-rs/core/src/agent/control/api.rs:41-43`.
- A spawned subagent starts from a new history or as a warm fork of its parent's (`InitialHistory::Forked`, `ForkPersistence::CopiedDeferred`). Both dispatch `SubagentStart`. `codex-rs/core/src/thread_manager.rs:2700-2712`, `codex-rs/core/src/hook_runtime.rs:150-163`.

### B9. Subagents

- `agent_id` is the subagent's own thread id. `agent_type` is its role name, or the default role. Both are present only for `SessionSource::SubAgent(ThreadSpawn)` sessions. `session_id` is the root's, so a subagent shares it. `codex-rs/core/src/hook_runtime.rs:1196-1225`.
- `SessionEnd` fires for the root only `:523-554`, and a subagent's `Stop` is dispatched as `SubagentStop` `:449-497`.
- A child inherits the parent's user and thread instructions, but not the project snapshot. It discovers project docs for its own cwd. `codex-rs/core/src/agents_md_manager.rs:185-197`, callers `codex-rs/core/src/agent/control/spawn.rs:595`, `codex-rs/core/src/agent/host/spawn.rs:48`.
- Context from async hooks is drained at turn boundaries. `codex-rs/core/src/hook_runtime.rs:887-933`.

### B10. What a hook is told about Codex

- `permission_mode` is `bypassPermissions` when the approval policy is Never, and `default` otherwise. `codex-rs/core/src/hook_runtime.rs:1185-1193`.
- No payload carries the Codex version or the effective configuration (schema.rs, as cited in B1).

### B2. Tool events: `PreToolUse`, `PostToolUse`, `PermissionRequest`

All **source** at tag `rust-v0.179.0` unless marked. No live confirmation: the one live session hit the account usage limit before any tool call (see "Not established").

**PreToolUse: outputs**

- Exit 0, empty stdout: call runs, nothing reaches the model. `codex-rs/hooks/src/events/pre_tool_use.rs:236-238`
- Exit 0, plain stdout (does not start with `{` or `[`): ignored, call runs, nothing reaches the model. `codex-rs/hooks/src/events/pre_tool_use.rs:236-283`, `codex-rs/hooks/src/engine/output_parser.rs:365`
- Exit 0, JSON-looking but unparsable or unknown key: hook run Failed; blocks only with `onFailure: block`. `codex-rs/hooks/src/events/pre_tool_use.rs:276-282`, `:318-321`
- Exit 2 with stderr: block, reason = trimmed stderr. Exit 2 with empty stderr: Failed. `codex-rs/hooks/src/events/pre_tool_use.rs:284-299`
- Any other exit code, or no exit code: Failed. `codex-rs/hooks/src/events/pre_tool_use.rs:301-314`
- `hookSpecificOutput.permissionDecision: "deny"` + `permissionDecisionReason`: block. `decision: "block"` + `reason` (legacy keys, used only when no `permissionDecision`/`permissionDecisionReason`/`updatedInput` is present): block. `codex-rs/hooks/src/engine/output_parser.rs:132-161`
- `hookSpecificOutput.additionalContext`: one `developer` message (kind `hooks.additional_context`, no wrapper text) appended to history when the hooks of that call finish, before the tool runs. `codex-rs/core/src/hook_runtime.rs:274-278`, `:964-980`, `codex-rs/core/src/context/hook_additional_context.rs:19-43`
- A valid blocking output may also carry `additionalContext`: the context is recorded first, then the block is returned, so the model gets both. `codex-rs/hooks/src/events/pre_tool_use.rs:247-276`, `codex-rs/core/src/hook_runtime.rs:274-303`
- `permissionDecision: "allow"` + `updatedInput`: rewrites the tool input. `allow` without `updatedInput`, `ask`, `updatedInput` without `allow`, deny without reason: invalid (Failed), and the `additionalContext` is dropped. `codex-rs/hooks/src/engine/output_parser.rs:444-470`, `codex-rs/core/src/tools/registry.rs:1290-1301`
- `continue: false`, `stopReason`, `suppressOutput`: invalid (Failed). `codex-rs/hooks/src/engine/output_parser.rs:372-382`
- `systemMessage`: a Warning entry on the hook-run event; `run_pre_tool_use_hooks` writes nothing but `additionalContext` to history. `codex-rs/hooks/src/events/pre_tool_use.rs:239-244`, `codex-rs/core/src/hook_runtime.rs:274-278`
- A handler with `async: true` cannot block or rewrite (control effects need sync mode). `codex-rs/hooks/src/engine/mod.rs:265-267`, `codex-rs/hooks/src/events/pre_tool_use.rs:259`
- `onFailure: block` turns any Failed run into a block with a fixed reason. `codex-rs/hooks/src/events/pre_tool_use.rs:318-321`, `codex-rs/hooks/src/events/common.rs:75-90`

**(a) Where the context lands in the next request**

- The model's `function_call` (or `custom_tool_call`) item is recorded in history when its `output_item.done` event arrives, before the call is dispatched. `codex-rs/core/src/stream_events_utils.rs:365-389`
- Dispatch starts at once in a spawned task while the response is still streaming (`[responses] process_mode`, default `streaming`: "A tool can start before its response is complete"). `codex-rs/core/src/stream_events_utils.rs:391-424`, `codex-rs/core/src/tools/parallel.rs:325`, `codex-rs/config/src/config_toml.rs:743-759`
- `PreToolUse` runs inside that dispatch, after environment resolution and before the handler. `codex-rs/core/src/tools/registry.rs:942-977`
- Tool outputs are recorded only after the response stream has ended, one by one in call order (`FuturesOrdered`), each when its call completes. `codex-rs/core/src/session/turn.rs:3487`, `:3813-3815`, `:4279-4296`, `:3322-3340`, `codex-rs/core/src/tools/parallel.rs:413`
- So for one call the next request holds: `function_call` → `developer` context → `function_call_output`. The context always precedes its own call's output, and reaches the model in the same request as that output, never before the call runs.
- With N calls the order is: each `function_call` at its stream time; each context when that call's hooks finish (so it can sit between later `function_call`/reasoning items of the same response, in hook-completion order, not call order); outputs in call order after the stream ends. Context k can land after output j (j < k) when call k's hooks finish after the stream ended and call j was already recorded (always possible for exclusive tools, which wait for the lock). Contexts and outputs therefore interleave. `codex-rs/core/src/session/turn.rs:3322-3340`, `codex-rs/core/src/tools/parallel.rs:347-359`
- Nothing reorders history when the prompt is built: normalization only adds missing outputs, drops orphan outputs and strips unsupported media. `codex-rs/core/src/context_manager/history.rs:1423-1438`

**(c) What a block looks like to the model**

- Text: `Command blocked by PreToolUse hook: <reason>` for `tool_name` `Bash` or `apply_patch`; `Tool call blocked by PreToolUse hook: <reason>. Tool: <tool_name>` otherwise. Trailing `.`s of the reason are trimmed. First blocking handler's reason in configured order. `codex-rs/core/src/hook_runtime.rs:284-303`, `codex-rs/hooks/src/events/pre_tool_use.rs:128-131`
- It is the output item of the blocked call itself: `function_call_output` (for the freeform `apply_patch`: `custom_tool_call_output`) with the same `call_id`, body = that text, internal `success: Some(false)`. `codex-rs/core/src/tools/registry.rs:958-971`, `codex-rs/core/src/tools/parallel.rs:175-177`, `:514-539`
- `success` is not sent to the model: the payload serializes as the plain string only. `codex-rs/protocol/src/models.rs:2455-2467`
- The handler does not run and `PostToolUse` does not fire for a blocked call. `codex-rs/core/src/tools/registry.rs:958-971` (returns before `:1083-1098`)
- A block of an `apply_patch` intercepted inside `exec_command` is delivered as the output of the enclosing `exec_command` call, same text. `codex-rs/core/src/tools/handlers/apply_patch.rs:537-557`, `codex-rs/core/src/tools/handlers/unified_exec/exec_command.rs:234-251`, `codex-rs/tools/src/function_call_error.rs:5-16`

**(b) PostToolUse**

- Fires after the handler returned `Ok` with `success_for_logging()` true and a payload exists. Not after a `PreToolUse` block, a handler error, or an abort. `codex-rs/core/src/tools/registry.rs:1132-1137`, `:1226-1227`
- Default payload needs a function payload, a successful result and at least one matching `PostToolUse` handler. `codex-rs/core/src/tools/registry.rs:1332-1353`
- `exec_command`: `success_for_logging` is always true, so it fires whatever the exit status, but only once the process has ended (no payload while `process_id` is set); a `write_stdin` poll that sees the end fires it, as `Bash`. `codex-rs/core/src/tools/context.rs:503-505`, `:536-543`, `codex-rs/core/src/tools/handlers/unified_exec/write_stdin.rs:157-164`
- Payload = PreToolUse fields + `tool_response`. `codex-rs/hooks/src/events/post_tool_use.rs:156-180`
- `hookSpecificOutput.additionalContext`: `developer` message recorded when the post hooks finish, i.e. before that call's output item is recorded. `codex-rs/core/src/tools/registry.rs:1314-1329`
- `decision: "block"` + `reason`, or exit 2 + stderr: the tool has already run; the model-visible output is REPLACED (not appended) by the reason text, as the call's output with `success: Some(false)`. Several reasons are joined with a blank line. `codex-rs/hooks/src/events/post_tool_use.rs:241-250`, `:266-275`, `:130-135`, `codex-rs/core/src/tools/registry.rs:1111`, `:1165-1173`
- `continue: false`: run status Stopped; the model-visible output is REPLACED by `reason` if non-empty, else `stopReason`, else `PostToolUse hook stopped execution`. The outcome has no stop field: the turn is not stopped by it. `codex-rs/hooks/src/events/post_tool_use.rs:45-51`, `:222-236`, `codex-rs/core/src/tools/registry.rs:1174-1182`, `:359-383`
- `decision: "block"` without reason, `reason` without `decision`, `suppressOutput`, `updatedMCPToolOutput`: invalid (Failed); `additionalContext` dropped. `codex-rs/hooks/src/engine/output_parser.rs:210-226`, `:396-402`, `:434-442`, `codex-rs/hooks/src/events/post_tool_use.rs:209-221`
- Plain stdout: ignored. Exit 2 with empty stderr, other exit codes: Failed. `onFailure: block` makes a failure replace the output with the fixed failure reason. `codex-rs/hooks/src/events/post_tool_use.rs:200-202`, `:258-296`, `:303-306`
- No output ever appends to the tool output; the only non-replacing channel is `additionalContext`.

**PermissionRequest**

- Fires only when a call needs approval, before the reviewer or user is asked. `codex-rs/core/src/tools/approvals.rs:624-635`
- Output: `hookSpecificOutput.decision.behavior` `allow`|`deny` (+ `message`); exit 2 + stderr = deny. Any deny wins. `codex-rs/hooks/src/schema.rs:190-212`, `codex-rs/hooks/src/events/permission_request.rs:157-170`, `:263-264`
- Allow: approved without asking (unless a human verdict is required). Deny: denied with the message (default `PermissionRequest hook denied approval`). No decision: normal approval flow. `codex-rs/core/src/tools/approvals.rs:637-650`, `codex-rs/hooks/src/engine/output_parser.rs:419-431`
- `continue: false`, `stopReason`, `suppressOutput`, `updatedInput`, `updatedPermissions`, `interrupt: true`: invalid. `codex-rs/hooks/src/engine/output_parser.rs:384-394`, `:404-417`
- It has no `additionalContext` and writes nothing to history. `codex-rs/hooks/src/schema.rs:190-195`, `codex-rs/core/src/hook_runtime.rs:364-370`

### B3. Limits

All **source** at tag `rust-v0.179.0`.

- `additionalContextLimit` (per handler): token limit on each `additionalContext` text, default 2,500 tokens, a token counted as 4 bytes rounded up (≈10,000 bytes); `0` disables it. Over the limit the full text goes to `<temp_dir>/hook_outputs/<thread_id>/<uuid>.txt` and the model gets a head/tail preview plus `\n\nFull hook output saved to: <path>`. `codex-rs/hooks/src/output_spill.rs:12-13`, `:60-92`, `:126-135`, `codex-rs/utils/string/src/truncate.rs:6`, `:94-96`
- It applies to `PreToolUse` and `PostToolUse` contexts alike. `codex-rs/hooks/src/events/post_tool_use.rs:124-128`
- A `PreToolUse` block reason has no cap in the hooks code or where the block text is built. `codex-rs/hooks/src/events/pre_tool_use.rs:128-131`, `codex-rs/core/src/hook_runtime.rs:294-303`
- But it travels as a `function_call_output` / `custom_tool_call_output`, and every such item is truncated when recorded into live history. `codex-rs/core/src/context_manager/history.rs:909-921`
- The budget is the model's `truncation_policy` × 1.2, fixed per item when recorded. `codex-rs/core/src/session/mod.rs:4510-4525`, `codex-rs/utils/output-truncation/src/lib.rs:48-52`
- It depends on the model: every model in the bundled catalogue has `tokens` / 10,000, so 12,000 tokens ≈ 48,000 bytes; the fallback for an unknown model is `bytes` / 10,000, so 12,000 bytes. `codex-rs/models-manager/models.json:16-18` (same at each entry), `codex-rs/models-manager/src/model_info.rs:131`, `codex-rs/protocol/src/protocol.rs:3953-3986`
- The owner's `tool_output_token_limit` in `config.toml` replaces the model's limit. `codex-rs/models-manager/src/model_info.rs:33-45`, `codex-rs/config/src/config_toml.rs:355`
- Over budget, the middle is cut and replaced by `…N tokens truncated…`, keeping head and tail; no warning header, no spill file. `codex-rs/utils/output-truncation/src/lib.rs:83-98`, `:166-173`, `codex-rs/utils/string/src/truncate.rs:28-40`
- The rollout file keeps the full payload ("truncation applies only to live history"), so a rollout does not show what the model received for an oversized output. `codex-rs/core/src/context_manager/history.rs:801-802`
- Hook stdout and stderr are captured whole (`wait_with_output`, lossy UTF-8): no size cap; the only bound is the handler timeout. `codex-rs/hooks/src/engine/command_runner.rs:334-345`, `:361-362`
- `PostToolUse` feedback text (block reason or stop text) is spilled at the default 2,500 tokens, whatever the handler's `additionalContextLimit`; it then replaces the tool output and so also falls under the output truncation above. `codex-rs/hooks/src/engine/mod.rs:586-600`, `codex-rs/hooks/src/output_spill.rs:60-63`
- `Stop` continuation text is spilled at the same default 2,500 tokens. `codex-rs/hooks/src/engine/mod.rs:647-655`, `codex-rs/hooks/src/output_spill.rs:110-123`
- Consequence for a chain delivered in a block reason: a reason up to ≈48,000 bytes survives on bundled models, ≈12,000 bytes on an unknown model, and less if the owner lowered `tool_output_token_limit`; a chain delivered as `additionalContext` is cut at ≈10,000 bytes unless the entry sets `additionalContextLimit`.

### B5. Parallel tool calls

All **source** at tag `rust-v0.179.0` unless marked **live**.

- Every sampling request is sent with `parallel_tool_calls: true`, except for a model flagged `use_responses_lite`. One response can hold several tool calls. `codex-rs/core/src/session/turn.rs:2217`, `codex-rs/core/src/client.rs:1506`
- Each tool has a `supports_parallel_tool_calls` flag, default `false`. `codex-rs/tools/src/tool_executor.rs:135-137`, `codex-rs/core/src/tools/registry.rs:792-795`
- `true` for `exec_command`, `write_stdin`, `view_image`, `tool_search`, dynamic tools, MCP resource tools, `list_agents`, and MCP tools that opt in or are read-only. `codex-rs/core/src/tools/handlers/unified_exec/exec_command.rs:172-174`, `unified_exec/write_stdin.rs:58-60`, `view_image.rs:87-89`, `tool_search.rs:215-217`, `dynamic.rs:93-95`, `mcp.rs:196-202`, `multi_agents_v2/list_agents.rs:13-15` (all under `codex-rs/core/src/tools/handlers/`)
- `false` (default) for `apply_patch`, `update_plan`, `spawn_agent` and the other tools that do not override it. `codex-rs/core/src/tools/handlers/apply_patch.rs:289-340` (no override)
- One `RwLock` per response's tool runtime: a parallel tool takes it for reading, any other tool for writing. So shell calls run together, and an `apply_patch` runs alone. `codex-rs/core/src/tools/parallel.rs:59`, `:123`, `:347-359`
- The lock is taken before dispatch and held until it returns, and dispatch contains `PreToolUse`, the handler and `PostToolUse`. An exclusive call's `PreToolUse` therefore starts only after every earlier-admitted sibling has finished, `PostToolUse` included. `codex-rs/core/src/tools/parallel.rs:337-412`, `codex-rs/core/src/tools/registry.rs:950-977`, `:1083-1157`
- Calls are dispatched as each output item completes in the stream, not after the whole response (default `[responses] process_mode = "streaming"`). With `after_complete_response` the items are held until the response completes. `codex-rs/core/src/stream_events_utils.rs:365-424`, `codex-rs/core/src/session/turn.rs:3690`, `:3813-3815`, `codex-rs/config/src/config_toml.rs:743-759`, `codex-rs/core/src/client/response_delivery.rs:59-68`
- Sibling `PreToolUse` hooks are NOT all run before any sibling executes. Each call runs its own hook → handler → post hook chain in its own task; chains of parallel tools overlap freely, so call B's `PreToolUse` can come after call A's `PostToolUse`, and call A can already have run before call B was even streamed. `codex-rs/core/src/tools/parallel.rs:325-412`
- Outputs are collected, in call order, only after the stream has ended; the next sampling request is built after all of them are recorded. `codex-rs/core/src/session/turn.rs:4279-4296`, `:3322-3340`
- No tool-hook payload field marks a batch: `PreToolUse`/`PostToolUse` carry `turn_id` and `tool_use_id` only, no response or request id, no sibling list. `codex-rs/hooks/src/schema.rs:276-315`, `:339-375`
- There is no `PostToolBatch` event. `codex-rs/hooks/src/lib.rs:29-44`
- The response boundary exists as two observer events. `PreModelRequest` (`kind: "sampling"`) fires before each request that opens a response stream; it carries `request_id` (one per sampling request, kept across retries), `attempt_number`, `turn_id`, and `agent_id`/`agent_type` for a subagent. `PostModelRequest` adds `status` `completed`|`failed`|`cancelled` and `response_id`. `codex-rs/core/src/hook_runtime/sampling.rs:30-43`, `:57-131`, `codex-rs/hooks/src/events/model_request.rs:22-36`, `:118-143`
- Seen **live** in `codex exec` 0.179.0: `PreModelRequest` then `PostModelRequest` with the same `request_id`, `attempt_number` 1, `status` `failed` (the request hit the usage limit). `/private/tmp/claude-501/s/549360835942/scratchpad/live-tools/log.txt`, rollout `/private/tmp/claude-501/s/549360835942/scratchpad/live-tools/codex/sessions/2026/12/21/rollout-2026-12-21T23-10-55-01a29927-d72e-70c3-a508-1b83e1a346e3.jsonl`
- Order that follows for one agent: `PreModelRequest` (request n) → that response's `PreToolUse`/`PostToolUse` events, in any overlap → `PreModelRequest` (request n+1), sent only after all outputs of response n are in history. A `PreToolUse` seen after `PreModelRequest` n+1 belongs to response n+1 or later.
- In streaming mode `PostModelRequest` n (fired at the response's `completed` event) can come AFTER the first `PreToolUse` events of response n, so it does not open the batch; `PreModelRequest` n+1 closes it. `codex-rs/core/src/client/response_delivery.rs:76-131`, `codex-rs/core/src/stream_events_utils.rs:391-424`
- Their stdout is ignored and `onFailure: block` is rejected for them: they observe, they cannot deliver or block. `codex-rs/hooks/src/events/model_request.rs:284-287`, `codex-rs/hooks/src/engine/discovery.rs:699-715`

## Differences from Claude Code that a shared contract must absorb

The Claude column is what the ADRs record (0001, 0002, 0006, 0007, verified on 2.1.332). The Codex column cites the sections above.

| Capability | Claude Code | Codex 0.179.0 |
| --- | --- | --- |
| Intercept a tool before it runs | `PreToolUse`, every tool | `PreToolUse`, every tool except hosted ones (web search); an `apply_patch` inside a shell command is intercepted too (B6) |
| Allow, and attach context the model reads | yes; read beside the tool result | yes; a `developer` message the model reads with the call's output (B2a) |
| Refuse, with text the model reads | exit 2; the reason reaches the model | exit 2; `Command blocked by PreToolUse hook: <reason>` as the call's output (B2c) |
| Structured read tools | `Read`, `Grep`, `Glob` | none: reads are shell commands |
| Size the model receives | 10,000 characters | `additionalContext` 2,500 tokens (≈10,000 bytes) per handler unless the entry sets `additionalContextLimit`; a block reason, as a tool output, ≈48,000 bytes on bundled models, 12,000 on an unknown one, middle-truncated (B3) |
| Subagent identity | `agent_id`, `agent_type` | `agent_id` (its thread id), `agent_type`; `session_id` is the root's (B9) |
| Response boundary | `PostToolBatch`, then the next `PreToolUse` or `Stop` | no batch event; `PreModelRequest` (`kind: "sampling"`) n+1, then the next `PreToolUse` or `Stop` (B5) |
| Compaction | `PreCompact`, `PostCompact`, `SessionStart` `compact` | the same for the main agent; a subagent gets only `PreCompact` and `PostCompact` (B7) |
| Clear, resume, fork | `SessionStart` sources; resume keeps the id, fork gets a new one | `SessionStart` `clear`, `resume` and `fork` (B8); not seen live whether `session_id` changes |
| Native instructions at start | root chain from the dialect, with imports and unscoped rules | the cwd chain within the 32 KiB budget; a cut or skipped file is not held whole (A4); nothing when the project is explicitly untrusted (A8) |
| Native instructions after compaction | root `CLAUDE.md`, its imports and unscoped rules | the whole cwd chain as cached at its last load (A6) |
| A native report of what was loaded | `InstructionsLoaded`, partial and late, not used at runtime | none |
| Imports, scoped rules, exclusions | `@imports`, `paths:` rules, `claudeMdExcludes` | none (A5) |
| A file edited mid-session | — | not reloaded while cwd, trust and the budget are unchanged (A6) |
| Lazy native loading | nested files and path-scoped rules on a read | none; the base prompt asks the model to look for them (A6) |

## Not established

- Whether `session_id` changes after `/clear` or `/new`. The TUI dispatch was read, but not the thread creation below it.
- Whether a hook's earlier `additionalContext` (a `developer` message) survives compaction. The replacement history is built from retained user messages and a summary, so it is believed dropped, but this was not traced item by item.
- Whether a `PostCompact` or `SubagentStart` output can carry `additionalContext` to the model. That is the channel for an epoch notice to a subagent.
- Whether a subagent spawned as a warm fork holds its parent's earlier hook context. The fork copies history, so it should, but this was not traced.
- The wire placement of base instructions per API mode.
- Behaviour under a sandboxed filesystem for symlinks that leave the readable roots.
- `.codex/prompts` and repository-level plugins were not searched.
- None of the tool path was seen live (B2a, B2b, B5): the account's usage limit was reached before the first tool call.

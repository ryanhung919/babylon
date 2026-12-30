# `babylon prompts`

`babylon prompts` finds wording in rules, skills and agent definitions that was shown to cost tokens without better results, and says what to write instead. It is advice: it changes nothing, blocks nothing and exits 0 whatever it finds. `--json` prints one JSON document.

Without a path it reads the Markdown that Claude Code and Codex give their agents, from your home folder and from the repository you are in. Hidden folders and skills downloaded from your account are left out, because you cannot edit them. Name files or folders to check those instead.

| Found | Measured effect | Source |
| --- | --- | --- |
| Asking to double-check | 23% more cost, no better results | [Anthropic](https://claude.dev/blog/unhobbling-agent-harnesses/) |
| Asking to be extra careful | 11% more cost | The same |
| A specialist that must be used | 55% more cost | The same |
| A review of every step | 89% more cost | The same |
| Comparing several approaches | 2.4 to 7.4 times the reasoning | [Study](https://arxiv.org/html/2608.01347) |
| Asking to think deeply | 1.6 to 2.2 times the reasoning | The same |
| A tour of the repository in `CLAUDE.md`, `AGENTS.md` or their local forms | No help in finding files. Such files as a whole cost over 20% more | [Study](https://arxiv.org/html/2602.11988v3) |
| An agent definition that never says what to report or what must pass | Not measured; Anthropic advises completion criteria | The first |
| Words in capitals, such as MUST | Not measured; Anthropic [advises plain wording](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices) | |

Anthropic's figures come from one small support benchmark and the first study used mostly open models on small tasks, so read them as a direction.

A wrong finding costs you more than a missed one, so it leaves alone:

- Text in quotes, code, a comment or a block quote.
- What follows a word such as "not", "avoid" or "skip" in its sentence, or in a list that such a sentence opens.
- A sentence about the wording, or about what a user asks for.
- "Be careful" that goes on to say of what, and a review of each finished task.
- Asking Haiku to run a real check, because Anthropic [advises it for that model](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/prompting-claude-haiku-5-5).
- An agent definition that orders a report or an answer anywhere, however vague.

It misses:

- The same request in other words: phrases are matched as written.
- A tour of the repository under another heading, such as "Architecture".
- Files it does not look at by itself: those that an `@` line imports, `CLAUDE.md` and `AGENTS.md` in subfolders, and Codex's agent definitions, which are TOML. Name the Markdown ones to check them.

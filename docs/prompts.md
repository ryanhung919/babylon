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
| A tour of the repository in `CLAUDE.md` or `AGENTS.md` | Over 20% more cost | [Study](https://arxiv.org/html/2602.11988v3) |
| An agent definition that never says what to report or what must pass | Not measured | |
| Words in capitals, such as MUST | Not measured; Anthropic [advises plain wording](https://platform.claude.com/docs/en/build-with-claude/prompt-engineering/claude-prompting-best-practices) | |

Anthropic's figures come from one small support benchmark and the first study used mostly open models on small tasks, so read them as a direction.

Text in quotes, code or a block quote is not read, nor is a phrase that its own sentence advises against. Asking Haiku to run a real check is left alone, because that improved its results. The words are matched as written, so the same request in other words is missed.

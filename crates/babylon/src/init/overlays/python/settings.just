# `uv run --locked` fails where `uv.lock` is out of date, and never changes it.

# Where `just setup` puts uv. A new terminal has it on PATH, this one may not.
export PATH := env("PATH") + ":" + env("HOME") / ".local/bin"

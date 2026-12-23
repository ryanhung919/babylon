# The recipes run the scripts of `package.json` on the Node that
# `.node-version` names.

# Where `just setup` puts fnm and pnpm. A new terminal has them on PATH, this
# one may not.
export PATH := env("PATH") + ":" + env("HOME") / ".local/share/fnm" + ":" + env("HOME") / ".local/share/pnpm/bin"

# Dependencies that differ from the lockfile are an error, not installed.
export PNPM_CONFIG_VERIFY_DEPS_BEFORE_RUN := "error"

run := "fnm exec -- pnpm run"

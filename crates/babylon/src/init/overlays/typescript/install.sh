# The justfile has both folders on PATH, so the two are found at once.
if ! have fnm; then
    say "installing fnm from https://fnm.vercel.app/install"
    # `--force-no-brew`: the script itself, so macOS needs no Homebrew for it.
    curl -fsSL https://fnm.vercel.app/install |
        SHELL="${SHELL:-/bin/bash}" bash -s -- --install-dir "$HOME/.local/share/fnm" --force-no-brew
fi
if ! have pnpm; then
    say "installing pnpm from https://get.pnpm.io/install.sh"
    curl -fsSL https://get.pnpm.io/install.sh |
        SHELL="${SHELL:-/bin/bash}" PNPM_HOME="$HOME/.local/share/pnpm" sh
fi

if ! fnm exec -- node --version >/dev/null 2>&1; then
    say "installing the Node that .node-version names"
    fnm install
fi

fnm exec -- pnpm install --frozen-lockfile

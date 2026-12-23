if ! have uv; then
    say "installing uv from https://astral.sh/uv/install.sh"
    # The justfile has this folder on PATH, so uv is found at once.
    curl -LsSf https://astral.sh/uv/install.sh | env UV_INSTALL_DIR="$HOME/.local/bin" sh
fi

# The newest uv installs it: an older one does not know a newer Python.
if ! uv python find >/dev/null 2>&1; then
    say "installing the Python that .python-version names"
    uv tool run uv@latest python install --no-bin
fi

uv sync --locked

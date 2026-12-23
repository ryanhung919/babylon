# The justfile has the folder of both on PATH, so they are found at once.
if ! have rustup; then
    say "installing rustup from https://sh.rustup.rs"
    # Without a toolchain: the project names its own, installed below.
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y --profile minimal --default-toolchain none
fi
if ! have cargo-nextest; then
    say "installing cargo-nextest from https://get.nexte.st/install.sh"
    curl -LsSf https://get.nexte.st/install.sh | sh
fi

# Told not to install it themselves, both fail where a part is missing.
if ! RUSTUP_AUTO_INSTALL=0 cargo fmt --version >/dev/null 2>&1 ||
    ! RUSTUP_AUTO_INSTALL=0 cargo clippy --version >/dev/null 2>&1; then
    say "installing the Rust that rust-toolchain.toml names"
    rustup toolchain install --no-self-update
    # A file of the owner's may name a channel alone.
    rustup component add clippy rustfmt
fi

cargo fetch --locked

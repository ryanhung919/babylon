# `--locked` fails where `Cargo.lock` is out of date, and never changes it.

# Where `just setup` puts cargo and its tools. A new terminal has it on PATH,
# this one may not. It comes first: another cargo does not read
# `rust-toolchain.toml`.
export PATH := env("CARGO_HOME", env("HOME") / ".cargo") / "bin" + ":" + env("PATH")

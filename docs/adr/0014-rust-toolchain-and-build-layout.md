---
status: accepted, amended by ADR 0015
---
# Rust is managed by rustup with a pinned toolchain and one central build directory

Babylon is the first Rust project on this machine, so its setup is the convention later projects inherit. The choices favour the official, widely adopted path and a small disk footprint on a 256 GB machine.

- **Toolchain manager: `rustup`**, from the official installer, with the minimal profile. Homebrew's `rust` formula installs one unpinnable version and is not used.
- **Pinned per repository.** A `rust-toolchain.toml` names an exact stable version and the `clippy` and `rustfmt` components, so `rustup` installs the right toolchain on first use. Upgrades are deliberate edits.
- **Central build directory.** The user-level Cargo configuration sets `build.build-dir = "{cargo-cache-home}/build/{workspace-path-hash}"` (stable since Cargo 1.91). Intermediate artifacts, which are the bulk of the disk cost, live under `~/.cargo/build/` for every project; a repository's `target/` holds only final binaries. Reclaiming space is deleting one directory, and everything in it rebuilds.
- **Lint and format: `clippy` and `rustfmt`**, the official tools. **Tests: `cargo-nextest`. Benchmarks: `hyperfine`.** Standalone tools are installed as prebuilt binaries through Homebrew, not compiled from source.
- **Task runner: `just`**, as in every stack Babylon provisions (ADR 0015).
- **Project defaults.** Edition 2024, a committed `Cargo.lock`, workspace-level dependency versions and lints, and a release profile tuned for small, fast-starting binaries (link-time optimisation, one codegen unit, abort on panic, stripped symbols).

## Considered options

- **A compilation cache (`sccache`).** Helps across machines or CI; on one machine it adds disk use for little gain. Rejected.
- **An alternative linker.** `mold` does not target macOS and the system linker is already fast. Rejected.
- **Nightly features.** Not needed. Rejected.
- **Prebuilt binaries from CI instead of local builds.** Removes the local toolchain but adds a release pipeline before anything runs. Rejected for now.

## Consequences

- Cargo never runs from a hook or a statusline render. `babylon install` copies release binaries out of the checkout (ADR 0008).
- The toolchain costs roughly 1 GB. Cargo cleans its own download cache automatically; the build directory is cleaned by hand.
- A panic aborts the process with a non-zero status, which an enforcement hook treats as a failure and blocks (ADR 0005).

## Amended by ADR 0015

A project that `babylon init` creates pins the latest stable Rust at that time, has its release profile in `.cargo/config.toml` rather than `Cargo.toml`, and runs clippy before each commit that touches its code.

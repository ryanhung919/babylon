//! What both of Babylon's binaries use: `babylon` and `statusline` (ADR 0020,
//! amending ADR 0013). Nothing goes in here that only one of them needs.
//!
//! It holds three things so far:
//!
//! - Reading a worktree's git layout from files on disk, without running
//!   git. `babylon`'s resolver uses it to tell which repository a path is
//!   in; the statusline uses it to find the worktree a working directory
//!   is in, which it then names.
//! - Reading a small file with a bound on how much of it is read
//!   ([`read_small_file`]): the layout's own files here, and the start of
//!   a repository's `config` in the statusline.
//! - The names by which Codex finds Babylon's statusline ([`codex`]),
//!   which `statusline` serves under and `babylon` registers.

pub mod codex;
mod layout;
mod paths;

pub use layout::{
    Worktree, WorktreeKind, main_checkout_of, main_checkout_of_worktree, worktree_at,
    worktrees_above,
};
pub use paths::{Longer, RealPath, RealPaths, on_disk, read_small_file, real_path};

//! What both of Babylon's binaries use: `babylon` and `statusline` (ADR 0020,
//! amending ADR 0013). Nothing goes in here that only one of them needs.
//!
//! It holds one thing so far: reading a worktree's git layout from files on
//! disk, without running git. `babylon`'s resolver uses it to tell which
//! repository a path is in; the statusline uses it to name the repository
//! and the linked worktree of a working directory.

mod layout;
mod names;
mod paths;

pub use layout::{Worktree, WorktreeKind, main_checkout_of, worktree_at, worktrees_above};
pub use names::{Names, names_of};
pub use paths::real_path;

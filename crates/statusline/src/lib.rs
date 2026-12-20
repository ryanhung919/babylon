//! The statusline's shared core and its provider adapters (ADR 0020).
//!
//! - [`rules`]: the readout and the shared rules that turn it into two
//!   lines. Knows nothing of any provider.
//! - [`text`]: the text emitter, which writes the lines as terminal text.
//! - [`tree`]: the UI tree emitter, which writes the lines as the JSON tree
//!   Codex shows in its footer.
//! - [`claude`]: the Claude Code adapter, which reads Claude Code's payload
//!   into a readout and renders it with the text emitter.
//! - [`codex`]: the Codex adapter, an MCP server that reads each thread
//!   snapshot into a readout and renders it with the UI tree emitter.
//! - `json`: follows a path of keys into the JSON either provider sends.
//! - [`names`]: the repository's and linked worktree's names for a working
//!   directory, which Codex does not report, read from its git files.

pub mod claude;
pub mod codex;
mod json;
pub mod names;
pub mod rules;
pub mod text;
pub mod tree;

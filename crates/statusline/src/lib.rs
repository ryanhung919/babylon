//! The statusline's shared core and its provider adapters (ADR 0020).
//!
//! - [`rules`]: the readout and the shared rules that turn it into two
//!   lines. Knows nothing of any provider.
//! - [`text`]: the text emitter, which writes the lines as terminal text.
//! - [`claude`]: the Claude Code adapter, which reads Claude Code's payload
//!   into a readout and renders it with the text emitter.

pub mod claude;
pub mod rules;
pub mod text;

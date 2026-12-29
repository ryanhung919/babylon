//! What registering Babylon with a provider, and taking it out again,
//! reports back: the same shapes whichever provider it was, so install and
//! uninstall read them without knowing whose file was edited.

use std::path::PathBuf;

use crate::statusline_slot::{OnInstall, OnUninstall, Settled};

/// What registering Babylon with a provider did.
pub struct Registered {
    /// Whether the provider's configuration was rewritten.
    pub rewritten: bool,
    /// How many surplus copies of a managed hook entry were taken out of
    /// the configuration.
    pub duplicates: usize,
    /// What was done about the statusline.
    pub statusline: OnInstall,
    /// A line for install's report when the provider will not run the
    /// entries just written until the owner approves them in the provider
    /// itself. `None` when nothing was added or changed, and for a
    /// provider that asks for no approval.
    pub approval: Option<String>,
}

/// What taking Babylon out of a provider's configuration did.
pub struct Unregistered {
    /// What was done about the statusline.
    pub statusline: OnUninstall,
    /// What became of the saved original.
    pub original: Settled,
    /// A warning for the owner when the configuration was left as it is
    /// although Babylon's entries may be in it: why, and what to delete by
    /// hand. The saved original is then left too.
    pub unsearched: Option<String>,
    /// A warning for the owner when an entry under Babylon's name that is
    /// not the one Babylon registers was left in place.
    pub foreign_entry: Option<String>,
}

/// A project-level configuration file that holds a managed hook entry,
/// which belongs in the user-level file only.
pub struct Elsewhere {
    pub path: PathBuf,
    pub events: Vec<String>,
}

/// A handler that runs `babylon hook` under another spelling of the
/// managed command, in the configuration file `path`.
pub struct OtherForm {
    pub path: PathBuf,
    pub event: String,
    pub command: String,
    /// It runs for tool calls and its `onFailure` is `block`: the provider
    /// blocks each call it runs it for once the program is gone.
    pub blocks_tool_calls: bool,
}

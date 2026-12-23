//! The resolver core (ADR 0022): what Babylon decides, written once for
//! every provider.
//!
//! The core decides from three inputs: Babylon's own events, the
//! capabilities an adapter declares, and the adapter's description of its
//! provider's discovery dialect. It never knows which provider an event
//! came from. Nothing under this module names a provider or its adapter,
//! even in a comment, and `just lint` fails on a line that does
//! (`scripts/check-provider-boundary.sh`).

mod capability;
mod command_scan;
mod decision;
mod dialect;
mod discovery;
mod epoch;
mod event;
mod gate;
mod quoting;
mod state;
mod targets;
mod words;

pub use capability::{Capabilities, Limit, PerAgent, Unit};
pub use command_scan::{Command, Operator, Step, Steps, Word, announces_script, is_shell, steps};
pub use decision::{Decision, DecisionClass};
pub use dialect::{
    Budget, Dialect, Exclusion, Group, Held, Imports, NativeHeld, OverBudget, Root, Rules, Take,
    When,
};
pub use discovery::{NativeLoad, NotDelivered, Place, Unresolved, Version, chain, find, walk};
pub use epoch::native_held;
pub use event::{Agent, Event, EventClass, EventKind, StartSource, Tool, ToolClass};
pub use gate::{Kept, ProjectChain, decide};
pub use quoting::closing;
pub use state::{Epoch, Holding, Record, Store, VersionId};
pub use targets::CallPath;
pub use words::words;

//! Shared plumbing for every Leonida crate and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.
//! * [`title_stats`]: what our code does on the title's threads (faults we
//!   take, instructions we emulate, hooks, HLE calls), counted per frame.

pub mod config;
pub mod logging;
pub mod policy;
pub mod title_stats;
#[cfg(feature = "vodka")]
pub mod pad;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

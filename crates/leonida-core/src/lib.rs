//! Shared plumbing for every leonida crate and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`latency`]: how old frames are, by the driver's own reports.
//! * [`live`]: variables the settings menu changes while the title runs.
//! * [`logging`]: one tracing setup for all binaries.
//! * [`pcl`]: the events by which other programs measure a frame's latency.
//! * [`runinfo`]: facts about the run that the log's summaries repeat.
//! * [`stops`]: whoever stops threads of this process does it alone.
//! * [`title_code`]: the title's code compared without keeping its bytes.
//! * [`watched`]: which reads of title memory answer for their own faults.

pub mod config;
pub mod i18n;
pub mod latency;
pub mod live;
pub mod logging;
pub mod pad;
pub mod pcl;
pub mod policy;
mod processors;
pub mod runinfo;
pub mod stops;
pub mod switch;
pub mod title_code;
pub mod watched;

pub use processors::processors;
pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

/// Native ultrawide output selected and verified by the runner before GPU startup.
pub static NATIVE_OUTPUT: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

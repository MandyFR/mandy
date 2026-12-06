// Uses tracy-client 0.19.0 (MIT OR Apache-2.0, https://github.com/nagisa/rust_tracy_client) and the Tracy
// client it bundles (BSD-3-Clause, Copyright (c) 2017-2025, Bartosz Taudul); nothing of them is copied here.
//! Instrumentation for the Tracy profiler, in one place.
//!
//! With the `tracy` feature (`leonida`'s `tracy` turns it on) the process is
//! a Tracy client: after [`start`] it listens on 127.0.0.1 (port 8086,
//! `TRACY_PORT` to change it) and gathers nothing until a profiler
//! (`tracy-profiler`, `tracy-capture -a 127.0.0.1`) connects. Without the
//! feature every macro and function here compiles to nothing: arguments are
//! type-checked, not evaluated. Nothing changes in a normal build.
//!
//! - [`zone!`]: a timed zone until the value is dropped, with a static name.
//! - [`zone_fine!`]: the same in paths that run thousands of times a frame,
//!   recorded only with `LEONIDA_TRACY_FINE=1` (read once).
//! - [`frame_mark`], [`frame_mark_named!`]: the end of a frame (the present)
//!   and of other periodic work.
//! - [`thread_name`]: names this thread in the profiler.

#[cfg(feature = "tracy")]
#[doc(hidden)]
pub use tracy_client as __client;

/// Whether the feature is on: for work done only to feed the profiler.
pub const ON: bool = cfg!(feature = "tracy");

/// Starts the client (once; later calls do nothing). Without the feature,
/// nothing.
pub fn start() {
    #[cfg(feature = "tracy")]
    {
        let _ = tracy_client::Client::start();
    }
}

/// Whether a profiler is connected now (always false without the feature).
#[inline(always)]
pub fn connected() -> bool {
    #[cfg(feature = "tracy")]
    {
        tracy_client::Client::is_connected()
    }
    #[cfg(not(feature = "tracy"))]
    {
        false
    }
}

/// Whether `LEONIDA_TRACY_FINE=1`: [`zone_fine!`] records.
#[doc(hidden)]
pub fn __fine() -> bool {
    static FINE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FINE.get_or_init(|| std::env::var_os("LEONIDA_TRACY_FINE").is_some_and(|v| v == "1"))
}

/// A zone, timed until it is dropped (nothing without the feature).
#[must_use = "a zone ends when it is dropped"]
pub struct Zone {
    #[cfg(feature = "tracy")]
    #[doc(hidden)]
    pub span: Option<tracy_client::Span>,
}

impl Zone {
    /// A zone that records nothing.
    #[inline(always)]
    pub fn none() -> Zone {
        Zone {
            #[cfg(feature = "tracy")]
            span: None,
        }
    }
}

// The macros are defined per feature here: a `cfg` inside a macro's body
// would be read in the crate that calls it.

/// `zone!("name")`: a zone until the value is dropped, while a profiler is
/// connected.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {
        $crate::Zone {
            span: if $crate::connected() {
                $crate::__client::Client::running().map(|c| c.span($crate::__client::span_location!($name), 0))
            } else {
                None
            },
        }
    };
}

/// `zone!("name")`: nothing without the feature.
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {
        $crate::Zone::none()
    };
}

/// `zone_fine!("name")`: [`zone!`] for hot paths, with `LEONIDA_TRACY_FINE=1`
/// only.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! zone_fine {
    ($name:literal) => {
        if $crate::__fine() { $crate::zone!($name) } else { $crate::Zone::none() }
    };
}

/// `zone_fine!("name")`: nothing without the feature.
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! zone_fine {
    ($name:literal) => {
        $crate::Zone::none()
    };
}

/// The end of a frame: called at the present.
#[inline(always)]
pub fn frame_mark() {
    #[cfg(feature = "tracy")]
    if let Some(client) = tracy_client::Client::running() {
        client.frame_mark();
    }
}

/// `frame_mark_named!("name")`: the end of one round of other periodic work.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! frame_mark_named {
    ($name:literal) => {
        if let Some(client) = $crate::__client::Client::running() {
            client.secondary_frame_mark($crate::__client::frame_name!($name));
        }
    };
}

/// `frame_mark_named!("name")`: nothing without the feature.
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! frame_mark_named {
    ($name:literal) => {{
        let _: &str = $name;
    }};
}

/// Names this thread in the profiler. For threads the runtime starts.
#[inline(always)]
pub fn thread_name(name: &str) {
    #[cfg(feature = "tracy")]
    if let Some(client) = tracy_client::Client::running() {
        client.set_thread_name(name);
    }
    #[cfg(not(feature = "tracy"))]
    let _ = name;
}

#[cfg(test)]
mod tests {
    #[test]
    fn without_the_feature_everything_is_empty() {
        super::start();
        super::thread_name("test");
        super::frame_mark();
        crate::frame_mark_named!("test frames");
        let _zone = crate::zone!("a zone");
        let _fine = crate::zone_fine!("a fine zone");
        assert_eq!(super::ON, cfg!(feature = "tracy"));
        if !super::ON {
            assert!(!super::connected());
        }
    }
}

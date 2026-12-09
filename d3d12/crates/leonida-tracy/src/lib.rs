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
//! - [`location!`] and [`Zone::at`]: a zone whose name is picked at run time
//!   from a fixed set (one `location!` per name, in a `match`).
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

/// A zone's name, file and line ([`location!`]).
#[cfg(feature = "tracy")]
pub type Location = tracy_client::SpanLocation;
/// A zone's name, file and line ([`location!`]).
#[cfg(not(feature = "tracy"))]
pub struct Location;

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

    /// [`Zone::none`], under the name the ported files give it.
    #[inline(always)]
    pub fn off() -> Zone {
        Zone::none()
    }

    /// A zone at `location` if a profiler is connected, recording nothing otherwise.
    #[inline(always)]
    pub fn at(location: &'static Location) -> Zone {
        #[cfg(feature = "tracy")]
        {
            if connected() {
                return Zone {
                    span: tracy_client::Client::running().map(|c| c.span(location, 0)),
                };
            }
        }
        let _ = location;
        Zone::none()
    }
}

// The macros are defined per feature here: a `cfg` inside a macro's body
// would be read in the crate that calls it.

/// `location!("name")`: a `&'static Location` to give [`Zone::at`], for a
/// zone whose name is picked at run time from a fixed set.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! location {
    ($name:literal) => {
        $crate::__client::span_location!($name)
    };
}

/// `location!("name")`: a `&'static Location` to give [`Zone::at`]; the name
/// is checked and not kept.
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! location {
    ($name:literal) => {
        &$crate::Location
    };
}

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

/// A row of zones timed by the card's clock, for the profiler's GPU timeline.
/// Made by the GPU layer's card zones; nothing without the `tracy` feature.
pub struct CardRow {
    #[cfg(feature = "tracy")]
    context: tracy_client::GpuContext,
    #[cfg(feature = "tracy")]
    next: std::sync::atomic::AtomicU16,
}

impl CardRow {
    /// A row named `name` for a clock that reads `now` at this call and
    /// ticks every `tick_ns` nanoseconds. None without the feature or
    /// without a running client.
    pub fn new(name: &str, now: i64, tick_ns: f32) -> Option<CardRow> {
        #[cfg(feature = "tracy")]
        {
            let client = tracy_client::Client::running()?;
            let context = client
                .new_gpu_context(Some(name), tracy_client::GpuContextType::Direct3D12, now, tick_ns)
                .ok()?;
            Some(CardRow { context, next: std::sync::atomic::AtomicU16::new(0) })
        }
        #[cfg(not(feature = "tracy"))]
        {
            let _ = (name, now, tick_ns);
            None
        }
    }

    /// Tells the profiler the clock reads `now` at this call: the two
    /// clocks drift apart otherwise.
    #[inline(always)]
    pub fn sync(&self, now: i64) {
        #[cfg(feature = "tracy")]
        self.context.sync_gpu_time(now);
        #[cfg(not(feature = "tracy"))]
        let _ = now;
    }

    /// The profiler's name for one end of a zone: taken up by the time
    /// given right after it, so none is ever open.
    #[cfg(feature = "tracy")]
    fn id(&self) -> u16 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    /// A zone named `name` that the card began at `at` by its clock.
    #[inline(always)]
    pub fn begin(&self, name: &str, at: i64) {
        #[cfg(feature = "tracy")]
        {
            let id = self.id();
            self.context.begin_span_alloc(name, "", "", 0, id);
            self.context.upload_gpu_timestamp(id, at);
        }
        #[cfg(not(feature = "tracy"))]
        let _ = (name, at);
    }

    /// The zone begun last and not ended ended at `at`.
    #[inline(always)]
    pub fn end(&self, at: i64) {
        #[cfg(feature = "tracy")]
        {
            let id = self.id();
            self.context.end_span(id);
            self.context.upload_gpu_timestamp(id, at);
        }
        #[cfg(not(feature = "tracy"))]
        let _ = at;
    }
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
        let _picked = super::Zone::at(crate::location!("a name picked at run time"));
        let _off = super::Zone::off();
        assert_eq!(super::ON, cfg!(feature = "tracy"));
        if !super::ON {
            assert!(!super::connected());
        }
    }
}

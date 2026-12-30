//! Our implementation of the Xbox system API surface.
//!
//! A title imports from three kinds of DLLs, and each gets its own policy:
//!
//! | kind | examples | handled by |
//! |------|----------|------------|
//! | Windows API sets the console shares with PC | `api-ms-win-core-synch-*`, `ws2_32.dll` | host pass-through, overridden here where console behaviour differs (paths, memory) |
//! | console-only system APIs | `xgameruntime.dll`, `xmem.dll`, `d3d12_xs.dll` | implemented here, in [`modules`] |
//! | anything else | | an unimplemented-import stub from the loader |
//!
//! Resolution order for every import: an implementation in [`modules`],
//! then the host if [`HostPolicy`] allows that DLL, then `Missing`.

/// Asserts a struct's size and field offsets against the Xbox console ABI.
#[cfg(test)]
macro_rules! assert_layout {
    ($t:ty, $size:expr, { $($field:ident: $offset:expr),* $(,)? }) => {{
        assert_eq!(::core::mem::size_of::<$t>(), $size, "size of {}", stringify!($t));
        $(
            assert_eq!(
                ::core::mem::offset_of!($t, $field),
                $offset,
                "{}.{}",
                stringify!($t),
                stringify!($field)
            );
        )*
    }};
}

pub mod firstperson;
pub mod leaving;
mod host;
#[cfg(test)]
mod pretend;
pub mod mousehook;
pub mod modules;
pub mod online;
mod online_hud;
pub mod inputnames;
#[cfg(windows)]
mod quiet;
#[cfg(windows)]
mod rear_speakers;
mod registry;
pub mod rainrange;
pub mod runtime;
pub mod mapmark;
pub mod mapmouse;
pub mod memcheck;
pub mod population;
pub mod settings;
pub mod sound_log;
pub mod spatial_fallback;
pub mod vehicle;

pub use host::HostPolicy;
pub use registry::{HleExport, HleModule, registry};

/// The book of pipelines the precompile before the title makes (`leonida warm`,
/// `leonida first-start`), and the tags of its keys: Mandy's.
pub use leonida_gpu::pipeline::known as known_pipelines;
pub use leonida_gpu::pipeline::tags as pipeline_tags;

pub use leonida_gpu::bvh;
pub use leonida_gpu::cardmem;
pub use leonida_gpu::cardzones;
pub use leonida_gpu::dlss;
pub use leonida_gpu::dlssfg;
pub use leonida_gpu::mfg;
pub use leonida_gpu::ffx;
pub use leonida_gpu::fsr;
pub use leonida_gpu::sharpen;
pub use leonida_gpu::slfg;
pub use leonida_gpu::console;
pub use leonida_gpu::copyback;
pub use leonida_gpu::descriptor::translate_as_host;
pub use leonida_gpu::reflex;
pub use leonida_gpu::{fence::wait_on_address, opt_fence_wait, opt_pager_park};
pub use modules::xmem::alias_pool_pages;
pub use leonida_gpu::title_wc_heap;
pub use leonida_gpu::wcdemand;
pub use leonida_gpu::descriptor::view_slot_freed;
pub use leonida_gpu::descriptor::view_slot_freeing;
pub use leonida_gpu::heapfeed;
pub use leonida_gpu::mips;
pub use leonida_gpu::slotfree;
#[cfg(feature = "diagnostics")]
pub use leonida_gpu::tableslots;
pub use leonida_gpu::rootsize;
pub use leonida_gpu::pager;
pub use leonida_gpu::pieces;
pub use leonida_gpu::streamed;
pub use leonida_gpu::tablefill;
pub use leonida_gpu::texevents;
pub use leonida_gpu::wcheap;

use leonida_loader::{ImportResolver, Provenance, Resolution};
use leonida_pe::ImportSymbol;

/// Held by the tests that capture a log line other tests reach too (the
/// lines of `modules::net`), and by those other tests. While a single tracing
/// subscriber is set anywhere, tracing caches a line's interest from the
/// default of the thread that reaches it first: a test without a subscriber,
/// running at the same time, would turn the line off for the test that
/// captures it. Tests that capture lines no other test reaches (the input
/// statistics in `modules::gameinput`) do without it.
#[cfg(test)]
pub(crate) fn tracing_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Resolves a title's imports against our runtime and the host.
#[derive(Debug, Default)]
pub struct HleResolver {
    pub host: HostPolicy,
}

impl HleResolver {
    pub fn new(host: HostPolicy) -> Self {
        HleResolver { host }
    }

    /// Where an import would come from, without binding anything.
    pub fn classify(&self, dll: &str, symbol: &ImportSymbol) -> Option<Provenance> {
        match self.resolve(dll, symbol) {
            Resolution::Found { provenance, .. } => Some(provenance),
            Resolution::Missing => None,
        }
    }
}

impl ImportResolver for HleResolver {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        // Ordinal imports look up `#n`.
        if let Some(address) = registry::lookup(dll, &symbol.to_string()) {
            return Resolution::Found {
                address,
                provenance: Provenance::Hle,
            };
        }
        match self.host.resolve(dll, symbol) {
            Some(address) => Resolution::Found {
                address,
                provenance: Provenance::Host,
            },
            None => Resolution::Missing,
        }
    }
}

/// A hook's after stub (`mapmouse`, `vehicle`, `mousehook`) ran on a thread
/// with no call of the hooked function pending: the return address it would
/// put back is lost, so the title cannot go on. Said in the log and the
/// crash log before the process ends (`abort` runs no handler that would
/// write either, and a report of a silent exit has nothing to go on).
pub(crate) fn hook_return_lost(hook: &str) -> ! {
    let text = hook_return_lost_text(hook, std::thread::current().name());
    tracing::error!("{text}");
    leonida_loader::log_crash(&text);
    std::process::abort();
}

fn hook_return_lost_text(hook: &str, thread: Option<&str>) -> String {
    format!(
        "leonida: {hook} returned on thread {} with no call of it pending (its return address is lost); ending",
        thread.unwrap_or("?")
    )
}

#[cfg(test)]
mod hook_return_lost_tests {
    #[test]
    fn the_crash_log_names_the_hook_and_the_thread() {
        let text = super::hook_return_lost_text("the map camera hook", Some("title 7"));
        assert!(
            text.starts_with("leonida: the map camera hook returned on thread title 7 "),
            "{text}"
        );
        assert!(super::hook_return_lost_text("x", None).contains("thread ?"));
    }
}

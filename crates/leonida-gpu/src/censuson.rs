//! `LEONIDA_TITLE_REBAR_CENSUS`, read once, in every build.
//!
//! The switch of the title rebar census (`crate::titlecensus`, diagnostics
//! builds only) and of the timer of texture events (`crate::texevents`,
//! every build). Its readers pay one load of the cached answer when it is
//! unset.

/// Whether `value` turns the census on: `1` or `on`, spaces and case ignored.
pub(crate) fn parse(value: Option<&str>) -> bool {
    matches!(value.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("1" | "on"))
}

/// `LEONIDA_TITLE_REBAR_CENSUS`, read once. (A test turns it on or off for
/// its own thread: [`forced`].)
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = forced::get() {
        return on;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| parse(std::env::var("LEONIDA_TITLE_REBAR_CENSUS").ok().as_deref()))
}

/// The switch on or off for a test's thread, whatever the environment says.
#[cfg(test)]
pub(crate) mod forced {
    use std::cell::Cell;

    thread_local! {
        static FORCED: Cell<Option<bool>> = const { Cell::new(None) };
    }

    pub(crate) fn get() -> Option<bool> {
        FORCED.with(Cell::get)
    }

    /// Until dropped: the switch as forced for this thread.
    pub(crate) struct Held(());

    impl Drop for Held {
        fn drop(&mut self) {
            FORCED.with(|f| f.set(None));
        }
    }

    /// The switch on (or off) for this thread until the answer is dropped.
    pub(crate) fn hold(on: bool) -> Held {
        FORCED.with(|f| f.set(Some(on)));
        Held(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_on_only_for_one_or_on() {
        for on in ["1", "on", " ON ", "On"] {
            assert!(parse(Some(on)), "{on:?}");
        }
        for off in [None, Some(""), Some("0"), Some("off"), Some("yes"), Some("2")] {
            assert!(!parse(off), "{off:?}");
        }
    }

    /// A test's thread has the switch as it forced it, and as the environment says once it lets go
    /// (unset in tests: off).
    #[test]
    fn a_test_forces_the_switch_for_its_thread_only() {
        {
            let _on = forced::hold(true);
            assert!(on());
            std::thread::scope(|s| {
                s.spawn(|| assert_eq!(forced::get(), None, "another thread is not forced"));
            });
        }
        assert_eq!(forced::get(), None);
        let _off = forced::hold(false);
        assert!(!on());
    }
}

//! What the usual engine's hooks for the light and for HDR ask of the rest of it: whether rays find anything in this run, how bright the screen gets, and
//! whether the player chose how bright the picture's lights are. This engine knows, and is asked ([`crate::Host`]).

/// (The usual engine's renderer, by the names these hooks have for it.)
pub mod hdr {
    /// The most the screen shows, in nits, as the game was told; none: there is no HDR.
    pub fn told_peak() -> Option<f32> {
        crate::HOST.get().and_then(|host| (host.screen_peak)())
    }

    pub fn hdr_active() -> bool {
        told_peak().is_some()
    }
}

pub fn rays_off() -> bool {
    crate::HOST.get().is_some_and(|host| !host.rays)
}

/// The rule for the lights' peak (`settings/highlights.rs` there), over as much of that engine's settings as it looks at: one option, and whether the player
/// has a value for it.
pub mod settings {
    pub struct Def {
        pub key: &'static str,
    }

    pub struct Opt {
        pub def: Def,
        chosen: bool,
    }

    impl Opt {
        pub fn written(&self) -> Option<f64> {
            self.chosen.then_some(0.0)
        }
    }

    pub struct State {
        pub opts: Vec<Opt>,
    }

    /// As it is now; none: somebody is at the settings this moment.
    fn now() -> Option<State> {
        let chosen = crate::HOST.get().and_then(|host| (host.peak_is_chosen)())?;
        Some(State { opts: vec![Opt { def: Def { key: "hdr_peak_brightness" }, chosen }] })
    }

    fn state() -> Option<State> {
        now()
    }

    struct Asked;
    static STATE: Asked = Asked;

    impl Asked {
        fn try_lock(&self) -> Result<Option<State>, ()> {
            now().map(Some).ok_or(())
        }
    }

    include!(concat!(env!("OUT_DIR"), "/highlights_mod.rs"));

    /// Has the game take its HDR settings again where it draws for another peak than it should now. Once a frame.
    ///
    /// # Safety
    /// `manager` is the game's keeper of its settings, whose current ones nobody writes meanwhile.
    pub unsafe fn keep_up(manager: usize) {
        // SAFETY: the caller's.
        unsafe { highlights::keep_up(manager) }
    }
}

include!(concat!(env!("OUT_DIR"), "/hair.rs"));

//! What nobody records with any more, while lists on their way may still use it: an upscaler's own things from before another size, mode or upscaler, some
//! hundred MiB of the card's. They go as soon as the card is through with every list that was begun before they were left, and not only some seconds
//! later: the engine makes its targets and the next upscaler in the frames right after, and on a full card the two did not fit beside each other.
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::ends::{LONGEST, MANY};

/// The card is through with everything recorded so long ago. (Where nobody can be asked: a test, or before the engine's first list.)
const GONE: Duration = Duration::from_secs(5);

type Through = Box<dyn Fn(Instant) -> bool + Send + Sync>;
type Frames = Box<dyn Fn() -> u64 + Send + Sync>;

/// Whether the card is through with all lists begun before a time, and the engine's frames so far.
static CARD: OnceLock<(Through, Frames)> = OnceLock::new();

/// From now on these are asked.
pub(super) fn watch(through: Through, frames: Frames) {
    let _ = CARD.set((through, frames));
}

/// The engine's frames so far. (0 where nobody can be asked.)
fn frames() -> u64 {
    CARD.get().map_or(0, |(_, frames)| frames())
}

/// Since when something is left.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Since {
    when: Instant,
    /// The engine's frames then.
    frame: u64,
}

/// Why something goes back.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Why {
    /// The card is through with it.
    Through,
    /// A list that was begun before does not end, and the card's memory would be gone for the rest of the run. As in `ends.rs` it takes so long and so
    /// many frames of the engine's: while one frame stands still, for however long, its list is still to be sent, and the card reads all of this then.
    GivenUp,
}

fn asked(since: Since) -> Option<Why> {
    goes(since, frames(), CARD.get().map(|(through, _)| through as &dyn Fn(Instant) -> bool), super::crash::gone)
}

/// Whether what was left goes back at the engine's frame `now`. `card`: whether the card is through with all lists begun before a time.
fn goes(since: Since, now: u64, card: Option<&dyn Fn(Instant) -> bool>, gone: impl FnOnce() -> bool) -> Option<Why> {
    let ago = since.when.elapsed();
    let why = match card {
        None => (ago >= GONE).then_some(Why::Through),
        Some(through) if through(since.when) => Some(Why::Through),
        Some(_) => (ago >= LONGEST && now.wrapping_sub(since.frame) >= MANY).then_some(Why::GivenUp),
    };
    // (Behind that: of a card that is gone all lists count as done, and it is said to be gone before the first of them does.)
    why.filter(|_| !gone())
}

/// `what`: whose they are, for the log.
pub(super) struct Left<T> {
    what: &'static str,
    /// It stays at least so long, whatever the card says of our lists.
    least: Duration,
    all: Mutex<Vec<(Since, T)>>,
}

impl<T> Left<T> {
    pub(super) const fn new(what: &'static str) -> Left<T> {
        Left { what, least: Duration::ZERO, all: Mutex::new(Vec::new()) }
    }

    /// Of a library that has work of its own on the card, in lists nobody here can ask about: these stay by the clock as well.
    pub(super) const fn of_its_own_work(what: &'static str) -> Left<T> {
        Left { what, least: GONE, all: Mutex::new(Vec::new()) }
    }

    #[cfg(test)]
    pub(super) fn has_any(&self) -> bool {
        !self.all().is_empty()
    }

    fn all(&self) -> MutexGuard<'_, Vec<(Since, T)>> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Nobody records with these from now on.
    pub(super) fn put(&self, these: impl IntoIterator<Item = T>) {
        let now = Since { when: Instant::now(), frame: frames() };
        self.all().extend(these.into_iter().map(|one| (now, one)));
    }

    /// Those the card is through with. (They end with whoever asks, and not under the lock: a library's own end may call back.)
    #[must_use]
    pub(super) fn done(&self) -> Vec<T> {
        self.of(asked)
    }

    fn of(&self, goes: impl Fn(Since) -> Option<Why>) -> Vec<T> {
        let mut done = Vec::new();
        {
            let mut all = self.all();
            for (since, one) in std::mem::take(&mut *all) {
                match goes(since).filter(|_| since.when.elapsed() >= self.least) {
                    Some(why) => done.push((since, why, one)),
                    None => all.push((since, one)),
                }
            }
        }
        for (since, why, _) in &done {
            let ms = since.when.elapsed().as_millis();
            match why {
                Why::Through => tracing::info!("{}: what was in use before goes back, {ms} ms after it was left", self.what),
                Why::GivenUp => {
                    tracing::warn!("{}: what was in use before goes back, {ms} ms after it was left, with a list still open that was begun before", self.what);
                }
            }
        }
        done.into_iter().map(|(.., one)| one).collect()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.all().is_empty()
    }

    /// As if all of it had been left so much sooner, and many frames ago.
    #[cfg(test)]
    pub(super) fn is_older(&self, by: Duration) {
        self.all().iter_mut().for_each(|(since, _)| {
            since.when -= by;
            since.frame = since.frame.wrapping_sub(MANY);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    use super::*;

    /// Left so long ago, at the engine's frame 0.
    fn ago(seconds: u64) -> Since {
        Since { when: Instant::now() - Duration::from_secs(seconds), frame: 0 }
    }

    /// Without these every other test is as green as before, and what is left stays for good or goes by the clock.
    #[test]
    fn somebody_asks_the_card_and_looks_at_what_is_left() {
        let [start, dlss] = [include_str!("start.rs"), include_str!("dlss.rs")].map(|text| text.replace('\r', ""));
        for (what, times) in [("super::left::watch(", 1), ("super::dlss::sweep();", 1)] {
            assert_eq!(start.matches(what).count(), times, "{what}");
        }
        // Where the engine begins an upscaler, and where it ends one.
        for name in ["create", "destroy"] {
            let from = dlss.find(&format!("extern \"system\" fn {name}(")).unwrap_or_else(|| panic!("dlss.rs has no {name}"));
            let body = dlss[from..].split("\n}\n").next().unwrap();
            assert!(body.lines().any(|line| line.trim() == "sweep();"), "{name}");
        }
    }

    /// Eight of them went five seconds after another size of the picture, whether or not the card was through with them: a frame that stood still for
    /// longer, its list not yet sent, read what was no longer there.
    #[test]
    fn nobody_gives_textures_back_by_the_clock_alone() {
        for (name, text) in [
            ("clean.rs", include_str!("clean.rs")),
            ("generate.rs", include_str!("generate.rs")),
            ("neural.rs", include_str!("neural.rs")),
            ("rr/energy.rs", include_str!("rr/energy.rs")),
            ("smooth/fog.rs", include_str!("smooth/fog.rs")),
            ("smooth/panes.rs", include_str!("smooth/panes.rs")),
            ("smooth/water.rs", include_str!("smooth/water.rs")),
            ("sparkles.rs", include_str!("sparkles.rs")),
        ] {
            assert!(!text.contains("(since, _)| since.elapsed()"), "{name}");
            assert!(text.contains(".put("), "{name}");
        }
    }

    #[test]
    fn what_a_library_may_still_work_on_by_itself_stays_by_the_clock_as_well() {
        let left = Left::of_its_own_work("a test");
        left.put([1]);
        assert!(left.of(|_| Some(Why::Through)).is_empty() && !left.is_empty());
        left.is_older(GONE);
        // (Not by the clock alone.)
        assert!(left.of(|_| None).is_empty());
        assert_eq!(left.of(|_| Some(Why::Through)), [1]);
    }

    #[test]
    fn what_is_left_goes_when_the_card_is_through_with_it_and_not_by_the_clock() {
        let left = Left::new("a test");
        left.put(["long ago"]);
        left.is_older(GONE * 3);
        left.put(["now"]);
        // A list begun before both is still on its way.
        assert!(left.of(|_| None).is_empty());
        let since = left.all()[1].0;
        // (The clock says nothing: the later one is done with, the other is not.)
        assert_eq!(left.of(|of| (of == since).then_some(Why::Through)), ["now"]);
        assert!(!left.is_empty());
        assert_eq!(left.of(|_| Some(Why::Through)), ["long ago"]);
        assert!(left.is_empty() && left.of(|_| Some(Why::Through)).is_empty());
    }

    #[test]
    fn where_nobody_can_be_asked_it_stays_for_some_seconds() {
        let left = Left::new("a test");
        left.put([1]);
        let of = |left: &Left<i32>| left.of(|since| goes(since, 0, None, || false));
        assert!(of(&left).is_empty());
        left.is_older(GONE);
        assert_eq!(of(&left), [1]);
    }

    /// A list that was begun and lost kept some hundred MiB for the rest of the run, with every change of the upscaler anew.
    #[test]
    fn a_list_that_never_ends_does_not_keep_it_for_good() {
        let open = |seconds, frames| goes(ago(seconds), frames, Some(&|_| false), || false);
        assert!([0, 5, 9].iter().all(|seconds| open(*seconds, 10_000).is_none()));
        assert_eq!(open(10, MANY), Some(Why::GivenUp));
        // (The card is through with it: at once, whatever the frames say.)
        assert_eq!(goes(ago(0), 0, Some(&|_| true), || false), Some(Why::Through));
    }

    /// The frame it was left in stood still for longer than that, its list not yet sent: the card was given what was no longer there.
    #[test]
    fn a_frame_that_stands_still_keeps_it_for_however_long() {
        let open = |seconds, frames| goes(ago(seconds), frames, Some(&|_| false), || false);
        assert!([10, 30, 60].iter().all(|seconds| (0..MANY).all(|frames| open(*seconds, frames).is_none())));
        // The frames count from the one it was left in.
        let late = Since { frame: 5000, ..ago(60) };
        let at = |now| goes(late, now, Some(&|_| false), || false);
        assert_eq!((at(5000), at(5000 + MANY - 1), at(5000 + MANY)), (None, None, Some(Why::GivenUp)));
    }

    /// A library is not asked to end anything on a card that is gone, nor on one that goes while the lists are looked at.
    #[test]
    fn nothing_goes_back_to_a_card_that_is_gone() {
        assert_eq!(goes(ago(0), 0, Some(&|_| true), || true), None);
        assert_eq!(goes(ago(10), MANY, Some(&|_| false), || true), None);
        assert_eq!(goes(ago(10), 0, None, || true), None);
        let gone = std::cell::Cell::new(false);
        let looked = |_| {
            gone.set(true);
            true
        };
        assert_eq!(goes(ago(0), 0, Some(&looked), || gone.get()), None);
    }

    /// A library's own end, which looks at what else is left.
    struct Ends(Arc<Left<Ends>>, Arc<AtomicUsize>);

    impl Drop for Ends {
        fn drop(&mut self) {
            assert!(self.0.all.try_lock().is_ok(), "it ends under the lock");
            self.1.fetch_add(1, Relaxed);
        }
    }

    #[test]
    fn it_ends_when_nobody_has_the_lock() {
        let (left, ended) = (Arc::new(Left::new("a test")), Arc::new(AtomicUsize::new(0)));
        left.put([Ends(left.clone(), ended.clone()), Ends(left.clone(), ended.clone())]);
        drop(left.of(|_| Some(Why::Through)));
        assert_eq!(ended.load(Relaxed), 2);
    }
}

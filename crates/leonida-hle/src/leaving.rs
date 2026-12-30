//! Leaving the game from its own pause menu: what the player is asked is `settings::leave`'s, the row in the menu and
//! what the title does itself are `apps/leonida`'s (`pause_entry.rs`), and the order of it all is here.
//!
//! « Save and quit » is the title's own save of the free world, the one it makes by itself. It takes it only while its
//! world goes on, so the menu is closed first; a session with others is left, so that what is saved is this player's
//! own; then the save is asked for, and the game ends once it is whole on the disk ([`story`]), not once the title said
//! that it will save. Where any of this does not come, nothing is ended and the player is told why.
//!
//! The title is only ever asked on its own update thread ([`on_update`]): its functions go by what it keeps for each of
//! its threads. The order itself runs on a thread of ours, and waits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, TryLockError};
use std::time::{Duration, Instant};

use crate::modules::xgamesave::story::{self, After};

/// What the title is asked on its update thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Its menus closed.
    CloseMenus,
    /// Whether it is making a save.
    Saving,
    /// Its own save of the free world.
    Save,
}

/// What it answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Done,
    Saving(bool),
    /// The save is on its way.
    Accepted,
    /// It makes one already: ask again.
    Busy,
    Refused,
    /// The player turned automatic saves off in the game's settings: it makes none of its own.
    TurnedOff,
}

/// One question at a time, and its answer.
struct Mail {
    ask: Option<Ask>,
    /// The mark ([`story::mark`]) is taken with a save's answer, before the save is asked for.
    answer: Option<(Answer, u64)>,
}

static MAIL: Mutex<Mail> = Mutex::new(Mail { ask: None, answer: None });
static ANSWERED: Condvar = Condvar::new();
/// Who asks, one after the other: the window can be closed while the pause menu's order still runs.
static ASKS: Mutex<()> = Mutex::new(());
/// A question waits: all that the title's update reads while none does.
static WAITS: AtomicBool = AtomicBool::new(false);
/// The title can be asked ([`provide`]).
static PROVIDED: AtomicBool = AtomicBool::new(false);

/// The title's update calls [`on_update`] from now on.
pub fn provide() {
    PROVIDED.store(true, Ordering::Release);
}

/// Whether the title can be asked for a save.
pub(crate) fn can_ask() -> bool {
    PROVIDED.load(Ordering::Acquire)
}

/// The row in the pause menu was confirmed: the player is asked, at the next poll of the input. False where the question
/// is there already.
pub fn row_confirmed() -> bool {
    crate::settings::leave::ask()
}

/// At each of the title's updates, on its thread: does what is asked, if anything is.
pub fn on_update(does: impl FnOnce(Ask) -> Answer) {
    if !WAITS.load(Ordering::Acquire) {
        return;
    }
    let Some(ask) = lock().ask.take() else { return };
    WAITS.store(false, Ordering::Release);
    // (Not under the lock: the title's own locks are taken in there.)
    let mark = story::mark();
    let answer = does(ask);
    lock().answer = Some((answer, mark));
    ANSWERED.notify_all();
}

fn lock() -> std::sync::MutexGuard<'static, Mail> {
    MAIL.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why the game was not saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// The title said no, or a mission is on: the title would save in the middle of it (seen: it does in a chase).
    Refused,
    /// Automatic saves are off in the game's settings.
    TurnedOff,
    /// The save could not be written on the disk (its own notice says what is wrong there).
    NotWritten,
    /// The title did not come to it: its menu stayed open, or nothing was heard of the save.
    NoAnswer,
}

/// What the order goes by: the title, the saves on the disk, the session and the clock.
trait World {
    fn now(&self) -> Duration;
    fn wait(&mut self, most: Duration);
    /// The title's answer; none where it gave none `within` that time.
    fn ask(&mut self, what: Ask, within: Duration) -> Option<(Answer, u64)>;
    /// Its menu, its map or a pause is over the world.
    fn is_covered(&self) -> bool;
    fn saves_after(&self, mark: u64) -> After;
    /// A mark for that: the saves that are whole on the disk.
    fn saves_written(&self) -> u64;
    fn in_session(&self) -> bool;
    fn leave_session(&mut self);
    /// The title still has something of the session to put back.
    fn has_to_put_back(&self) -> bool;
}

const LOOK: Duration = Duration::from_millis(30);
/// The menu closes with a small animation: asked again after this, given up after that.
const CLOSE_AGAIN: Duration = Duration::from_millis(1_200);
const CLOSE_MOST: Duration = Duration::from_secs(8);
/// How long the world has to have gone on before it is saved, and at most how long a session's things are waited for.
const SETTLES: Duration = Duration::from_millis(400);
const PUT_BACK_MOST: Duration = Duration::from_secs(3);
/// A save is asked for again after this. Given up after so many refusals (nobody plays meanwhile), or when the one being
/// made does not end.
const ASK_AGAIN: Duration = Duration::from_millis(800);
const REFUSALS: u32 = 3;
const BUSY_MOST: Duration = Duration::from_secs(20);
/// Nothing was asked of the saves this long after the title said yes; one that is being written has longer (a disk that
/// wakes up, an antivirus).
const BEGINS_MOST: Duration = Duration::from_secs(10);
const WRITES_MOST: Duration = Duration::from_secs(60);
/// Longer than any frame, a stall of the picture included.
const ANSWERS_IN: Duration = Duration::from_secs(4);
/// Whoever closes the window of a game that hangs is not to wait long for it.
const AT_FIRST: Duration = Duration::from_secs(1);
/// The most a save under way holds up the end of the game, all in all.
const ENDS_MOST: Duration = Duration::from_secs(10);

/// The game saved, whole on the disk.
fn save(w: &mut impl World) -> Result<(), Why> {
    // Out of the menu.
    let began = w.now();
    let mut asked: Option<Duration> = None;
    while w.is_covered() {
        if w.now() - began >= CLOSE_MOST {
            return Err(Why::NoAnswer);
        }
        if asked.is_none_or(|at| w.now() - at >= CLOSE_AGAIN) {
            w.ask(Ask::CloseMenus, ANSWERS_IN).ok_or(Why::NoAnswer)?;
            asked = Some(w.now());
        }
        w.wait(LOOK);
    }
    // Out of the session: the title puts back what is this player's at its next updates.
    if w.in_session() {
        w.leave_session();
        let left = w.now();
        w.wait(SETTLES);
        while w.has_to_put_back() && w.now() - left < PUT_BACK_MOST {
            w.wait(LOOK);
        }
    }
    w.wait(SETTLES);

    let (from, mut refused) = (w.now(), 0);
    let mark = loop {
        match w.ask(Ask::Save, ANSWERS_IN).ok_or(Why::NoAnswer)? {
            (Answer::Accepted, mark) => break mark,
            (Answer::TurnedOff, _) => return Err(Why::TurnedOff),
            (Answer::Busy, _) if w.now() - from < BUSY_MOST => {}
            (Answer::Busy, _) => return Err(Why::NoAnswer),
            _ => {
                refused += 1;
                if refused >= REFUSALS {
                    return Err(Why::Refused);
                }
            }
        }
        w.wait(ASK_AGAIN);
    };

    let since = w.now();
    loop {
        let waited = w.now() - since;
        match w.saves_after(mark) {
            After::Written => return Ok(()),
            After::Lost => return Err(Why::NotWritten),
            After::Nothing if waited >= BEGINS_MOST => return Err(Why::NoAnswer),
            After::Writing if waited >= WRITES_MOST => return Err(Why::NotWritten),
            _ => w.wait(LOOK),
        }
    }
}

/// What became of a save the title was making as the game had to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// The title is through with it.
    Done,
    /// The title fell silent, or took too long, and a save is whole on the disk since.
    Kept,
    /// The same, and none is.
    Unknown,
}

/// Before the game ends, saved or not: a save the title is making is let end. One that does not answer is not waited for
/// (what it has given to the disk is, as at every end: `xgamesave::settle`); one that said it saves has longer, unless the
/// save is on the disk already. None where it was making none.
fn let_end(w: &mut impl World) -> Option<Ended> {
    let (from, mark) = (w.now(), w.saves_written());
    let (mut was, mut silent) = (false, Duration::ZERO);
    loop {
        let asked = w.now();
        match w.ask(Ask::Saving, AT_FIRST.min((from + ENDS_MOST).saturating_sub(asked))) {
            Some((Answer::Saving(true), _)) => (was, silent) = (true, Duration::ZERO),
            None if was => silent += w.now() - asked,
            _ => return was.then_some(Ended::Done),
        }
        let (disk, over) = (w.saves_after(mark), w.now() >= from + ENDS_MOST);
        match disk {
            After::Written if over || silent >= AT_FIRST => return Some(Ended::Kept),
            After::Writing if !over => {}
            _ if over || silent >= ANSWERS_IN => return Some(Ended::Unknown),
            _ => {}
        }
        w.wait(LOOK * 3);
    }
}

/// The same where the game ends and nobody asked for it here: its window is closed, a script ends it, it begins anew. A
/// save the title has begun and not handed to the disk yet was lost there, and the one before it stayed. Not to be called
/// on the title's own threads, nor after a crash: it waits for the title's update.
pub fn a_save_is_let_end() {
    let mut title = Title::now_asked();
    let Some(ended) = let_end(&mut title) else { return };
    let ms = title.now().as_millis() as u64;
    match ended {
        Ended::Done => tracing::info!(ms, "leaving: the save the title was making was waited for"),
        Ended::Kept => tracing::info!(ms, "leaving: the title was making a save and says no more: it is on the disk"),
        Ended::Unknown => tracing::warn!(ms, "leaving: the title was making a save and did not come to its end: it may be lost"),
    }
}

/// The title this program runs.
struct Title {
    since: Instant,
}

impl Title {
    fn now_asked() -> Self {
        Self { since: Instant::now() }
    }
}

impl World for Title {
    fn now(&self) -> Duration {
        self.since.elapsed()
    }

    fn wait(&mut self, most: Duration) {
        std::thread::sleep(most);
    }

    fn ask(&mut self, what: Ask, within: Duration) -> Option<(Answer, u64)> {
        if !can_ask() {
            return None;
        }
        let from = Instant::now();
        let _asks = loop {
            match ASKS.try_lock() {
                Ok(asks) => break asks,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(TryLockError::WouldBlock) if from.elapsed() >= within => return None,
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let mut mail = lock();
        (mail.ask, mail.answer) = (Some(what), None);
        WAITS.store(true, Ordering::Release);
        let (mut mail, _) = ANSWERED
            .wait_timeout_while(mail, within.saturating_sub(from.elapsed()), |mail| mail.answer.is_none())
            .unwrap_or_else(|e| e.into_inner());
        if mail.answer.is_none() {
            // Not asked any more: it would be done when nobody waits for it.
            mail.ask = None;
            WAITS.store(false, Ordering::Release);
        }
        mail.answer.take()
    }

    fn is_covered(&self) -> bool {
        crate::mousehook::is_world_covered()
    }

    fn saves_after(&self, mark: u64) -> After {
        story::after(mark)
    }

    fn saves_written(&self) -> u64 {
        story::written()
    }

    fn in_session(&self) -> bool {
        crate::online::active() || crate::online::connecting()
    }

    fn leave_session(&mut self) {
        crate::online::leave();
    }

    fn has_to_put_back(&self) -> bool {
        crate::online::wants_step()
    }
}

/// Saves, then ends the game; `then` hears why it was not saved, and the game goes on. On a thread of its own.
pub(crate) fn save_and_quit(then: impl FnOnce(Why) + Send + 'static) {
    on_a_thread(move || {
        let mut title = Title::now_asked();
        tracing::info!("leaving: saved first");
        match save(&mut title) {
            Ok(()) => {
                tracing::info!(ms = title.now().as_millis() as u64, "leaving: the save is on the disk");
                end();
            }
            Err(why) => {
                tracing::warn!(?why, "leaving: not saved, the game goes on");
                then(why);
            }
        }
    });
}

/// Ends the game without a save of its own. On a thread of its own.
pub(crate) fn quit() {
    on_a_thread(|| {
        tracing::info!("leaving: without saving");
        end();
    });
}

/// (That lets a save the title is making end: [`a_save_is_let_end`].)
fn end() {
    crate::modules::lifecycle::end_run("left from the pause menu");
}

fn on_a_thread(work: impl FnOnce() + Send + 'static) {
    let work = Mutex::new(Some(work));
    let work = std::sync::Arc::new(move || {
        if let Some(work) = work.lock().unwrap_or_else(|e| e.into_inner()).take() {
            work();
        }
    });
    let there = work.clone();
    if std::thread::Builder::new().name("leonida: leaving".into()).spawn(move || there()).is_err() {
        work();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A title of the tests: a clock that only [`World::wait`] moves, and what it says to each question.
    struct Fake {
        now: Duration,
        /// It closes its menu this long after it was asked to; none: never.
        closes_in: Option<Duration>,
        covered_until: Option<Duration>,
        session: bool,
        saves: Vec<Answer>,
        /// What the disk says from so long after the title's yes.
        disk: Vec<(Duration, After)>,
        accepted: Option<Duration>,
        /// It makes a save of its own until then.
        saving_until: Duration,
        /// It answers until then.
        answers_until: Duration,
        did: Vec<String>,
    }

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn title() -> Fake {
        Fake {
            now: at(0),
            closes_in: Some(at(500)),
            covered_until: Some(Duration::MAX),
            session: false,
            saves: vec![Answer::Accepted],
            disk: vec![(at(300), After::Writing), (at(900), After::Written)],
            accepted: None,
            saving_until: at(0),
            answers_until: Duration::MAX,
            did: Vec::new(),
        }
    }

    impl World for Fake {
        fn now(&self) -> Duration {
            self.now
        }

        fn wait(&mut self, most: Duration) {
            self.now += most;
        }

        fn ask(&mut self, what: Ask, within: Duration) -> Option<(Answer, u64)> {
            if self.now >= self.answers_until {
                self.now += within;
                return None;
            }
            self.now += at(16);
            let answer = match what {
                Ask::CloseMenus => {
                    self.covered_until = self.closes_in.map(|d| self.now + d).or(Some(Duration::MAX));
                    Answer::Done
                }
                Ask::Saving => Answer::Saving(self.now < self.saving_until),
                Ask::Save => {
                    assert!(!self.is_covered(), "the title takes no save behind its menu");
                    assert!(!self.session, "a save of the others' world");
                    let answer = if self.saves.len() > 1 { self.saves.remove(0) } else { self.saves[0] };
                    if answer == Answer::Accepted {
                        self.accepted = Some(self.now);
                    }
                    answer
                }
            };
            self.did.push(format!("{what:?}"));
            Some((answer, 7))
        }

        fn is_covered(&self) -> bool {
            self.covered_until.is_some_and(|until| self.now < until)
        }

        fn saves_after(&self, mark: u64) -> After {
            assert_eq!(mark, 7, "the mark taken before the save was asked for");
            let since = self.now - self.accepted.expect("asked for");
            self.disk.iter().rev().find(|(from, _)| since >= *from).map_or(After::Nothing, |d| d.1)
        }

        fn saves_written(&self) -> u64 {
            7
        }

        fn in_session(&self) -> bool {
            self.session
        }

        fn leave_session(&mut self) {
            self.session = false;
            self.did.push("left".into());
        }

        fn has_to_put_back(&self) -> bool {
            false
        }
    }

    #[test]
    fn the_game_is_saved_once_it_is_on_the_disk() {
        let mut t = title();
        assert_eq!(save(&mut t), Ok(()));
        assert_eq!(t.did, ["CloseMenus", "Save"]);
        assert!(t.now - t.accepted.unwrap() >= at(900), "not when the title said yes, nor while it was written");
    }

    /// The title answers on its own thread, at its next update, and only what is still waited for.
    #[test]
    fn the_title_is_asked_at_its_update() {
        on_update(|_| panic!("nothing was asked"));
        provide();
        let updates = std::thread::spawn(|| {
            let mut asked = Vec::new();
            while asked.len() < 2 {
                on_update(|ask| {
                    asked.push(ask);
                    if ask == Ask::Save { Answer::Accepted } else { Answer::Saving(true) }
                });
                std::thread::sleep(at(1));
            }
            asked
        });
        let mut title = Title::now_asked();
        assert_eq!(title.ask(Ask::Saving, ANSWERS_IN).map(|a| a.0), Some(Answer::Saving(true)));
        assert_eq!(title.ask(Ask::Save, ANSWERS_IN).map(|a| a.0), Some(Answer::Accepted));
        assert_eq!(updates.join().unwrap(), [Ask::Saving, Ask::Save]);
        // One that has no updates any more is not waited for, and is not asked later.
        assert_eq!(title.ask(Ask::CloseMenus, at(300)), None);
        on_update(|_| panic!("nobody waits for it"));

        // Its window is closed while it makes a save: that is let end. (In this test, for there is one title in a process.)
        let updates = std::thread::spawn(|| {
            let (began, mut said) = (Instant::now(), Vec::new());
            while said.last() != Some(&false) && began.elapsed() < at(10_000) {
                on_update(|ask| {
                    assert_eq!(ask, Ask::Saving);
                    said.push(said.len() < 3);
                    Answer::Saving(said.len() <= 3)
                });
                // (Once with an update that takes longer than one that hangs is given.)
                std::thread::sleep(at(if said.len() == 2 { 1_300 } else { 1 }));
            }
            said
        });
        a_save_is_let_end();
        assert_eq!(updates.join().unwrap(), [true, true, true, false], "asked until it makes none any more");
        // One that hangs is given a second, not the four of a player who asked for a save.
        let began = Instant::now();
        a_save_is_let_end();
        assert!((at(900)..at(3_000)).contains(&began.elapsed()), "{:?}", began.elapsed());
    }

    #[test]
    fn a_session_is_left_before_the_save() {
        let mut t = Fake { session: true, ..title() };
        assert_eq!(save(&mut t), Ok(()));
        assert_eq!(t.did, ["CloseMenus", "left", "Save"]);
    }

    #[test]
    fn a_menu_that_stays_open_saves_nothing() {
        let mut t = Fake { closes_in: None, ..title() };
        assert_eq!(save(&mut t), Err(Why::NoAnswer));
        assert!(t.did.iter().all(|did| did == "CloseMenus") && (2..=8).contains(&t.did.len()), "{:?}", t.did);
        assert!(t.now < at(9_000));
        // Nor does a title that does not answer.
        let mut t = Fake { answers_until: at(0), ..title() };
        assert_eq!(save(&mut t), Err(Why::NoAnswer));
    }

    #[test]
    fn a_refused_save_is_asked_for_a_few_times_only() {
        let mut t = Fake { saves: vec![Answer::Refused], ..title() };
        assert_eq!(save(&mut t), Err(Why::Refused));
        assert_eq!(t.did.iter().filter(|did| *did == "Save").count(), REFUSALS as usize);
        assert!(t.now < at(5_000), "nobody plays meanwhile");
        // Taken at the second time: saved.
        let mut t = Fake { saves: vec![Answer::Refused, Answer::Accepted], ..title() };
        assert_eq!(save(&mut t), Ok(()));
        let mut t = Fake { saves: vec![Answer::TurnedOff], ..title() };
        assert_eq!(save(&mut t), Err(Why::TurnedOff));
    }

    #[test]
    fn a_save_under_way_is_waited_for_and_is_not_the_one_asked_for() {
        let mut t = Fake { saves: vec![Answer::Busy, Answer::Busy, Answer::Busy, Answer::Busy, Answer::Accepted], ..title() };
        assert_eq!(save(&mut t), Ok(()));
        let mut t = Fake { saves: vec![Answer::Busy], ..title() };
        assert_eq!(save(&mut t), Err(Why::NoAnswer));
    }

    #[test]
    fn a_save_that_does_not_reach_the_disk_ends_no_game() {
        let mut t = Fake { disk: vec![(at(200), After::Writing), (at(400), After::Lost)], ..title() };
        assert_eq!(save(&mut t), Err(Why::NotWritten));
        let mut t = Fake { disk: Vec::new(), ..title() };
        assert_eq!(save(&mut t), Err(Why::NoAnswer), "the title said yes and saved nothing");
        let mut t = Fake { disk: vec![(at(200), After::Writing)], ..title() };
        assert_eq!(save(&mut t), Err(Why::NotWritten));
        assert!(t.now >= WRITES_MOST, "a slow disk has a minute");
    }

    /// A title that makes a save, which the disk has so long after the window was closed.
    fn saving(until: Duration, disk: Vec<(Duration, After)>) -> Fake {
        Fake { saving_until: until, accepted: Some(at(0)), disk, ..title() }
    }

    #[test]
    fn the_end_waits_for_a_save_the_title_is_making() {
        let mut t = saving(at(4_000), vec![(at(900), After::Written)]);
        assert_eq!(let_end(&mut t), Some(Ended::Done));
        assert!(t.now >= at(4_000) && t.now < at(4_500));
        for (disk, ended) in [(vec![], Ended::Unknown), (vec![(at(900), After::Writing)], Ended::Unknown), (vec![(at(900), After::Written)], Ended::Kept)] {
            let mut t = saving(Duration::MAX, disk);
            assert_eq!(let_end(&mut t), Some(ended), "given up");
            assert!(t.now >= ENDS_MOST && t.now < ENDS_MOST + at(200), "ten seconds, all in all: {:?}", t.now);
        }
        // One that makes none, and one that never answers.
        let mut t = title();
        assert_eq!((let_end(&mut t), t.now < at(100)), (None, true));
        let mut t = Fake { answers_until: at(0), ..title() };
        assert_eq!((let_end(&mut t), t.now), (None, AT_FIRST));
    }

    /// The title said that it saves, and then nothing any more: the disk knows whether it was kept.
    #[test]
    fn a_title_that_falls_silent_is_not_believed_to_have_lost_its_save() {
        let silent = |disk| Fake { answers_until: at(1_500), ..saving(Duration::MAX, disk) };
        let mut t = silent(vec![(at(300), After::Writing), (at(1_400), After::Written)]);
        assert_eq!(let_end(&mut t), Some(Ended::Kept));
        assert!(t.now < at(3_000), "its save is on the disk: {:?}", t.now);
        let mut t = silent(vec![(at(300), After::Writing), (at(6_000), After::Written)]);
        assert_eq!(let_end(&mut t), Some(Ended::Kept), "a slow disk");
        assert!(t.now < at(8_000), "{:?}", t.now);
        for disk in [vec![], vec![(at(300), After::Lost)]] {
            let mut t = silent(disk);
            assert_eq!(let_end(&mut t), Some(Ended::Unknown));
            assert!(t.now >= at(1_500) + ANSWERS_IN && t.now < at(7_000), "{:?}", t.now);
        }
        // And one that falls silent at the end has no longer than the others: the launcher ends the game after that.
        let mut t = Fake { answers_until: at(9_600), ..saving(Duration::MAX, vec![]) };
        assert_eq!(let_end(&mut t), Some(Ended::Unknown));
        assert!(t.now >= ENDS_MOST && t.now < ENDS_MOST + at(200), "{:?}", t.now);
    }
}

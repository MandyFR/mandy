//! What the player is asked before the game ends, once its pause menu's row « Save & quit » is confirmed: save and quit
//! (the picked one), quit without saving, or stay. It stands over the pause menu, which stays open under it, and it
//! takes the keys, the pad and the mouse as the settings menu does. What is done then is [`crate::leaving`]'s.
//!
//! A save the game refuses gives the game back at once, in the middle of whatever kept it from saving: why is told on a
//! card that takes no key and goes by itself.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use leonida_core::i18n::{format, text};
use leonida_menu::settings::{ButtonKind, Device, Hit, MenuView, Spot};

use super::State;
use super::menu::{self, BACK, CONFIRM, DOWN, LEFT, MouseAct, RIGHT, Swallow, TOGGLE, UP};
use crate::leaving::{self, Why};

/// The row was confirmed, and the question is not there yet.
static ASKED: AtomicBool = AtomicBool::new(false);
/// The question, or the save after it, is on the screen: the row asks nothing more.
static SHOWN: AtomicBool = AtomicBool::new(false);

/// How long is told why the game was not saved.
const TOLD_FOR: Duration = Duration::from_secs(10);
/// Longer than saving and ending take together, each at its slowest: the player has the keys again then, whatever
/// became of it.
const AT_MOST: Duration = Duration::from_secs(150);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Save,
    Quit,
    Stay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Which answer is picked.
    Asked(usize),
    /// The game is saved, then closed; the player answered then.
    Saving(Instant),
    Closing(Instant),
    /// Why it was not saved, and until when that is told.
    Told(Why, Instant),
}

pub(super) struct Leave {
    stage: Stage,
    /// The title can be asked for a save.
    can_save: bool,
    /// The session with others ends with the game.
    session: bool,
    /// The keys that confirmed the row, until they are let go.
    opened_with: Option<Swallow>,
}

impl Leave {
    fn answers(&self) -> &'static [Answer] {
        if self.can_save { &[Answer::Save, Answer::Quit, Answer::Stay] } else { &[Answer::Quit, Answer::Stay] }
    }

    /// The answer picked at first: none loses anything.
    fn first(can_save: bool) -> usize {
        usize::from(!can_save)
    }

    /// Whether it takes the keys.
    fn takes_input(&self) -> bool {
        !matches!(self.stage, Stage::Told(..))
    }
}

/// The row is confirmed: asked at the next poll. False while it is there.
pub(crate) fn ask() -> bool {
    !SHOWN.load(Ordering::Acquire) && !ASKED.swap(true, Ordering::AcqRel)
}

/// Its share of a poll of the input: whether the title gets none of it; `None`: nothing of ours is shown, or only told.
pub(super) fn poll(s: &mut State, held: u32, pad_buttons: u32, raw_vks: &[u8], now: Instant) -> Option<bool> {
    if ASKED.load(Ordering::Acquire) {
        SHOWN.store(true, Ordering::Release);
        ASKED.store(false, Ordering::Release);
        let can_save = leaving::can_ask();
        s.menu.leaving = Some(Leave {
            stage: Stage::Asked(Leave::first(can_save)),
            can_save,
            session: crate::online::active(),
            opened_with: Some(Swallow::start(held, pad_buttons, raw_vks, now)),
        });
        s.menu.mouse_let_go();
        s.menu.set_held(held);
        // (The mouse is the question's.)
        super::set_menu_open(true);
        menu::show(s);
        return Some(true);
    }
    let stage = s.menu.leaving.as_ref()?.stage;
    match stage {
        Stage::Told(_, until) => {
            // (The settings menu takes its place.)
            if now >= until || held & TOGGLE != 0 {
                s.menu.leaving = None;
                menu::take_away();
            }
            None
        }
        Stage::Saving(since) | Stage::Closing(since) => {
            s.menu.set_held(held);
            if now.saturating_duration_since(since) >= AT_MOST {
                told(s, Why::NoAnswer, now);
            }
            Some(true)
        }
        Stage::Asked(_) => {
            let leave = s.menu.leaving.as_mut()?;
            if let Some(opened) = &leave.opened_with {
                if opened.active(held, pad_buttons, raw_vks, now) {
                    s.menu.set_held(held);
                    return Some(true);
                }
                leave.opened_with = None;
                s.menu.set_held(held);
                return Some(true);
            }
            let pressed = s.menu.set_held(held);
            for (act, at) in s.menu.mouse_let_go() {
                super::cards::apply(s, act, &at);
            }
            act_on(s, pressed);
            Some(true)
        }
    }
}

/// The keys `pressed` of this poll.
fn act_on(s: &mut State, pressed: u32) {
    let Some(leave) = s.menu.leaving.as_mut() else { return };
    let (Stage::Asked(picked), answers) = (leave.stage, leave.answers()) else { return };
    let n = answers.len();
    if pressed & BACK != 0 {
        answer(s, Answer::Stay);
    } else if pressed & CONFIRM != 0 {
        answer(s, answers[picked.min(n - 1)]);
    } else if pressed & (UP | LEFT) != 0 {
        leave.stage = Stage::Asked((picked + n - 1) % n);
        menu::show(s);
    } else if pressed & (DOWN | RIGHT) != 0 {
        leave.stage = Stage::Asked((picked + 1) % n);
        menu::show(s);
    }
}

/// The mouse on the question: it picks what it is on, and a click takes it. As [`super::cards::apply`] answers.
pub(super) fn mouse(s: &mut State, act: MouseAct, hit: Option<Hit>) -> (bool, bool) {
    let Some(leave) = s.menu.leaving.as_mut() else { return (false, false) };
    let (Stage::Asked(picked), Some(Hit::Button(i))) = (leave.stage, hit) else { return (act == MouseAct::Click, false) };
    match act {
        MouseAct::Click if leave.opened_with.is_none() => {
            let chosen = leave.answers().get(i).copied();
            if let Some(chosen) = chosen {
                answer(s, chosen);
            }
            (true, false)
        }
        MouseAct::Move | MouseAct::Drag => {
            leave.stage = Stage::Asked(i);
            (false, i != picked)
        }
        _ => (true, false),
    }
}

fn answer(s: &mut State, chosen: Answer) {
    let stage = match chosen {
        Answer::Stay => {
            tracing::info!("leaving: the player stays");
            s.menu.leaving = None;
            SHOWN.store(false, Ordering::Release);
            // (What was pressed is let go before the title has its keys again: B would close its menu.)
            menu::close(s);
            return;
        }
        Answer::Save => Stage::Saving(Instant::now()),
        Answer::Quit => Stage::Closing(Instant::now()),
    };
    if let Some(leave) = s.menu.leaving.as_mut() {
        leave.stage = stage;
    }
    menu::show(s);
    // (The tests answer, and go on.)
    if !cfg!(test) {
        match chosen {
            Answer::Save => leaving::save_and_quit(not_saved),
            _ => leaving::quit(),
        }
    }
}

/// The game was not saved: it goes on, with its keys, and the player is told `why`.
fn not_saved(why: Why) {
    let mut guard = super::state();
    let Some(s) = guard.as_mut() else { return };
    told(s, why, Instant::now());
}

fn told(s: &mut State, why: Why, now: Instant) {
    let Some(mut leave) = s.menu.leaving.take() else { return };
    menu::close(s);
    // (The row can be confirmed again at once, to leave without a save.)
    SHOWN.store(false, Ordering::Release);
    leave.stage = Stage::Told(why, now + TOLD_FOR);
    s.menu.leaving = Some(leave);
    menu::show(s);
}

/// What is shown, if anything of this is.
pub(super) fn view(s: &State) -> Option<MenuView> {
    let leave = s.menu.leaving.as_ref()?;
    let word = |key: &str| text(key).to_owned();
    let (title, mut told, warn) = match leave.stage {
        Stage::Asked(_) => (word("leave.title"), word(if leave.can_save { "leave.text" } else { "leave.cannot" }), false),
        Stage::Saving(_) => (word("leave.saving"), word("leave.saving_text"), false),
        Stage::Closing(_) => (word("leave.closing"), String::new(), false),
        Stage::Told(why, _) => {
            let key = match why {
                Why::Refused => "leave.refused",
                Why::TurnedOff => "leave.off",
                Why::NotWritten => "leave.not_written",
                Why::NoAnswer => "leave.no_answer",
            };
            let anyway = format("leave.anyway", &[&text("leave.entry"), &text("leave.quit")]);
            (word("leave.not_saved"), std::format!("{} {anyway}", text(key)), true)
        }
    };
    let mut view = MenuView {
        question: true,
        heading_warn: warn,
        device: if s.menu.look.pad { Device::Pad } else { Device::Keyboard },
        ..Default::default()
    };
    if let Stage::Asked(picked) = leave.stage {
        if leave.session {
            told = std::format!("{told} {}", text("leave.session"));
        }
        let name = |answer: &Answer| match answer {
            Answer::Save => word("leave.save"),
            Answer::Quit => word("leave.quit"),
            Answer::Stay => word("leave.cancel"),
        };
        view.buttons = leave.answers().iter().map(|a| (name(a), ButtonKind::Ghost)).collect();
        view.button = Some(picked);
        view.hover = Some(Spot::Button(picked));
        view.way_out = Some(word("leave.cancel"));
    }
    view.heading = Some((title, told));
    Some(view)
}

/// Whether it takes the keys and the mouse now.
pub(super) fn takes_input(s: &State) -> bool {
    s.menu.leaving.as_ref().is_some_and(Leave::takes_input)
}

/// What `s` shows as the `n`th of the previews; how many there are.
#[cfg(test)]
pub(super) fn preview(s: &mut State, n: usize) -> usize {
    let until = Instant::now();
    let stages =
        [Stage::Asked(0), Stage::Asked(1), Stage::Saving(until), Stage::Told(Why::Refused, until), Stage::Told(Why::TurnedOff, until)];
    let stage = stages[n % stages.len()];
    s.menu.leaving = Some(Leave { stage, can_save: true, session: n == 1, opened_with: None });
    stages.len()
}

#[cfg(test)]
mod tests {
    use super::super::cards::tests::state;
    use super::*;

    const A: u32 = 0x4;

    /// One of these tests at a time, and nothing of it left open after: what is open is the process's.
    struct Alone(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

    impl Alone {
        fn now() -> Alone {
            Alone(crate::settings::test_menu_lock())
        }
    }

    impl Drop for Alone {
        fn drop(&mut self) {
            super::super::set_menu_open(false);
            ASKED.store(false, Ordering::Release);
            SHOWN.store(false, Ordering::Release);
        }
    }

    /// The question over `s`, the press that opened it let go.
    fn opened(s: &mut State, can_save: bool, t: Instant) {
        ASKED.store(false, Ordering::Release);
        SHOWN.store(false, Ordering::Release);
        assert!(ask());
        assert_eq!(poll(s, CONFIRM, A, &[], t), Some(true));
        let leave = s.menu.leaving.as_mut().unwrap();
        (leave.can_save, leave.stage) = (can_save, Stage::Asked(Leave::first(can_save)));
        assert!(!ask(), "asked once");
        // Held on: neither taken for an answer nor given to the title.
        assert_eq!(poll(s, CONFIRM, A, &[], t), Some(true));
        assert_eq!(stage(s), Some(Stage::Asked(Leave::first(can_save))));
        assert_eq!(poll(s, 0, 0, &[], t), Some(true));
    }

    fn stage(s: &State) -> Option<Stage> {
        s.menu.leaving.as_ref().map(|l| l.stage)
    }

    fn press(s: &mut State, act: u32, t: Instant) {
        assert_eq!(poll(s, act, 0, &[], t), Some(true));
        if s.menu.leaving.is_some() {
            poll(s, 0, 0, &[], t);
        }
    }

    #[test]
    fn the_question_is_answered_by_keys_and_by_the_mouse() {
        let _one = Alone::now();
        let t = Instant::now();
        let mut s = state(None);
        // Saving is what is picked, and what a press takes.
        opened(&mut s, true, t);
        assert_eq!(view(&s).unwrap().button, Some(0));
        assert_eq!(view(&s).unwrap().buttons[0].0, text("leave.save"));
        press(&mut s, CONFIRM, t);
        assert!(matches!(stage(&s), Some(Stage::Saving(_))));
        // While it is saved nothing is taken back, and the title gets no key.
        press(&mut s, BACK, t);
        press(&mut s, CONFIRM, t);
        assert!(matches!(stage(&s), Some(Stage::Saving(_))));

        // Down, and round.
        let mut s = state(None);
        opened(&mut s, true, t);
        press(&mut s, UP, t);
        assert_eq!(stage(&s), Some(Stage::Asked(2)));
        press(&mut s, DOWN, t);
        press(&mut s, RIGHT, t);
        assert_eq!(stage(&s), Some(Stage::Asked(1)));
        press(&mut s, CONFIRM, t);
        assert!(matches!(stage(&s), Some(Stage::Closing(_))));

        // Back is no, wherever the cursor is; the title's keys come back once it is let go.
        let mut s = state(None);
        opened(&mut s, true, t);
        press(&mut s, BACK, t);
        assert!(s.menu.leaving.is_none() && s.menu.swallow.is_some() && !crate::settings::menu_open());
        assert_eq!(poll(&mut s, 0, 0, &[], t), None);

        // The mouse picks what it is on and takes what it clicks; beside the answers it does nothing.
        let mut s = state(None);
        opened(&mut s, true, t);
        assert_eq!(mouse(&mut s, MouseAct::Move, Some(Hit::Button(2))), (false, true));
        assert_eq!(stage(&s), Some(Stage::Asked(2)));
        assert_eq!(mouse(&mut s, MouseAct::Click, None), (true, false));
        assert_eq!(stage(&s), Some(Stage::Asked(2)));
        mouse(&mut s, MouseAct::Click, Some(Hit::Button(1)));
        assert!(matches!(stage(&s), Some(Stage::Closing(_))));

        // Without a title to ask for a save, the picked one loses nothing.
        let mut s = state(None);
        opened(&mut s, false, t);
        let shown = view(&s).unwrap();
        assert_eq!((shown.buttons.len(), shown.button), (2, Some(1)));
        press(&mut s, CONFIRM, t);
        assert!(s.menu.leaving.is_none(), "it stays");
    }

    /// Whatever became of the save, the player is not left without keys.
    #[test]
    fn nothing_keeps_the_keys_for_good() {
        let _one = Alone::now();
        let t = Instant::now();
        let mut s = state(None);
        opened(&mut s, true, t);
        press(&mut s, CONFIRM, t);
        assert_eq!(poll(&mut s, 0, 0, &[], t + AT_MOST / 2), Some(true));
        poll(&mut s, 0, 0, &[], Instant::now() + AT_MOST);
        assert!(matches!(stage(&s), Some(Stage::Told(Why::NoAnswer, _))));
        assert_eq!(poll(&mut s, 0, 0, &[], t), None);
    }

    #[test]
    fn a_refused_save_gives_the_game_back_and_says_why() {
        let _one = Alone::now();
        let t = Instant::now();
        let mut s = state(None);
        opened(&mut s, true, t);
        press(&mut s, CONFIRM, t);
        told(&mut s, Why::Refused, t);
        assert!(!crate::settings::menu_open(), "the mouse is the game's again");
        assert_eq!(poll(&mut s, 0, 0, &[], t), None, "and the keys");
        let shown = view(&s).unwrap();
        assert!(shown.buttons.is_empty() && shown.heading_warn);
        assert!(shown.heading.unwrap().1.starts_with(text("leave.refused")));
        // It goes by itself.
        assert_eq!(poll(&mut s, 0, 0, &[], t + TOLD_FOR), None);
        assert!(s.menu.leaving.is_none());
        // While it is told the row asks again, to leave without a save.
        opened(&mut s, true, t);
        press(&mut s, CONFIRM, t);
        told(&mut s, Why::Refused, t);
        assert!(ask());
        assert_eq!(poll(&mut s, 0, 0, &[], t), Some(true));
        // (Whether the title can save is told by its own calls, and another test makes some.)
        let can_save = s.menu.leaving.as_ref().is_some_and(|leave| leave.can_save);
        assert_eq!(stage(&s), Some(Stage::Asked(Leave::first(can_save))));
    }

    #[test]
    fn every_reason_is_said_in_every_language() {
        for (tag, _) in leonida_core::i18n::languages() {
            let of = |key: &str| leonida_core::i18n::text_of(tag, key).unwrap();
            for key in ["refused", "off", "not_written", "no_answer", "saving", "saving_text", "closing", "session", "cannot"] {
                assert!(!of(&std::format!("leave.{key}")).is_empty(), "{tag}: {key}");
            }
            assert!(of("leave.anyway").contains("{0}") && of("leave.anyway").contains("{1}"), "{tag}");
            // The row stands in the title's own menu, beside short words.
            assert!((2..=20).contains(&of("leave.entry").chars().count()), "{tag}");
        }
    }
}

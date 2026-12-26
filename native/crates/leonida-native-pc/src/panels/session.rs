//! What a session with other players shows over the picture and hears of the keys (`leonida-native-online`): the names over the players, who is there, the
//! messages, the line of the chat that is typed. Its page of the settings menu is in [`super::f1`].
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::*};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use leonida_native_online::sprites::{Picture, Placed, Source, Sprites};
use leonida_native_online::{self as online, Host, Section};

use super::{Pane, lock};
use crate::{engine, system};

/// Where the game is, for whom a session is asked later. Nothing of the game is changed here.
pub fn provide(image: &leonida_native_loader::LoadedImage, build: &str, sections: &[Section], folder: &Path) {
    let host = Host {
        menu_open: super::open,
        pad: || {
            let pad = leonida_native_input::shown_now();
            (pad.buttons, pad.left_trigger, pad.right_trigger)
        },
        copy_saves: system::copy_saves,
        streets_are_anothers: engine::crowds::are_anothers,
        sprites: &Shown,
    };
    online::provide(build, image.base(), image.info().size_of_image, sections, folder, host);
}

/// Draws what is handed over as the panels are drawn: each small picture is a pane of its own.
struct Shown;

static SHOWN: AtomicBool = AtomicBool::new(false);
static SOURCE: Mutex<Option<Source>> = Mutex::new(None);
/// The pictures as the present wants them, by their number, and how many pictures of the game were shown when each was last drawn.
static TEXELS: Mutex<(u64, BTreeMap<u64, (u64, Arc<Vec<u32>>)>)> = Mutex::new((0, BTreeMap::new()));
/// One is kept for so many without being drawn: a name that goes behind a corner and comes back is not made anew.
const KEEP: u64 = 240;
/// The most at once.
const MOST: usize = 96;

impl Shown {
    fn set(source: Option<Source>) {
        let on = source.is_some();
        *lock(&SOURCE) = source;
        SHOWN.store(on, Release);
    }
}

impl Sprites for Shown {
    fn show(&self, source: Source) {
        Shown::set(Some(source));
    }

    fn hide(&self) {
        Shown::set(None);
        lock(&TEXELS).1.clear();
    }
}

/// Straight RGBA as a pane has it.
fn texels(of: &Picture) -> Vec<u32> {
    let one = |&[r, g, b, a]: &[u8; 4]| {
        let by = |c: u8| (u32::from(c) * u32::from(a) + 127) / 255;
        u32::from(a) << 24 | by(r) << 16 | by(g) << 8 | by(b)
    };
    of.pixels.iter().map(one).collect()
}

/// What lies over a picture so large as things stand now, the lowest first: each has moved since the last, and goes to the card once. (On the thread that
/// shows the picture.) Without a session: a look at one number.
pub(super) fn over([width, height]: [u32; 2]) -> Vec<Arc<Pane>> {
    if !SHOWN.load(Acquire) {
        return Vec::new();
    }
    let Some(source) = lock(&SOURCE).clone() else { return Vec::new() };
    let mut placed = source(width, height);
    says_what_is_shown(placed.len());
    // (What does not fit on the picture is not cut: it is left out. The rest is moved in where it would pass an edge.)
    placed.retain(|p| p.opacity > 0.004 && p.picture.width <= width && p.picture.height <= height);
    placed.truncate(MOST);
    let (now, kept) = &mut *lock(&TEXELS);
    *now += 1;
    let within = |at: i32, long: u32, room: u32| (at.max(0) as u32).min(room - long);
    let pane = |p: &Placed| {
        let (of, last) = (&p.picture, *now);
        let own = kept.entry(of.number).or_insert_with(|| (last, Arc::new(texels(of))));
        own.0 = last;
        Arc::new(Pane { at: [within(p.at.0, of.width, width), within(p.at.1, of.height, height)], size: [of.width, of.height], texels: own.1.clone(), solid: p.opacity.min(1.0) })
    };
    let panes = placed.iter().map(pane).collect();
    kept.retain(|_, (last, _)| *now - *last < KEEP);
    panes
}

/// Now and then, and only where it changed: how much lies over the game, and why no name does.
fn says_what_is_shown(many: usize) {
    const LOOKS: Duration = Duration::from_secs(5);
    static LAST: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let mut last = lock(&LAST);
    if last.as_ref().is_some_and(|(at, _)| at.elapsed() < LOOKS) {
        return;
    }
    let is = online::names_hidden_by().map_or_else(|| if many == 0 { "nothing".to_owned() } else { "names or marks".to_owned() }, |why| format!("no name: {why}"));
    if last.as_ref().is_none_or(|(_, was)| *was != is) {
        tracing::info!("online: over the picture: {is} ({many} small pictures)");
    }
    *last = Some((Instant::now(), is));
}

/// Whether the keys are to be looked at often: a session is on, or a text for one is typed.
pub(super) fn polls() -> bool {
    online::active() || online::typing() || online::typing_over_game()
}

/// A look at them.
pub(super) fn look() -> bool {
    online::poll(leonida_native_input::pads_now().buttons)
}

/// The window has heard of a key: whether it is a session's.
pub(super) fn hears_key() -> bool {
    polls() && look()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_moves_is_the_same_for_the_card_and_stays_on_the_output() {
        assert!(over([100, 50]).is_empty());
        let picture = Arc::new(Picture::new(2, 1, vec![[255, 0, 0, 128], [0, 0, 255, 255]]).unwrap());
        static AT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-5);
        let large = Arc::new(Picture::new(200, 1, vec![[9; 4]; 200]).unwrap());
        let source = move |_, _| {
            let x = AT.fetch_add(1000, std::sync::atomic::Ordering::Relaxed);
            let one = |picture: &Arc<Picture>, opacity| Placed { picture: picture.clone(), at: (x, 7), opacity };
            vec![one(&picture, 0.5), one(&picture, 0.0), one(&large, 1.0)]
        };
        Shown.show(Arc::new(source));
        let [first, second] = [over([100, 50]), over([100, 50])];
        assert_eq!((first.len(), first[0].at, second[0].at), (1, [0, 7], [98, 7]));
        assert_eq!((*first[0].texels).clone(), [0x8080_0000, 0xFF00_00FF]);
        assert!(Arc::ptr_eq(&first[0].texels, &second[0].texels) && first[0].solid == 0.5);
        Shown.hide();
        assert!(over([100, 50]).is_empty());
    }
}

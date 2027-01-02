//! Who makes the generated pictures, what Streamline is told of a frame, and when it is left alone.
use super::generate::tests::{SAID_LARGE, view_at};
use super::*;

/// For a test whose window nobody sees.
pub(super) static IN_FRONT: AtomicBool = AtomicBool::new(false);

pub(in super::super) fn in_front() {
    IN_FRONT.store(true, Relaxed);
}

pub(in super::super) fn unlock(file: &Path) -> Result<(), String> {
    super::unlock(file).inspect(|()| UNLOCKED.store(true, Relaxed))
}

const PLAIN: Start = Start { wish: Wish::Auto, nvidia: true, card: Arch::Blackwell, wine: false, dlss: true, generates: true, upscaled: true, warp: false, unlocked: false, tries: Tries { starts: 0, pictures: 0 }, preload: false };

/// Too many, whatever the card.
const ENDED: Tries = Tries { starts: 0, pictures: 2 };

/// The counts of a test, in a folder of its own. (One test at a time: there is one count.)
pub(crate) struct Counted(PathBuf, #[expect(dead_code, reason = "held")] MutexGuard<'static, ()>);

impl Counted {
    pub(crate) fn new(starts: u32, pictures: u32) -> Counted {
        static ONE: Mutex<()> = Mutex::new(());
        let one = held(&ONE);
        let folder = std::env::temp_dir().join(format!("mandy-streamline-tries-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        remembers_in(&folder);
        tries(|t| *t = Tries { starts: 9, pictures: 9 });
        tries(|t| *t = Tries { starts, pictures });
        Counted(folder, one)
    }

    /// As they are on disk.
    pub(crate) fn kept(&self) -> (u32, u32) {
        let Tries { starts, pictures } = Tries::read(&std::fs::read_to_string(self.0.join("streamline-tries.txt")).unwrap());
        (starts, pictures)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        *held(&TRIES) = None;
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_row_says_who() {
    assert_eq!([None, Some(""), Some("auto"), Some("x")].map(wish), [Wish::Auto; 4]);
    assert_eq!([Some("ngx"), Some(" NGX\r"), Some("mandy")].map(wish), [Wish::Own; 3]);
    assert_eq!([Some("streamline"), Some("SL")].map(wish), [Wish::Streamline; 2]);
}

#[test]
fn it_is_not_left_where_it_was_named_nor_with_mfg_unlocker() {
    assert!(stays_on(true, false));
    assert!(stays_on(false, true));
    assert!(!stays_on(false, false));
}

#[test]
fn it_is_left_when_it_stands_still_again_and_again() {
    let start = Instant::now();
    // The seconds it said so, in players' runs; whether that is too often by the last of them.
    let after = |seconds: &[f64]| {
        let mut late = Late::default();
        let mut when = None;
        for s in seconds {
            late.again(start + Duration::from_secs_f64(*s));
            when = when.or(late.too_often().then_some(*s));
        }
        when
    };
    assert_eq!(after(&[0.0, 48.6, 48.6, 51.4, 51.4, 59.1, 59.1, 62.2, 62.2, 63.8, 63.8]), Some(63.8));
    assert_eq!(after(&[0.0, 1.3, 3.0, 4.4, 6.0, 7.6]), Some(6.0));
    assert_eq!(after(&[0.0, 30.1, 50.1, 55.1, 60.2, 65.2]), Some(65.2));
    // A world is loaded; now and then.
    assert_eq!(after(&[0.0, 0.5, 1.0, 1.6, 2.4, 3.2, 4.1]), None);
    assert_eq!(after(&[0.0, 90.3]), None);
    assert_eq!(after(&[0.0, 20.0, 40.0, 65.0, 85.0, 105.0]), None);
}

#[test]
fn the_log_says_why_there_are_no_pictures() {
    assert_eq!(off_for(0, false, true), "none are wanted now");
    assert_eq!(off_for(1, true, true), "another window is in front");
    assert!(off_for(1, false, false).starts_with("the frame has nothing pictures are made of"));
    assert_eq!(off_for(1, false, true), "the frame's camera is not known");
}

#[test]
fn by_itself_it_is_streamline_on_cards_that_have_it() {
    let ada = Start { card: Arch::Ada, ..PLAIN };
    for start in [PLAIN, ada] {
        assert_eq!(stays_out(&start), None, "{start:?}");
    }
    let older = Start { card: Arch::AmpereTuring, ..PLAIN };
    // Nothing of it is loaded for any of these.
    for start in [
        Start { nvidia: false, card: Arch::Other, ..PLAIN },
        Start { card: Arch::Other, ..PLAIN },
        older,
        Start { wine: true, ..PLAIN },
        Start { warp: true, ..PLAIN },
        Start { tries: ENDED, ..PLAIN },
        Start { dlss: false, ..PLAIN },
        Start { generates: false, ..PLAIN },
        Start { upscaled: false, ..PLAIN },
        Start { wish: Wish::Own, ..PLAIN },
    ] {
        assert!(stays_out(&start).is_some(), "{start:?}");
    }
    // `LEONIDA_SL_PRELOAD=1` loads it even where frame generation is off at the start, but not under Wine by itself.
    assert_eq!(stays_out(&Start { generates: false, preload: true, ..PLAIN }), None);
    assert!(stays_out(&Start { generates: false, preload: true, wine: true, ..PLAIN }).is_some());
}

#[test]
fn the_first_nvidia_card_is_considered_after_other_cards() {
    let tried_nvidia = AtomicBool::new(false);
    let other = Start { nvidia: false, card: Arch::Other, ..PLAIN };
    let ada = Start { card: Arch::Ada, ..PLAIN };
    for start in [other, other] {
        assert!(considers_card(&tried_nvidia, start.nvidia));
        assert!(stays_out(&start).is_some());
    }
    assert!(considers_card(&tried_nvidia, ada.nvidia));
    assert_eq!(stays_out(&ada), None);
    assert!(!considers_card(&tried_nvidia, ada.nvidia));
    assert!(!considers_card(&tried_nvidia, other.nvidia));
}

/// In a window of another shape, with Frame Warp on, an RTX 30 lost its generated pictures for the rest of the run.
#[test]
fn bars_with_frame_warp_go_to_ours_only_where_ours_makes_pictures() {
    assert!(leaves_to_ours(true, true, false));
    assert!(!leaves_to_ours(true, true, true));
    assert!(!leaves_to_ours(false, true, false) && !leaves_to_ours(true, false, false));
}

#[test]
fn an_older_card_has_it_with_mfg_unlocker() {
    let older = Start { card: Arch::AmpereTuring, unlocked: true, ..PLAIN };
    // There is no other way to DLSS's pictures on it, so what else speaks for ours does not.
    for start in [
        older,
        Start { wine: true, ..older },
        Start { warp: true, ..older },
        Start { wish: Wish::Streamline, ..older },
        // Frame generation off at the start: loaded all the same, so that F1 turns it on live.
        Start { generates: false, ..older },
    ] {
        assert_eq!(stays_out(&start), None, "{start:?}");
    }
    for start in [
        Start { unlocked: false, ..older },
        Start { wish: Wish::Own, ..older },
        Start { dlss: false, ..older },
        Start { upscaled: false, ..older },
        Start { tries: ENDED, ..older },
    ] {
        assert!(stays_out(&start).is_some(), "{start:?}");
    }
    // One early end at its pictures does not leave it out where there is no other way to them; the unlocker of a card that has another changes nothing.
    let once = Tries { starts: 0, pictures: 1 };
    assert_eq!(stays_out(&Start { tries: once, ..older }), None);
    for start in [PLAIN, Start { unlocked: true, ..PLAIN }, Start { card: Arch::Ada, unlocked: true, ..PLAIN }] {
        assert!(!start.only_way() && stays_out(&Start { tries: once, ..start }).is_some(), "{start:?}");
    }
    // Left out of this start for what the menu changes in play: the next one has it.
    let (fsr, no_upscaler) = (Start { dlss: false, generates: false, ..older }, Start { upscaled: false, ..older });
    for start in [fsr, no_upscaler, Start { upscaled: false, ..fsr }, Start { wine: true, warp: true, ..fsr }] {
        assert!(comes_next_start(&start), "{start:?}");
    }
    // It is there in this one; or it would be left out again, for something else; or DLSS has a way of ours.
    for start in [
        older,
        Start { generates: false, ..older },
        Start { unlocked: false, ..fsr },
        Start { wish: Wish::Own, ..fsr },
        Start { tries: ENDED, ..fsr },
        Start { card: Arch::Blackwell, ..fsr },
    ] {
        assert!(!comes_next_start(&start), "{start:?}");
    }
}

/// It may give up as it makes the window's first buffers: they are ours then, and FSR's pictures are shown in them.
#[test]
fn only_a_window_it_had_stays_its_own_when_it_gives_up() {
    assert!(keeps(RETIRED, true, true));
    for (phase, unlocked, window) in [(RETIRED, true, false), (RETIRED, false, true), (LIVE, true, true), (READY, true, false)] {
        assert!(!keeps(phase, unlocked, window), "{phase} {unlocked} {window}");
    }
}

#[test]
fn mfg_unlocker_is_the_file_the_launcher_names_or_the_one_in_its_folder() {
    let home = std::env::temp_dir().join(format!("leonida-unlocker-{}", std::process::id()));
    let file = home.join("mfg").join("MFGUnlocker.dll");
    std::fs::create_dir_all(home.join("mfg")).unwrap();
    let is = |said: &str| unlocker(Some(said.as_ref()), Some(&home));
    assert_eq!(is("1"), None, "it is not there");
    std::fs::write(&file, b"MZ").unwrap();
    assert_eq!([is("1"), is(" On "), is(&file.to_string_lossy())], [const { None::<PathBuf> }; 3].map(|_| Some(file.clone())));
    assert_eq!([is(""), is("0"), is("off"), is(&home.join("other.dll").to_string_lossy())], [const { None::<PathBuf> }; 4]);
    assert_eq!(unlocker(None, Some(&home)), None);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn chosen_by_name_it_is_tried_wherever_it_could_be() {
    let named = Start { wish: Wish::Streamline, ..PLAIN };
    for start in [
        named,
        Start { card: Arch::Ada, ..named },
        Start { card: Arch::AmpereTuring, ..named },
        Start { warp: true, wine: true, ..named },
        // Frame generation off at the start: loaded all the same, so that F1 turns it on live.
        Start { generates: false, ..named },
    ] {
        assert_eq!(stays_out(&start), None, "{start:?}");
    }
    assert!(stays_out(&Start { nvidia: false, ..named }).is_some());
    assert!(stays_out(&Start { dlss: false, generates: false, ..named }).is_some());
    assert!(stays_out(&Start { upscaled: false, ..named }).is_some());
    // It ended the last start: not again and again.
    assert!(stays_out(&Start { tries: ENDED, ..named }).is_some_and(|why| why.contains("Pick Streamline again")));
}

#[test]
fn its_first_pictures_come_when_the_world_has_stood_for_a_while() {
    let begin = Instant::now();
    let at = |ms: u64| begin + Duration::from_millis(ms);
    // Frames of 16 ms after a load whose first ones are long.
    let mut calm = Calm::default();
    assert!(!calm.waits());
    assert!([0, 1160, 1380].iter().all(|&ms| !calm.stands(at(ms))) && calm.waits());
    let came = (1..).map(|n| 1380 + 16 * n).find(|&ms| calm.stands(at(ms))).unwrap();
    assert!((4160..4400).contains(&came), "{came}");
    assert!(!calm.waits());
    // It is there from then on: a menu or a long frame does not send it away.
    assert!(calm.stands(at(60_000)) && calm.stands(at(61_000)));
    // A menu between starts it over.
    let mut calm = Calm::default();
    assert!((0..100).all(|n| !calm.stands(at(16 * n))));
    assert!((0..180).all(|n| !calm.stands(at(5000 + 16 * n))));
    assert!(calm.stands(at(8010)));
    // Where every frame is long it comes all the same.
    let mut calm = Calm::default();
    assert_eq!((0..).map(|n| 300 * n).find(|&ms| calm.stands(at(ms))), Some(15_000));
}

#[test]
fn all_of_its_files_have_to_be_there_and_signed() {
    let root = std::env::temp_dir().join(format!("mandy-streamline-{}", std::process::id()));
    let (own, models) = (root.join("streamline"), root.join("dlss"));
    std::fs::create_dir_all(&own).unwrap();
    std::fs::create_dir_all(&models).unwrap();
    let put = |folder: &Path, file: &str| std::fs::write(folder.join(file), b"x").unwrap();
    let all = [own.clone(), models.clone()];
    assert!(files(&all, |_| true).unwrap_err().contains(INTERPOSER));
    put(&own, INTERPOSER);
    PLUGINS[..3].iter().for_each(|f| put(&own, f));
    assert!(files(&all, |_| true).unwrap_err().contains("sl.pcl.dll"));
    put(&own, "sl.pcl.dll");
    assert!(files(&all, |_| true).unwrap_err().contains(MODEL));
    put(&models, MODEL);
    assert_eq!(files(&all, |_| true), Ok(own.clone()));
    assert!(files(&all, |f| !f.ends_with("sl.reflex.dll")).unwrap_err().contains("sl.reflex.dll"));
    // Windows does not take these for signed.
    assert!(files(&all, nvidia_files::signed).unwrap_err().contains("not signed"));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_end_at_its_first_pictures_or_two_before_them_are_enough() {
    // Where nobody else makes DLSS's pictures (MFG Unlocker on an RTX 20 or 30) it takes two at its pictures as well.
    assert_eq!([0, 1, 2].map(|pictures| Tries { starts: 0, pictures }.too_many(true)), [false, false, true]);
    assert_eq!([0, 1, 2].map(|starts| Tries { starts, pictures: 1 }.too_many(true)), [false, false, true]);
    assert_eq!(Tries::read("1 2\n"), Tries { starts: 1, pictures: 2 });
    assert_eq!([Tries::read(""), Tries::read("x")], [Tries::default(); 2]);
    assert!(!Tries { starts: 1, pictures: 0 }.too_many(false));
    assert!(Tries { starts: 2, pictures: 0 }.too_many(false) && Tries { starts: 0, pictures: 1 }.too_many(false));
    // The player's own end is none, and what is on disk says so.
    let counted = Counted::new(1, 1);
    // A start that made none, with it or without, ended well: what its pictures did is still known, whatever else went wrong is not held against it.
    ended(false);
    assert_eq!(counted.kept(), (0, 1));
    ended(true);
    assert_eq!(counted.kept(), (0, 0));
    // Another try is the player's to give: by its name, in its row, and by nothing else.
    tries(|t| t.pictures = 2);
    for (variable, value) in [(BACKEND, ""), (BACKEND, "mandy"), ("LEONIDA_MFG_UNLOCKER", "1"), ("LEONIDA_MFG_UNLOCKER", "streamline")] {
        picked(variable, value);
        assert_eq!(counted.kept(), (0, 2), "{variable}={value}");
    }
    picked(BACKEND, "streamline");
    assert_eq!(counted.kept(), (0, 0));
}

#[test]
fn a_frames_constants_are_those_of_our_own_way() {
    let (now, before) = (view_at(1.0), view_at(0.5));
    let said = Said { jitter: [0.25, -0.5], vectors_scale: [-1280.0, 720.0], vectors_size: [1280, 720], inverted: true, vectors_jittered: true, reset: false, ..SAID_LARGE };
    let c = constants(&said, &now, Some(&before));
    assert_eq!((c.jitter_offset, c.mvec_scale), ([0.25, -0.5], [-1.0, 1.0]));
    assert_eq!((c.clip_to_prev_clip, c.prev_clip_to_clip), (single(&now.to(&before)), single(&before.to(&now))));
    assert_ne!(c.clip_to_prev_clip, single(&now.to(&now)));
    assert_eq!((c.camera_view_to_clip, c.camera_pos, c.camera_near, c.camera_far), (single(&now.to_clip), now.axes()[3], now.near, now.far));
    assert_eq!((c.depth_inverted, c.camera_motion_included, c.motion_vectors_jittered, c.reset), (abi::TRUE, abi::TRUE, abi::TRUE, abi::FALSE));
    // Nought is no scale, as for NGX.
    assert_eq!(constants(&Said { vectors_scale: [0.0; 2], ..said }, &now, None).mvec_scale, [1.0 / 1280.0, 1.0 / 720.0]);
    // Nothing before it, or the engine says so.
    assert_eq!(constants(&said, &now, None).reset, abi::TRUE);
    let cut = constants(&Said { reset: true, ..said }, &now, Some(&before));
    assert_eq!(cut.reset, abi::TRUE);
    assert_eq!([cut.clip_to_prev_clip, cut.prev_clip_to_clip], [single(&now.to(&now)); 2], "no way from where the camera was before the cut");
}

#[test]
fn a_frames_tags_name_their_parts_and_clear_what_is_gone() {
    let mut resources = [16usize, 32, 48, 64].map(|p| abi::Resource::texture(p as *mut c_void, HOME));
    let sizes = [[1280, 720], [1280, 720], [2560, 1440]];
    let of = |all: &[abi::ResourceTag]| all.iter().map(|t| (t.kind, t.extent.width, t.resource.is_null(), t.lifecycle)).collect::<Vec<_>>();
    let until = abi::VALID_UNTIL_PRESENT;
    let whole = abi::Extent::sized([2560, 1440]);
    let (none, plain) = (Had::default(), Had { plain: true, ..Had::default() });
    let mut tags = |now, before| tags(&mut resources, sizes, whole, now, before);
    let two = [(abi::BUFFER_DEPTH, 1280, false, until), (abi::BUFFER_MOTION_VECTORS, 1280, false, until)];
    assert_eq!(of(&tags(none, none)), two);
    assert_eq!(of(&tags(plain, none))[2], (abi::BUFFER_HUDLESS_COLOR, 2560, false, until));
    assert_eq!(of(&tags(none, plain))[2], (abi::BUFFER_HUDLESS_COLOR, 2560, true, until));
    let field = abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD;
    let turned = Had { field: Some([1280, 720]), ..none };
    assert_eq!(of(&tags(turned, none))[2], (field, 1280, false, until));
    assert_eq!(of(&tags(plain, Had { plain: true, ..turned }))[3], (field, 2560, true, until));
    assert_eq!(HOME, D3D12_RESOURCE_STATE_COMMON.0 as u32);
}

#[test]
fn black_beside_the_picture_is_named_and_what_comes_after_it() {
    let mut resources = [16usize, 32, 48, 64].map(|p| abi::Resource::texture(p as *mut c_void, HOME));
    let sizes = [[1280, 720], [1280, 720], [2560, 1600]];
    let (part, whole) = (abi::Extent::part([0, 80], [2560, 1440]), abi::Extent::sized([2560, 1600]));
    assert_eq!((part.left, part.top, part.width, part.height), (0, 80, 2560, 1440));
    let (none, bars) = (Had::default(), Had { plain: true, field: None, bars: true });
    let mut of = |shown, now, before| tags(&mut resources, sizes, shown, now, before).iter().skip(2).map(|t| (t.kind, t.extent, t.resource.is_null())).collect::<Vec<_>>();
    // The picture without the interface lies in its texture as in the window.
    assert_eq!(of(part, bars, none), [(abi::BUFFER_HUDLESS_COLOR, part, false), (abi::BUFFER_BACKBUFFER, part, true)]);
    // A window it fills again: all of the buffer, once.
    assert_eq!(of(whole, none, bars), [(abi::BUFFER_HUDLESS_COLOR, whole, true), (abi::BUFFER_BACKBUFFER, whole, true)]);
    assert!(of(whole, none, none).is_empty());
}

#[test]
fn a_full_card_is_a_warning_and_no_failure() {
    assert!(fine(abi::RESULT_OK) && fine(abi::RESULT_WARN_OUT_OF_VRAM));
    assert!(!fine(abi::RESULT_WARN_OUT_OF_VRAM - 1) && !fine(1));
}

#[test]
fn another_window_in_front_holds_it_and_two_presents_bring_it_back() {
    let mut focus = Focus::default();
    assert!(!focus.holds(true));
    assert!(focus.holds(false));
    assert!(focus.holds(true));
    assert!(focus.holds(false) && focus.holds(true));
    assert!(!focus.holds(true) && !focus.holds(true));
}

#[test]
fn fewer_than_asked_for_is_named_whoever_holds_it_back() {
    // The card or its driver makes one to a frame, and it is not told to make more.
    assert_eq!(short(2, 1, None), Some([3, 2]));
    // It is told, and by its own count makes fewer.
    assert_eq!(short(3, 3, Some(1)), Some([4, 2]));
    assert_eq!([short(1, 1, None), short(3, 3, None)], [None, None]);
}

#[test]
fn a_switch_of_windows_in_its_way_is_named() {
    assert_eq!(has(abi::RESULT_OK, "Reflex"), Ok(()));
    let off = has(abi::RESULT_OS_DISABLED_HWS, "DLSS frame generation").unwrap_err();
    assert!(off.contains("Hardware-accelerated GPU scheduling is off") && off.contains("Display > Graphics and restart"), "{off}");
    let other = has(abi::RESULT_ADAPTER_NOT_SUPPORTED, "DLSS frame generation").unwrap_err();
    assert!(other.starts_with("DLSS frame generation is not to be had through it: ") && !other.contains("scheduling"), "{other}");
    // Who left it to Mandy hears of the switch, too; of the rest only who chose Streamline.
    let said = [format!("Streamline: {off}"), format!("Streamline: {other}"), String::new()];
    assert_eq!(said.each_ref().map(|why| worth_saying(false, why)), [true, false, false]);
    assert_eq!(said.each_ref().map(|why| worth_saying(true, why)), [true, true, false]);
}

#[test]
fn what_it_shows_is_counted_and_not_what_it_was_told() {
    let mut fewer = Fewer::default();
    // It shows what it was told, or does not say.
    assert!((0..200).all(|_| fewer.came(2, 3) == 2) && (0..200).all(|_| fewer.came(2, 1) == 2) && fewer.came(2, 0) == 2);
    assert_eq!(fewer.holds(), None);
    // It is told 3x and shows 2x. (A hitch is not enough to say so.)
    assert!((1..Fewer::SURE).all(|_| fewer.came(2, 2) == 1) && fewer.holds().is_none());
    assert_eq!((fewer.came(2, 2), fewer.holds()), (1, Some(1)));
    assert_eq!((fewer.came(2, 3), fewer.holds()), (2, None));
    // Another number is another matter, and what it is told counts then too.
    assert!((0..Fewer::SURE).all(|_| fewer.came(3, 2) == 1));
    assert_eq!(fewer.holds(), Some(1));
    assert_eq!((fewer.came(1, 2), fewer.holds()), (1, None));
}

/// A card whose memory is full answers with a warning, and what it says of itself is right.
#[test]
fn a_full_card_makes_as_many_as_it_says() {
    assert_eq!([abi::RESULT_OK, abi::RESULT_WARN_OUT_OF_VRAM].map(|code| most_of(code, 5)), [5, 5]);
    assert_eq!([0, 1, 3, 9].map(|said| most_of(abi::RESULT_WARN_OUT_OF_VRAM, said)), [1, 1, 3, generate::MOST]);
    assert_eq!(most_of(-1, 5), 1, "no answer");
}

#[test]
fn it_is_asked_again_how_many_it_makes_once_another_number_is_picked() {
    let mut most = Most { number: 0, wanted: 0 };
    assert!(!most.is_open(0) && most.is_open(2), "the first time pictures are wanted");
    most.number = 1;
    assert!([2, 2, 0, 2].iter().all(|&count| !most.is_open(count)), "it did not go, and a pause changes nothing");
    assert!(most.is_open(3) && !most.is_open(3), "another number, once");
    // (Back to what it makes, and up again: the player tries it once more.)
    assert!(!most.is_open(1) && most.is_open(3));
    most.number = 5;
    assert!((0..=5).all(|count| !most.is_open(count)));
    // One it named itself and then refused.
    most = Most { number: 1, wanted: 2 };
    assert!(!most.is_open(2) && most.is_open(4));
}

#[test]
fn without_it_nothing_is_wanted_of_it_and_nothing_changes() {
    // (`retire` counts, and there is one count.)
    let _counted = Counted::new(0, 0);
    assert!(!live() && !has_reflex() && !needs_reflex() && !on() && !is_over());
    assert_eq!((wants(), after_present(), does(), line()), (0, 0, None, None));
    // It cannot be left alone before it is there.
    retire("a test");
    assert!(!is_over());
}

/// What [`State::set`] asks for, in order: whether it is on, how many, and whether it keeps its memory.
static ASKED: Mutex<Vec<(bool, u32, bool)>> = Mutex::new(Vec::new());

unsafe extern "C" fn noted(_: *const abi::ViewportHandle, options: *const abi::DlssgOptions) -> i32 {
    // SAFETY: the options of the call.
    let o = unsafe { &*options };
    held(&ASKED).push((o.mode == abi::DLSSG_ON, o.num_frames_to_generate, o.flags & abi::DLSSG_RETAIN_RESOURCES_WHEN_OFF != 0));
    abi::RESULT_OK
}

unsafe extern "C" fn no_reflex(_: *const abi::ReflexOptions) -> i32 {
    -1
}

unsafe extern "C" fn no_sleep(_: *const abi::FrameToken) -> i32 {
    -1
}

unsafe extern "C" fn no_mark(_: u32, _: *const abi::FrameToken) -> i32 {
    -1
}

/// Switched off and rid of its memory in one call, the card was lost under pictures it was still at.
#[test]
fn it_goes_off_first_and_its_memory_goes_once_the_card_is_through() {
    unsafe extern "C" fn state(_: *const abi::ViewportHandle, _: *mut abi::DlssgState, _: *const abi::DlssgOptions) -> i32 {
        -1
    }
    let f = Functions { set_options: noted, get_state: state, reflex_set_options: no_reflex, reflex_sleep: no_sleep, set_marker: no_mark };
    let asked = || std::mem::take(&mut *held(&ASKED));
    let new = || State { most: Most { number: 3, wanted: 0 }, ..State::NEW };
    let (on, off, freed) = ((true, 1, true), (false, 1, true), (false, 1, false));
    // One present: so many pictures wanted, the last number sent and the one the card is at.
    let present = |s: &mut State, count: u32, sent: u64, done: u64| {
        s.switch(&f, count, [1280, 720], "").unwrap();
        s.rested(&f, count > 0, [sent, done]);
    };
    // Never on: there is nothing to give back.
    let mut s = new();
    (0..20).for_each(|n| present(&mut s, 0, n, n));
    assert_eq!(asked(), []);
    // On, another number, off: the memory goes that many presents later, once.
    present(&mut s, 1, 1, 0);
    present(&mut s, 2, 2, 1);
    assert_eq!(asked(), [on, (true, 2, true)]);
    (0..u64::from(RESTS)).for_each(|n| present(&mut s, 0, 3 + n, 2 + n));
    assert_eq!(asked(), [off]);
    (0..20).for_each(|n| present(&mut s, 0, 20 + n, 19 + n));
    assert_eq!(asked(), [freed]);
    // The card is not through with what came before: it stays however long that takes, and goes then.
    present(&mut s, 1, 50, 49);
    (0..100).for_each(|n| present(&mut s, 0, 51 + n, 50));
    assert_eq!(asked(), [on, off]);
    present(&mut s, 0, 151, 51);
    assert_eq!(asked(), [freed]);
    // Wanted again meanwhile: nothing goes, and the count begins anew.
    present(&mut s, 1, 200, 200);
    (0..5).for_each(|_| present(&mut s, 0, 201, 201));
    present(&mut s, 1, 202, 202);
    (0..RESTS).for_each(|_| present(&mut s, 0, 203, 203));
    assert_eq!(asked(), [on, off, on, off]);
    // The card is lost: nothing is asked of it.
    (0..20).for_each(|_| present(&mut s, 0, 204, u64::MAX));
    assert_eq!(asked(), []);
    // None to be made of a menu's frames, but wanted: it keeps its memory.
    let mut s = new();
    present(&mut s, 1, 1, 1);
    (0..20).for_each(|_| {
        s.switch(&f, 0, [1280, 720], "a menu").unwrap();
        s.rested(&f, true, [2, 2]);
    });
    assert_eq!(asked(), [on, off]);
    // The window's buffers change while it is on: off alone. They go for good: its memory too, after the card.
    present(&mut s, 1, 3, 3);
    s.goes_off(&f);
    assert_eq!((asked(), s.retained), (vec![on, off], true));
    s.gives_back(&f);
    s.gives_back(&f);
    assert_eq!((asked(), s.retained), (vec![freed], false));
    // It is asked for its first picture: counted before it makes one, and this start came to them.
    let counted = Counted::new(0, 1);
    let mut first = State::NEW;
    first.switch(&f, 1, [1280, 720], "").unwrap();
    assert_eq!((counted.kept(), PICTURES.load(Relaxed)), ((0, 2), true));
}

/// What the window's buffers are is known to whoever chooses the generator, and the menu says it: with MFG Unlocker nobody else's pictures are shown in
/// Streamline's. (In a process of its own: all of this is settled for a whole run.)
#[test]
fn the_menu_knows_whose_the_windows_buffers_are() {
    const HERE: &str = "LEONIDA_NATIVE_TEST_WHOSE_BUFFERS";
    if std::env::var_os(HERE).is_none() {
        let test = concat!(module_path!(), "::the_menu_knows_whose_the_windows_buffers_are").split_once("::").unwrap().1;
        let ran = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", test, "--nocapture"]).env(HERE, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
        return;
    }
    use generate::Generator::{Dlss, Fsr};
    use leonida_core::i18n::{format, text};
    // An RTX 30 with MFG Unlocker, and AMD's library. DLSS is named.
    UNLOCKED.store(true, Relaxed);
    generate::offered(Dlss, Err("an older card".into()));
    generate::offered(Fsr, Ok(1));
    generate::ask(1);
    generate::ask_generator(Some(1));
    PHASE.store(READY, Release);
    buffers_made();
    assert!(live() && !keeps_window());
    assert_eq!(generate::stands().1, Dlss);
    // An earlier start ended at its first pictures. This one makes none: whether it ends well or gives up, that stays known.
    let counted = Counted::new(1, 1);
    ended_in_good_order();
    assert_eq!(counted.kept(), (0, 1));
    retire("a test");
    assert_eq!(counted.kept(), (0, 1));
    PICTURES.store(true, Relaxed);
    ended_in_good_order();
    assert_eq!(counted.kept(), (0, 0));
    assert!(keeps_window());
    let (_, who, wanted) = generate::stands();
    assert!(who == Dlss && wanted.is_err(), "{who}: {wanted:?}");
    assert_eq!(generate::status(), text("status.taken_next_start"));
    // Buffers of ours: FSR does it, and the menu says in whose place, and that the next start tries DLSS again.
    buffers_are_others();
    assert!(!keeps_window());
    let (_, who, wanted) = generate::stands();
    assert_eq!((who, wanted), (Fsr, Ok(1)));
    let instead = |key| format(key, &[&"DLSS", &"FSR"]);
    assert!(generate::status().ends_with(&instead("status.fg_instead_now")), "{}", generate::status());
    // (Without the unlocker it is not Streamline's failure that leaves them out.)
    UNLOCKED.store(false, Relaxed);
    assert!(generate::status().ends_with(&instead("status.fg_instead")), "{}", generate::status());
    generate::ask_generator(None);
    assert!(!generate::status().contains(&instead("status.fg_instead")));
    // However often it stands still: with the unlocker nobody else makes DLSS's pictures.
    let now = Instant::now();
    (0..Late::OFTEN).for_each(|n| LATE.lock().unwrap().again(now + Late::APART * n as u32));
    assert!(stands_still().is_some());
    UNLOCKED.store(true, Relaxed);
    assert!(stands_still().is_none());
    // It fails as well, as all do where no thread shows them.
    generate::offered(generate::Generator::Mvfg, Ok(1));
    generate::offered(generate::Generator::Ditto, Ok(1));
    generate::ask_generator(Some(3));
    assert_eq!(generate::wanted(), Ok(1));
    generate::ask_generator(None);
    let mut paced = true;
    super::super::screen::generated::is_paced(&mut paced, Err(std::io::Error::other("none is left")));
    assert!(!paced);
    let none = "no thread shows them: none is left";
    assert_eq!(generate::wanted(), Err(format!("DLSS: {none}; FSR: {none}")));
    for named in 1..=4 {
        generate::ask_generator(Some(named));
        assert!(generate::wanted().is_err(), "{named}");
    }
}

/// Streamline has the queue that presents wait until its pictures are made: that is no list of ours, and no word of the game's. The report on a card that stands says how far it is,
/// also where the thread that presents stands in one of its calls. (In a process of its own, as the one above.)
#[test]
fn the_report_on_a_card_that_stands_says_how_far_streamline_is() {
    const HERE: &str = "LEONIDA_NATIVE_TEST_ITS_SIGNAL";
    if std::env::var_os(HERE).is_none() {
        let test = concat!(module_path!(), "::the_report_on_a_card_that_stands_says_how_far_streamline_is").split_once("::").unwrap().1;
        let ran = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", test, "--nocapture"]).env(HERE, "1").output().unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
        return;
    }
    /// The fence it names, and the number behind the last present.
    static NAMES: Mutex<(usize, u64)> = Mutex::new((0, 0));
    unsafe extern "C" fn state(_: *const abi::ViewportHandle, said: *mut abi::DlssgState, _: *const abi::DlssgOptions) -> i32 {
        let (fence, n) = *held(&NAMES);
        // SAFETY: the structure of the call.
        unsafe { ((*said).inputs_processing_completion_fence, (*said).last_present_inputs_processing_completion_fence_value) = (fence as *mut c_void, n) };
        abi::RESULT_OK
    }
    // (The report's clock begins as it is first asked: here, so that "the last" below is not the beginning.)
    let began = presents::now();
    let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
    // SAFETY: plain creations.
    let [first, second]: [ID3D12Fence; 2] = [3, 0].map(|at| unsafe { gpu.device.CreateFence(at, D3D12_FENCE_FLAG_NONE) }.unwrap());
    let f = Functions { set_options: noted, get_state: state, reflex_set_options: no_reflex, reflex_sleep: no_sleep, set_marker: no_mark };
    assert!(FUNCTIONS.set(f).is_ok());
    PHASE.store(READY, Release);
    buffers_made();
    assert_eq!(told(), "", "it was asked for nothing yet");
    held(&STATE).on = true;
    let presents = |fence: Option<&ID3D12Fence>, n: u64| {
        *held(&NAMES) = (fence.map_or(0, |f| f.as_raw() as usize), n);
        after_present();
        told()
    };
    let far = |done: u64, n: u64| format!("; Streamline's own signal behind what it read of our frames: {done} of {n}");
    assert_eq!(presents(None, 0), "", "it names no signal");
    assert_eq!(presents(Some(&first), 5), far(3, 5));
    assert_eq!(presents(Some(&first), 6), far(3, 6));
    // SAFETY: a fence of the test's.
    unsafe { first.Signal(6) }.unwrap();
    assert_eq!(told(), far(6, 6), "asked when it is told, not when it was named");
    assert_eq!(presents(Some(&second), 1), far(0, 1), "another signal");
    while presents::seconds(began, presents::now()) < 1.5 {
        std::thread::sleep(Duration::from_millis(50));
    }
    // It said so twice, and the log may have dropped it among its other warnings.
    for _ in 0..2 {
        // SAFETY: a text with an end.
        unsafe { says(abi::LOG_WARN, c"[waitCPUFence] Wait on gpu fence timed out after 500ms value 7".as_ptr()) };
    }
    let late = told();
    assert!(late.starts_with(&far(0, 1)) && late.contains("; it said 2 times that it gave up waiting for the card, the last 0.") && late.ends_with(" s ago"), "{late}");
    // The thread that presents is in one of its calls and does not come back: nobody waits for it.
    let stands = held(&STATE);
    let (done, ready) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(told()));
    let said = ready.recv_timeout(Duration::from_secs(10)).expect("the report waits for the thread that stands");
    drop(stands);
    assert!(said.starts_with("; how far Streamline is, is not said: a thread is in one of its calls; it said 2 times that it gave up waiting"), "{said}");
}

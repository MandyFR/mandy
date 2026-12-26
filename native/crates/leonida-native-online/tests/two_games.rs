//! Two programs with this engine's session, and no game: one hosts, the other joins by the invitation, on this PC alone. What stands in the place of the
//! game is memory that is nought all over, with functions that answer nought and the call its build is known by: nobody is in the world, and everything else
//! of a session goes its way.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use leonida_menu::settings::{Entry, MenuView};
use leonida_native_online::sprites::{Placed, Source, Sprites};
use leonida_native_online::page::{self, Answer, Press};
use leonida_native_online::{Host, goodbye, online, provide, settings};
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};

/// The other program is told by these that it is the guest, and what to join.
const GUEST: &str = "MANDY_TEST_GUEST_FOLDER";
const INVITATION: &str = "MANDY_TEST_GUEST_JOINS";

const SIZE: usize = 0x0E00_0000;

/// Where the session's table has a function of the game's, or another place in its code.
fn functions() -> impl Iterator<Item = usize> {
    /// The game's code ends before, its data begin behind.
    const CODE: std::ops::Range<usize> = 0x1000..0x0640_0000;
    let table = include_str!("../../../../crates/leonida-coop/rvas-1.0.2.1.json");
    table.split('"').filter_map(|word| usize::from_str_radix(word.strip_prefix("0x")?, 16).ok()).filter(|at| CODE.contains(at))
}

fn a_game(folder: &Path) {
    // (Windows' firewall asks nobody: nothing is heard beyond this PC.)
    leonida_coop::coop::leonida_stay_on_this_pc();
    let table = leonida_coop::trainer::RvaTable::leonida_embedded();
    let (site, target) = (table.main_tick_callsite as usize, table.main_tick_orig_target as usize);
    // SAFETY: new memory, written within its size.
    let base = unsafe {
        let base = VirtualAlloc(std::ptr::null(), SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE).cast::<u8>();
        assert!(!base.is_null());
        for at in functions() {
            base.add(at).copy_from_nonoverlapping([0x31u8, 0xC0, 0xC3].as_ptr(), 3);
        }
        base.add(site).write(0xE8);
        base.add(site + 1).cast::<i32>().write_unaligned((target as i64 - site as i64 - 5) as i32);
        base as usize
    };
    online::provide(online::Title {
        base,
        size: SIZE,
        known: true,
        hook: Box::new(|| Ok(())),
        gets_into: || None,
        gets_out: || false,
        lamps: |_| None,
        set_lamps: |_, _| {},
    });
    let host = Host {
        menu_open: || OPEN.load(std::sync::atomic::Ordering::Relaxed),
        pad: || (0, 0.0, 0.0),
        copy_saves: |to| {
            std::fs::create_dir_all(to)?;
            std::fs::write(to.join("a-save"), b"as it was").map(|()| 1)
        },
        streets_are_anothers: |_| {},
        sprites: &Shown,
    };
    // (Another program than the one its menus are known of: its memory says nothing.)
    provide("none", base, SIZE as u32, &[], folder, host);
}

/// Who draws in this test: it only keeps whom to ask.
struct Shown;
static SOURCE: Mutex<Option<Source>> = Mutex::new(None);

impl Sprites for Shown {
    fn show(&self, source: Source) {
        *SOURCE.lock().unwrap() = Some(source);
    }

    fn hide(&self) {
        *SOURCE.lock().unwrap() = None;
    }
}

fn over() -> Vec<Placed> {
    let source = SOURCE.lock().unwrap().clone();
    source.map_or_else(Vec::new, |source| source(1920, 1080))
}

static OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// This program's player walks east, two centimetres an update.
static WALKED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// How far east the other player was, each time.
static SEEN: Mutex<Vec<f32>> = Mutex::new(Vec::new());

/// The other player is seen to walk.
fn they_walk() -> bool {
    let seen = SEEN.lock().unwrap();
    let after = |x: f32| seen.iter().any(|y| *y > x + 0.5);
    seen.iter().any(|x| *x > 19.0 && after(*x))
}

/// The game's updates, until `done` says so; `what` it was, if that takes too long.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let since = Instant::now();
    while !done() {
        assert!(since.elapsed() < Duration::from_secs(20), "{what}: {} | {}", online::for_log(), online::note());
        online::step();
        // (The session's own step sends and hears once this player is in the world, which nobody is here.)
        if online::active() {
            let walks = 1000 + WALKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let frame = leonida_coop::coop::LocalCoopFrame { pos: [walks as f32 * 0.02, 200.0, 10.0], ..Default::default() };
            let now = leonida_coop::coop::tick_network_and_peers(&frame);
            SEEN.lock().unwrap().extend(now.peers.iter().map(|p| p.interp_pos[0]));
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mandy-native-online-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn view() -> MenuView {
    let mut view = MenuView { pages: vec!["Other".into(), leonida_core::i18n::text(page::NAME).to_owned()], page: 1, ..Default::default() };
    assert!(page::is_in(&view));
    page::shown(&mut view);
    view
}

fn labels(view: &MenuView) -> Vec<String> {
    view.entries.iter().map(|e| if let Entry::Setting(s) = e { s.label.clone() } else { String::new() }).collect()
}

fn t(key: &str) -> String {
    leonida_core::i18n::text(key).to_owned()
}

/// Presses until the cursor is on the row of this name.
fn go_to(label: &str) {
    for _ in 0..40 {
        let view = view();
        if labels(&view).get(view.selected.unwrap()).is_some_and(|on| on == label) {
            return;
        }
        page::press(Press::Down);
    }
    panic!("no row {label} in {:?}", labels(&view()));
}

/// A key pressed and let go. (A look before it: only what goes down after one is typed.)
fn key(vk: u8) {
    settings::poll_with(0, &[]);
    settings::poll_with(0, &[vk]);
    settings::poll_with(0, &[]);
}

/// The guest's program: joins, hears the host, answers, and leaves as a game that ends.
#[test]
#[ignore = "run by the test below, in a program of its own"]
fn the_guest() {
    let folder = PathBuf::from(std::env::var_os(GUEST).expect("only as the guest of the other"));
    a_game(&folder);
    let to = online::join_text(&std::env::var(INVITATION).unwrap()).expect("an invitation");
    online::go(&folder.join("settings.ini"), online::Ask::Join(to), "Guest", online::Rules::default()).unwrap();
    until("the host is there", || online::players().iter().any(|p| p.name == "Host"));
    until("the host has said what is played", || online::mode() == Some(online::Mode::Free));
    assert!(!online::hosting());
    until("the host is seen to walk", they_walk);
    until("the host is heard", || online::chat().iter().any(|line| line.contains("hello")));
    assert!(online::say("and to you"));
    until("the host has read it", || online::chat().iter().any(|line| line.contains("bye")));
    goodbye(Duration::from_millis(700));
    assert!(!online::active());
}

#[test]
fn two_games_meet_talk_and_part() {
    let folder = folder("host");
    a_game(&folder);
    // Alone nothing is there: no turn in the game's update, no picture, no key.
    assert!(!online::wants_step() && !online::active() && over().is_empty() && !settings::poll(0));
    assert_eq!(labels(&view()), ["online.name.label", "online.join.label", "online.new.label"].map(t));
    // A name is typed on the page: the menu gets no press meanwhile.
    OPEN.store(true, std::sync::atomic::Ordering::Relaxed);
    page::opened();
    go_to(&t("online.name.label"));
    assert_eq!(page::press(Press::Confirm), Answer::Taken);
    assert!(settings::typing() && page::press(Press::Back) == Answer::Nothing);
    (0..12).for_each(|_| key(0x08));
    [0x48, 0x4F, 0x53, 0x54].into_iter().for_each(key);
    key(0x0D);
    settings::poll_with(0, &[]);
    assert!(!settings::typing(), "Enter takes it");
    let kept = std::fs::read_to_string(folder.join("online.ini")).unwrap();
    assert!(kept.lines().any(|line| line.eq_ignore_ascii_case("name = host")), "{kept}");
    // Out of the menu from the first page, and back to it from the second.
    assert_eq!(page::press(Press::Back), Answer::Out);
    go_to(&t("online.new.label"));
    page::press(Press::Confirm);
    assert!(view().way_out.is_some() && labels(&view()).contains(&t("online.host_code.label")));
    assert_eq!(page::press(Press::Back), Answer::Taken);
    assert!(view().way_out.is_none());

    online::go(&folder.join("settings.ini"), online::Ask::HostDirect(0), "Host", online::Rules::default()).unwrap();
    until("the session is there", online::active);
    until("it is made", || !online::connecting());
    assert!(online::hosting() && online::wants_step());
    let copies = std::fs::read_dir(folder.join("online")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("saves-")).count();
    assert_eq!(copies, 1, "the saves were copied first");
    assert!(view().aside.is_some() && labels(&view()).contains(&t("online.leave.label")));

    let whole = online::invite().expect("an invitation");
    let (place, secret) = whole.split_once('#').expect("with a secret");
    let port = place.rsplit_once(':').expect("an address").1;
    let guests = folder.join("guest");
    std::fs::create_dir_all(&guests).unwrap();
    let says = guests.join("says.txt");
    let file = std::fs::File::create(&says).unwrap();
    let mut guest = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--ignored", "the_guest", "--nocapture"])
        .env(GUEST, &guests)
        .env(INVITATION, format!("127.0.0.1:{port}#{secret}"))
        .stdout(file.try_clone().unwrap())
        .stderr(file)
        .spawn()
        .unwrap();
    let gone = || std::fs::read_to_string(&says).unwrap_or_default();
    until("the guest is there", || {
        assert!(guest.try_wait().unwrap().is_none(), "the guest ended: {}", gone());
        online::players().iter().any(|p| p.name == "Guest")
    });
    until("the guest is seen to walk", they_walk);
    // What is shown of it: who came, and the card of the players.
    OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
    page::closed();
    until("it is shown", || over().len() >= 2);
    for p in over() {
        assert_eq!(p.picture.pixels.len(), (p.picture.width * p.picture.height) as usize);
        assert!(p.picture.pixels.iter().any(|t| t[3] != 0) && p.at.0 >= 0 && p.at.0 as u32 + p.picture.width <= 1920);
    }
    // The chat over the game: its key begins a line, and the game gets none of what is typed.
    settings::keys("horn = H\n", "online_chat = K\n");
    settings::poll_with(0, &[]);
    assert!(settings::poll_with(0, &[b'K']) && settings::typing_over_game());
    [0x48, 0x45, 0x4C, 0x4C, 0x4F].into_iter().for_each(key);
    key(0x0D);
    settings::poll_with(0, &[]);
    assert!(!settings::typing_over_game(), "it is said");
    // (What the letters are is the keyboard's of this PC.)
    assert!(online::say("hello"));
    until("the guest answers", || online::chat().iter().any(|line| line.contains("and to you")));
    assert!(online::say("bye"));
    until("the guest has gone", || online::players().is_empty());
    let end = guest.wait().unwrap();
    assert!(end.success(), "{}", gone());
    online::leave();
    until("what it left is seen to", || !online::wants_step());
    assert!(!online::active());
    std::fs::remove_dir_all(&folder).unwrap();
}

//! Puts the renderer together and in the engine's place (`docs/PC_RENDER.md`, "Switches").
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::ahead::{Drawn, Wanted};
use super::beside;
use super::broken::Broken;
use super::card;
use super::compiled::{self, Compiled};
use super::created;
use super::desc::Pipeline;
use super::device::{self, Device, Parts};
use super::driver;
use super::engine::Engine;
use super::files::Files;
use super::frames;
use super::handles;
use super::hooks;
use super::met::Met;
use super::objects::Objects;
use super::pace::Pace;
use super::pack::Pack;
use super::pipelines::{Pipelines, SPARE, kept_here, kept_on};
use super::{preload, prepare};
use super::programs::Programs;
use super::recorder::Renderer;
use super::sampler_places;
use super::screen::{Asked, Screen};
use super::space::Space;
use super::submit::Submission;
use super::textures::Textures;
use super::views::{Views, Writer};
use crate::system::window;

/// The buffer of the tables' words: one for every persistent view, twice, and what draws of [`super::space`]'s frames in flight need besides.
const TABLES: u64 = 64 << 20;
/// The same on a card with little memory. The words of the views take 5 of it; what is left lasts for some 100 pieces a frame, and the most any frame in the
/// logs took was 27.
const TABLES_SMALL: u64 = 32 << 20;
/// `LEONIDA_NATIVE_RENDER_TABLES_MB`: so many MiB on every card (32 to 256).
fn tables_bytes(said: Option<&str>, small: bool) -> u64 {
    let said = said.and_then(|v| v.trim().parse().ok()).filter(|mib| (32..=256).contains(mib));
    said.map_or(if small { TABLES_SMALL } else { TABLES }, |mib: u64| mib << 20)
}
/// Threads that make pipelines.
const PIPELINE_THREADS: usize = 8;
/// Threads that lay out textures which came whole with their resource.
const LOAD_THREADS: usize = 2;
/// How long a draw waits for its pipeline before it is left out.
const WAIT: Duration = Duration::from_secs(5);
/// A turn of the pipelines ([`Pipelines::turn`]).
const TURN: Duration = Duration::from_secs(1);

/// Where this renderer finds its things.
pub struct Places {
    /// The pack with the PC programs ([`super::pack`]). Beside it, with the ending `pipelines`, lies the list of the engine's pipelines.
    pub programs: PathBuf,
    /// The folder for what is kept of pipelines from run to run.
    pub pipelines: PathBuf,
}

impl Places {
    /// The pack beside the other with what mods bring ([`Pack::with_more`]).
    pub(super) fn more(&self) -> PathBuf {
        self.programs.with_file_name("render.more.pack")
    }

    /// The pack beside it with 16-bit values two to a dword ([`super::packed`]), where they are wanted; or why it is left out ([`beside`]).
    pub(super) fn packed(&self) -> Option<Result<PathBuf, String>> {
        super::packed::wanted().then(|| beside::file(&self.programs, super::packed::FILE, super::packed::made_for))?
    }

    /// The pack beside it with several lanes in a thread ([`super::woven`]), where they are wanted; or why it is left out.
    pub(super) fn woven(&self) -> Option<Result<PathBuf, String>> {
        super::woven::wanted().then(|| beside::file(&self.programs, super::woven::FILE, super::woven::made_for))?
    }

    /// `pack` with both, for the game and for what prepares it alike.
    pub(super) fn with_other_forms(&self, pack: Pack) -> Pack {
        let opened = |file: Option<Result<PathBuf, String>>| file?.inspect_err(|why| tracing::warn!(why, "PC renderer: other forms of its programs are left out")).ok();
        pack.with_packed(opened(self.packed()).as_deref()).with_woven(opened(self.woven()).as_deref())
    }
}

/// The folder for what is kept of pipelines (`LEONIDA_NATIVE_RENDER_KEEP=0`: nothing is).
pub(super) fn folder(places: &Places) -> Option<PathBuf> {
    let kept = !std::env::var("LEONIDA_NATIVE_RENDER_KEEP").is_ok_and(|v| v.trim() == "0");
    kept.then(|| places.pipelines.join("pc"))
}

/// The lists of the engine's pipelines: what it was seen to create anywhere, a file beside the pack; what else it created on this PC ([`met`]), also
/// with the renderer before this one. (A few are created only where the game needs them, so no single run knows them all.)
pub(super) fn known(places: &Places) -> Vec<PathBuf> {
    vec![places.programs.with_extension("pipelines"), prepare::own_list(places), places.pipelines.join("created-pipelines.bin")]
}

/// What the driver made of pipelines in earlier runs, and what those drew with. Without a folder the renderer
/// does without: all is compiled at its first use. If somebody else is at its files they are only read.
pub(super) fn kept(device: &ID3D12Device, queue: &ID3D12CommandQueue, folder: Option<&Path>) -> (Option<Compiled>, Option<Drawn>, Vec<Wanted>) {
    let Some(folder) = folder else { return (None, None, Vec::new()) };
    let say = |why: String| tracing::warn!(why, "PC renderer: pipelines are not kept");
    let compiled = compiled::card(device).and_then(|head| {
        Compiled::open(folder, head).or_else(|why| {
            let read = Compiled::open_to_read(folder, head).map_err(|_| why.clone())?;
            tracing::warn!(why, "PC renderer: another program is at the compiled pipelines: the {} there are used, and those made in this run are not kept", read.len());
            Ok(read)
        })
    });
    let compiled = compiled.and_then(|all| sampler_places::hold(device, queue, folder).map(|()| all)).map_err(say).ok();
    if let Some(all) = &compiled {
        let own = driver::with_its_own(device);
        let are = if all.keeps() { "kept" } else { "read" };
        tracing::info!("PC renderer: compiled pipelines are {are} in {}; what Windows and the driver keep of them {own}", folder.display());
    }
    match Drawn::open(folder) {
        Ok((drawn, before)) => (compiled, Some(drawn), before),
        Err(why) => {
            say(why);
            (compiled, None, Vec::new())
        }
    }
}

/// The pipelines this driver's compiler crashes on, as far as that is known. The log names them. `plays`: for the game, and not for the step before it.
pub(super) fn broken(device: &ID3D12Device, folder: Option<&Path>, plays: bool) -> Option<Broken> {
    let (folder, card) = (folder?, compiled::card(device).ok()?);
    let broken = if plays { Broken::for_the_game(folder, &card) } else { Broken::open(folder, &card) };
    broken.say();
    Some(broken)
}

/// Whether targets and depth rest in the graphics queue's own layout ([`Textures::on_one_queue`]): with AMD's cards, which gain by it (no other maker's
/// is known to) and their own driver, not under Wine, or as `LEONIDA_NATIVE_RENDER_NEAR` has it; never beside a second queue.
fn rest_near(one_queue: bool, amds: bool, wine: bool, asked: Option<&str>) -> bool {
    one_queue && !super::is_off(asked) && (amds && !wine || asked.is_some_and(|v| v.trim() == "1"))
}

/// The renderer's textures, with targets and depth where this card, this title and `asked` have them rest.
fn textures(device: &ID3D12Device, asked: Option<&str>) -> Result<Textures, String> {
    let near = rest_near(crate::engine::threads::one_queue(), card::radeon().is_some(), crate::panels::on_wine(), asked);
    tracing::info!("PC renderer: targets and depth rest in {}", if near { "the graphics queue's own layout" } else { "COMMON" });
    Ok(Textures::new(device)?.on_one_queue(near))
}

/// The driver would fill the PC over one pipeline: the game begins again without it. (If it could not be put on the list, that would happen again and
/// again: then the game only ends.)
fn without_it(is_listed: bool) {
    if is_listed { crate::system::again(Vec::new(), Vec::new()) } else { crate::system::end("a pipeline the driver finds no end with, which could not be put on the list") }
}

/// `1`: this program is not to play. It ends where the game would begin: with 0 when nothing is missing for that, or with [`NOT_WHOLE`].
pub const ONLY_PREPARES: &str = "LEONIDA_NATIVE_ONLY_PREPARES";
pub const NOT_WHOLE: u32 = 75;

/// Replaces the engine's graphics functions. On an error the title must not be started: it would draw with half of each.
///
/// # Safety
/// `base` is where the build all of this is for is mapped, for good, and none of its code has run. Behind [`super::card`].
pub unsafe fn install(base: usize, places: &Places) -> Result<(), String> {
    let card::Card { device, graphics, .. } = card::get().ok_or("PC renderer: there is no device")?;
    let device = device.clone();
    let folder = folder(places);
    let prepared = prepare::before_play(&device, places);
    if std::env::var(ONLY_PREPARES).is_ok_and(|v| v.trim() == "1") {
        tracing::info!("PC renderer: {}, and no game was asked for", if prepared { "everything is prepared" } else { "not everything is prepared" });
        crate::system::gone(if prepared { 0 } else { NOT_WHOLE });
    }
    let (compiled, drawn, before) = kept(&device, graphics, folder.as_deref());
    super::rr::made::if_wanted(&places.programs.with_file_name("render.raw.pack"));
    let pack = Pack::open(&places.programs)?.with_others(std::env::var_os("LEONIDA_NATIVE_RENDER_SWAP").map(Into::into));
    let pack = Arc::new(places.with_other_forms(pack.with_raw(&places.programs.with_file_name("render.raw.pack")).with_more(&places.more())));
    super::rr::raw_is_there(pack.any_raw());
    pack.say_what_is_not_shorter();
    let said = std::env::var("LEONIDA_NATIVE_RENDER_PIPELINES").ok().and_then(|v| v.trim().parse().ok());
    let (kept, spare) = kept_on(kept_here(), card::radeon().is_some(), card::get().map_or(0, |c| c.memory));
    let most = said.unwrap_or(kept);
    let preload = preload::asked(most);
    let more = said.is_none() && spare && super::stays_on(SPARE);
    let pipelines = Pipelines::with(&device, pack.clone(), PIPELINE_THREADS, compiled)?.at_most(most).and_more(more).without(broken(&device, folder.as_deref(), true)).guarded(without_it);
    let space = Arc::new(Space::new(&device)?);
    let textures = Arc::new(textures(&device, std::env::var("LEONIDA_NATIVE_RENDER_NEAR").ok().as_deref())?);
    // (Before the first frame nobody has asked how much memory there is: [`card::small`] does not know yet.)
    card::look();
    let tables = Arc::new(space.near(tables_bytes(std::env::var("LEONIDA_NATIVE_RENDER_TABLES_MB").ok().as_deref(), card::small()))?);
    let files = Files::new(&device)?;
    let views = Views::new(&device, space.clone(), textures.clone(), tables, files.clone())?;
    // A draw waits for its pipeline. What is left out may never come again: the engine fills tables its lighting divides by once, while it
    // starts, and draws into atlases when something appears.
    let wait = if std::env::var("LEONIDA_NATIVE_RENDER_WAIT").is_ok_and(|v| v.trim() == "0") { Duration::ZERO } else { WAIT };
    let programs = Programs::new(pipelines, Box::new(device::described), wait).noted_in(drawn).with_raw_of(pack.clone());
    super::clock::start(&device);
    {
        let (space, views, near, all) = (space.clone(), views.clone(), space.clone(), space.clone());
        let there = move |va| space.what_is(va).or_else(|| super::ours::what_is(va)).or_else(|| views.beside(va));
        super::crash::ask(Box::new(there), Box::new(move |va| super::crash::nearest(near.nearest_below(va), super::ours::nearest_below(va))), Box::new(move || all.whereabouts()));
    }
    let lists = Arc::new(Submission::new(&device, graphics.clone(), space.mapper().clone())?);
    let shows = views.clone();
    if lists.on_sending(Box::new(move |behind| shows.before_sending(behind))) {
        views.hold_new_memory_back();
    }
    let screen = Arc::new(Screen::new(&device, lists.queue(0).clone(), textures.clone(), Box::new(Asked), |_| window::handle(), crate::panels::over)?);
    // SAFETY: the caller's.
    let engine = unsafe { Engine::at(base) };
    let met = Arc::new(Met::new(pack.clone()));
    let made: &'static Device = Box::leak(Device::new(Parts {
        objects: Objects::new(lists.clone(), screen.clone(), base),
        writer: Writer::new(views.clone(), engine.views),
        files: files.clone(),
        hears: views.clone(),
        met: met.clone(),
        // SAFETY: as above.
        memory: unsafe { crate::system::allocator(base) },
        pace: Pace::new(frames::most, frames::begins),
    }));
    super::libraries::device_is(made.address());
    let r = Arc::new(Renderer::new(&device, engine, space, textures, views.clone(), programs, lists.clone())?);
    {
        let (there, all, also) = (r.clone(), r.clone(), r.clone());
        super::crash::ask_too(Box::new(move |va| there.what_is(va)), Box::new(move || all.rays.addresses()), Box::new(move || also.rays.with_none() + &also.views.written_over() + &also.as_of_now()));
    }
    let thread = |name: String, f: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new().name(name).spawn(f).map(drop).map_err(|e| format!("PC renderer: a thread: {e}"))
    };
    if let Some(folder) = folder.clone() {
        let textures = r.textures.clone();
        let budget = || card::memory().map(|[used, room, _]| (room, used));
        thread("pc-targets".into(), Box::new(move || super::targets_ahead::work(&textures, &folder, &budget)))?;
    }
    // (A Mac has a stock of its own, which knows what the last run wanted: [`super::targets_in_play`].)
    if !crate::panels::on_mac() {
        let textures = r.textures.clone();
        thread("pc-target-spares".into(), Box::new(move || super::target_spares::work(&textures)))?;
    }
    {
        let f = files.clone();
        thread("pc-files".into(), Box::new(move || f.work()))?;
    }
    for i in 0..LOAD_THREADS {
        let f = files.clone();
        thread(format!("pc-loads-{i}"), Box::new(move || f.work_loads()))?;
    }
    // (The functions in place of its streaming name textures by handles, and write views of them without the device.)
    if !handles::answer(files, Writer::new(views, r.engine.views)) {
        return Err("PC renderer: it is there already".into());
    }
    if let Some(folder) = folder {
        let (known, r, soon) = (known(places), r.clone(), super::stays_on("LEONIDA_NATIVE_PIPELINES_SOON"));
        let make = move |of: &Pipeline| if soon { r.programs.soon(of) };
        thread("pc-met".into(), Box::new(move || met.work(&folder, &known, &make)))?;
    }
    {
        let l = lists.clone();
        thread("pc-landed".into(), Box::new(move || l.work()))?;
        let l = lists.clone();
        thread("pc-lists".into(), Box::new(move || l.make_ready()))?;
        let l = lists.clone();
        thread("pc-stands".into(), Box::new(move || super::standing::work(&l)))?;
    }
    {
        let (r, mapper, space, l) = (r.clone(), r.space.mapper().clone(), r.space.clone(), lists.clone());
        thread("pc-memory".into(), Box::new(move || r.space.work()))?;
        thread("pc-close-up".into(), Box::new(move || space.work_close_up(&*l)))?;
        let copies = mapper.clone();
        thread("pc-mapping".into(), Box::new(move || mapper.work()))?;
        thread("pc-copies".into(), Box::new(move || copies.work_copies()))?;
    }
    {
        let (r, lists) = (r.clone(), lists.clone());
        let mut learning = driver::Learning::of(&device);
        let of = lists.clone();
        let frames = r.clone();
        super::left::watch(Box::new(move |when| of.through(when)), Box::new(move || frames.ends.all()));
        let turns = move || {
            let mut driver_last = None;
            for turn in 0u64.. {
                for _ in 0..10 {
                    std::thread::sleep(TURN / 10);
                    super::dlss::sweep();
                }
                if turn.is_multiple_of(5) {
                    driver::look(&mut driver_last);
                    driver::put_aside();
                }
                learning.turn(turn);
                // SAFETY: a draw has a pipeline in its list, or is through with it, within microseconds; or the title stands still for good.
                unsafe { r.programs.turn(&|when| lists.through(when)) };
            }
        };
        thread("pc-pipelines".into(), Box::new(turns))?;
    }
    {
        let (r, device) = (r.clone(), device.clone());
        thread("pc-takes-in".into(), Box::new(move || super::taken_in::work(&device, &|| r.programs.pipelines.in_use())))?;
    }
    {
        let r = r.clone();
        let build = blake3::Hash::from_hex(crate::title::BUILD).ok();
        // SAFETY: the engine's own time of its last frame, eight bytes at an address of eight's multiple, there as long as the program is. It is only
        // ever stored to and compared.
        let beats = build.and_then(|build| leonida_native_loader::watchdog_heartbeat(base, &build)).map(|at| unsafe { &*(at as *const AtomicU64) });
        let turns = move || {
            let mut since = None;
            loop {
                std::thread::sleep(Duration::from_millis(250));
                since = beats.and_then(|beats| alive(beats, r.programs.waiting(), since));
                super::ours::follow(r.programs.made(), r.programs.waiting());
                r.views.one_more_heap();
            }
        };
        thread("pc-alive".into(), Box::new(turns))?;
        if let Some(beats) = beats {
            let l = lists.clone();
            thread("pc-put-off".into(), Box::new(move || super::put_off::work(&l, beats, super::card::intel())))?;
        }
    }
    {
        let (r, own, lists) = (r.clone(), prepare::own_list(places), known(places));
        let ahead = move || {
            r.programs.ahead(&before);
            let began = Instant::now();
            let others = r.programs.usual(&lists, &before);
            let fades = r.programs.fades(&before, &others);
            let (usual, fade) = (others.len(), fades.len());
            let took = began.elapsed().as_secs_f64() * 1000.0;
            tracing::info!("PC renderer: made ahead: of {} pipelines this PC drew with, and {usual} more that runs usually draw with, and {fade} that these fade with ({took:.0} ms)", before.len());
            match driver::wake(&device) {
                Ok(took) => tracing::info!("PC renderer: the driver's compiler is awake after {:.0} ms", took.as_secs_f64() * 1000.0),
                Err(why) => tracing::warn!(why, "PC renderer: the driver's compiler was not woken"),
            }
            let new = r.programs.keep(&own);
            if new > 0 {
                tracing::info!("PC renderer: {new} pipelines the last runs met are compiled and kept");
            }
            // (Where the step before play did not say that nothing is missing, most of the others are not on disk, and each would be a compile.)
            let room = if prepared { preload.saturating_sub(before.len() + usual + fade) } else { 0 };
            if room > 0 {
                let all = lists.iter().flat_map(|list| created::pipelines(list).unwrap_or_default()).chain(prepare::elsewhere(&pack).cloned());
                let more = preload::likely(all.collect(), [before, others, fades].concat(), room);
                preload::fill(&r.programs, &more);
            }
        };
        thread("pc-ahead".into(), Box::new(ahead))?;
    }
    super::looks::start().map_err(|e| format!("PC renderer: a thread: {e}"))?;
    super::busy::start().map_err(|e| format!("PC renderer: a thread: {e}"))?;
    // (Before the hooks: it compares the first bytes of functions they take.)
    // SAFETY: as above, and no code of the title runs yet.
    unsafe { super::path_tracing::install(base) }?;
    // SAFETY: as above.
    unsafe { hooks::install(base, r, lists, screen, made) }.map_err(|e| format!("PC renderer: {e}"))?;
    // SAFETY: as above.
    unsafe { super::ready_tables::install(base) };
    tracing::info!("PC renderer: it is in the engine's place");
    Ok(())
}

/// The engine ends itself when none of its frames got anywhere for 30 seconds. A draw waits for its pipeline, and where a world is entered for the
/// first time on a PC that has none of them yet, one frame waits for hundreds, half a minute and more. So the engine is told that it gets on for as long
/// as pipelines are being made; when none is, a frame that stands still ends it as before. Returns since when they are made without a pause.
fn alive(beats: &AtomicU64, waiting: u64, since: Option<Instant>) -> Option<Instant> {
    if waiting == 0 {
        if let Some(began) = since.filter(|s| s.elapsed() >= Duration::from_secs(10)) {
            tracing::info!("PC renderer: pipelines were being made for {:.0} s without a pause; they are there now", began.elapsed().as_secs_f64());
        }
        return None;
    }
    beats.fetch_add(1, Ordering::Relaxed);
    since.or_else(|| Some(Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_rest_near_by_themselves_on_amds_cards_alone_and_never_beside_a_second_queue() {
        let rest = |amds, asked| rest_near(true, amds, false, asked);
        assert_eq!([true, false].map(|amds| rest(amds, None)), [true, false]);
        let asked = [("0", true), ("off", true), ("1", false), (" 1 ", false), ("what", true), ("what", false), ("", false)];
        assert_eq!(asked.map(|(asked, amds)| rest(amds, Some(asked))), [false, false, true, true, true, false, false]);
        assert!(![None, Some("1")].iter().any(|&asked| rest_near(false, true, false, asked) || rest_near(false, false, false, asked)));
        // Under Wine somebody else decides what a layout means, and nobody has tried it: only who asks for it has it.
        assert_eq!([None, Some("1")].map(|asked| rest_near(true, true, true, asked)), [false, true]);
        // (The title has its own five threads here, and its other queues with them.)
        assert!(!crate::engine::threads::one_queue());
    }

    /// The renderer starts on a card: what its textures are made in, and what every barrier says of them, goes by whose card it is.
    #[test]
    fn on_amds_cards_alone_the_renderer_makes_targets_that_rest_near() {
        use crate::engine::threads::TEST_ONE_QUEUE;
        use crate::render::textures::{DEPTH, Shape, TARGET};
        let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
        let near = |amds: bool, one_queue: bool, asked: Option<&str>| {
            card::TEST_RADEON.set(amds.then_some(card::Radeon::Later));
            TEST_ONE_QUEUE.set(one_queue);
            let all = textures(&gpu.device, asked).expect("textures");
            card::TEST_RADEON.set(None);
            TEST_ONE_QUEUE.set(false);
            let made = |format, flags| all.make(Shape { dimension: 3, width: 64, height: 64, depth: 1, mips: 1, format, samples: 1, flags }, false).expect("a texture").near;
            assert_eq!(made(28, TARGET), made(45, DEPTH));
            made(28, TARGET)
        };
        assert_eq!([true, false].map(|amds| near(amds, true, None)), [!crate::panels::on_wine(), false]);
        assert_eq!([near(true, false, None), near(true, true, Some("0")), near(false, true, Some("1"))], [false, false, true]);
    }

    #[test]
    fn a_small_card_has_a_shorter_buffer_for_tables() {
        assert_eq!([tables_bytes(None, false), tables_bytes(None, true), tables_bytes(Some("x"), true)], [TABLES, TABLES_SMALL, TABLES_SMALL]);
        assert_eq!([tables_bytes(Some(" 64 "), true), tables_bytes(Some("128"), false), tables_bytes(Some("8"), false)], [TABLES, 128 << 20, TABLES]);
        // Pieces for the lists of four frames beside the views' words: three times what any frame took.
        assert!((TABLES_SMALL - super::super::views::WORDS) / (64 << 10) >= 4 * 3 * 27);
    }

    #[test]
    fn the_engine_is_told_that_it_gets_on_only_while_pipelines_are_made() {
        let beats = AtomicU64::new(7);
        assert_eq!((alive(&beats, 0, None), beats.load(Ordering::Relaxed)), (None, 7));
        let since = alive(&beats, 3, None);
        assert_eq!((since.is_some(), beats.load(Ordering::Relaxed)), (true, 8));
        assert_eq!((alive(&beats, 1, since), beats.load(Ordering::Relaxed)), (since, 9));
        assert_eq!((alive(&beats, 0, since), beats.load(Ordering::Relaxed)), (None, 9));
    }
}

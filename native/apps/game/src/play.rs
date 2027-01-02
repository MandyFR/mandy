//! `leonida-native play <the game's exe>`: everything between "the player wants this engine" and the game's own window. What this engine needs of the
//! game is made on the player's PC and lies in the cache, never beside the programs that are given out: it is the player's own game.
//!
//! In this order, each a reason to stay with the other engine if it cannot be ([`CANNOT`]):
//!
//! 1. the parts of this engine are there; 2. the game is the one version all of it is for; 3. nobody plays already; 4. a card of this PC can do what is
//!    asked of it; 5. the disk has room; 6. `render.pack`, the game's programs for this kind of card, is made once (minutes: `make-pack`, the one way to
//!    what lies in `pack/`); 7. the game's program is made into one Windows starts; 8. it runs. Its own window shows how far its pipelines are.
//!
//! The list of those comes from the one shipped beside `leonida.exe` ([`list`]). Without it the game plays all the same, and compiles in play.
use std::io::Write as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use leonida_native_pc::{render, title};
use leonida_time_left::{Countdown, Measured, Pace, Times, awake, plausible, step};

/// What `play` ends with when the game did not begin: whoever asked goes on without this engine. The last line says why, behind [`WHY`].
const CANNOT: u8 = 77;
/// In front of the one line with the reason. (`apps/leonida/src/native.rs` of the repository looks for it.)
const WHY: &str = "native: not here: ";

/// The program made out of the game's. (NVIDIA's driver keeps its settings by this name.)
const PROGRAM: &str = "leonida-native-game.exe";
const LIBRARY: &str = "leonida_native.dll";
const MAKER: &str = "make-pack.exe";
const RUNTIME: &str = "D3D12/D3D12Core.dll";
const PACK: &str = "render.pack";
/// Another number, and every player's pack is made again: one more with each change of what `make-pack` makes. Which programs that is stands in
/// `CHANGED` of the pack's `lib.rs`, and only those are made anew where a pack of the number before is there ([`earlier`]).
/// (2: the light grid, foliage and one answer for both halves of a pair, after Mandy 2.2.2.)
/// (3: the light on the ground behind what moves away, the clean-up of the visibility heap, and Arc A cards.)
/// (4: fifteen programs fence what one lane writes to the group's memory for the others; eleven, of the water and of the scenery far away, have a wait
/// of the console's back; five find the light under skin by the picture's own size; two draw the power cables of the main picture, with
/// all of their pixels.)
/// (5: thirty-one programs find a ray's numbers in the long list at 3840x2160 too, the reflections in narrow panes of glass are read whole,
/// twenty compute programs run as whole console waves, as in the usual engine, and the six that cull far trees keep all of them;
/// thirteen programs keep the shape of what they show on a picture wider than 16:9, and one leaves the interface's alpha alone in the opening credits;
/// our own programs are exact on AMD's cards, and one of the fog is the translation, with exact floats, on the RX 9000 ones.)
/// (6: on NVIDIA's cards the mesh programs, too, read the constants of their tables at rows the driver does not know; a second program of the fog, which rain
/// is said to ask for, has exact floats on the RX 9000 cards; four of the lamps' shadows no longer read what other lanes have
/// not written yet, and
/// the indirect light is gathered over the frames at the lowest setting too; on AMD's cards three programs, painted weapons among them, no longer open
/// the heap's last view; what water mirrors takes no light that no ray wrote, and eleven programs behind the traced reflections no colour of a ray that
/// was not traced; three programs draw the overhead cables into the sun's shadow maps, 3 cm in radius at least;
/// on Intel's the 64 programs that trace keep a ray that comes from or goes to infinity, or goes nowhere, from the card, and every count in a buffer the
/// game declares with a format goes through a typed view, in 823 programs (`counted_typed_now` of the pack's `lib.rs`); on every other card these two
/// leave each program as it is, byte for byte.)
/// (7: the noise by which the reflections fade out on half-rough floors leaves no grain that stands, and three programs that gather the reflections over the
/// frames draw no dark line every 8 pixels where every pixel is traced; the bridges' concrete reads its normal maps without the upscaler's finer level;
/// on NVIDIA's cards what a program works out as a place in the heap of views ends with the game's own there, as on every other card, two programs load
/// elsewhere round a branch, a texture read behind a branch that only some pixels of a quad take is one at the level of the whole quad, and twenty-five
/// that blend the reflections' rays keep the console's rule for one of endless light;
/// the march through the fog is ours for fifteen of its 32 kinds of tile;
/// every program of an AMD card's is cleaned up in part, `emit::set_lean_parts`, and its loops leave by their own end; a Mac's are all cleaned up
/// whole, `emit::set_tidy`.)
/// (8: on NVIDIA's cards the march through the fog is ours for two more kinds of tile, which thick mist is made of: two of the sixteen with the height ramps;
/// on RX 6000 cards the program that cuts out the projected decals says of every one of its places that it differs between the lanes;
/// on every card the balance of what the tiles of the sun's ray traced shadows cost goes round its twelve slices and no further;
/// the leaves that come off plants run as a dispatch that is folded where it has too many groups on one side;
/// and on every card what the programs did twice they do once, `pack/README.md`.)
const PACK_IS: u32 = 8;
/// What spares the driver of one kind of card (the word begins so), by the switch of the converter that takes it off and its name here; for every card
/// (no word) what a player may not want in the picture. `make-pack` reads the switches itself; a pack made with one off is another pack ([`without`]).
const SPARED: &[(&str, &str, &str)] = &[
    ("intel-", "LEONIDA_NATIVE_SHADER_NO_LIVE_QUADS", "-quads"),
    ("intel-", "LEONIDA_NATIVE_SHADER_BYTES_APART", "-bytes"),
    ("intel-", "LEONIDA_NATIVE_SHADER_LDS_FENCE", "-fence"),
    ("intel-", "LEONIDA_NATIVE_SHADER_RAY_SOUND", "-rays"),
    ("intel-", "LEONIDA_NATIVE_SHADER_TYPED_COUNTS", "-counts"),
    ("intel-", "LEONIDA_NATIVE_SHADER_JOINED_ADDITIONS", "-adds"),
    ("intel-", "LEONIDA_NATIVE_SHADER_LEAN_BOUNDS", "-bounds"),
    ("intel-", "LEONIDA_NATIVE_SHADER_LEAN_VALUES", "-values"),
    ("intel-", "LEONIDA_NATIVE_SHADER_LEAN_GUARDS", "-guards"),
    ("intel-", "LEONIDA_NATIVE_SHADER_LEAN_READS", "-reads"),
    ("intel-", "LEONIDA_NATIVE_SHADER_LEAN_WAVES", "-votes"),
    ("amd-64-rdna3", "LEONIDA_NATIVE_SHADER_HELPER_AT_ENTRY", "-helper"),
    ("amd-64-rdna2", "LEONIDA_NATIVE_SHADER_LIGHT_APART", "-light"),
    ("amd-", "LEONIDA_NATIVE_SHADER_DWORD_COMPARES", "-dwords"),
    ("amd-", "LEONIDA_NATIVE_SHADER_RAY_SOUND", "-rays"),
    ("amd-", "LEONIDA_NATIVE_SHADER_SPLIT_JOINS", "-joins"),
    ("amd-", "LEONIDA_NATIVE_SHADER_HEAP_INDICES_APART", "-places"),
    ("amd-", "LEONIDA_NATIVE_SHADER_EXACT_REPLACEMENTS", "-exact"),
    ("amd-", "LEONIDA_NATIVE_SHADER_LEAN_BOUNDS", "-bounds"),
    ("amd-", "LEONIDA_NATIVE_SHADER_LEAN_VALUES", "-values"),
    ("amd-", "LEONIDA_NATIVE_SHADER_LEAN_GUARDS", "-guards"),
    ("amd-", "LEONIDA_NATIVE_SHADER_LEAN_READS", "-reads"),
    ("amd-", "LEONIDA_NATIVE_SHADER_LEAN_WAVES", "-votes"),
    ("amd-", "LEONIDA_NATIVE_SHADER_SUN_TRANSLATED", "-sun"),
    ("amd-", "LEONIDA_NATIVE_SHADER_LOOPS_LEAVE", "-loops"),
    ("amd-", "LEONIDA_NATIVE_SHADER_PROBE_LOOP", "-probes"),
    ("amd-64-later", "LEONIDA_NATIVE_SHADER_FOG_TRANSLATED", "-fog"),
    ("amd-64-later", "LEONIDA_NATIVE_SHADER_FOG_EXACT", "-floats"),
    ("amd-64-later", "LEONIDA_NATIVE_SHADER_WHOLE_WAVES", "-waves"),
    ("nvidia-", "LEONIDA_NATIVE_SHADER_MESH_ROWS", "-rows"),
    ("nvidia-", "LEONIDA_NATIVE_SHADER_VIEW_ENDS", "-ends"),
    ("nvidia-", "LEONIDA_NATIVE_SHADER_VIEW_ENDS_ALL", "-hits"),
    ("nvidia-", "LEONIDA_NATIVE_LAYER_GRADIENTS", "-gradients"),
    ("nvidia-", "LEONIDA_NATIVE_SHADER_CHANGES_ONCE", "-changes"),
    ("nvidia-", "LEONIDA_NATIVE_SHADER_ENDLESS_LIGHT", "-endless"),
    ("nvidia-", "LEONIDA_NATIVE_SHADER_FOG_BURSTS", "-bursts"),
    ("nvidia-", "LEONIDA_NATIVE_SHADER_ONCE_FOR_ROUNDS", "-rounds"),
    ("other-", "LEONIDA_NATIVE_SHADER_LEAN_BOUNDS", "-bounds"),
    ("other-", "LEONIDA_NATIVE_SHADER_LEAN_VALUES", "-values"),
    ("other-", "LEONIDA_NATIVE_SHADER_LEAN_GUARDS", "-guards"),
    ("other-", "LEONIDA_NATIVE_SHADER_LEAN_READS", "-reads"),
    ("other-", "LEONIDA_NATIVE_SHADER_LEAN_WAVES", "-votes"),
    ("", "LEONIDA_NATIVE_SHADER_ONCE_AHEAD", "-ahead"),
    ("", "LEONIDA_NATIVE_SHADER_ONCE_BEHIND", "-behind"),
    ("", "LEONIDA_NATIVE_SHADER_FIELDS_ONCE", "-fields"),
    ("", "LEONIDA_NATIVE_SHADER_OUTPUTS_ONCE", "-outputs"),
    ("", "LEONIDA_NATIVE_SHADER_QUADS_IN_TWO", "-pairs"),
    ("", "LEONIDA_NATIVE_SHADER_ROWS_ONCE", "-tables"),
    ("", "LEONIDA_NATIVE_SHADER_KILLS_FORGOTTEN", "-killed"),
    ("", "LEONIDA_NATIVE_SHADER_FRACTIONS_PLAIN", "-fractions"),
    ("", "LEONIDA_NATIVE_SHADER_CABLES", "-cables"),
];
/// The kinds of card whose packs changed when nobody else's did: with which number, and what goes behind it for them. The last ones of a number stay
/// here behind it: a pack with them is what the next number goes on from.
/// (AMD's: 64-bit numbers are compared by their dwords, and on RX 6000 cards the light around says that its places differ between the lanes. The RX 7000
/// cards' packs were new with that version. With number 5 the RX 9000 cards had a program of the fog as we wrote it, before they had the translation.)
/// (Intel's: a pack of number 6 made while that number was in the making has not the typed counts, and is made again whole. Behind one of number 5 this
/// changes nothing: that is gone on from as by any other card. The same once more for every card: such a pack may be without the programs behind the
/// reflections that take no colour of a ray that was not traced, and no later number would name them. The first that fits a card counts.)
/// (And once more for every card: a pack from when number 7 was in the making may be without a part of what that number changed. The same for number 8.)
/// (RX 6000 cards: one from when number 8 was in the making, with the `.2` of every card too, may have the program of the decals as it was. So theirs is
/// another word, in front of that one.)
/// (Of number 8 the line of every card stands in front of all others: since .9 a pack has what .1 to .7 brought, each to its cards, and every program made by the
/// converter that does once what it did twice. Builds that were tried gave that word out before the sun's ray traced shadows walked with one ray query: with
/// .10 a pack has those, too. What changes the pack after it and before a release takes the next word, `.11`, in front again.)
const AGAIN: &[(u32, &str, &str)] = &[
    (8, "", ".10"),
    (3, "amd-64-rdna2", ".1"),
    (3, "amd-64-later", ".1"),
    (5, "amd-64-later", ".1"),
    (6, "intel-", ".2"),
    (6, "", ".1"),
    (7, "", ".1"),
    (8, "amd-64-rdna3", ".7"),
    (8, "", ".5"),
    (8, "", ".4"),
    (8, "amd-64-rdna2", ".1"),
    (8, "", ".2"),
];
/// In front of what the launcher shows of a start that takes minutes: `@progress <shaders | pipelines> <done> <of so many> <seconds left>`, the one
/// form it reads. Its own process says so with this variable.
const PROGRESS: &str = "@progress ";
const SHOWS: &str = "MANDY_LAUNCHER";
/// What the program's log says once all of ours is in place.
const BEGINS: &str = "everything is in place; the game begins";

const GIB: u64 = 1 << 30;
/// The pack at the most, with what it is made from piece by piece; the pipelines with what the driver and Windows keep of them; and what is left alone.
const ROOM: [u64; 3] = [2 * GIB, 7 * GIB, 2 * GIB];

type Said<T> = Result<T, String>;

/// Where everything is.
struct Folders {
    /// The programs that are given out: this one's.
    here: PathBuf,
    /// What is made for the player, in the cache.
    made: PathBuf,
    /// The player's settings, saves and what says that somebody plays.
    data: PathBuf,
    log: PathBuf,
    config: leonida_native_core::Config,
}

/// Plays the game, or makes all that comes before it and nothing more (`only_prepares`).
pub fn play(exe: &Path, only_prepares: bool) -> u8 {
    match begin(exe, only_prepares) {
        Ok(ended) => ended,
        Err(why) => {
            println!("{WHY}{why}");
            CANNOT
        }
    }
}

fn of(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

fn begin(exe: &Path, only_prepares: bool) -> Said<u8> {
    let exe = &std::path::absolute(exe).map_err(|e| of(exe, e))?;
    let at = folders()?;
    let parts = parts(&at.here)?;
    let build = blake3::hash(&std::fs::read(exe).map_err(|e| of(exe, e))?).to_hex();
    if build.as_str() != title::BUILD {
        return Err(format!("this is another version of the game than this engine is for (BLAKE3 {build})"));
    }
    if somebody_plays(&at.data) {
        return Err("the game is running already".into());
    }
    // (The card the player chose draws the game, so its programs are the ones to make: read before the cards are asked.)
    leonida_native_pc::settings::choose_card_as_set(&at.data.join(leonida_native_pc::start::SETTINGS));
    // (Before the pack's minutes: the game cannot start without these.)
    if let Some(why) = no_media(loads_from_system) {
        return Err(why);
    }
    let card = render::enough(|can| println!("native: {can}"))?;
    for why in &card.passed {
        println!("native: passed over: {why}");
    }
    println!("native: {}, programs for {}", card.name, card.kind);
    if !card.in_place {
        println!("native: no Resizable BAR: what the processor writes goes to the card by copies, which is slower");
    }
    if let Some(gib) = short_of_memory(card.memory) {
        println!("native: this card has {gib} GB: nobody has measured this engine on so little yet");
    }

    let put = |from: &Path, name: &str| -> Said<()> {
        let to = at.made.join(name);
        std::fs::create_dir_all(to.parent().unwrap_or(&at.made)).map_err(|e| of(&to, e))?;
        let is = std::fs::read(from).map_err(|e| of(from, e))?;
        if std::fs::read(&to).ok().as_deref() != Some(&is) {
            std::fs::write(&to, is).map_err(|e| of(&to, e))?;
        }
        Ok(())
    };
    put(&parts.library, LIBRARY)?;
    put(&parts.runtime, RUNTIME)?;
    let game = exe.parent().ok_or("the game's folder")?;
    let without = without(&card.kind, |name| std::env::var(name).ok());
    let off = again(PACK_IS, &card.kind).to_owned() + &without;
    let made_for = made_for(build.as_str(), &card.kind, PACK_IS, &without);
    let has_pack = pack_is_there(&at.made, &made_for);
    let times = at.config.cache_dir.join(Times::FILE);
    let packs = [render::woven::is_wanted_for(&card.kind), render::packed::is_wanted_for(&card.kind)];
    let mut left = Left::new(&Times::read(&times), &card.kind, threads(), packs[1]);
    let has_pipelines = at.config.cache_dir.join("pipelines").is_dir();
    room(&at.made, u64::from(!has_pack) * ROOM[0] + u64::from(!has_pipelines) * ROOM[1])?;
    // (Before the minutes that follow: without a copy they would be for nothing.)
    if let Some(copy) = keep_saves(&at.data)? {
        println!("native: the saves as they are now are kept in {}", copy.display());
    }
    if !has_pack {
        let since = earlier(&at.made, build.as_str(), &card.kind, &without);
        if has_pipelines {
            left.behind = Behind::of(&at.made, &made_for, since);
        }
        make_pack(&parts.maker, game, &at.made, [&card.kind, &off, &made_for], since, &times, &mut left)?;
    }
    foresee(&times, &card.kind, threads());
    if packs[0] {
        // (Without them everything runs from the pack alone. What another version left there is not opened: `render/beside.rs`.)
        let woven = Beside { file: render::woven::FILE, word: "--woven", switch: "LEONIDA_NATIVE_SHADER_LANES", still: STILL };
        if let Err(why) = make_beside(&woven, &parts.maker, game, &at.made, [&card.kind, &render::woven::made_for(&made_for)], &mut left) {
            println!("native: no mesh programs with several lanes in a thread: {why}");
        }
    }
    if packs[1]
        && let Err(why) = make_beside(&PACKED, &parts.maker, game, &at.made, [&card.kind, &render::packed::made_for(&made_for)], &mut left)
    {
        // (As with those.)
        println!("native: no programs with 16-bit values two to a dword: {why}");
    }
    let program = at.made.join(PROGRAM);
    super::make(exe, &program, option_env!("LEONIDA_NATIVE_BUILD_ID").unwrap_or("dev"))?;
    settings(&at.data);
    list(&at.here, &at.made);
    // (Once more: somebody may have played with the other engine meanwhile.)
    keep_saves(&at.data)?;
    run(&at, &program, game, (&card.kind, card.memory), &format!("{}|{}|{made_for}", parts.maker.display(), game.display()), only_prepares)
}

/// The line for the player if a library of Media Foundation's, which the game asks Windows for, does not load: an N edition of Windows has none,
/// nor a Server without the feature.
fn no_media(loads: impl Fn(&str) -> bool) -> Option<String> {
    let dll = ["mfplat.dll", "mfreadwrite.dll"].into_iter().find(|dll| !loads(dll))?;
    Some(format!(
        "Windows Media Foundation is missing on this PC ({dll}), and the game needs it. Install \"Media Feature Pack\" (Windows Settings, \
         Optional features; on Windows Server, add the Media Foundation feature), then restart the PC."
    ))
}

fn loads_from_system(dll: &str) -> bool {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let wide: Vec<u16> = dll.encode_utf16().chain([0]).collect();
    // SAFETY: a name with its end; the library is one of Windows' own, and is let go at once.
    unsafe {
        let library = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        !library.is_null() && {
            FreeLibrary(library);
            true
        }
    }
}

/// Unpacks the textures of the game's files into the store play has them from, until that has so many GB. Whoever ends it goes on there the next time.
pub fn textures(exe: &Path, gigabytes: &std::ffi::OsStr, only: Option<&str>, every: bool) -> Said<()> {
    let most = gigabytes.to_str().and_then(|gb| gb.trim().parse::<u64>().ok()).filter(|&gb| gb > 0).ok_or("how many GB at the most?")?;
    let game = exe.parent().ok_or("this is no file of the game's")?;
    let kept = folders()?.config.cache_subdir("dstorage").map_err(|e| format!("{e:#}"))?;
    let (began, shows) = (std::time::Instant::now(), std::env::var(SHOWS).is_ok_and(|v| v.trim() == "1"));
    let says = |far: leonida_native_pc::system::Prepared| {
        if shows {
            let left = if far.bytes == 0 { 0 } else { (began.elapsed().as_secs_f64() * (far.of_bytes - far.bytes) as f64 / far.bytes as f64) as u64 };
            println!("{PROGRESS}textures {} {} {left}", far.done, far.of);
        }
    };
    let far = leonida_native_pc::system::prepare_textures(game, &kept, most.saturating_mul(GIB), only, every, &Default::default(), &says)?;
    let (mb, of) = (far.bytes >> 20, far.of_bytes >> 20);
    println!("native: {} of {} textures ({mb} of {of} MB) looked at in {:.0} s, {} could not be unpacked; they are in {}", far.done, far.of, began.elapsed().as_secs_f64(), far.failed, kept.display());
    Ok(())
}

fn folders() -> Said<Folders> {
    let here = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())).ok_or("this program does not know where it is")?;
    // (`leonida.exe` says where the player keeps things; without it they are where it has them by itself.)
    let config = leonida_native_core::Config::load().map_err(|e| format!("{e:#}"))?;
    let made = config.cache_subdir("program").map_err(|e| format!("{e:#}"))?;
    let data = config.data_subdir(&format!("{:08X}", title::ID)).map_err(|e| format!("{e:#}"))?;
    let log = match std::env::var_os("LEONIDA_NATIVE_LOG_FILE").filter(|v| !v.is_empty()) {
        Some(log) => log.into(),
        None => config.cache_subdir("logs").map_err(|e| format!("{e:#}"))?.join("native.log"),
    };
    Ok(Folders { here, made, data, log, config })
}

struct Parts {
    library: PathBuf,
    maker: PathBuf,
    runtime: PathBuf,
}

/// What this engine consists of, beside this program. (Microsoft's runtime may be the one beside `leonida.exe`, one folder above.)
fn parts(here: &Path) -> Said<Parts> {
    let there = |all: &[PathBuf]| all.iter().find(|p| p.is_file()).cloned().ok_or_else(|| format!("{} is missing", all[0].display()));
    Ok(Parts {
        library: there(&[here.join(LIBRARY)])?,
        maker: there(&[here.join(MAKER)])?,
        runtime: there(&[here.join(RUNTIME), here.join("..").join(RUNTIME)])?,
    })
}

/// Whether somebody plays with these saves: this engine keeps the file `playing` to itself (`system/alone.rs`), and the other one holds it open.
fn somebody_plays(data: &Path) -> bool {
    const HELD: i32 = 32; // ERROR_SHARING_VIOLATION
    let playing = data.join("playing");
    playing.is_file() && std::fs::File::options().write(true).share_mode(0).open(playing).is_err_and(|e| e.raw_os_error() == Some(HELD))
}

fn short_of_memory(bytes: u64) -> Option<u64> {
    (bytes < 10 * GIB).then(|| bytes.div_ceil(GIB))
}

fn free(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: a path with its end, and a place for the answer.
    let known = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0;
    known.then_some(free)
}

fn room(folder: &Path, needs: u64) -> Said<()> {
    let needs = if needs == 0 { return Ok(()) } else { needs + ROOM[2] };
    match free(folder) {
        Some(free) if free < needs => Err(format!("getting ready takes {} GB on the disk of {}, and {} are free", needs / GIB, folder.display(), free / GIB)),
        _ => Ok(()),
    }
}

fn note(made: &Path) -> PathBuf {
    made.join("render.pack.from")
}

/// A whole pack for this game and card. (Where the engine finds that it came to harm on the disk, it puts a word beside it.)
fn pack_is_there(made: &Path, made_for: &str) -> bool {
    let Ok(pack) = std::fs::metadata(made.join(PACK)) else { return false };
    !made.join("render.pack.damaged").exists() && std::fs::read_to_string(note(made)).is_ok_and(|n| n.trim() == format!("{made_for} {}", pack.len()))
}

/// What a pack is noted for: the game's version, the kind of card and what it was made with.
fn made_for(build: &str, kind: &str, number: u32, without: &str) -> String {
    format!("{build} {kind} {number}{}{without}", again(number, kind))
}

/// What stands in the word of a card without barycentrics.
const NO_BARYCENTRICS: &str = "-without-barycentrics";

/// The number of the pack that is there, if a version before this one made it: whole, for this game and card and with the same switches, and with all
/// that its number had for this kind of card. None, and all of the programs are made.
///
/// A card without barycentrics also goes on from its maker's usual pack, of this number too: `make-pack` makes anew what the card would refuse, and
/// all the rest is the same for both. (Its player has the usual one from before its programs were made. The other way there is none: nothing in
/// a program says that it was made to do without.)
fn earlier(made: &Path, build: &str, kind: &str, without: &str) -> Option<u32> {
    let is = |kind: &str, number| pack_is_there(made, &made_for(build, kind, number, without));
    let own = (1..PACK_IS).rev().find(|&number| is(kind, number));
    own.or_else(|| {
        let usual = kind.contains(NO_BARYCENTRICS).then(|| kind.replace(NO_BARYCENTRICS, ""))?;
        (1..=PACK_IS).rev().find(|&number| is(&usual, number))
    })
}

/// How many of the pipelines are compiled behind the programs, as far as that can be told here.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Behind {
    /// Every one of the list: none is there yet.
    All,
    /// Those of the programs that came out otherwise than in the pack before.
    OfTheOthers,
    /// None: the pack had come to harm and is made again as it was.
    Nothing,
}

impl Behind {
    /// Where pipelines are there, by why the pack is made: `since` as [`earlier`] says it. One of this very name came to harm. One for another card or another version
    /// of the game is another pack: its pipelines are of no use to this one.
    fn of(made: &Path, made_for: &str, since: Option<u32>) -> Behind {
        /// Up to this number a Mac's pipelines went where the game does not look (`render/compiled.rs`): all of them are compiled once more.
        const LOST_ON_A_MAC: u32 = 7;
        let is_noted = || std::fs::read_to_string(note(made)).is_ok_and(|n| n.strip_prefix(made_for).is_some_and(|bytes| bytes.starts_with(' ')));
        match since {
            Some(number) if number <= LOST_ON_A_MAC && made_for.contains("-mac") => Behind::All,
            Some(_) => Behind::OfTheOthers,
            None if is_noted() => Behind::Nothing,
            None => Behind::All,
        }
    }
}

/// The time left of both steps that take minutes, the programs and behind them the pipelines. Said from a PC's first start on: how fast it makes the programs is
/// seen within seconds, and tells how long the pipelines take it ([`Measured`]). What a start before took here goes before that.
struct Left {
    measured: Measured,
    /// The threads that make the programs, and those that compile behind them.
    threads: [usize; 2],
    /// The seconds all of the pipelines took here before.
    list: Option<f64>,
    behind: Behind,
    /// Whether a pack beside this one comes between them ([`PACKED`]).
    beside: bool,
    /// The seconds of all that comes behind the programs, as far as it is known.
    later: f64,
    pace: Pace,
    said: Countdown,
    /// The seconds a program takes, as it goes now, and how many were made by then: those of the turns that died, and of this one.
    each: Option<f64>,
    before: f64,
    made: f64,
}

impl Left {
    fn new(times: &Times, kind: &str, threads: [usize; 2], beside: bool) -> Left {
        let measured = Measured::of(kind);
        let list = times.each(step::NATIVE_LIST).map(|part| part * step::NATIVE_LIST_PARTS);
        let pace = match times.each(step::NATIVE_PROGRAMS) {
            Some(each) => Pace::new(Some(each), ALL, 0.0),
            None => Pace::of_another(measured.program / threads[0].max(1) as f64),
        };
        Left { measured, threads, list, behind: Behind::All, beside, later: 0.0, pace, said: Countdown::default(), each: None, before: 0.0, made: 0.0 }
    }

    /// A line of `make-pack`, `secs` after it was started, as the launcher is to get it: with the seconds of both steps, 0 while nobody knows.
    fn line(&mut self, line: &str, secs: f64) -> String {
        let words: Vec<&str> = line.split_whitespace().collect();
        let &["@progress", "shaders", done, all, _, made, to_make, same] = &words[..] else { return line.to_owned() };
        let [Ok(done), Ok(made), Ok(to_make), Ok(same)] = [done, made, to_make, same].map(str::parse::<f64>) else { return line.to_owned() };
        if made < self.made {
            self.before += self.made;
        }
        self.made = made;
        self.each = self.pace.left(secs, self.before + made, 1.0);
        let left = self.each.zip(self.share(done, same)).map(|(each, share)| {
            let [threads, compile] = self.threads;
            let beside = if self.beside { each * self.measured.beside } else { 0.0 };
            self.later = share * plausible(self.list, self.measured.list_behind(each, threads, compile));
            each * (to_make - made).max(0.0) + beside + self.later
        });
        format!("@progress shaders {done} {all} {:.0}", self.said.say(secs, left))
    }

    /// The same of a pack that is made beside the other: with its own seconds, as `make-pack` has them, and those of the pipelines.
    fn line_beside(&mut self, line: &str) -> String {
        let words: Vec<&str> = line.split_whitespace().collect();
        let &["@progress", "shaders", done, all, own, ..] = &words[..] else { return line.to_owned() };
        let left = own.parse::<f64>().ok().filter(|own| *own > 0.0 || done == all).map_or(0.0, |own| own + self.later);
        format!("@progress shaders {done} {all} {left:.0}")
    }

    /// How much of the list comes behind the programs; none while too few are done to tell. (They come in the order of their names, which have nothing to do with
    /// what is in them.)
    fn share(&self, done: f64, same: f64) -> Option<f64> {
        const TELL: f64 = 200.0;
        match self.behind {
            Behind::All => Some(1.0),
            Behind::Nothing => Some(0.0),
            Behind::OfTheOthers => (done >= TELL).then(|| ((done - same) / done).clamp(0.0, 1.0)),
        }
    }
}

/// A whole pack has so many programs, by what they take, and so many tell how long one takes.
const ALL: f64 = 26_422.0;
const TELLS_ALL: f64 = 2000.0;

/// Notes for the step behind this one how long it should take on this PC: that one only sees pipelines (`render/prepare.rs`).
fn foresee(file: &Path, kind: &str, [threads, compile]: [usize; 2]) {
    let measured = Measured::of(kind);
    let each = Times::read(file).each(step::NATIVE_PROGRAMS).unwrap_or(measured.program / threads as f64);
    const UNITS: f64 = 1e6;
    // (Only an estimate's.)
    let _ = Times::put(file, step::NATIVE_FORESEEN, measured.unit_behind(each, threads, compile) * UNITS, UNITS);
}

/// The threads that make the programs, and those that compile the pipelines (`render/prepare.rs`).
fn threads() -> [usize; 2] {
    let all = std::thread::available_parallelism().map_or(4, |n| n.get());
    [1, 2].map(|spared| all.saturating_sub(spared).max(1))
}

/// What of [`SPARED`] is switched off for this kind of card; nothing, as with nearly everybody: the pack is the usual one.
fn without(kind: &str, set: impl Fn(&str) -> Option<String>) -> String {
    // (As the converter reads them.)
    let off = |name: &str| set(name).is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no"));
    SPARED.iter().filter(|(cards, name, _)| kind.starts_with(cards) && off(name)).map(|(_, _, short)| *short).collect()
}

/// What is behind `number` for this kind of card ([`AGAIN`]).
fn again(number: u32, kind: &str) -> &'static str {
    AGAIN.iter().find(|(of, cards, _)| *of == number && kind.starts_with(cards)).map_or("", |(.., again)| again)
}

/// What is begun has the number too: the next version must not go on with programs the one before translated. `off`: [`again`] and [`without`].
fn unfinished(off: &str) -> String {
    format!("{PACK}.part{PACK_IS}{off}")
}

/// What another version began and nobody ends any more (`make-pack` keeps its pieces in `<name>.work`).
fn forget_older_work(made: &Path, off: &str) {
    let (part, ours) = (format!("{PACK}.part"), unfinished(off));
    for entry in std::fs::read_dir(made).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(&part) || name == ours || name == format!("{ours}.work") {
            continue;
        }
        let _ = if entry.path().is_dir() { std::fs::remove_dir_all(entry.path()) } else { std::fs::remove_file(entry.path()) };
    }
}

/// `make-pack` is begun so often at the most, in one start of the game.
const TURNS: u32 = 3;
/// One that dies at one program every time is a little further each time all the same, for it has several threads. So it has to be so many programs further.
const FURTHER: u64 = 250;

/// After so many seconds without one more program `make-pack` stands still. The longest one takes 28 s of a slow core, 34 s by the clock. With many threads it
/// was 8 s, 11 s, and 35 s on four processors until the next where the count was looked at. It is far more than that for the PC nobody measured: where one
/// program takes longer than this, its player never gets behind it. (The end counts too, when the pack is written out to the disk and no more programs come:
/// on this project's PCs that took less than a second.)
const STILL: f64 = 600.0;
/// How one ended that stood still and was ended here for that: Windows' own word for threads that wait for each other.
const STOOD_STILL: u32 = 0xC000_0194;

/// Whether a program died: in a broken heap, at an address where nothing is, at an instruction that is none, with a full stack, or of its own as it saw that
/// it cannot go on (two ways). One that stood still counts as one, too. Not one that ended with an error it says (1: a full disk, a file that is not there),
/// nor one that was ended (`0xC000013A`: its window was closed).
fn died(ended: ExitStatus) -> bool {
    matches!(ended.code().map(|code| code as u32), Some(0xC000_0374 | 0xC000_0005 | 0xC000_001D | 0xC000_00FD | 0xC000_0409 | 0x8000_0003 | STOOD_STILL))
}

/// How a program ended that [`died`], in words.
fn how(ended: ExitStatus) -> String {
    let did = if ended.code() == Some(STOOD_STILL as i32) { "stood still and was ended" } else { "died" };
    format!("{did} ({ended})")
}

/// How long `make-pack` has made no more programs. Its lines go on all the same where it stands still, each with the same number: a thread of its own
/// says them. And it has work for the processor then, as a healthy one has: in Wine's broken heap one thread went round for ever, and all others waited.
#[derive(Default)]
struct Silence {
    far: u64,
    secs: f64,
    /// When it was looked at last.
    at: f64,
}

impl Silence {
    /// So much of the time between two looks counts at the most. There are some each second: where more went by, the PC slept.
    const LOOK: f64 = 2.0;

    /// It has made `far` at `now`, in seconds of whatever clock: for how long already. Before the first one it reads the game's files, and nobody knows
    /// how long a slow disk takes for them: that does not count.
    fn is(&mut self, far: u64, now: f64) -> f64 {
        let more = (now - self.at).clamp(0.0, Silence::LOOK);
        self.secs = if far == 0 || far != self.far { 0.0 } else { self.secs + more };
        (self.far, self.at) = (far, now);
        self.secs
    }
}

/// How many programs `make-pack` has made, over all of its turns. Each counts from the first one again, and is soon where the one before it ended.
#[derive(Default)]
struct Far(u64);

impl Far {
    /// What a line says of it: `@progress shaders 65 26000 9`.
    fn said(line: &str) -> Option<u64> {
        line.strip_prefix(PROGRESS)?.strip_prefix("shaders ")?.split(' ').next()?.parse().ok()
    }

    /// Whether the player is told a line: not one that counts what was counted before.
    fn tells(&mut self, line: &str) -> bool {
        let done = Far::said(line);
        let new = done.is_none_or(|done| done >= self.0);
        self.0 = self.0.max(done.unwrap_or(0));
        new
    }
}

/// Whether a launcher shows how far this start is.
fn is_shown() -> bool {
    std::env::var(SHOWS).is_ok_and(|v| v.trim() == "1")
}

/// Hands on a line of `make-pack`. One that says how far it is goes to a launcher alone: elsewhere it is for this program ([`one_turn`]).
fn hand_on(line: &str, is_shown: bool, to: &mut dyn std::io::Write) -> std::io::Result<()> {
    if is_shown || Far::said(line).is_none() { writeln!(to, "{line}") } else { Ok(()) }
}

/// Runs `make-pack` once to its end: how it ended, and how many programs this turn came to. `tell` gets its lines. (It says how many there are where it is
/// told that somebody shows it, and this program wants to know whether anybody does or not.) After `still` seconds without one more it is ended here
/// ([`STOOD_STILL`]).
fn one_turn(run: &mut Command, still: f64, tell: &mut dyn FnMut(&str) -> std::io::Result<()>) -> std::io::Result<(ExitStatus, u64)> {
    let mut run = run.env(SHOWS, "1").stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let (mut far, mut is_heard, mut stood_still) = (0, true, false);
    if let Some(says) = run.stdout.take() {
        // (Read on a thread of its own: nobody comes back from waiting for a line that does not come.)
        let (reads, lines) = mpsc::channel::<String>();
        std::thread::spawn(move || lines_of(says, |line| reads.send(line.to_owned()).map_err(std::io::Error::other)));
        let mut silence = Silence::default();
        loop {
            match lines.recv_timeout(Duration::from_secs(1)) {
                Ok(line) => {
                    far = far.max(Far::said(&line).unwrap_or(0));
                    // (Nobody listens any more: it is made to the end all the same.)
                    is_heard = is_heard && tell(&line).is_ok();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if silence.is(far, awake()) >= still && run.kill().is_ok() {
                stood_still = true;
                break;
            }
        }
    }
    Ok((as_it_ended(run.wait()?, stood_still), far))
}

/// How it ended, where it was ended here because it stood still or was not. (It may have come to a good end just then.)
fn as_it_ended(ended: ExitStatus, stood_still: bool) -> ExitStatus {
    if stood_still && !ended.success() { ExitStatus::from_raw(STOOD_STILL) } else { ended }
}

/// Runs `turn` ([`one_turn`]), and again if that died or stood still, for it goes on where it was: how the last one ended, and how many there were. Not if
/// one comes no further than the one before it, and [`TURNS`] at the most.
///
/// (`make-pack` has died in its heap: three times under Wine on a Mac on 27 December 2026, once under Windows on the 31st. Why is not known. What it had
/// made by then is on the disk, each program with its hash. A heap that is broken may have broken a program before it was written: its hash fits then, too,
/// as it does where the player starts the game again by himself. The one pack of which it is known came out as the one made in one go.)
fn to_its_end(mut turn: impl FnMut() -> std::io::Result<(ExitStatus, u64)>) -> std::io::Result<(ExitStatus, u32)> {
    let mut before = None;
    for n in 1.. {
        let (ended, far) = turn()?;
        if !died(ended) {
            return Ok((ended, n));
        }
        let again = n < TURNS && before.is_none_or(|before| far >= before + FURTHER);
        let then = if again { "it goes on from there" } else { "it is not begun once more" };
        let there = if far == 0 { "before the first of them".to_owned() } else { format!("behind {far} of them") };
        println!("native: what makes the shaders ready {}, {there}, in its turn {n}: {then}", how(ended));
        if !again {
            return Ok((ended, n));
        }
        before = Some(far);
    }
    unreachable!("the last turn returns")
}

/// The game's programs, out of the player's own files. What is begun is kept, and the next time goes on there. `since`: the number of the pack that is
/// there, whose programs are taken where they have not changed ([`earlier`]). `times`: where it is noted how long that took; `left` says how long it goes on.
fn make_pack(maker: &Path, game: &Path, made: &Path, [kind, off, made_for]: [&str; 3], since: Option<u32>, times: &Path, left: &mut Left) -> Said<()> {
    match since {
        Some(number) => println!("native: some of the game's shaders are made ready anew for this card, once (the others are there since {number})"),
        None => println!("native: the game's shaders are made ready for this card, once: this takes minutes"),
    }
    let _ = std::io::stdout().flush();
    let (pack, new) = (made.join(PACK), made.join(unfinished(off)));
    forget_older_work(made, off);
    let (began, from) = (Instant::now(), awake());
    // (One thread is left to whatever else the player does meanwhile.)
    let mut run = Command::new(maker);
    if let Some(number) = since {
        run.arg("--before").arg(&pack).args(["--since", &number.to_string()]);
    }
    run.args([game, &new]).args(["--threads", &threads()[0].to_string(), "--card", kind]);
    // (What a turn before made is no measure of the others: those lines are not told.)
    let (mut all_turns, is_shown) = (Far::default(), is_shown());
    let mut tell = |line: &str| if all_turns.tells(line) { hand_on(&left.line(line, awake() - from), is_shown, &mut std::io::stdout()) } else { Ok(()) };
    let (ended, turns) = to_its_end(|| one_turn(&mut run, STILL, &mut tell)).map_err(|e| of(maker, e))?;
    if died(ended) {
        return Err(format!("the game's shaders were not made ready: what makes them did not come to its end in {turns} turns, and in the last one it {}. The next start of the game goes on from there", how(ended)));
    }
    if !ended.success() {
        return Err(format!("the game's shaders were not made ready ({ended})"));
    }
    if let Some(each) = left.each.filter(|_| left.before + left.made >= TELLS_ALL) {
        // (Only an estimate's. What was copied took next to nothing, and a turn that died is none of it: how the last one went counts.)
        let made = left.before + left.made;
        let _ = Times::add(times, &[(step::NATIVE_PROGRAMS, each * made, made)]);
    }
    for old in [note(made), made.join("render.pack.damaged")] {
        let _ = std::fs::remove_file(old);
    }
    std::fs::rename(&new, &pack).map_err(|e| of(&pack, e))?;
    let bytes = std::fs::metadata(&pack).map_err(|e| of(&pack, e))?.len();
    std::fs::write(note(made), format!("{made_for} {bytes}")).map_err(|e| of(&note(made), e))?;
    println!("native: ready in {} s, {} MB", began.elapsed().as_secs(), bytes >> 20);
    Ok(())
}

/// Other forms of some programs in a file beside the pack: its name, the word `make-pack` makes it for, the switch, and [`STILL`].
struct Beside {
    file: &'static str,
    word: &'static str,
    switch: &'static str,
    still: f64,
}

/// The packed forms of the mesh programs and of those behind them.
const PACKED: Beside = Beside { file: render::packed::FILE, word: "--packed", switch: "LEONIDA_NATIVE_HALF_PAIRS", still: STILL };

/// Makes such a file. Nothing is done where it is there already; a word that it came to harm (`render/pack.rs`) has it made again.
fn make_beside(what: &Beside, maker: &Path, game: &Path, made: &Path, [kind, made_for]: [&str; 2], left: &mut Left) -> Said<()> {
    let of_it = |end: &str| made.join(format!("{}{end}", what.file));
    let (file, note, harmed, new) = (of_it(""), of_it(".from"), of_it(".damaged"), of_it(".part"));
    let is = |bytes: u64| format!("{made_for} {bytes}");
    let is_there = || Some(!harmed.exists() && std::fs::read_to_string(&note).ok()?.trim() == is(std::fs::metadata(&file).ok()?.len()));
    if is_there() == Some(true) {
        return Ok(());
    }
    println!("native: more of the game's shaders are made ready for this card, once ({})", what.switch);
    let began = Instant::now();
    // (What a stopped start left is of no use: it takes a minute or so.)
    let _ = std::fs::remove_dir_all(of_it(".part.work"));
    let mut run = Command::new(maker);
    run.args([game, &new]).args([what.word, "--threads", &threads()[0].to_string(), "--card", kind]);
    run.env("LEONIDA_NATIVE_SHADER_LANES", if render::woven::is_wanted_for(kind) { "1" } else { "0" });
    let is_shown = is_shown();
    let (ended, _) = one_turn(&mut run, what.still, &mut |line| hand_on(&left.line_beside(line), is_shown, &mut std::io::stdout())).map_err(|e| of(maker, e))?;
    if !ended.success() {
        return Err(format!("they were not made ready ({ended})"));
    }
    for old in [&note, &harmed] {
        let _ = std::fs::remove_file(old);
    }
    std::fs::rename(&new, &file).map_err(|e| of(&file, e))?;
    let bytes = std::fs::metadata(&file).map_err(|e| of(&file, e))?.len();
    std::fs::write(&note, is(bytes)).map_err(|e| of(&note, e))?;
    println!("native: ready in {} s, {} MB", began.elapsed().as_secs(), bytes >> 20);
    Ok(())
}

/// The pipelines to compile before play, out of the list shipped beside `leonida.exe` (or beside this program). One that is right already is not
/// touched. Whatever goes wrong is said, and keeps nobody from playing: what is not listed is compiled when it is first drawn with.
fn list(here: &Path, made: &Path) {
    const SHIPPED: &str = "pipeline-recipes.bin";
    let shipped = [here.join(SHIPPED), here.join("..").join(SHIPPED)].into_iter().find(|p| p.is_file());
    let came = shipped.ok_or_else(|| format!("{SHIPPED} is missing")).and_then(|shipped| leonida_native_recipes::make(&shipped, &made.join("render.pipelines")));
    match came {
        Ok((turned, new)) => println!("native: the list of pipelines {}: {turned}", if new { "is made" } else { "is there" }),
        Err(why) => println!("native: no new list of pipelines, so more of them are compiled in play: {why}"),
    }
}

/// Says what the player set in Mandy that this engine has nothing for yet. (Its settings are Mandy's own files, which the game's process reads itself.)
fn settings(data: &Path) {
    let lacking = leonida_native_pc::settings::lacking(data);
    if !lacking.is_empty() {
        println!("native: this engine has nothing yet for: {}", lacking.join(", "));
    }
}

/// The saves as they are before this engine has them, copied ([`super::kept`]).
fn keep_saves(data: &Path) -> Said<Option<PathBuf>> {
    super::kept::keep(data).map_err(|e| format!("the saves could not be copied first, and without that this engine does not touch them: {e}"))
}

/// Runs the game to its end. An error: it ended before it began. `kind`: of the card, which the player's settings go by, and how many bytes of memory it has. `raw_by`: how the game has the raw forms of some programs made, should the player want
/// raw reflections (`render/rr/made.rs`).
fn run(at: &Folders, program: &Path, game: &Path, (kind, memory): (&str, u64), raw_by: &str, only_prepares: bool) -> Said<u8> {
    let _ = std::fs::create_dir_all(at.log.parent().unwrap_or(&at.made));
    let _ = std::fs::remove_file(&at.log);
    let mut run = Command::new(program);
    run.current_dir(&at.made).envs([
        ("LEONIDA_NATIVE_GAME_DIR", game),
        ("LEONIDA_NATIVE_LOG_FILE", &at.log),
        ("LEONIDA_NATIVE_CACHE_DIR", &at.config.cache_dir),
        ("LEONIDA_NATIVE_DATA_DIR", &at.config.data_dir),
    ]);
    run.env("LEONIDA_NATIVE_RAW_BY", raw_by).env("LEONIDA_NATIVE_CARD", kind).env("LEONIDA_NATIVE_CARD_BYTES", memory.to_string());
    if only_prepares {
        run.env(render::ONLY_PREPARES, "1");
    }
    if std::env::var_os("LEONIDA_NATIVE_DSTORAGE_CACHE_GB").is_none() {
        // Unpacked textures are kept on the disk to save the processor work: only where there is plenty.
        let there = at.config.cache_dir.join("dstorage").join("data.bin").metadata().map_or(0, |data| data.len());
        run.env("LEONIDA_NATIVE_DSTORAGE_CACHE_GB", unpacked(free(&at.made).unwrap_or(0), there).to_string());
    }
    println!("native: {}, its log: {}", program.display(), at.log.display());
    let _ = std::io::stdout().flush();
    let to = if is_shown() { Stdio::piped() } else { Stdio::null() };
    let mut child = run.stdin(Stdio::null()).stdout(to).stderr(Stdio::piped()).spawn().map_err(|e| of(program, e))?;
    if let Some(says) = child.stdout.take() {
        // (Until the game and all it started are gone: one that begins anew has the same place to say it.)
        std::thread::spawn(move || progress_of(says));
    }
    let words = Arc::new(Mutex::new(Vec::new()));
    if let Some(says) = child.stderr.take() {
        let words = words.clone();
        std::thread::spawn(move || last_words_of(says, &words));
    }
    let mut begun = false;
    let ended = loop {
        if let Some(ended) = child.try_wait().map_err(|e| of(program, e))? {
            break ended;
        }
        // (Whoever started this counts the time played from here.)
        if !begun && std::fs::read(&at.log).is_ok_and(|log| String::from_utf8_lossy(&log).contains(BEGINS)) {
            begun = true;
            println!("native: the game begins");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let said = std::fs::read(&at.log).map(|text| String::from_utf8_lossy(&text).into_owned()).unwrap_or_default();
    if !ended.success() {
        // (What it wrote as it ended may still be on its way.)
        std::thread::sleep(Duration::from_millis(200));
        let words = words.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !words.is_empty() {
            println!("native: its last words: {}", words.join(" | "));
        }
    }
    if only_prepares && ended.code() == Some(render::NOT_WHOLE as i32) {
        println!("native: not everything is prepared: {} says why, and the next time goes on there", at.log.display());
        return Ok(render::NOT_WHOLE as u8);
    }
    outcome(ended, &said)
}

/// So many of them are kept, and so much of each.
const WORDS: usize = 4;
const LETTERS: usize = 300;

/// Keeps the last lines the game's program wrote beside its log. An end by the system's own quick way out (0xC0000409: memory that could not be had, a
/// failure in the middle of another) passes every handler of crashes by, and this is the one place that says which it was.
fn last_words_of(says: impl std::io::Read, words: &Mutex<Vec<String>>) {
    lines_of(says, |line| {
        if beside_the_log(line) {
            let mut words = words.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if words.len() == WORDS {
                words.remove(0);
            }
            words.push(line.chars().take(LETTERS).collect());
        }
        Ok(())
    });
}

/// Whether a line is neither the log's (which begins with its time, in colours where it has them) nor of a crash's report, both of which are kept elsewhere,
/// nor one of a session's first ones (`session.rs`): those name the player's folder.
fn beside_the_log(line: &str) -> bool {
    let time = |line: &str| line.len() > 20 && line.as_bytes()[..4].iter().all(u8::is_ascii_digit) && line.as_bytes()[10] == b'T';
    let plain = line.trim_start_matches(|c: char| c == '\u{1b}');
    let plain = plain.strip_prefix("[2m").unwrap_or(plain);
    let first = ["console", "title", "exe"].iter().any(|about| line.strip_prefix(about).is_some_and(|rest| rest.starts_with(' ')) && line.len() > 15);
    !(first || line.trim().is_empty() || line.starts_with("  ") || line.starts_with("mandy: ") || time(plain))
}

/// Hands on how far the game's program is, and nothing else it says.
fn progress_of(says: impl std::io::Read) {
    lines_of(says, |line| if line.starts_with(PROGRESS) { writeln!(std::io::stdout(), "{line}") } else { Ok(()) });
}

/// Each line of what a program says, until it says no more or `tell` cannot hand it on.
fn lines_of(says: impl std::io::Read, mut tell: impl FnMut(&str) -> std::io::Result<()>) {
    use std::io::BufRead as _;
    let mut says = std::io::BufReader::new(says);
    let mut line = Vec::new();
    while says.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        if tell(String::from_utf8_lossy(&line).trim_end()).is_err() {
            return;
        }
        line.clear();
    }
}

/// So many GB, of a disk with so many bytes free where `there` are kept already: those are used however full the disk is, and no more come.
fn unpacked(free: u64, there: u64) -> u64 {
    (free.saturating_add(there) / GIB).saturating_sub(40).div_euclid(2).min(20).max(there.div_ceil(GIB))
}

/// What Windows ends a program with that it does not let run, or a library of it: Smart App Control, or a rule of whoever looks after the PC.
const NOT_LET: u32 = 0xC0E9_0002;

fn outcome(ended: ExitStatus, log: &str) -> Said<u8> {
    let why = || {
        let after = |line: &str| ["the game cannot start: ", "the game ends here: "].iter().find_map(|mark| Some(line.split_once(mark)?.1.trim().to_owned()));
        log.lines().rev().find_map(after)
    };
    match (ended.success(), log.contains(BEGINS)) {
        (true, _) => Ok(0),
        // (It was played: starting the other engine now would only surprise.)
        (false, true) => {
            println!("native: the game ended with {ended}{}", why().map_or(String::new(), |why| format!(": {why}")));
            Ok(1)
        }
        (false, false) if ended.code() == Some(NOT_LET as i32) => Err(format!(
            "Windows did not let the game's program run ({ended}): Smart App Control, or a rule of this PC, blocks programs it does not know. It is in Windows \
             Security, under App & browser control"
        )),
        (false, false) => Err(why().unwrap_or_else(|| format!("the game's program ended before it began ({ended})"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            let at = std::env::temp_dir().join(format!("leonida-native-play-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&at);
            std::fs::create_dir_all(&at).unwrap();
            Scratch(at)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_windows_without_media_foundation_is_told_the_remedy() {
        assert_eq!(no_media(|_| true), None);
        for gone in ["mfplat.dll", "mfreadwrite.dll"] {
            let why = no_media(|dll| dll != gone).expect("refused");
            assert!(why.contains(gone) && why.contains("Media Feature Pack") && why.contains("restart"), "{why}");
        }
    }

    /// A player's start ended so on the first day of 2027, and all it said was a number.
    #[test]
    fn a_program_windows_blocks_is_told_of_as_that() {
        let said = |code: u32, log: &str| outcome(ExitStatus::from_raw(code), log);
        let why = said(NOT_LET, "").unwrap_err();
        assert!(why.contains("Smart App Control") && why.contains("0xc0e90002"), "{why}");
        assert!(said(0xC000_0135, "").unwrap_err().contains("ended before it began"));
        // (One that was played is no such thing, whatever it ended with.)
        assert_eq!(said(NOT_LET, BEGINS), Ok(1));
    }

    fn nobody_timed() -> Left {
        Left::new(&Times::default(), "nvidia-32", [15, 14], true)
    }

    /// What stands in a line for the player.
    fn said(line: &str) -> f64 {
        let words: Vec<&str> = line.split(' ').collect();
        assert!(words.len() == 5 && words[..2] == ["@progress", "shaders"], "the launcher knows five words: {line}");
        words[4].parse().unwrap()
    }

    /// The launcher gets the time of both steps: by what a start before took here, from the first second on. Every other line stays as it is.
    #[test]
    fn the_programs_lines_have_the_time_of_the_pipelines_too() {
        let mut times = Times::default();
        times.note(step::NATIVE_PROGRAMS, 400.0, 26_000.0);
        times.note(step::NATIVE_LIST, 700.0, step::NATIVE_LIST_PARTS);
        let mut both = Left::new(&times, "nvidia-32", [15, 14], false);
        let line = |s: f64| format!("@progress shaders {0} 26000 9 {0} 26000 0", 65.0 * s);
        assert_eq!(both.line(&line(1.0), 1.0), "@progress shaders 65 26000 1099");
        for s in 2..400 {
            both.line(&line(f64::from(s)), f64::from(s));
        }
        let left = said(&both.line(&line(400.0), 400.0));
        assert!((690.0..715.0).contains(&left), "{left}");
        for other in ["26000 containers in 400 s: quad 1", "@progress shaders x 5 9 1 2 3", "@progress pipelines 1 2 3", ""] {
            assert_eq!(both.line(other, 401.0), other);
        }
        // The pack that NVIDIA's cards have beside it counts, and while that is made the pipelines are still to come.
        let mut three = Left::new(&times, "nvidia-32", [15, 14], true);
        let more = said(&three.line(&line(1.0), 1.0)) - 1099.0;
        assert!((80.0..110.0).contains(&more), "{more}");
        assert_eq!(three.line_beside("@progress shaders 10 100 90 10 100 0"), "@progress shaders 10 100 790");
        assert_eq!(three.line_beside("@progress shaders 1 100 0 1 100 0"), "@progress shaders 1 100 0", "not known yet");
        assert_eq!(three.line_beside("@progress shaders 100 100 0 100 100 0"), "@progress shaders 100 100 700");
        assert_eq!(three.line_beside("native: something"), "native: something");
        let mut heard = Vec::new();
        lines_of(&b"one\r\ntwo\n\xff three"[..], |line| {
            heard.push(line.to_owned());
            Ok(())
        });
        assert_eq!(heard, ["one", "two", "\u{fffd} three"]);
    }

    /// The same of a Mac, by what an M4 Max took with nothing in D3DMetal's store: its programs as its log had them, and the pipelines behind in 333 and in 368 s.
    #[test]
    fn a_macs_first_start_says_how_long_it_takes() {
        const MADE: [(f64, f64); 11] = [
            (0.0, 0.0), (46.0, 2646.0), (93.0, 5288.0), (138.0, 7927.0), (178.0, 10_574.0), (223.0, 13_212.0), (265.0, 15_855.0), (311.0, 18_503.0), (355.0, 21_138.0), (401.0, 23_781.0),
            (464.0, 26_422.0),
        ];
        for slower in [1.0, 1.5, 3.0] {
            let mut left = Left::new(&Times::default(), "amd-32-later-mac", [13, 12], false);
            let (made_in, mut off) = (464.0 * slower, 0.0f64);
            for second in 1..made_in as u32 {
                let (now, at) = (f64::from(second), f64::from(second) / slower);
                let two = MADE.windows(2).find(|two| at <= two[1].0).unwrap();
                let done = two[0].1 + (two[1].1 - two[0].1) * (at - two[0].0) / (two[1].0 - two[0].0);
                let line = left.line(&format!("@progress shaders {done:.0} 26422 0 {done:.1} 26422.0 0"), now);
                if second < 10 {
                    continue;
                }
                let wrong = said(&line) / (made_in - now + 350.0 * slower) - 1.0;
                assert!(wrong.abs() < if second < 60 { 0.4 } else { 0.25 }, "{slower} times as slow, {second} s: {wrong:+.2}");
                off += wrong.abs();
            }
            let mean = off / (made_in - 10.0);
            assert!(mean < 0.12, "{slower} times as slow: {mean}");
        }
    }

    /// A PC that was never timed is told how long all of it takes within ten seconds, and from the first minute on right to a quarter of what is left, to an eighth in the
    /// middle. The starts are real ones: the programs, and the pipelines behind them.
    #[test]
    fn a_first_start_says_how_long_it_takes() {
        // (An RTX 5070 Ti beside 28 threads, with the 46 s of the pack beside it.)
        const PC: &[(f64, f64)] = &[(0.0, 0.0), (192.0, 26_422.0)];
        // (And an RTX 4060 beside 16.)
        const SMALL: &[(f64, f64)] = &[(0.0, 0.0), (320.0, 26_422.0)];
        for (kind, threads, run, behind) in
            [("nvidia-32", [27, 26], PC, 46.0 + 583.0), ("nvidia-32", [15, 14], SMALL, 75.0 + 918.0)]
        {
            // As they were, and on PCs that take so many times as long for both steps.
            for slower in [1.0, 0.6, 2.0, 4.0] {
                let mut left = Left::new(&Times::default(), kind, threads, kind.starts_with("nvidia"));
                let (made_in, mut off) = (run.last().unwrap().0 * slower, 0.0f64);
                for second in 1..made_in as u32 {
                    let (now, at) = (f64::from(second), f64::from(second) / slower);
                    let two = run.windows(2).find(|two| at <= two[1].0).unwrap();
                    let done = two[0].1 + (two[1].1 - two[0].1) * (at - two[0].0) / (two[1].0 - two[0].0);
                    let line = left.line(&format!("@progress shaders {done:.0} 26422 0 {done:.1} 26422.0 0"), now);
                    if second < 10 {
                        assert_eq!(said(&line), 0.0, "not known yet: {line}");
                        continue;
                    }
                    let truly = made_in - now + behind * slower;
                    let wrong = said(&line) / truly - 1.0;
                    // (Ten seconds more until the time said, which goes slowly, has come to another.)
                    assert!(wrong.abs() < if second < 60 { 0.4 } else { 0.25 }, "{kind}, {slower} times as slow, {second} s: {wrong:+.2}");
                    off += wrong.abs();
                }
                let mean = off / (made_in - 10.0);
                assert!(mean < 0.12, "{kind}, {slower} times as slow: {mean}");
            }
        }
    }

    /// Behind an update as many pipelines are compiled as there are programs that came out otherwise: all of them, a few, or none. That is seen while they are made.
    #[test]
    fn an_update_says_the_time_of_what_it_changes() {
        let times = |secs: f64| {
            let mut times = Times::default();
            times.note(step::NATIVE_PROGRAMS, 400.0, 26_422.0);
            times.note(step::NATIVE_LIST, secs, step::NATIVE_LIST_PARTS);
            times
        };
        let of = |behind, secs, line: &str| {
            let mut left = Left::new(&times(secs), "amd-64-later", [13, 12], false);
            left.behind = behind;
            said(&left.line(line, 1.0))
        };
        // (So it is behind a version that alters every program. No time at all was said of it.)
        let all = of(Behind::OfTheOthers, 900.0, "@progress shaders 300 26422 0 66.0 26422.0 0");
        assert!((1260.0..1310.0).contains(&all), "{all}");
        // One in twenty is made, and comes out otherwise.
        let some = of(Behind::OfTheOthers, 900.0, "@progress shaders 1000 26422 0 50.0 1321.0 950");
        assert!((58.0..71.0).contains(&some), "{some}");
        // The first few say nothing of the others.
        assert_eq!(of(Behind::OfTheOthers, 900.0, "@progress shaders 100 26422 0 66.0 1321.0 0"), 0.0);
        // A pack that had come to harm: the pipelines are there.
        let again = of(Behind::Nothing, 900.0, "@progress shaders 300 26422 0 66.0 26422.0 0");
        assert!((380.0..410.0).contains(&again), "{again}");
        // The time of a list that was there already, 52 s, is not believed.
        let all = of(Behind::All, 52.0, "@progress shaders 66 26422 0 66.0 26422.0 0");
        assert!(all > 1400.0, "{all}");
    }

    /// The pipelines that are there say nothing for a pack of another card or another version of the game: all of its own are to come, and their time is said.
    #[test]
    fn what_comes_behind_a_pack_goes_by_why_it_is_made() {
        let at = Scratch::new("behind");
        let (ours, others) = (made_for("game", "nvidia-32", PACK_IS, ""), [made_for("game", "nvidia-32-without-rays", PACK_IS, ""), made_for("another", "nvidia-32", PACK_IS, "")]);
        let of = |since| Behind::of(&at.0, &ours, since);
        assert_eq!(of(None), Behind::All, "nothing says what was there");
        std::fs::write(note(&at.0), format!("{ours} 1000")).unwrap();
        assert_eq!([of(None), of(Some(1))], [Behind::Nothing, Behind::OfTheOthers]);
        for other in others {
            std::fs::write(note(&at.0), format!("{other} 1000")).unwrap();
            assert_eq!(of(None), Behind::All, "{other}");
        }
        let macs = made_for("game", "amd-32-later-mac", PACK_IS, "");
        assert_eq!([7, 8].map(|since| Behind::of(&at.0, &macs, Some(since))), [Behind::All, Behind::OfTheOthers], "a Mac compiles them once more");
    }

    /// A turn that died, and another that goes on: what the first had made counts, and the time does not begin anew.
    #[test]
    fn a_second_turn_goes_on_with_the_time() {
        let mut left = Left::new(&Times::default(), "amd-64-later", [13, 12], false);
        let mut at = |s: u32, made: f64, to_make: f64| said(&left.line(&format!("@progress shaders {0:.0} 26422 0 {made} {to_make} 0", 26_422.0 - to_make + made), f64::from(s)));
        let first = (1..=200).map(|s| at(s, 56.0 * f64::from(s), 26_422.0)).last().unwrap();
        let second = (1..=60).map(|s| at(200 + s, 56.0 * f64::from(s), 26_422.0 - 11_200.0)).last().unwrap();
        assert!((first - second - 60.0).abs() < 12.0, "{first}, {second}");
        assert!((left.before - 11_200.0).abs() < 1.0);
    }

    #[test]
    fn a_missing_part_is_named() {
        let at = Scratch::new("parts");
        let here = at.0.join("native");
        std::fs::create_dir_all(at.0.join("D3D12")).unwrap();
        std::fs::create_dir_all(&here).unwrap();
        assert!(parts(&here).is_err_and(|why| why.contains(LIBRARY)));
        std::fs::write(here.join(LIBRARY), b"").unwrap();
        std::fs::write(here.join(MAKER), b"").unwrap();
        assert!(parts(&here).is_err_and(|why| why.contains("D3D12Core.dll")));
        std::fs::write(at.0.join(RUNTIME), b"").unwrap();
        assert!(parts(&here).is_ok_and(|p| p.runtime.is_file()));
    }

    /// The packed forms are made once for a game, a card and a version, and again when they came to harm; what fails leaves nothing behind that counts.
    #[test]
    fn packed_forms_are_made_once() {
        let at = Scratch::new("packed");
        let maker = |name: &str, text: &str| {
            std::fs::write(at.0.join(name), text).unwrap();
            at.0.join(name)
        };
        let (makes, fails) = (maker("makes.cmd", "@echo %3 %6 %7>\"%~2\"\r\n"), maker("fails.cmd", "@exit /b 1\r\n"));
        let there = || std::fs::read_to_string(at.0.join(render::packed::FILE)).ok();
        let make = |by: &Path, made_for| make_beside(&PACKED, by, Path::new("game"), &at.0, ["nvidia-32", made_for], &mut Left::new(&Times::default(), "nvidia-32", [1, 1], true));
        assert!(make(&fails, "game nvidia-32 3 1").is_err() && there().is_none());
        make(&makes, "game nvidia-32 3 1").unwrap();
        assert!(there().is_some_and(|said| said.trim() == "--packed --card nvidia-32"));
        make(&fails, "game nvidia-32 3 1").expect("they are there");
        assert!(make(&fails, "game nvidia-32 4 1").is_err() && make(&fails, "game nvidia-32 3 2").is_err());
        std::fs::write(at.0.join("render.packed.pack.damaged"), b"").unwrap();
        assert!(make(&fails, "game nvidia-32 3 1").is_err());
        make(&makes, "game nvidia-32 3 1").unwrap();
        make(&fails, "game nvidia-32 3 1").expect("and the word is gone");
        // (One that stands still: it would say "late" in the end.)
        let stands = maker("stands.cmd", "@echo @progress shaders 5 10 0\r\n@ping -n 15 127.0.0.1 >nul\r\n@echo late>\"%~2\"\r\n");
        let ended = make_beside(&Beside { still: 3.0, ..PACKED }, &stands, Path::new("game"), &at.0, ["nvidia-32", "game nvidia-32 4 1"], &mut nobody_timed());
        assert!(ended.as_ref().is_err_and(|why| why.contains("0xc0000194")), "{ended:?}");
    }

    /// A new version has made its pack, and its maker ends half way through the packed forms. Those of the version before are still there, with their note:
    /// the renderer opened them beside the new pack, and the player was told that there are none.
    #[test]
    fn packed_forms_of_another_pack_are_not_opened() {
        let at = Scratch::new("half");
        let maker = |name: &str, text: &str| {
            std::fs::write(at.0.join(name), text).unwrap();
            at.0.join(name)
        };
        let (makes, ends) = (maker("makes.cmd", "@echo %3 %6 %7>\"%~2\"\r\n"), maker("ends.cmd", "@echo half>\"%~2\"\r\n@exit /b 1\r\n"));
        let pack = |number| {
            std::fs::write(at.0.join(PACK), b"12345").unwrap();
            std::fs::write(note(&at.0), format!("game nvidia-32 {number} 5")).unwrap();
            render::packed::made_for(&format!("game nvidia-32 {number}"))
        };
        let make = |by: &Path, made_for: &str| make_beside(&PACKED, by, Path::new("game"), &at.0, ["nvidia-32", made_for], &mut nobody_timed());
        let opened = || render::beside::file(&at.0.join(PACK), render::packed::FILE, render::packed::made_for).is_some_and(|file| file.is_ok());
        assert!(!opened(), "there are none");
        make(&makes, &pack("6.1")).unwrap();
        assert!(opened());
        let new = pack("7.1");
        assert!(make(&ends, &new).is_err() && at.0.join(render::packed::FILE).is_file() && !opened());
        make(&makes, &new).unwrap();
        assert!(opened());
    }

    #[test]
    fn a_pack_counts_only_whole_and_for_this_game_and_card() {
        let at = Scratch::new("pack");
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"));
        std::fs::write(at.0.join(PACK), b"12345").unwrap();
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"), "without a note nobody knows what it is for");
        std::fs::write(note(&at.0), "game nvidia-32 1 5").unwrap();
        assert!(pack_is_there(&at.0, "game nvidia-32 1") && !pack_is_there(&at.0, "game amd-64-later 1") && !pack_is_there(&at.0, "game nvidia-32 2"));
        std::fs::write(at.0.join(PACK), b"123").unwrap();
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"), "cut short");
        std::fs::write(at.0.join(PACK), b"12345").unwrap();
        std::fs::write(at.0.join("render.pack.damaged"), b"").unwrap();
        assert!(!pack_is_there(&at.0, "game nvidia-32 1"));
    }

    /// Stands for `make-pack` where a test of [`to_its_end`] runs this program: says how far it is, and dies there, or stands still, or ends.
    #[test]
    fn a_maker_for_the_test_below() {
        let Ok(what) = std::env::var("LEONIDA_TEST_MAKER") else { return };
        let (far, end) = what.split_once(' ').unwrap();
        // (As `make-pack` does: only where it is told that somebody shows it.)
        if is_shown() {
            println!("\n@progress shaders 0 26422 0\n@progress shaders {far} 26422 0");
        }
        match end {
            "dies" => std::process::abort(),
            // (As under Wine: the lines go on. Not for ever: nobody may be there to end it.)
            "stands" => {
                for _ in 0..200 {
                    println!("@progress shaders {far} 26422 0");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            "stands, silent" => std::thread::sleep(Duration::from_secs(20)),
            code => std::process::exit(code.parse().unwrap()),
        }
    }

    /// A line comes every quarter of a second, whether it goes on or not.
    #[test]
    fn it_stands_still_where_its_number_stays_and_the_pc_is_awake() {
        // (Each: so many looks, the seconds between two, and how many programs there are then.)
        let still = |looks: &[(u32, f64, u64)]| {
            let (mut silence, mut now, mut longest) = (Silence::default(), 5000.0, 0.0_f64);
            for &(times, secs, far) in looks {
                for _ in 0..times {
                    now += secs;
                    longest = longest.max(silence.is(far, now));
                }
            }
            longest
        };
        assert_eq!([still(&[(401, 0.25, 5293)]), still(&[(101, 1.0, 5293)])], [100.0; 2], "with lines and without");
        assert_eq!(still(&[(40_000, 0.25, 0)]), 0.0, "the game's files are read");
        assert_eq!(still(&[(201, 0.25, 5293), (241, 0.25, 5294), (201, 0.25, 26_940)]), 60.0, "one more each time");
        assert_eq!(still(&[(21, 1.0, 5293), (1, 30_000.0, 5293), (20, 1.0, 5293)]), 40.0 + Silence::LOOK, "a night asleep");
        assert_eq!(still(&[(21, 1.0, 5293), (1, -30.0, 5293), (20, 1.0, 5293)]), 40.0, "a clock that goes back");
    }

    /// Every other test here gives a time of its own: none of them would see another number.
    #[test]
    fn it_has_ten_minutes_for_one_program() {
        assert_eq!([STILL, PACKED.still], [600.0; 2]);
    }

    /// It died in its heap now and then. What it had made was there, and the player was told that something was wrong.
    #[test]
    fn a_maker_that_died_goes_on_and_one_that_gave_up_does_not() {
        // (Each turn: how far it comes, and how it ends. Then how many turns there are, whether the last one died, and what the player is told of.)
        let cases: [(&[&str], u32, bool, &[u64]); 17] = [
            (&["26422 0"], 1, false, &[0, 26422]),
            (&["5000 dies", "18497 dies", "26422 0"], 3, false, &[0, 5000, 18497, 26422]),
            (&["18497 dies", "18520 dies", "26422 0"], 2, true, &[0, 18497, 18520]),
            (&["18497 dies", "9000 dies", "26422 0"], 2, true, &[0, 18497]),
            (&["5000 dies", "9000 dies", "13000 dies", "26422 0"], 3, true, &[0, 5000, 9000, 13000]),
            (&["5000 1", "26422 0"], 1, false, &[0, 5000]),
            (&["5000 -1073741510", "26422 0"], 1, false, &[0, 5000]),
            // (A heap that is broken, as it was seen under Windows, and an address where nothing is, as on a Mac.)
            (&["5000 -1073740940", "26422 0"], 2, false, &[0, 5000, 26422]),
            (&["5000 -1073741819", "26422 0"], 2, false, &[0, 5000, 26422]),
            // (An instruction that is none, and a breakpoint: so ends what saw a fault of its own.)
            (&["5000 -1073741795", "26422 0"], 2, false, &[0, 5000, 26422]),
            (&["5000 -2147483645", "26422 0"], 2, false, &[0, 5000, 26422]),
            // (A full stack.)
            (&["5000 -1073741571", "26422 0"], 2, false, &[0, 5000, 26422]),
            // (Before the first program is made.)
            (&["0 dies", "0 dies", "26422 0"], 2, true, &[0]),
            // (Its lines go on, or not even those come.)
            (&["5293 stands", "26422 0"], 2, false, &[0, 5293, 26422]),
            (&["5293 stands, silent", "26422 0"], 2, false, &[0, 5293, 26422]),
            (&["5293 stands", "5300 stands", "26422 0"], 2, true, &[0, 5293, 5300]),
            (&["5293 stands", "9000 dies", "26422 0"], 3, false, &[0, 5293, 9000, 26422]),
        ];
        for (turns, wanted, dead, told) in cases {
            let still = if turns.iter().any(|turn| turn.contains("stands")) { 3.0 } else { STILL };
            let (mut next, mut far, mut says) = (turns.iter(), Far::default(), Vec::new());
            let mut tell = |line: &str| {
                if far.tells(line)
                    && let Some(done) = Far::said(line)
                    && says.last() != Some(&done)
                {
                    says.push(done);
                }
                Ok(())
            };
            let turn = || {
                let mut run = Command::new(std::env::current_exe()?);
                run.args(["--exact", "play::tests::a_maker_for_the_test_below", "--nocapture"]).env("LEONIDA_TEST_MAKER", next.next().unwrap()).stderr(Stdio::null());
                // (A start without a launcher: how far it is, is known all the same.)
                run.env_remove(SHOWS);
                one_turn(&mut run, still, &mut tell)
            };
            let (ended, n) = to_its_end(turn).unwrap();
            assert_eq!((n, died(ended), &says[..]), (wanted, dead, told), "{turns:?}: {ended}");
        }
        assert_eq!(["@progress shaders 65 26000 9", "@progress pipelines 65 26000 9", "26000 containers in 400 s: quad 1", ""].map(Far::said), [Some(65), None, None, None]);
    }

    #[test]
    fn a_good_end_that_came_first_counts() {
        let of = |code, stood_still| as_it_ended(ExitStatus::from_raw(code), stood_still).code().map(|code| code as u32);
        assert_eq!([of(0, true), of(1, true), of(1, false), of(0xC000_0374, false)], [Some(0), Some(STOOD_STILL), Some(1), Some(0xC000_0374)]);
    }

    /// Nobody listens any more. It is not left alone for that, whether it comes to its end or not.
    #[test]
    fn a_maker_nobody_hears_is_watched_too() {
        let turn = |what| {
            let mut run = Command::new(std::env::current_exe().unwrap());
            run.args(["--exact", "play::tests::a_maker_for_the_test_below", "--nocapture"]).env("LEONIDA_TEST_MAKER", what).stderr(Stdio::null());
            let (ended, far) = one_turn(&mut run, 3.0, &mut |_| Err(std::io::ErrorKind::BrokenPipe.into())).unwrap();
            (ended.success(), died(ended), far)
        };
        assert_eq!([turn("26422 0"), turn("5293 stands")], [(true, false, 26422), (false, true, 5293)]);
    }

    /// How far it is, is for a launcher's bar. In a window with text, four such lines a second would push everything else out.
    #[test]
    fn a_launcher_alone_is_told_how_far_it_is() {
        let told = |is_shown| {
            let mut to = Vec::new();
            for line in ["26422 containers in 400 s", "@progress shaders 65 26422 9", "0 not made"] {
                hand_on(line, is_shown, &mut to).unwrap();
            }
            String::from_utf8(to).unwrap()
        };
        assert_eq!(told(true), "26422 containers in 400 s\n@progress shaders 65 26422 9\n0 not made\n");
        assert_eq!(told(false), "26422 containers in 400 s\n0 not made\n");
    }

    /// A driver that begins to say that its card has barycentrics, and a player who puts another card in: the word is another, and the pack is made again,
    /// all of it. A card that has none goes on from its maker's usual pack, whatever number that has.
    #[test]
    fn a_card_that_says_something_else_has_its_pack_made_again() {
        let at = Scratch::new("weights");
        std::fs::write(at.0.join(PACK), b"12345").unwrap();
        let cases = [
            ("intel-32-without-barycentrics", "intel-32", None),
            ("intel-32", "nvidia-32-without-barycentrics", None),
            ("intel-32", "intel-32-without-barycentrics-without-rays", None),
            ("intel-32", "intel-32-without-barycentrics", Some(PACK_IS)),
            ("intel-32-without-rays", "intel-32-without-barycentrics-without-rays", Some(PACK_IS)),
            ("nvidia-32", "nvidia-32-without-barycentrics", Some(PACK_IS)),
        ];
        for (made, now, since) in cases {
            std::fs::write(note(&at.0), format!("{} 5", made_for("game", made, PACK_IS, ""))).unwrap();
            assert!(pack_is_there(&at.0, &made_for("game", made, PACK_IS, "")) && !pack_is_there(&at.0, &made_for("game", now, PACK_IS, "")));
            assert_eq!(earlier(&at.0, "game", now, ""), since, "{made}, then {now}");
        }
        // Its player's pack of the version before: of the usual kind, with what its number had for that. Another's game or another switch: none.
        std::fs::write(note(&at.0), "game intel-32 6.2 5").unwrap();
        let now = "intel-32-without-barycentrics";
        assert_eq!([earlier(&at.0, "game", now, ""), earlier(&at.0, "game", now, "-quads"), earlier(&at.0, "another", now, "")], [Some(6), None, None]);
    }

    /// The pack of the version before is gone on from: if it is whole, for this game and card, and has all its number had for the card.
    #[test]
    fn a_new_number_takes_what_the_pack_of_the_one_before_has() {
        const OF_THE_PACK: &str = include_str!("../../../pack/crates/leonida-native-pack/src/lib.rs");
        assert!(OF_THE_PACK.contains(&format!("({PACK_IS}, ")), "`CHANGED` of the pack says which programs number {PACK_IS} changed (`|_| true`: all)");
        let at = Scratch::new("earlier");
        let there = |noted: &str| {
            std::fs::write(at.0.join(PACK), b"12345").unwrap();
            std::fs::write(note(&at.0), format!("{noted} 5")).unwrap();
        };
        let since = |kind: &str, without: &str| earlier(&at.0, "game", kind, without);
        assert_eq!(since("nvidia-32", ""), None, "none is there");
        there(&made_for("game", "nvidia-32", PACK_IS - 1, ""));
        assert_eq!(since("nvidia-32", ""), Some(PACK_IS - 1));
        assert_eq!([since("nvidia-32-without-rays", ""), since("intel-32", ""), since("nvidia-32", "-quads"), earlier(&at.0, "another", "nvidia-32", "")], [None; 4]);
        std::fs::write(at.0.join("render.pack.damaged"), b"").unwrap();
        assert_eq!(since("nvidia-32", ""), None, "it came to harm");
        std::fs::remove_file(at.0.join("render.pack.damaged")).unwrap();
        std::fs::write(at.0.join(PACK), b"1234").unwrap();
        assert_eq!(since("nvidia-32", ""), None, "cut short");
        for later in [PACK_IS, PACK_IS + 1] {
            there(&format!("game nvidia-32 {later}"));
            assert_eq!(since("nvidia-32", ""), None, "{later}");
        }
        // A number 5 these cards had with our program of the fog in it is not the one of today, and neither is it gone on from; a number 4 is.
        there("game amd-64-later 5");
        assert!(!pack_is_there(&at.0, &made_for("game", "amd-64-later", 5, "")) && pack_is_there(&at.0, "game amd-64-later 5"));
        assert_eq!(since("amd-64-later", ""), None);
        there("game amd-64-later 4");
        assert_eq!(since("amd-64-later", ""), Some(4));
        // The number 5 these cards have had since is: only what later numbers changed is made anew.
        there("game amd-64-later 5.1");
        assert_eq!(since("amd-64-later", ""), Some(5));
        // Without what number 3 had for these cards last, more than number 4 is new.
        there("game amd-64-rdna2 3");
        assert_eq!(since("amd-64-rdna2", ""), None);
        there("game amd-64-rdna2 3.1");
        assert_eq!(since("amd-64-rdna2", ""), Some(3));
        // How `make-pack` is told, and that the pack it went on from is the new one's behind it.
        let maker = |name: &str, text: &str| {
            std::fs::write(at.0.join(name), text).unwrap();
            at.0.join(name)
        };
        let (makes, fails) = (maker("makes.cmd", "@echo %1 %3 %4 >\"%~6\"\r\n"), maker("fails.cmd", "@exit /b 1\r\n"));
        let make = |by: &Path| make_pack(by, Path::new("game"), &at.0, ["amd-64-rdna2", "", "game amd-64-rdna2 4"], Some(3), &at.0.join("times"), &mut Left::new(&Times::default(), "amd-64-rdna2", [1, 1], false));
        assert!(make(&fails).is_err());
        assert_eq!(since("amd-64-rdna2", ""), Some(3), "what is there stays until the new one is whole");
        make(&makes).unwrap();
        assert_eq!(std::fs::read_to_string(at.0.join(PACK)).unwrap().trim(), "--before --since 3");
        assert!(pack_is_there(&at.0, "game amd-64-rdna2 4") && !at.0.join("times").exists());
    }

    /// A switch of the converter's makes another pack, for the cards it is for alone; without one everybody's note is what it was.
    #[test]
    fn a_switch_has_the_pack_made_again_for_its_own_cards() {
        let all = |value: &'static str| move |_: &str| Some(value.to_owned());
        let nvidia = "-rows-ends-hits-gradients-changes-endless-bursts-rounds-ahead-behind-fields-outputs-pairs-tables-killed-fractions-cables";
        let other = "-bounds-values-guards-reads-votes-ahead-behind-fields-outputs-pairs-tables-killed-fractions-cables";
        for (kind, off) in [("nvidia-32", nvidia), ("nvidia-32-without-rays", nvidia), ("other-32", other)] {
            assert_eq!((without(kind, all("0")).as_str(), again(6, kind), again(3, kind)), (off, ".1", ""), "{kind}");
        }
        assert_eq!(without("intel-32-without-barycentrics", all("0")), without("intel-32", all("0")), "a card without them is one of Intel's all the same");
        // Another number for the kinds of card whose packs changed alone.
        let cards = ["amd-64-rdna2", "amd-64-later-without-rays", "amd-64-rdna3", "intel-32"];
        assert_eq!([3, 4, 5].map(|number| cards.map(|kind| again(number, kind))), [[".1", ".1", "", ""], [""; 4], ["", ".1", "", ""]]);
        for (cards, name, short) in SPARED {
            let kind = format!("{cards}-32");
            assert_eq!(without(&kind, |asked| (asked == *name).then(|| " 0 ".to_owned())), *short);
            assert!(without(&kind, |_| None).is_empty() && without(&kind, all("1")).is_empty());
            assert!(include_str!("../../../pack/crates/leonida-native-shader/src/lib.rs").contains(&format!("\"{name}\"")), "{name} is no switch of the converter's");
        }
    }

    /// Each mend for NVIDIA's cards, or for every card, that is told from the program stands in the list by which the renderer's shorter programs are asked
    /// for it, for the pack's mends do not reach those.
    #[test]
    fn a_general_mend_is_asked_of_the_shorter_programs_too() {
        macro_rules! general_mends {
            ($(($mend:ident, $since:literal, $cards:literal, $switch:literal, [$($stage:ident),*])),* $(,)?) => { [$(($since, $cards, $switch)),*] };
        }
        let listed: &[(u32, &str, &str)] = &include!("../../../pack/crates/leonida-native-pack/src/general_mends.rs");
        // (The first three go by lists of hashes; no shorter program stands for one of the second's or the third's. The end of a place in the heap of views
        // stands in the text of each shorter program since it was written: all 57 were followed as compiled, with a number far too high. Two compute
        // programs open views without one, by numbers of the renderer's own lists. What is done once on both sides of a branch or for
        // all rounds, how bits are taken, where a vertex is handed on, and how a quad is asked, are no mends: the program gives what it gave.)
        const NOT_ASKED: [&str; 15] = [
            "LEONIDA_NATIVE_SHADER_CABLES",
            "LEONIDA_NATIVE_SHADER_CHANGES_ONCE",
            "LEONIDA_NATIVE_SHADER_ENDLESS_LIGHT",
            "LEONIDA_NATIVE_SHADER_FIELDS_ONCE",
            "LEONIDA_NATIVE_SHADER_FRACTIONS_PLAIN",
            "LEONIDA_NATIVE_SHADER_KILLS_FORGOTTEN",
            "LEONIDA_NATIVE_SHADER_FOG_BURSTS",
            "LEONIDA_NATIVE_SHADER_ONCE_AHEAD",
            "LEONIDA_NATIVE_SHADER_ONCE_BEHIND",
            "LEONIDA_NATIVE_SHADER_ONCE_FOR_ROUNDS",
            "LEONIDA_NATIVE_SHADER_OUTPUTS_ONCE",
            "LEONIDA_NATIVE_SHADER_QUADS_IN_TWO",
            "LEONIDA_NATIVE_SHADER_ROWS_ONCE",
            "LEONIDA_NATIVE_SHADER_VIEW_ENDS",
            "LEONIDA_NATIVE_SHADER_VIEW_ENDS_ALL",
        ];
        for (cards, switch, _) in SPARED.iter().filter(|s| (s.0.is_empty() || s.0.starts_with("nvidia")) && !NOT_ASKED.contains(&s.1)) {
            assert!(listed.iter().any(|l| (l.1, l.2) == (*cards, *switch)), "{switch} is not in `general_mends.rs` of the pack");
        }
        for (since, cards, switch) in listed {
            assert!(*since <= PACK_IS && SPARED.iter().any(|s| (s.0, s.1) == (*cards, *switch)), "{switch}");
        }
        // And a new switch of the converter's is not passed over. (These it had when the first of the shorter programs were written: what those were held against
        // was made with them. The last is off for every card. A mend without a switch of its own is seen by nobody.)
        #[rustfmt::skip]
        const OLDER: [&str; 21] = [
            "LEONIDA_NATIVE_CBUF_DWORD", "LEONIDA_NATIVE_CLASS_CONE", "LEONIDA_NATIVE_EARLY_DEPTH", "LEONIDA_NATIVE_FAST_FP",
            "LEONIDA_NATIVE_GUARDED_SELECTS", "LEONIDA_NATIVE_LICM_CBUF", "LEONIDA_NATIVE_LOOP_ALIKE", "LEONIDA_NATIVE_LOOP_REPORT",
            "LEONIDA_NATIVE_MESH_EDGE_FLAGS", "LEONIDA_NATIVE_MESH_EXACT", "LEONIDA_NATIVE_MOVREL_WATERFALL", "LEONIDA_NATIVE_OPT_MORE",
            "LEONIDA_NATIVE_PAIRED_LANE_READS", "LEONIDA_NATIVE_ROOT_CONSTANTS", "LEONIDA_NATIVE_ROOT_LISTS", "LEONIDA_NATIVE_RR",
            "LEONIDA_NATIVE_SHADER_LOOP_LIMIT", "LEONIDA_NATIVE_SHADER_NONUNIFORM_HELPER", "LEONIDA_NATIVE_SHADER_OPT", "LEONIDA_NATIVE_SMEM_VEC",
            "LEONIDA_NATIVE_SHADER_LEAN_REPEATED_TESTS",
        ];
        let converter = include_str!("../../../pack/crates/leonida-native-shader/src/lib.rs");
        let (_, switches) = converter.split_once("pub const SWITCHES").expect("the converter names its switches");
        let switches: Vec<&str> = switches.split("];").next().unwrap_or_default().split('"').skip(1).step_by(2).collect();
        assert!(OLDER.iter().all(|switch| switches.contains(switch)), "one of these is gone");
        for switch in switches {
            assert!(OLDER.contains(&switch) || SPARED.iter().any(|s| s.1 == switch), "{switch} is new: name it in `SPARED` with the cards it is for");
        }
    }

    /// A pack from when its number, 6, 7 or 8, was in the making is not gone on from, on any card. The finished ones of 6 and 7 are, and one of number 5,
    /// on every card. One of number 8 counts with the last word alone, 8.10: any other is made again whole.
    #[test]
    fn a_pack_from_when_its_number_was_in_the_making_is_made_again() {
        let at = Scratch::new("making");
        std::fs::write(at.0.join(PACK), b"a pack").unwrap();
        let is = |kind: &str, number: &str| {
            std::fs::write(note(&at.0), format!("1.0 {kind} {number} 6")).unwrap();
            (pack_is_there(&at.0, &made_for("1.0", kind, PACK_IS, "")), earlier(&at.0, "1.0", kind, ""))
        };
        for kind in [
            "nvidia-32", "intel-32", "intel-32-without-barycentrics", "other-32", "amd-64-rdna2", "amd-64-rdna2-without-rays", "amd-64-rdna3", "amd-64-later",
        ] {
            assert_eq!([is(kind, "7"), is(kind, "7.1")], [(false, None), (false, Some(7))], "{kind}");
            // (Written out, not asked of [`AGAIN`]: of the marks that fit a card the first counts, and an older one in front would be taken for the latest.)
            assert_eq!(["8", "8.1", "8.2", "8.3", "8.4", "8.5", "8.6", "8.7", "8.9"].map(|number| is(kind, number)), [(false, None); 9], "{kind}");
            assert_eq!(is(kind, "8.10"), (true, None), "{kind}");
        }
        for kind in ["intel-32", "intel-32-without-rays", "intel-32-without-barycentrics"] {
            assert_eq!([is(kind, "6"), is(kind, "6.1"), is(kind, "6.2")], [(false, None), (false, None), (false, Some(6))], "{kind}");
            assert_eq!(is(kind, "5"), (false, Some(5)), "{kind}");
        }
        for kind in ["nvidia-32", "nvidia-32-without-rays", "other-32", "amd-64-rdna2", "amd-64-rdna3", "amd-64-later"] {
            let five = format!("5{}", again(5, kind));
            assert_eq!([is(kind, "6"), is(kind, "6.1"), is(kind, &five)], [(false, None), (false, Some(6)), (false, Some(5))], "{kind}");
        }
    }

    #[test]
    fn what_another_version_began_is_not_gone_on_with() {
        let at = Scratch::new("begun");
        let ours = format!("{}.work", unfinished(""));
        let without_one = format!("{}.work", unfinished("-quads"));
        for folder in ["render.pack.part.work", "render.pack.part1.work", &without_one, &ours, "D3D12"] {
            std::fs::create_dir_all(at.0.join(folder)).unwrap();
            std::fs::write(at.0.join(folder).join("programs-nvidia-32"), b"1").unwrap();
        }
        for file in ["render.pack.part", PACK, "render.pack.from"] {
            std::fs::write(at.0.join(file), b"1").unwrap();
        }
        forget_older_work(&at.0, "");
        let mut left: Vec<String> = std::fs::read_dir(&at.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        let mut kept = ["D3D12".to_owned(), PACK.to_owned(), "render.pack.from".to_owned(), ours];
        kept.sort();
        assert_eq!(left, kept);
    }

    #[test]
    fn two_games_do_not_play_with_the_same_saves() {
        let at = Scratch::new("playing");
        assert!(!somebody_plays(&at.0));
        let playing = at.0.join("playing");
        // As this engine holds it, and as the other one does: that one lets others of its kind in.
        for share in [0, 3] {
            let held = std::fs::File::options().write(true).create(true).truncate(false).share_mode(share).open(&playing).unwrap();
            assert!(somebody_plays(&at.0), "share mode {share}");
            drop(held);
            assert!(!somebody_plays(&at.0), "a file that is only left over");
        }
    }

    #[test]
    fn a_game_that_never_began_leaves_it_to_the_other_engine() {
        let [well, badly] = [0, 1].map(ExitStatus::from_raw);
        assert_eq!(outcome(well, ""), Ok(0));
        assert_eq!(outcome(badly, &format!("INFO {BEGINS}\nERROR the game ends here: the card was lost")), Ok(1));
        assert_eq!(outcome(badly, "ERROR the game cannot start: no card.\n"), Err("no card.".into()));
        assert!(outcome(badly, "").is_err_and(|why| why.contains("before it began")));
    }

    /// What the runtime writes as it ends a program at once is kept; the log's lines and a crash's report are not.
    #[test]
    fn the_last_words_are_those_that_are_nowhere_else() {
        let words = Mutex::new(Vec::new());
        let said = "2026-12-28T10:00:00.000000Z  INFO x: all is well\n\u{1b}[2m2026-12-28T10:00:00.000000Z\u{1b}[0m  INFO x: in colours\n\
                    mandy: unhandled exception 0xc0000005 at a.exe+0x1\n  rax 0x0\n\nconsole        a model\n\
                    title          0, storage C:\\Users\\somebody\\data/storage (1 MB)\nexe            game.exe 1 bytes\nmemory allocation of 1048576 bytes failed\n";
        last_words_of(said.as_bytes(), &words);
        assert_eq!(*words.lock().unwrap(), ["memory allocation of 1048576 bytes failed"]);
        let many: String = (0..9).map(|n| format!("{n}{}\n", "é".repeat(400))).collect();
        last_words_of(many.as_bytes(), &words);
        let words = words.lock().unwrap();
        assert_eq!((words.len(), words[0].chars().count()), (WORDS, LETTERS));
        assert!(words[0].starts_with('5') && words[3].starts_with('8'), "the last ones");
    }

    #[test]
    fn unpacked_textures_are_kept_only_where_there_is_plenty() {
        assert_eq!([0, 40, 44, 60, 500].map(|gib| unpacked(gib * GIB, 0)), [0, 0, 2, 10, 20]);
        assert_eq!([5, 42, 500].map(|gib| unpacked(gib * GIB, 16 * GIB + 1)), [17, 17, 20], "prepared ones are used on a disk that is nearly full");
        assert_eq!([8, 7, 10, 12].map(|gib| short_of_memory(gib * GIB)), [Some(8), Some(7), None, None]);
    }

    #[test]
    fn without_a_list_of_pipelines_the_game_plays_all_the_same() {
        let at = Scratch::new("list");
        let (here, made) = (at.0.join("native"), at.0.join("made"));
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&made).unwrap();
        std::fs::write(made.join("render.pipelines"), b"the one before").unwrap();
        // None there, and one that is none: the list of before stays.
        list(&here, &made);
        std::fs::write(at.0.join("pipeline-recipes.bin"), b"no such list").unwrap();
        list(&here, &made);
        assert_eq!(std::fs::read(made.join("render.pipelines")).unwrap(), b"the one before");
    }

    #[test]
    fn mandys_settings_are_only_read() {
        let at = Scratch::new("settings");
        let text = "resolution = 3840x1080\nmemory_warning = off\n";
        std::fs::write(at.0.join("settings.ini"), text).unwrap();
        settings(&at.0);
        assert_eq!(leonida_native_pc::settings::lacking(&at.0), ["memory_warning = off"]);
        assert_eq!(std::fs::read_to_string(at.0.join("settings.ini")).unwrap(), text);
        assert_eq!(std::fs::read_dir(&at.0).unwrap().count(), 1, "no copy of them is made");
    }
}

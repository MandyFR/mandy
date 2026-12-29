//! NVIDIA DLSS or AMD FSR in place of the title's FidelityFX upscaler
//! (on by default; `LEONIDA_UPSCALER=off` leaves the title as it is).
//!
//! The title calls FidelityFX through four imports of
//! `amd_fidelityfx_loader_xbox.dll`; `apps/leonida` puts [`create_context`],
//! [`destroy_context`], [`query`] and [`dispatch`] in their slots, so the
//! console's FidelityFX code never runs. The descriptions are FidelityFX's
//! public API (`ffx_api.h`, `ffx_upscale.h`): a context is an object of
//! ours, made for DLSS or for FSR ([`crate::fsr`]) as the upscaler taken
//! when the title makes it. On a DLSS context the jitter queries are
//! answered as FSR answers them, and a dispatch is a DLSS evaluation
//! recorded into the title's host list where the dispatch stands; on an
//! FSR context both are AMD's runtime's. The title picks the FidelityFX path
//! only on a Series S; `apps/leonida` detours its pick, after [`prepare`]
//! or [`crate::fsr::prepare`] said one of the two is ready.
//!
//! DittoSR ([`DITTO`]) is a third answer, on the FSR path with its own
//! FidelityFX runtime ([`crate::ffx::Library::Ditto`]). Intel's XeSS
//! ([`XESS`], [`crate::xess`]) is a fourth, only ever by name; where it is not
//! there, or fails, the upscaler there was answers on ([`asked_upscaler`],
//! [`Context::leaves_xess`]).
//!
//! Which upscaler answers (the title's own, DLSS or FSR), and at what part
//! of the output size the title renders for DLSS or FSR, is asked for at any
//! time ([`ask_upscaler`], [`ask_scale`]: the layer's settings) and taken up
//! where the title takes up its own
//! settings: at its start and at its frame reset, which makes the
//! render-size targets, the upscaler and its context again from sizes it
//! asks for anew: every reset
//! destroys the title's FidelityFX context and makes it again (its callback
//! 18, "FidelityFX upscaler (FSR)"), so a change between DLSS and FSR is
//! a context of the other kind. The reset's
//! callback that sets those sizes is detoured ([`resetting`]) and what is
//! asked is taken there, so every size the reset reads is the new one and
//! none read before it is; outside a reset the title is answered as it was
//! at the last. A change asks the title for the reset by the request its
//! own settings raise, on the title's render thread as it begins a frame
//! ([`render_frame_begins`]). The thread matters: the render thread tests
//! the request twice at a frame's end, before and after it lets the update
//! thread go on. A reset found at the first test runs while the update
//! thread waits; one found only at the second runs while the update thread
//! builds the next frame, which is then recorded with pointers the reset
//! freed (the cascade shadows' shader instance, for one). Raised on the
//! render thread at its frame's begin, the request is there at the first test.
//! And only while the title's game ticks ([`raise_reset`], `crate::playing`):
//! a change made before, as it starts or loads, waits for that.
//!
//! NGX is called by function pointer from the driver's core library
//! (`_nvngx.dll`), not linked: nothing of NVIDIA's is part of this program.
//! Its parameter maps are a C++ interface, called through its table of
//! virtual functions, whose layout is checked at start ([`Layout`]).

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use crate::object::This;
use crate::roomfirst::ask::Room;

mod model;

/// The title's upscaler is answered by DLSS or FSR where the host has one
/// (checked when the title loads; with neither, the title keeps its own).
/// `LEONIDA_UPSCALER=off` (or `0`, its number) leaves the title's own, unhooked.
pub fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| wanted_for(std::env::var("LEONIDA_UPSCALER").ok().as_deref()))
}

/// [`wanted`] for the variable's value: every value but `off` or `0`, the
/// settings' off by its text or its number (`leonida_hle::settings`).
fn wanted_for(value: Option<&str>) -> bool {
    value.is_none_or(|v| {
        let v = v.trim();
        !(v.eq_ignore_ascii_case("off") || v == "0")
    })
}

#[cfg(test)]
mod wanted_tests {
    use super::wanted_for;

    #[test]
    fn upscaler_off_by_text_or_number_is_unhooked() {
        assert!(wanted_for(None));
        for off in ["off", " OFF ", "0", " 0 "] {
            assert!(!wanted_for(Some(off)), "{off:?}");
        }
        for on in ["dlss", "fsr", "dittosr", "xess", "1", "2", "3", "4", ""] {
            assert!(wanted_for(Some(on)), "{on:?}");
        }
    }
}

/// The upscalers: the title's own (TAA2), DLSS, FSR, DittoSR, XeSS.
pub const OWN: u32 = 0;
pub const DLSS: u32 = 1;
pub const FSR: u32 = 2;
pub const DITTO: u32 = 3;
pub const XESS: u32 = 4;
/// Asked for: the default ([`ask_upscaler`]).
const DEFAULT: u32 = u32::MAX;

/// What is asked for: the upscaler, and the render size as a part of the
/// output size (an `f32`'s bits).
static ASKED_UPSCALER: AtomicU32 = AtomicU32::new(DEFAULT);
static ASKED_SCALE: AtomicU32 = AtomicU32::new((DEFAULT_SCALE as f32).to_bits());
/// Of the output's sides where nothing else is asked for: quality, as in the native engine.
pub const DEFAULT_SCALE: f64 = 2.0 / 3.0;

/// What the title is answered with: the scale's bits, the upscaler above
/// them ([`UPSCALER_SHIFT`]); nothing until the title first asks.
static TAKEN: AtomicU64 = AtomicU64::new(NOT_TAKEN);
const NOT_TAKEN: u64 = u64::MAX;
const UPSCALER_SHIFT: u32 = 32;

/// Why DLSS and FSR, by their number less one, cannot answer in this run.
static MISSING: [OnceLock<String>; 3] = [const { OnceLock::new() }; 3];

/// The title's request for its frame reset (`g_frame_reset_request`, a
/// byte), as an address; 0 where the reset is not hooked, and what is asked
/// later than the start is then for the next start.
static RESET_REQUEST: AtomicUsize = AtomicUsize::new(0);

/// The title's render thread tells its frames' begins
/// ([`render_frame_begins`]); without them the request is not raised.
static RENDER_THREAD: AtomicBool = AtomicBool::new(false);

/// Why neither DLSS nor FSR answers in this run, where neither can.
static NOT_USED: OnceLock<String> = OnceLock::new();

/// Both sides of the title's render size are multiples of this: it makes
/// targets of a half, a quarter and a sixteenth of the size rounding down
/// and counts the 16-pixel tiles they hold rounding up.
const GRID: i32 = 16;

/// Whether `upscaler` can answer in this run.
fn ready(upscaler: u32) -> bool {
    match upscaler {
        DLSS => NGX.get().is_some(),
        FSR => crate::fsr::ready(crate::ffx::Library::Amd),
        DITTO => crate::fsr::ready(crate::ffx::Library::Ditto),
        XESS => crate::xess::ready(),
        _ => true,
    }
}

fn name(upscaler: u32) -> &'static str {
    match upscaler {
        DLSS => "DLSS",
        FSR => "FSR",
        DITTO => "DittoSR",
        XESS => "XeSS",
        _ => "the title's own",
    }
}

/// The upscaler of what is asked or taken.
fn upscaler_of(taken: u64) -> u32 {
    (taken >> UPSCALER_SHIFT) as u32
}

/// The upscaler asked for, as it can answer: the default is DLSS where it
/// is ready, else FSR where it is, else the title's own, and DLSS asked by
/// name is that too: with the title's own no frame can be generated either.
/// Another asked that is not ready leaves the title's own ([`status`] says
/// why); XeSS leaves the one that answers ([`without_xess`]).
fn asked_upscaler() -> u32 {
    let asked = ASKED_UPSCALER.load(Relaxed);
    if asked == XESS && !ready(XESS) {
        return without_xess(TAKEN.load(Relaxed), ready);
    }
    answering(asked, ready)
}

/// What answers while XeSS, asked for, cannot (its library is still loading,
/// is not there, or failed): what the title was answered with (`taken`), so
/// that nothing is made anew for it, else the default.
fn without_xess(taken: u64, ready: impl Fn(u32) -> bool) -> u32 {
    match upscaler_of(taken) {
        before if taken != NOT_TAKEN && before != XESS && ready(before) => before,
        _ => answering(DEFAULT, ready),
    }
}

/// The rule of [`asked_upscaler`].
fn answering(asked: u32, ready: impl Fn(u32) -> bool) -> u32 {
    match asked {
        DEFAULT | DLSS => [DLSS, FSR].into_iter().find(|&u| ready(u)).unwrap_or(OWN),
        u if ready(u) => u,
        _ => OWN,
    }
}

#[cfg(test)]
mod answering_tests {
    use super::{DEFAULT, DITTO, DLSS, FSR, NOT_TAKEN, OWN, UPSCALER_SHIFT, XESS, answering, without_xess};

    #[test]
    fn dlss_asked_and_not_there_leaves_it_to_fsr() {
        let there = |list: &'static [u32]| move |u: u32| list.contains(&u);
        for asked in [DEFAULT, DLSS] {
            assert_eq!(answering(asked, there(&[DLSS, FSR])), DLSS);
            assert_eq!(answering(asked, there(&[FSR, DITTO])), FSR);
            assert_eq!(answering(asked, there(&[DITTO])), OWN);
        }
        // The others, and the title's own, are what is asked or nothing.
        assert_eq!(answering(FSR, there(&[DLSS])), OWN);
        assert_eq!(answering(DITTO, there(&[DLSS, FSR])), OWN);
        assert_eq!(answering(OWN, there(&[DLSS, FSR])), OWN);
    }

    #[test]
    fn xess_answers_by_name_alone() {
        let all = |_: u32| true;
        assert_eq!(answering(XESS, all), XESS);
        for asked in [DEFAULT, DLSS, FSR, DITTO, OWN] {
            assert_ne!(answering(asked, all), XESS);
        }
        // The card it is made for has none by default either: its own upscaler stays the title's.
        assert_eq!(answering(DEFAULT, |u| u == XESS), OWN);
    }

    #[test]
    fn xess_is_given_no_side_under_a_third_and_the_others_what_they_had() {
        use super::render_side;
        let third = 1.0 / 3.0;
        assert_eq!([render_side(2560, third, false), render_side(2560, third, true)], [848, 864]);
        for output in [1080, 1280, 1440, 1600, 1920, 2160, 2560, 3440, 3840, 5120] {
            for scale in [1.0, 0.77, 2.0 / 3.0, 0.58, 0.5, third, 0.33] {
                let (theirs, ours) = (render_side(output, scale, true), render_side(output, scale, false));
                assert!(theirs * 3 >= output && theirs <= output && theirs % 16 == 0, "{output} {scale}: {theirs}");
                assert!(theirs == ours || scale < 0.34 && theirs == ours + 16, "{output} {scale}: {theirs}, {ours}");
            }
        }
    }

    #[test]
    fn xess_asked_and_not_there_leaves_what_answered_before() {
        let taken = |upscaler: u32| u64::from(upscaler) << UPSCALER_SHIFT | 0x3F00_0000;
        let there = |list: &'static [u32]| move |u: u32| u == OWN || list.contains(&u);
        for before in [DLSS, FSR, DITTO, OWN] {
            assert_eq!(without_xess(taken(before), there(&[DLSS, FSR, DITTO])), before);
        }
        // At the start, or where XeSS itself had the place: the card's default.
        assert_eq!(without_xess(NOT_TAKEN, there(&[DLSS, FSR])), DLSS);
        assert_eq!(without_xess(taken(XESS), there(&[FSR])), FSR);
        assert_eq!(without_xess(taken(XESS), there(&[])), OWN);
    }
}

fn asked_for() -> u64 {
    u64::from(ASKED_SCALE.load(Relaxed)) | u64::from(asked_upscaler()) << UPSCALER_SHIFT
}

/// Leonida: the upscaler that answers when none is asked for ([`DLSS`] where the card has it, else [`FSR`], else
/// [`OWN`]), so that the settings menu names it.
pub fn by_default() -> u32 {
    answering(DEFAULT, ready)
}

/// Asks for an upscaler: [`OWN`], [`DLSS`], [`FSR`], [`DITTO`] or [`XESS`];
/// `None` (or any other number) for the default. From any thread, taken at the
/// title's frame reset (module comment); XeSS once its library is loaded.
pub fn ask_upscaler(which: Option<u32>) {
    let which = which.filter(|w| matches!(*w, OWN | DLSS | FSR | DITTO | XESS)).unwrap_or(DEFAULT);
    ASKED_UPSCALER.store(which, Relaxed);
    if which == XESS {
        crate::xess::asked();
    }
}

/// At the title's start: XeSS made ready where it is asked for, and nothing of
/// Intel's looked for where it is not (none). Ok: the line to print; Err: why
/// it does not answer.
pub fn prepare_xess() -> Option<Result<String, String>> {
    (ASKED_UPSCALER.load(Relaxed) == XESS).then(crate::xess::prepare)
}

/// XeSS has the place and cannot upscale, and none here takes over from it
/// ([`Context::leaves_xess`]): the title's own upscaler is to come, whatever
/// makes other changes wait.
fn lost(taken: u64) -> bool {
    taken != NOT_TAKEN && upscaler_of(taken) == XESS && !ready(XESS)
}

/// `upscaler` ([`DLSS`] or [`FSR`]) cannot answer in this run: why, for
/// [`status`].
pub fn missing(upscaler: u32, why: &str) {
    if let Some(slot) = upscaler.checked_sub(1).and_then(|i| MISSING.get(i as usize)) {
        let _ = slot.set(why.to_owned());
    }
}

/// Why `upscaler` cannot answer in this run, where [`missing`] was told.
pub(crate) fn why_missing(upscaler: u32) -> Option<&'static str> {
    MISSING.get(upscaler.checked_sub(1)? as usize)?.get().map(String::as_str)
}

/// Asks for a render size of `scale` of the output size (to the title's
/// grid: [`render_size`]); from any thread, taken at the title's frame
/// reset.
pub fn ask_scale(scale: f64) {
    ASKED_SCALE.store((scale as f32).to_bits(), Relaxed);
}

/// The title's frame reset is hooked ([`resetting`] is called from it) and
/// its request is the byte at `request`.
pub fn reset_hooked(request: usize) {
    RESET_REQUEST.store(request, Relaxed);
    // Before the title starts: its first samplers come before its first
    // frame reset.
    tell_mip_bias(asked_for());
}

/// Tells the samplers' bias (`crate::mip_bias`) the scale `choice` renders
/// at, or that no upscaler answers.
fn tell_mip_bias(choice: u64) {
    let active = wanted() && NOT_USED.get().is_none() && upscaler_of(choice) != OWN;
    crate::mip_bias::set_scale(active.then(|| f32::from_bits(choice as u32)));
}

/// The begin of the render thread's frames is hooked
/// ([`render_frame_begins`] is called from it).
pub fn render_thread_hooked() {
    RENDER_THREAD.store(true, Relaxed);
}

/// Neither DLSS nor FSR can answer in this run: why, for [`status`].
pub fn not_used(why: &str) {
    let _ = NOT_USED.set(why.to_owned());
}

/// What is asked for is taken while the title runs.
pub fn live() -> bool {
    NOT_USED.get().is_none()
        && RESET_REQUEST.load(Relaxed) != 0
        && RENDER_THREAD.load(Relaxed)
        && !reset_later()
}

/// Whether the title's frame reset can be asked for in play ([`reset_again`]), for what is taken there besides the
/// upscaler's: it is hooked, and a change does not wait for the next start on this card.
pub fn resets_in_play() -> bool {
    RESET_REQUEST.load(Relaxed) != 0 && RENDER_THREAD.load(Relaxed) && !reset_later()
}

/// AMD's PCI vendor id.
const AMD: u32 = 0x1002;

/// Whether a change of upscaler while the title runs waits for the next
/// start on this card (`LEONIDA_UPSCALER_RESET_LATER`): `auto` (unset, the
/// default) on AMD's cards, `1` on every card, `0` on none. On AMD a frame reset
/// in play was followed by a lost device, or kept the old size's memory, in
/// reports of other ports (docs/credits.md). Known once the host device is there;
/// before it, `auto` is no. On any card a change the card has no room for waits
/// ([`no_room`]).
fn reset_later() -> bool {
    static LATER: OnceLock<bool> = OnceLock::new();
    if let Some(&later) = LATER.get() {
        return later;
    }
    let value = std::env::var_os("LEONIDA_UPSCALER_RESET_LATER");
    // Not `crate::xefg::host_vendor`, which would make the host device here.
    let Some(vendor) = crate::host::host_if_initialized().and_then(|h| h.adapter_vendor_id())
    else {
        return reset_later_for(value.as_deref(), None);
    };
    *LATER.get_or_init(|| {
        let later = reset_later_for(value.as_deref(), Some(vendor));
        tracing::info!(
            later,
            vendor = format_args!("{vendor:#06x}"),
            "upscaler: a change while the title runs waits for the next start (LEONIDA_UPSCALER_RESET_LATER)"
        );
        later
    })
}

/// `LEONIDA_UPSCALER_RESET_LATER=0`: a change never waits, room or not.
fn never_later() -> bool {
    static NEVER: OnceLock<bool> = OnceLock::new();
    // (On AMD's cards only that value says no.)
    *NEVER.get_or_init(|| !reset_later_for(std::env::var_os("LEONIDA_UPSCALER_RESET_LATER").as_deref(), Some(AMD)))
}

/// The choice that is not what the title was answered with, as last looked at,
/// and since when it stands.
/// Last: the card has room for it.
static LOOKED: Mutex<Option<(u64, Instant, bool)>> = Mutex::new(None);
/// That choice, where the card has no room for its surfaces ([`no_room`]);
/// [`NOT_TAKEN`]: none.
static NO_ROOM: AtomicU64 = AtomicU64::new(NOT_TAKEN);
/// A choice is taken once it stands this long: the menu passes through the modes
/// between two, and a frame reset for each takes about a second.
const STANDS: Duration = Duration::from_millis(600);

/// Whether the choice `asked` waits for the next start for want of room on the
/// card: looked at once as it is made ([`due`]), so that it does not come by
/// surprise minutes later.
fn no_room(asked: u64) -> bool {
    NO_ROOM.load(Relaxed) == asked
}

/// What waits for the next start for want of room on the card, for the settings
/// menu: `Some(true)` the upscaler picked, `Some(false)` its mode alone.
pub fn waits_for_room() -> Option<bool> {
    waits_in(asked_for(), TAKEN.load(Relaxed), no_room)
}

/// Whether what is asked for is not yet what the title is answered with, and whether it will not be before the next
/// start (`crate::measured`).
pub(crate) fn change_waits() -> (bool, bool) {
    let (asked, taken) = (asked_for(), TAKEN.load(Relaxed));
    let changing = taken != NOT_TAKEN && asked != taken;
    (changing, changing && no_room(asked))
}

/// [`waits_for_room`] for the choice `asked` where the title was answered with `taken`.
fn waits_in(asked: u64, taken: u64, no_room: impl FnOnce(u64) -> bool) -> Option<bool> {
    (taken != NOT_TAKEN && asked != taken && no_room(asked)).then(|| upscaler_of(asked) != upscaler_of(taken))
}

/// Whether the title's frame reset is to be asked for at `now`, for the choice
/// `asked` where the title was answered with `taken`: once the choice stands for
/// [`STANDS`], and never while the card has no room for it. `room` says whether it
/// has, as the choice is made; where it has to be asked for, that is done once the
/// choice stands (`room(true)`), at every frame until it is there or refused.
fn due(asked: u64, taken: u64, now: Instant, mut room: impl FnMut(bool) -> Room) -> bool {
    let mut looked = LOOKED.lock().unwrap_or_else(|e| e.into_inner());
    if asked == taken {
        *looked = None;
        NO_ROOM.store(NOT_TAKEN, Relaxed);
        return false;
    }
    match &mut *looked {
        Some((of, since, there)) if *of == asked => {
            if no_room(asked) || now.saturating_duration_since(*since) < STANDS {
                return false;
            }
            if !*there {
                match room(true) {
                    Room::There => *there = true,
                    Room::Coming => {}
                    Room::No => NO_ROOM.store(asked, Relaxed),
                }
            }
            *there
        }
        _ => {
            let found = room(false);
            *looked = Some((asked, now, found == Room::There));
            NO_ROOM.store(if found == Room::No { asked } else { NOT_TAKEN }, Relaxed);
            false
        }
    }
}

/// Whether the card was found to have room for the choice `asked` ([`due`]).
fn room_is_there(asked: u64) -> bool {
    LOOKED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|(of, _, there)| of == asked && there)
}

/// The share of the output's sides the title renders at with `choice`; none
/// where its own upscaler answers, which picks its own.
fn scale_of(choice: u64) -> Option<f32> {
    (upscaler_of(choice) != OWN).then(|| f32::from_bits(choice as u32))
}

/// [`reset_later`] for the value `value` of the variable on a card of
/// vendor `vendor`.
fn reset_later_for(value: Option<&std::ffi::OsStr>, vendor: Option<u32>) -> bool {
    let said = value
        .map(|v| v.to_string_lossy().trim().to_ascii_lowercase())
        .unwrap_or_default();
    match said.as_str() {
        "1" | "on" | "true" | "yes" => true,
        "0" | "off" | "false" | "no" => false,
        _ => vendor == Some(AMD),
    }
}

/// The most a DLSS feature made in this run took of the card, in bytes.
static FEATURE_COST: AtomicU64 = AtomicU64::new(0);

/// What the upscaler of `to` takes that the one of `from` does not give back: a
/// feature of another kind, 401 MB at 1440p for DLSS's preset K, in proportion to
/// the `output` (`w << 32 | h`), or more where one was measured to (`cost`);
/// for XeSS, what it takes on an RTX 4070 (119 MB at 1440p, 72 at 1080p).
fn feature_needs(from: u64, to: u64, output: u64, cost: u64) -> u64 {
    let pixels = (output >> 32) * (output & 0xffff_ffff);
    match upscaler_of(to) {
        OWN => 0,
        kind if kind == upscaler_of(from) => 0,
        XESS => pixels * 37,
        _ => (pixels * 114).max(cost),
    }
}

/// For the settings menu: how the upscaler stands against what was asked
/// for: which answers (and FSR's version), why one asked is not there, or
/// when what is asked is taken; empty with nothing to say.
pub fn status() -> String {
    if let Some(why) = NOT_USED.get() {
        return leonida_core::i18n::format("status.not_there", &[why]);
    }
    let mut said = Vec::new();
    let asked = ASKED_UPSCALER.load(Relaxed);
    if asked == XESS {
        said.extend(crate::xess::status());
    }
    if matches!(asked, DLSS | FSR | DITTO) && !ready(asked) {
        let why = MISSING[asked as usize - 1]
            .get()
            .map(String::as_str)
            .unwrap_or_else(|| leonida_core::i18n::text("status.not_readied"));
        said.push(leonida_core::i18n::format("status.upscaler_missing", &[&name(asked), &why]));
    }
    match TAKEN.load(Relaxed) {
        taken if taken != NOT_TAKEN && taken != asked_for() => {
            let key = match waits_for_room() {
                Some(_) => "status.upscaler_no_room",
                None if crate::roomfirst::ask::coming(asked_for()) => "status.upscaler_makes_room",
                None if live() => "status.waits_frame_reset",
                None => "status.taken_next_start",
            };
            said.push(leonida_core::i18n::text(key).to_owned());
        }
        taken => match upscaler_of(if taken == NOT_TAKEN { asked_for() } else { taken }) {
            DLSS => said.push(leonida_core::i18n::text("status.dlss_answers").to_owned()),
            DITTO => said.push(match crate::fsr::version(crate::ffx::Library::Ditto) {
                Some(v) => leonida_core::i18n::format("status.ditto_version_answers", &[&v]),
                None => leonida_core::i18n::text("status.ditto_answers").to_owned(),
            }),
            FSR => said.push(match crate::fsr::version(crate::ffx::Library::Amd) {
                Some(v) => leonida_core::i18n::format("status.fsr_version_answers", &[&v]),
                None => leonida_core::i18n::text("status.fsr_answers").to_owned(),
            }),
            XESS => {
                let version = crate::xess::version().unwrap_or("");
                said.push(leonida_core::i18n::format("status.xess_answers", &[&version]));
                // (What is on and waits for DLSS: not silently.)
                if crate::rr::asked() || crate::dlssnr::asked() {
                    said.push(leonida_core::i18n::text("status.xess_not_with").to_owned());
                }
                if crate::xess::driver_is_old() {
                    said.push(leonida_core::i18n::text("status.xess_old_driver").to_owned());
                }
            }
            _ => {}
        },
    }
    said.join(" ")
}

/// What the title is answered with: at its first question what is asked,
/// from then on what its last frame reset took ([`resetting`]).
fn taken() -> u64 {
    let asked = asked_for();
    match TAKEN.compare_exchange(NOT_TAKEN, asked, Relaxed, Relaxed) {
        Ok(_) => {
            SIZES_FOR_XESS.store(upscaler_of(asked) == XESS, Relaxed);
            asked
        }
        Err(taken) => taken,
    }
}

/// The title's render thread begins a frame: while what is asked is not
/// what the title was answered with, its request for the frame reset is
/// raised, here and on this thread so that the frame's end finds it at its
/// first test (module comment), and at every frame until the reset has
/// taken it.
pub fn render_frame_begins() {
    crate::roomfirst::frame_begins();
    crate::rr::raw::frame_begins();
    let taken = TAKEN.load(Relaxed);
    let lost = lost(taken);
    if reset_later() && !lost {
        return;
    }
    let request = RESET_REQUEST.load(Relaxed);
    if request == 0 || taken == NOT_TAKEN {
        return;
    }
    let asked = asked_for();
    // (What was asked of the textures for another choice, or for one taken back.)
    crate::roomfirst::ask::frame((asked != taken).then_some(asked));
    // (Nor is the card's room looked at before: the world is not on it yet.)
    if asked != taken && !crate::playing::may_reset() {
        crate::playing::hold();
        return;
    }
    let room = |asks: bool| {
        if never_later() || lost {
            return Room::There;
        }
        // (The title's own upscaler picks its size: the change that takes most.)
        let (from, to) = (scale_of(taken).unwrap_or(DEFAULT_SCALE), scale_of(asked).unwrap_or(1.0));
        let besides = feature_needs(taken, asked, crate::host::output_size(), FEATURE_COST.load(Relaxed));
        crate::roomfirst::room(crate::roomfirst::Choice { id: asked, from, to, besides }, asks)
    };
    if due(asked, taken, Instant::now(), room) {
        raise_reset();
    }
}

/// Raises the title's request for its frame reset, on its render thread as it begins a frame, if the title can have
/// one now (`crate::playing`). `false`: it cannot, or the reset is not hooked; whoever wants it asks again at the
/// next frame. The one place that writes the request.
pub fn raise_reset() -> bool {
    let request = RESET_REQUEST.load(Relaxed);
    if request == 0 {
        return false;
    }
    if !crate::playing::may_reset() {
        crate::playing::hold();
        return false;
    }
    crate::playing::asked();
    // SAFETY: the title's global in its mapped image, a byte its own
    // code sets to 1 (`frame_reset_request`) and reads on its update
    // and render threads.
    unsafe { (request as *mut u8).write_volatile(1) };
    true
}

/// Asks the title for its frame reset with nothing changed: it makes its
/// render targets again (`crate::roomfirst`). On the render thread as it begins
/// a frame, as the request for a change ([`render_frame_begins`]). `false`: not
/// where the reset is not hooked, nor where a change waits for the next start,
/// nor yet while the title starts or loads ([`raise_reset`]).
pub fn reset_again() -> bool {
    !reset_later() && TAKEN.load(Relaxed) != NOT_TAKEN && raise_reset()
}

/// The upscaler that answers as the title was last told, or as asked
/// before it was told anything (for the settings menu): [`OWN`], [`DLSS`]
/// or [`FSR`].
pub(crate) fn upscaler() -> u32 {
    upscaler_of(match TAKEN.load(Relaxed) {
        NOT_TAKEN => asked_for(),
        taken => taken,
    })
}

/// DLSS or FSR answers as the title was last told, or as asked before it
/// was told anything (for the settings menu).
pub(crate) fn on() -> bool {
    upscaler() != OWN
}

/// The title's frame reset is about to set its output and render size, the
/// first thing it makes again: what is asked is taken from here on.
pub fn resetting() {
    crate::slotfree::frame_reset();
    let mut asked = asked_for();
    // A reset of the title's own while it runs keeps what was taken where a
    // change waits for the next start ([`reset_later`], [`no_room`]) or for room.
    if (reset_later() || no_room(asked) || crate::roomfirst::ask::coming(asked) && !room_is_there(asked))
        && let was = TAKEN.load(Relaxed)
        && was != NOT_TAKEN
        && !lost(was)
    {
        asked = was;
    }
    // (Of an unknown size, as if it grew.)
    let sides = scale_of(TAKEN.load(Relaxed)).zip(scale_of(asked));
    crate::roomfirst::ask::taken(asked, scale_of(asked));
    crate::roomfirst::reset_begins(sides.is_none_or(|(from, to)| to > from));
    tell_mip_bias(asked);
    crate::rr::rebuilt();
    let was = TAKEN.swap(asked, Relaxed);
    SIZES_FOR_XESS.store(upscaler_of(asked) == XESS, Relaxed);
    if upscaler_of(asked) != DLSS {
        // Only DLSS's dispatches let the guides of ray reconstruction go, and none comes now.
        crate::rr::idle();
    }
    crate::rr::raw::resetting();
    if was != asked {
        tracing::info!(
            upscaler = name(upscaler_of(asked)),
            scale = f32::from_bits(asked as u32),
            "upscaler: the settings' choice taken at the title's frame reset"
        );
    }
}

/// Whether the next frame reset is to be answered by DLSS or FSR: what is
/// asked for now, not what the last reset took ([`answers`]), so a live
/// switch counts before it is taken. For the settings that the title's
/// jitter depends on (`leonida_hle::settings`, `taa`).
pub fn external_requested() -> bool {
    wanted() && NOT_USED.get().is_none() && asked_upscaler() != OWN
}

/// DLSS or FSR answers in place of the title's own upscaler (for the
/// detour of its pick): the layer answers the title's FidelityFX path.
pub fn answers() -> bool {
    wanted() && NOT_USED.get().is_none() && upscaler_of(taken()) != OWN
}

/// The render size on the path DLSS or FSR answers for an output of `width` x
/// `height`: each side the scale taken of the output's ([`render_side`]).
pub fn render_size(width: i32, height: i32) -> (i32, i32) {
    let scale = f64::from(f32::from_bits(taken() as u32));
    let xess = SIZES_FOR_XESS.load(Relaxed);
    (render_side(width, scale, xess), render_side(height, scale, xess))
}

/// The sizes the title was last told are for XeSS: they stay so where another
/// upscaler takes over from it with no frame reset.
static SIZES_FOR_XESS: AtomicBool = AtomicBool::new(false);

/// A side of the render size for one of `output`: `scale` of it, to the
/// nearest line of the title's grid ([`GRID`]) that is not past the output's.
/// XeSS (`xess`) takes nothing under a third of the output, which the nearest
/// line can be by a few: the line above, there.
pub fn render_side(output: i32, scale: f64, xess: bool) -> i32 {
    let lines = (f64::from(output) * scale / f64::from(GRID) + 0.5).floor() as i32;
    let least = if xess { (output + 3 * GRID - 1) / (3 * GRID) } else { 1 };
    lines.max(least).min(output / GRID).max(1) * GRID
}

// FidelityFX API constants (`ffx_api.h`, `ffx_upscale.h`).
const FFX_OK: u32 = 0;
const FFX_ERROR: u32 = 1;
const FFX_UNKNOWN_DESCTYPE: u32 = 2;
const FFX_PARAMETER: u32 = 6;
const CREATE_UPSCALE: u64 = 0x0001_0000;
const DISPATCH_UPSCALE: u64 = 0x0001_0001;
const QUERY_PHASE_COUNT: u64 = 0x0001_0004;
const QUERY_JITTER_OFFSET: u64 = 0x0001_0005;
const QUERY_GPU_MEMORY: u64 = 0x0001_0008;
/// `FFX_UPSCALE_ENABLE_*` create flags.
const FFX_HDR: u32 = 1 << 0;
const FFX_DISPLAY_RESOLUTION_MV: u32 = 1 << 1;
const FFX_MV_JITTERED: u32 = 1 << 2;
const FFX_DEPTH_INVERTED: u32 = 1 << 3;
const FFX_AUTO_EXPOSURE: u32 = 1 << 5;

// NGX constants (`nvsdk_ngx_defs.h`).
pub(crate) const NGX_VERSION_API: u32 = 0x15;
const NGX_ENGINE_CUSTOM: i32 = 0;
const NGX_FEATURE_SUPER_SAMPLING: i32 = 1;
/// DLSS Ray Reconstruction (`nvngx_dlssd.dll`, `crate::rr`).
const NGX_FEATURE_RAY_RECONSTRUCTION: i32 = 13;
const DLSS_IS_HDR: i32 = 1 << 0;
const DLSS_MV_LOW_RES: i32 = 1 << 1;
const DLSS_MV_JITTERED: i32 = 1 << 2;
const DLSS_DEPTH_INVERTED: i32 = 1 << 3;
const DLSS_AUTO_EXPOSURE: i32 = 1 << 6;
/// `NVSDK_NGX_DLSS_Hint_Render_Preset_K`: the preset requested by default (a lighter model than M).
const PRESET_DEFAULT: u32 = 11;
/// `.._L` and `.._M`: the models NVIDIA names for Ultra Performance and for Performance.
const PRESET_L: u32 = 12;
const PRESET_M: u32 = 13;

/// `NVSDK_NGX_SUCCEED`.
pub(crate) fn succeeded(result: u32) -> bool {
    result & 0xFFF0_0000 != 0xBAD0_0000
}

/// What NGX's header says of a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResultName {
    /// The header's name for it, without the `NVSDK_NGX_Result_` or
    /// `NVSDK_NGX_Result_FAIL_` before it.
    pub name: &'static str,
    /// The header's comment on it, in short.
    pub meaning: &'static str,
}

/// The name and meaning NGX's header gives a failure (`NVSDK_NGX_Result`).
/// None: a success, or a failure the header has no name for.
///
/// From `include/nvsdk_ngx_defs.h` of NVIDIA/DLSS (commit 9981c63), lines
/// 96 to 178; each arm names the line of its value.
pub(crate) fn result_name(result: u32) -> Option<ResultName> {
    let (name, meaning) = match result {
        // Line 102.
        0xBAD0_0000 => ("Fail", "a failure of no named kind"),
        // Line 106.
        0xBAD0_0001 => (
            "FeatureNotSupported",
            "not supported by this system, card or graphics API",
        ),
        // Line 113.
        0xBAD0_0002 => (
            "PlatformError",
            "an error in the graphics API, the operating system or a library NGX uses, such as NvAPI",
        ),
        // Line 118.
        0xBAD0_0003 => (
            "FeatureAlreadyExists",
            "a feature with the same parameters exists already",
        ),
        // Line 121.
        0xBAD0_0004 => ("FeatureNotFound", "no feature of this handle was found"),
        // Line 125.
        0xBAD0_0005 => (
            "InvalidParameter",
            "a parameter had the wrong value or type, or a required one was missing",
        ),
        // Line 130.
        0xBAD0_0006 => (
            "ScratchBufferTooSmall",
            "a scratch buffer was needed, and none or too small a one was given",
        ),
        // Line 134.
        0xBAD0_0007 => ("NotInitialized", "NGX was not initialised"),
        // Line 138.
        0xBAD0_0008 => (
            "UnsupportedInputFormat",
            "an input buffer has a format that is not supported",
        ),
        // Line 143.
        0xBAD0_0009 => (
            "RWFlagMissing",
            "an output buffer does not allow unordered access",
        ),
        // Line 146.
        0xBAD0_000A => ("MissingInput", "a required input was not given"),
        // Line 150.
        0xBAD0_000B => (
            "UnableToInitializeFeature",
            "the feature could not be initialised: its library is not in a folder NGX was given when it started \
             (by us or by Streamline before us), or the driver does not take it",
        ),
        // Line 154.
        0xBAD0_000C => ("OutOfDate", "a newer driver or feature library is needed"),
        // Line 158.
        0xBAD0_000D => ("OutOfGPUMemory", "not enough GPU memory"),
        // Line 161.
        0xBAD0_000E => (
            "UnsupportedFormat",
            "a buffer has a format that is not supported",
        ),
        // Line 165.
        0xBAD0_000F => (
            "UnableToWriteToAppDataPath",
            "NGX has no permission to write to its data folder",
        ),
        // Line 169.
        0xBAD0_0010 => (
            "UnsupportedParameter",
            "a parameter or its value is not supported by this version",
        ),
        // Line 173.
        0xBAD0_0011 => (
            "Denied",
            "NVIDIA has restricted the feature for this application",
        ),
        // Line 177.
        0xBAD0_0012 => (
            "NotImplemented",
            "not implemented in this version of NGX, the driver or the feature library",
        ),
        _ => return None,
    };
    Some(ResultName { name, meaning })
}

/// A result code as a message shows it: the number, and where the header
/// names it ([`result_name`]) the name and meaning, as in
/// `0xbad00005 (InvalidParameter: a parameter had the wrong value ...)`.
pub(crate) fn result_text(result: u32) -> String {
    match result_name(result) {
        Some(ResultName { name, meaning }) => format!("{result:#x} ({name}: {meaning})"),
        None => format!("{result:#x}"),
    }
}

/// A feature's `FeatureInitResult` capability parameter as a message shows
/// it: a result code ([`result_text`]) NGX gives as a signed integer, or
/// that NGX gave none.
pub(crate) fn init_result_text(init_result: Option<i32>) -> String {
    init_result.map_or("not given".to_owned(), |result| result_text(result as u32))
}

#[cfg(test)]
mod result_tests {
    use super::{init_result_text, result_name, result_text, succeeded};

    /// Every failure of the header's `NVSDK_NGX_Result`, in its order.
    const NAMES: [(u32, &str); 19] = [
        (0xBAD0_0000, "Fail"),
        (0xBAD0_0001, "FeatureNotSupported"),
        (0xBAD0_0002, "PlatformError"),
        (0xBAD0_0003, "FeatureAlreadyExists"),
        (0xBAD0_0004, "FeatureNotFound"),
        (0xBAD0_0005, "InvalidParameter"),
        (0xBAD0_0006, "ScratchBufferTooSmall"),
        (0xBAD0_0007, "NotInitialized"),
        (0xBAD0_0008, "UnsupportedInputFormat"),
        (0xBAD0_0009, "RWFlagMissing"),
        (0xBAD0_000A, "MissingInput"),
        (0xBAD0_000B, "UnableToInitializeFeature"),
        (0xBAD0_000C, "OutOfDate"),
        (0xBAD0_000D, "OutOfGPUMemory"),
        (0xBAD0_000E, "UnsupportedFormat"),
        (0xBAD0_000F, "UnableToWriteToAppDataPath"),
        (0xBAD0_0010, "UnsupportedParameter"),
        (0xBAD0_0011, "Denied"),
        (0xBAD0_0012, "NotImplemented"),
    ];

    #[test]
    fn every_failure_of_the_header_has_its_name() {
        for (at, (result, name)) in NAMES.into_iter().enumerate() {
            assert_eq!(result, 0xBAD0_0000 + at as u32, "{name}");
            assert!(!succeeded(result), "{name}");
            assert_eq!(
                result_name(result).map(|named| named.name),
                Some(name),
                "{result:#x}"
            );
        }
    }

    #[test]
    fn every_name_has_a_meaning_of_its_own() {
        let meanings: std::collections::BTreeSet<&str> = NAMES
            .iter()
            .filter_map(|&(result, _)| result_name(result))
            .map(|named| named.meaning)
            .collect();
        assert_eq!(meanings.len(), NAMES.len(), "{meanings:?}");
        assert!(meanings.iter().all(|meaning| !meaning.is_empty()));
    }

    #[test]
    fn a_result_the_header_names_is_shown_with_its_name_and_meaning() {
        assert_eq!(
            result_text(0xBAD0_0005),
            "0xbad00005 (InvalidParameter: a parameter had the wrong value or type, or a required one was missing)"
        );
        assert_eq!(
            result_text(0xBAD0_0000),
            "0xbad00000 (Fail: a failure of no named kind)"
        );
        assert!(result_text(0xBAD0_0012).starts_with("0xbad00012 (NotImplemented: "));
    }

    #[test]
    fn a_result_the_header_does_not_name_is_shown_as_its_number() {
        // One past the header's last, a success and a number of another library's.
        for (result, shown) in [
            (0xBAD0_0013, "0xbad00013"),
            (1, "0x1"),
            (0x8007_000E, "0x8007000e"),
        ] {
            assert_eq!(result_name(result), None, "{shown}");
            assert_eq!(result_text(result), shown);
        }
    }

    #[test]
    fn a_feature_init_result_is_shown_as_the_result_code_it_is() {
        // 0xBAD0000B as NGX gives it, in a signed integer.
        let shown = init_result_text(Some(0xBAD0_000B_u32 as i32));
        assert!(
            shown.starts_with("0xbad0000b (UnableToInitializeFeature: "),
            "{shown}"
        );
        assert_eq!(init_result_text(Some(1)), "0x1");
        assert_eq!(init_result_text(None), "not given");
    }
}

// The core's exports (`nvsdk_ngx.h`; `__cdecl`, the Win64 convention).
type InitProjectId = unsafe extern "C" fn(
    project: *const u8,
    engine: i32,
    engine_version: *const u8,
    data_path: *const u16,
    device: *mut c_void,
    version: u32,
    info: *const CommonInfo,
) -> u32;
pub(crate) type GetParams = unsafe extern "C" fn(out: *mut *mut Params) -> u32;
pub(crate) type DestroyParams = unsafe extern "C" fn(params: *mut Params) -> u32;
pub(crate) type CreateFeature =
    unsafe extern "C" fn(list: *mut c_void, feature: i32, params: *mut Params, handle: *mut *mut c_void) -> u32;
pub(crate) type EvaluateFeature =
    unsafe extern "C" fn(list: *mut c_void, handle: *const c_void, params: *const Params, progress: *const c_void) -> u32;
pub(crate) type ReleaseFeature = unsafe extern "C" fn(handle: *mut c_void) -> u32;
type LogCallback = unsafe extern "C" fn(message: *const u8, level: u32, feature: i32);

/// `NVSDK_NGX_FeatureCommonInfo`.
#[repr(C)]
struct CommonInfo {
    paths: *const *const u16,
    path_count: u32,
    internal: *mut c_void,
    log: Option<LogCallback>,
    log_level: u32,
    other_sinks_off: bool,
}

/// `NVSDK_NGX_Parameter`: a C++ object, its virtual function table first.
#[repr(C)]
pub(crate) struct Params {
    vtable: *const usize,
}

/// Where each `Set` and `Get` overload of `NVSDK_NGX_Parameter` is in its
/// table. Declared: `Set` for u64, f32, f64, u32, i32, D3D11, D3D12,
/// pointer, the same eight `Get`, then `Reset`. MSVC places the overloads
/// of one name in reverse order of declaration; which layout the core has
/// is found at start ([`probe`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    set_u32: usize,
    set_i32: usize,
    set_f32: usize,
    set_d3d12: usize,
    set_pointer: usize,
    get_u32: usize,
    get_i32: usize,
    get_f32: usize,
    get_u64: usize,
    get_pointer: usize,
    name: &'static str,
}

const LAYOUTS: [Layout; 2] = [
    Layout {
        set_u32: 4,
        set_i32: 3,
        set_f32: 6,
        set_d3d12: 1,
        set_pointer: 0,
        get_u32: 12,
        get_i32: 11,
        get_f32: 14,
        get_u64: 15,
        get_pointer: 8,
        name: "overloads in reverse order",
    },
    Layout {
        set_u32: 3,
        set_i32: 4,
        set_f32: 1,
        set_d3d12: 6,
        set_pointer: 7,
        get_u32: 11,
        get_i32: 12,
        get_f32: 9,
        get_u64: 8,
        get_pointer: 15,
        name: "overloads in declared order",
    },
];

/// A parameter map of NGX's and the layout of its table.
#[derive(Clone, Copy)]
pub(crate) struct Map {
    pub(crate) params: *mut Params,
    pub(crate) layout: Layout,
}

impl Map {
    fn slot(&self, index: usize) -> usize {
        // SAFETY: a live map from the core; its table has 17 entries and
        // every index here is below that.
        unsafe { (*self.params).vtable.add(index).read() }
    }

    pub(crate) fn set_u32(&self, name: &std::ffi::CStr, value: u32) {
        // SAFETY: the table's entry for this overload ([`Layout`]).
        let f: unsafe extern "C" fn(*mut Params, *const u8, u32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_u32)) };
        // SAFETY: a live map and a terminated name.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_i32(&self, name: &std::ffi::CStr, value: i32) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, i32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_i32)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_f32(&self, name: &std::ffi::CStr, value: f32) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, f32) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_f32)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    pub(crate) fn set_resource(&self, name: &std::ffi::CStr, value: *mut c_void) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, *mut c_void) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_d3d12)) };
        // SAFETY: as `set_u32`; NGX holds no reference to the resource.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    /// A pointer the feature reads at its evaluation (a matrix): it must stay
    /// valid until then.
    pub(crate) fn set_pointer(&self, name: &std::ffi::CStr, value: *const c_void) {
        // SAFETY: as `set_u32`.
        let f: unsafe extern "C" fn(*mut Params, *const u8, *const c_void) =
            unsafe { std::mem::transmute(self.slot(self.layout.set_pointer)) };
        // SAFETY: as `set_u32`.
        unsafe { f(self.params, name.as_ptr().cast(), value) };
    }

    /// A `Get` overload into eight bytes (wider than any of the kinds read).
    fn get(&self, index: usize, name: &std::ffi::CStr) -> Option<u64> {
        let mut out = 0u64;
        // SAFETY: the table's entry; every overload takes a pointer to at
        // most eight bytes.
        let f: unsafe extern "C" fn(*const Params, *const u8, *mut u64) -> u32 =
            unsafe { std::mem::transmute(self.slot(index)) };
        // SAFETY: a live map, a terminated name and eight writable bytes.
        let result = unsafe { f(self.params, name.as_ptr().cast(), &mut out) };
        succeeded(result).then_some(out)
    }

    pub(crate) fn get_i32(&self, name: &std::ffi::CStr) -> Option<i32> {
        self.get(self.layout.get_i32, name).map(|v| v as u32 as i32)
    }

    pub(crate) fn get_u32(&self, name: &std::ffi::CStr) -> Option<u32> {
        self.get(self.layout.get_u32, name).map(|v| v as u32)
    }

    fn get_u64(&self, name: &std::ffi::CStr) -> Option<u64> {
        self.get(self.layout.get_u64, name)
    }

    /// A pointer the core put in the map, not null.
    fn get_pointer(&self, name: &std::ffi::CStr) -> Option<usize> {
        self.get(self.layout.get_pointer, name).map(|v| v as usize).filter(|&v| v != 0)
    }
}

/// What the upscaler's features hold on the card by NGX's own count, in bytes,
/// asked when one is made ([`features_bytes`]); 0: none made, or not said.
static FEATURE_BYTES: AtomicU64 = AtomicU64::new(0);

/// For the account (`crate::cardsave::account`): [`FEATURE_BYTES`].
pub(crate) fn card_bytes() -> Option<u64> {
    Some(FEATURE_BYTES.load(Relaxed)).filter(|&bytes| bytes != 0)
}

/// Asks NGX what its features of the kind hold on the card
/// (`NGX_DLSS_GET_STATS` of `nvsdk_ngx_helpers.h`, `NGX_DLSSD_GET_STATS` of the
/// ray reconstruction's: a call the capability map holds, then its answer).
/// Called with [`LOCK`] held.
fn features_bytes(ngx: &Ngx, rr: bool) -> Option<u64> {
    let mut caps = std::ptr::null_mut();
    // SAFETY: the core's export; it writes the map's pointer.
    if !succeeded(unsafe { (ngx.capability)(&mut caps) }) || caps.is_null() {
        return None;
    }
    let map = Map { params: caps, layout: ngx.layout };
    let bytes = map.get_pointer(if rr { c"DLSSDGetStatsCallback" } else { c"DLSSGetStatsCallback" }).and_then(|call| {
        // SAFETY: the core's own function for this map, of that signature.
        let call: unsafe extern "C" fn(*mut Params) -> u32 = unsafe { std::mem::transmute(call) };
        // SAFETY: a live map.
        succeeded(unsafe { call(caps) }).then(|| map.get_u64(c"SizeInBytes")).flatten()
    });
    // SAFETY: a map from `capability`, which the caller destroys.
    unsafe { (ngx.destroy)(caps) };
    bytes
}

/// The core's functions and what init gave.
pub(crate) struct Ngx {
    pub(crate) capability: GetParams,
    pub(crate) allocate: GetParams,
    pub(crate) destroy: DestroyParams,
    pub(crate) create: CreateFeature,
    pub(crate) evaluate: EvaluateFeature,
    pub(crate) release: ReleaseFeature,
    pub(crate) layout: Layout,
    negate_jitter: bool,
    /// Why DLSS Ray Reconstruction cannot run on this card and driver (no
    /// `nvngx_dlssd.dll`, an old driver); `None` where it can.
    rr_missing: Option<String>,
}

// SAFETY: function pointers into the core, and plain values.
unsafe impl Send for Ngx {}
// SAFETY: as above; calls into NGX go under [`LOCK`].
unsafe impl Sync for Ngx {}

static NGX: OnceLock<Ngx> = OnceLock::new();

/// NGX, once [`prepare`] made it ready.
pub(crate) fn ngx() -> Option<&'static Ngx> {
    NGX.get()
}

/// Whether NGX can make DLSS Ray Reconstruction here (`crate::rr`).
pub(crate) fn rr_capable() -> bool {
    NGX.get().is_some_and(|ngx| ngx.rr_missing.is_none())
}

/// Why DLSS Ray Reconstruction cannot run here, once NGX was asked.
pub(crate) fn rr_missing() -> Option<&'static str> {
    match NGX.get() {
        Some(ngx) => ngx.rr_missing.as_deref(),
        None => Some("DLSS is not ready"),
    }
}

/// What NGX's capability map says of ray reconstruction: `None` where it
/// can run, else why not.
fn rr_missing_of(available: Option<i32>, old_driver: Option<i32>, init_result: Option<i32>) -> Option<String> {
    if old_driver.is_some_and(|v| v != 0) {
        Some("the driver is too old for it".to_owned())
    } else if available != Some(1) {
        Some(format!(
            "the card or NGX does not offer it (SuperSamplingDenoising.Available {available:?}, FeatureInitResult {}; \
             is nvngx_dlssd.dll beside nvngx_dlss.dll?)",
            init_result_text(init_result)
        ))
    } else {
        None
    }
}

/// NGX's calls are not thread-safe: every one goes under this.
static LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// A UTF-16 string, terminated.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The folders the registry names for NGX's core, in the order NVIDIA's
/// own loader reads them (`nvsdk_ngx_loader.h`): the driver's keys (a
/// driver installed into the driver store), then the older location, which
/// is the one Wine and Proton set. The loader's first source, a query of
/// the adapter for the same path, is not made.
fn core_folders() -> Vec<String> {
    [
        (r"SYSTEM\CurrentControlSet\Services\nvlddmkm\Parameters\NGXCore", "NGXPath"),
        (r"SYSTEM\CurrentControlSet\Services\nvlddmkm\NGXCore", "NGXPath"),
        (r"SOFTWARE\NVIDIA Corporation\Global\NGXCore", "FullPath"),
    ]
    .into_iter()
    .filter_map(|(key, value)| registry_text(key, value))
    .collect()
}

/// A text value under `HKEY_LOCAL_MACHINE`.
fn registry_text(key: &str, value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key = wide(key);
    let value = wide(value);
    let mut buffer = vec![0u16; 1024];
    let mut bytes = (buffer.len() * 2) as u32;
    // SAFETY: terminated strings and a buffer of `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// Loads NGX's core: from the registry's folders, else by name.
fn load_core() -> Result<(usize, String), String> {
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
    let mut tried = Vec::new();
    let named = core_folders().into_iter().map(|folder| format!(r"{}\_nvngx.dll", folder.trim_end_matches('\\')));
    for path in named.chain(["_nvngx.dll".to_owned(), "nvngx.dll".to_owned()]) {
        let w = wide(&path);
        // SAFETY: a terminated path.
        let module = unsafe { LoadLibraryW(w.as_ptr()) };
        if !module.is_null() {
            return Ok((module as usize, path));
        }
        tried.push(path);
    }
    Err(format!("no NGX core ({})", tried.join(", ")))
}

fn export(module: usize, name: &std::ffi::CStr) -> Result<usize, String> {
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    // SAFETY: a loaded module and a terminated name.
    match unsafe { GetProcAddress(module as _, name.as_ptr().cast()) } {
        Some(f) => Ok(f as usize),
        None => Err(format!("the NGX core has no {}", name.to_string_lossy())),
    }
}

/// The model folder (`LEONIDA_DLSS_PATH`), or `dlss\` beside `leonida.exe` if present:
/// NGX looks for its models there after the program's own folder.
pub(crate) fn model_folder() -> Option<String> {
    folder_of(std::env::var("LEONIDA_DLSS_PATH").ok()).or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("dlss")))
            .filter(|d| d.is_dir())
            .map(|d| d.display().to_string())
    })
}

/// The folder a variable of the value `value` names: none where it is not
/// set, empty or blank.
fn folder_of(value: Option<String>) -> Option<String> {
    value.filter(|folder| !folder.trim().is_empty())
}

#[cfg(test)]
#[test]
fn a_variable_that_is_unset_empty_or_blank_names_no_folder() {
    for value in [None, Some(""), Some("  "), Some("\t")] {
        assert_eq!(folder_of(value.map(str::to_owned)), None, "{value:?}");
    }
    let named = Some(r"C:\Leonida\bin\dlss".to_owned());
    assert_eq!(folder_of(named.clone()), named);
}

/// NGX's own log lines (`LEONIDA_DLSS_LOG=1`).
unsafe extern "C" fn ngx_log(message: *const u8, _level: u32, _feature: i32) {
    if message.is_null() {
        return;
    }
    // SAFETY: NGX passes a terminated string, valid for the call.
    let text = unsafe { std::ffi::CStr::from_ptr(message.cast()) };
    // This callback is registered only when LEONIDA_DLSS_LOG=1. Keep it at INFO
    // so an opt-in NGX capture is available in ordinary release builds too;
    // the release logging cap intentionally filters DEBUG events.
    tracing::info!(
        "NGX: the library says: {}",
        text.to_string_lossy().trim_end()
    );
}

/// Which layout the core's parameter maps have: an integer and a float set
/// and read back on a map of its own. None if neither layout reads them.
fn probe(allocate: GetParams, destroy: DestroyParams) -> Option<Layout> {
    for layout in LAYOUTS {
        let mut params = std::ptr::null_mut();
        // SAFETY: the core's export; it writes the map's pointer.
        if !succeeded(unsafe { allocate(&mut params) }) || params.is_null() {
            return None;
        }
        let map = Map { params, layout };
        map.set_u32(c"leonida.probe.u32", 0x1234_5678);
        map.set_f32(c"leonida.probe.f32", 2.5);
        let whole = map.get_u32(c"leonida.probe.u32") == Some(0x1234_5678)
            && map.get(layout.get_f32, c"leonida.probe.f32").map(|v| v as u32) == Some(2.5f32.to_bits());
        // SAFETY: a map from `allocate`.
        unsafe { destroy(params) };
        if whole {
            return Some(layout);
        }
    }
    None
}

/// What `LEONIDA_DLSS_PRESET` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preset {
    /// One preset at every quality.
    Fixed(u32),
    /// `auto`: by the quality and the card ([`preset_for`]).
    ByMode,
}

impl Preset {
    /// The preset for a perf-quality value ([`perf_quality`]) on this card.
    fn at(self, quality: i32) -> u32 {
        match self {
            Preset::Fixed(preset) => preset,
            Preset::ByMode => preset_for(crate::mfg::arch(), quality),
        }
    }

    fn name(self) -> String {
        match self {
            Preset::Fixed(preset) => preset_name(preset),
            Preset::ByMode => "by quality (auto)".to_owned(),
        }
    }
}

/// NVIDIA's choice by quality: K from DLAA to Balanced, M at Performance, L at Ultra Performance.
/// Only on RTX 40 and 50 cards: M and L compute in a format older cards do not have, and cost them
/// more than the smaller scene gives.
fn preset_for(arch: crate::mfg::Arch, quality: i32) -> u32 {
    use crate::mfg::Arch;
    match (arch, quality) {
        (Arch::Ada | Arch::Blackwell, 0) => PRESET_M,
        (Arch::Ada | Arch::Blackwell, 3) => PRESET_L,
        _ => PRESET_DEFAULT,
    }
}

/// The preset asked (`LEONIDA_DLSS_PRESET`: a letter, the number or `auto`), else K.
/// Read at NGX's start, and as a feature is made after the menu gave it another
/// ([`model`]).
fn preset() -> Preset {
    let value = std::env::var("LEONIDA_DLSS_PRESET").ok();
    asked_preset(value.as_deref()).unwrap_or_else(|v| {
        tracing::warn!(
            "LEONIDA_DLSS_PRESET=\"{v}\" is no preset NGX has (A to O, 0 to 15, or auto): preset K is asked"
        );
        Preset::Fixed(PRESET_DEFAULT)
    })
}

/// `LEONIDA_DLSS_PRESET`'s value as NGX's preset number: `A`..`O` are 1..15,
/// and a number is taken as it is if NGX has it (0, its default, to 15).
/// Unset or blank is K; anything else is the trimmed value, refused.
fn parse_preset(value: Option<&str>) -> Result<u32, &str> {
    let v = value.unwrap_or("").trim();
    if v.is_empty() {
        return Ok(PRESET_DEFAULT);
    }
    match v.parse::<u32>() {
        Ok(n @ 0..=15) => Ok(n),
        Ok(_) => Err(v),
        Err(_) => match v.to_ascii_uppercase().as_bytes() {
            [c @ b'A'..=b'O'] => Ok(u32::from(c - b'A') + 1),
            _ => Err(v),
        },
    }
}

/// [`parse_preset`], or `auto`: by the quality.
fn asked_preset(value: Option<&str>) -> Result<Preset, &str> {
    match value {
        Some(v) if v.trim().eq_ignore_ascii_case("auto") => Ok(Preset::ByMode),
        _ => parse_preset(value).map(Preset::Fixed),
    }
}

/// Whether the preset asked is one of DLSS 4.5's models (L, M; K when unset
/// or refused, as [`preset`] takes it): for the F3 pill's badge, read without
/// [`preset`]'s warning. With `auto`, the last feature's.
pub(crate) fn newer_model() -> bool {
    let made = || last_feature().is_some_and(|made| matches!(made.preset.as_str(), "L" | "M"));
    newer_model_of(std::env::var("LEONIDA_DLSS_PRESET").ok().as_deref(), made)
}

fn newer_model_of(value: Option<&str>, made: impl FnOnce() -> bool) -> bool {
    match asked_preset(value).unwrap_or(Preset::Fixed(PRESET_DEFAULT)) {
        Preset::Fixed(preset) => matches!(preset, PRESET_L | PRESET_M),
        Preset::ByMode => made(),
    }
}

fn preset_name(preset: u32) -> String {
    match preset {
        1..=15 => char::from(b'A' + (preset - 1) as u8).to_string(),
        n => n.to_string(),
    }
}

/// Makes NGX ready on the host device, before the title runs: loads the
/// core, initialises it with a project identifier, asks whether DLSS is
/// there and checks the parameter maps' layout. Ok: the line to print;
/// Err: why DLSS is not used.
pub fn prepare() -> Result<String, String> {
    let _zone = leonida_tracy::zone!("upscaler: prepare");
    let host = crate::host::host().ok_or("no host D3D12 device")?;
    let (module, core) = load_core()?;
    let init = export(module, c"NVSDK_NGX_D3D12_Init_ProjectID")?;
    let get_capability = export(module, c"NVSDK_NGX_D3D12_GetCapabilityParameters")?;
    let allocate = export(module, c"NVSDK_NGX_D3D12_AllocateParameters")?;
    let destroy = export(module, c"NVSDK_NGX_D3D12_DestroyParameters")?;
    let create = export(module, c"NVSDK_NGX_D3D12_CreateFeature")?;
    let evaluate = export(module, c"NVSDK_NGX_D3D12_EvaluateFeature")?;
    let release = export(module, c"NVSDK_NGX_D3D12_ReleaseFeature")?;
    // SAFETY: the core's exports, of these signatures (`nvsdk_ngx.h`).
    let (init, get_capability, allocate, destroy, create, evaluate, release): (
        InitProjectId,
        GetParams,
        GetParams,
        DestroyParams,
        CreateFeature,
        EvaluateFeature,
        ReleaseFeature,
    ) = unsafe {
        (
            std::mem::transmute::<usize, InitProjectId>(init),
            std::mem::transmute::<usize, GetParams>(get_capability),
            std::mem::transmute::<usize, GetParams>(allocate),
            std::mem::transmute::<usize, DestroyParams>(destroy),
            std::mem::transmute::<usize, CreateFeature>(create),
            std::mem::transmute::<usize, EvaluateFeature>(evaluate),
            std::mem::transmute::<usize, ReleaseFeature>(release),
        )
    };
    // The model's folder, searched after the program's own (or `dlss\` beside `leonida.exe`).
    let model = model_folder();
    let neural = crate::dlssnr::folder();
    // Frame Warp's DLL, where `LEONIDA_LATEWARP_DIR` names a folder of its own.
    let latewarp = crate::framewarp::folder();
    // Kept for the run: NGX may look in the folders after init returns.
    let paths: &'static [*const u16] = Box::leak(
        model
            .as_deref()
            .into_iter()
            .chain(neural.as_deref())
            .chain(latewarp.as_deref())
            .map(|p| Box::leak(wide(p).into_boxed_slice()).as_ptr())
            .collect(),
    );
    let log = std::env::var_os("LEONIDA_DLSS_LOG").is_some_and(|v| v == "1");
    let info: &'static CommonInfo = Box::leak(Box::new(CommonInfo {
        paths: if paths.is_empty() { std::ptr::null() } else { paths.as_ptr() },
        path_count: paths.len() as u32,
        internal: std::ptr::null_mut(),
        log: log.then_some(ngx_log as LogCallback),
        log_level: u32::from(log),
        other_sinks_off: false,
    }));
    // NGX writes its own files (logs) under this folder.
    let data = wide(&std::env::temp_dir().to_string_lossy());
    // A project identifier of ours (GUID form), engine "custom".
    const PROJECT: &std::ffi::CStr = c"6e0c1f52-5b0a-4c1e-9d63-2f1a7c9b4d10";
    // SAFETY: the export, with terminated strings, the live host device and
    // an information block that outlives the call.
    let result = unsafe {
        init(
            PROJECT.as_ptr().cast(),
            NGX_ENGINE_CUSTOM,
            c"1.0".as_ptr().cast(),
            data.as_ptr(),
            host.device.as_raw(),
            NGX_VERSION_API,
            info,
        )
    };
    if !succeeded(result) {
        return Err(format!(
            "NGX init refused ({}; core {core})",
            result_text(result)
        ));
    }
    let layout = probe(allocate, destroy).ok_or("NGX's parameter maps have neither known layout")?;
    let mut caps = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { get_capability(&mut caps) };
    if !succeeded(result) || caps.is_null() {
        return Err(format!(
            "NGX gave no capability parameters ({})",
            result_text(result)
        ));
    }
    let map = Map { params: caps, layout };
    let available = map.get_i32(c"SuperSampling.Available");
    let old_driver = map.get_i32(c"SuperSampling.NeedsUpdatedDriver");
    let init_result = map.get_i32(c"SuperSampling.FeatureInitResult");
    let rr_missing = rr_missing_of(
        map.get_i32(c"SuperSamplingDenoising.Available"),
        map.get_i32(c"SuperSamplingDenoising.NeedsUpdatedDriver"),
        map.get_i32(c"SuperSamplingDenoising.FeatureInitResult"),
    );
    // SAFETY: a map from `get_capability`, which the caller destroys.
    unsafe { destroy(caps) };
    if old_driver.is_some_and(|v| v != 0) {
        return Err("DLSS needs a newer driver".to_owned());
    }
    if available != Some(1) {
        return Err(format!(
            "DLSS is not available (SuperSampling.Available {available:?}, FeatureInitResult {}; \
             model folder {})",
            init_result_text(init_result),
            model.as_deref().unwrap_or("none: LEONIDA_DLSS_PATH unset")
        ));
    }
    let preset = preset();
    let negate_jitter = parse_negate_jitter(std::env::var("LEONIDA_DLSS_JITTER").ok().as_deref());
    let _ = NGX.set(Ngx {
        capability: get_capability,
        allocate,
        destroy,
        create,
        evaluate,
        release,
        layout,
        negate_jitter,
        rr_missing: rr_missing.clone(),
    });
    // Said at the start, with the other DLSS lines.
    reactive_wanted();
    crate::firefly::settings();
    crate::firefly::temporal::settings();
    if crate::rr::asked() {
        match &rr_missing {
            None => tracing::info!("DLSS Ray Reconstruction: available (LEONIDA_DLSS_RR / dlss_rr asks for it)"),
            Some(why) => tracing::warn!("DLSS Ray Reconstruction asked for but not available, DLSS Super Resolution runs: {why}"),
        }
    }
    Ok(format!(
        "NGX core {core}, model folder {}, preset {}, parameter maps with {}{}",
        model.as_deref().unwrap_or("none (the program's own)"),
        preset.name(),
        layout.name,
        if negate_jitter { ", jitter negated (LEONIDA_DLSS_JITTER=negate)" } else { "" }
    ))
}

/// `LEONIDA_DLSS_JITTER=negate`, as [`leonida_core::switch::word`] reads it.
fn parse_negate_jitter(value: Option<&str>) -> bool {
    let value = value.map(std::ffi::OsStr::new);
    leonida_core::switch::word_in("LEONIDA_DLSS_JITTER", value, &["negate"]).is_some()
}

/// The title's mode pick went through the detour: `picked` is what the
/// title's function gave, `answered` what the title is told.
pub fn mode_picked(picked: u32, answered: u32) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if picked != answered && !SAID.swap(true, Relaxed) {
        tracing::debug!(picked, answered, "upscaler: the title's mode pick answered with FidelityFX in place of its own, run by DLSS or FSR");
    }
    FORCED.fetch_add(u64::from(picked != answered), Relaxed);
}

/// A DLSS feature and the parameter map it is evaluated with. Released
/// when the last share goes: the context's, and each host list's that
/// evaluated it ([`crate::host::HostList::hold`]), let go once it has run.
struct Feature {
    handle: usize,
    params: usize,
    history: History,
    /// Render and output size it was made for.
    render: [u32; 2],
    output: [u32; 2],
    /// Its perf-quality value ([`perf_quality`]) and the model it was made with
    /// ([`model`]).
    quality: i32,
    model: u32,
    /// Made to find the exposure itself (the context's flag, or a dispatch
    /// without an exposure texture).
    auto_exposure: bool,
    /// Ray reconstruction's camera, read by NGX at the evaluation: kept
    /// here so the pointers passed stay valid.
    camera: Mutex<[[[f32; 4]; 4]; 2]>,
    /// The title's camera at the last dispatch it was evaluated for, and
    /// that dispatch: what the motion of the reflections goes on from
    /// ([`crate::rr::motion`]).
    seen: Mutex<Option<(u64, crate::dlssfg::View)>>,
}

/// Only the dispatch following a successful evaluation can reproject from
/// this feature's history. The title's motion vectors span one frame.
/// A history older than this is not reprojected from either: the title
/// stopped upscaling meanwhile (a full-screen menu, a pause, a load), and its
/// next frame's motion vectors do not span the time since.
const HISTORY_GAP_MS: u64 = 1000;

#[derive(Default)]
struct History {
    /// Context dispatches start at one. Zero means the feature has no history.
    next_dispatch: AtomicU64,
    /// When the last successful evaluation ran ([`now_ms`]).
    evaluated_ms: AtomicU64,
}

/// Milliseconds since the first call: the clock [`History`] compares.
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

impl History {
    /// Called under the NGX lock, together with the evaluation.
    fn needs_reset(&self, dispatch: u64, title_reset: bool, now: u64) -> bool {
        title_reset || self.next_dispatch.load(Relaxed) != dispatch || self.stale(now)
    }

    /// Whether the history is there but older than [`HISTORY_GAP_MS`].
    fn stale(&self, now: u64) -> bool {
        self.next_dispatch.load(Relaxed) != 0 && now.saturating_sub(self.evaluated_ms.load(Relaxed)) > HISTORY_GAP_MS
    }

    /// Whether the feature has a history that `dispatch` does not follow:
    /// one or more dispatches since its last evaluation never reached NGX.
    fn skipped(&self, dispatch: u64) -> bool {
        let next = self.next_dispatch.load(Relaxed);
        next != 0 && next != dispatch
    }

    fn evaluated(&self, dispatch: u64, result: u32, now: u64) {
        self.next_dispatch.store(if succeeded(result) { dispatch.wrapping_add(1) } else { 0 }, Relaxed);
        self.evaluated_ms.store(now, Relaxed);
    }
}

impl Drop for Feature {
    fn drop(&mut self) {
        let Some(ngx) = NGX.get() else { return };
        let _held = lock();
        // SAFETY: a handle and a map from the core, used by nothing that is
        // still to run (every list that evaluated it held a share).
        unsafe {
            let result = (ngx.release)(self.handle as *mut c_void);
            if !succeeded(result) {
                tracing::warn!(result = %result_text(result), "DLSS: a feature could not be released");
            }
            (ngx.destroy)(self.params as *mut Params);
        }
        RELEASED.fetch_add(1, Relaxed);
    }
}

/// A feature just made on `list`, which holds a share of it from here: its creation is commands of
/// the list's, that run whether or not the frame evaluates it (the guides' decode may fail in
/// between).
fn made_on<T: Send + Sync + 'static>(list: &crate::host::HostList, made: Option<T>) -> Option<Arc<T>> {
    let made = Arc::new(made?);
    list.hold(Box::new(made.clone()));
    Some(made)
}

/// The features that may be alive when another is made: the one it replaces,
/// which the lists still to run hold.
const FEATURES_ALIVE: u64 = 1;

/// `LEONIDA_DLSS_REMAKE_WAIT_MS`: the longest a new feature waits for the
/// ones before it to go ([`one_more_waits`]); 0 makes it at once. Read once.
fn remake_wait_ms() -> u64 {
    static MS: OnceLock<u64> = OnceLock::new();
    *MS.get_or_init(|| {
        std::env::var("LEONIDA_DLSS_REMAKE_WAIT_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3000)
    })
}

/// Whether a feature that is needed is made later, with `alive` of them not
/// released and `waited` milliseconds since the first dispatch that needed
/// it. A feature takes hundreds of megabytes of the card's memory and goes
/// with the last list that holds it: with the upscaler's mode changed again
/// before that, each change left one more beside the others, and a card of
/// 8 GB was taken past its budget, from which Windows is slow to bring the
/// rest back. One is replaced as before (two alive for a few frames); a
/// third waits until the first of them has gone, for `most` at the longest,
/// as a list that never runs would hold one for good.
///
/// The defect and the idea are from a GPL-3.0-or-later port (docs/credits.md).
fn one_more_waits(alive: u64, waited: u64, most: u64) -> bool {
    alive > FEATURES_ALIVE && waited < most
}

/// Since when a feature waits to be made ([`now_ms`] and one; 0: none does).
static REMAKE_SINCE: AtomicU64 = AtomicU64::new(0);

/// [`one_more_waits`], now.
fn remake_waits() -> bool {
    // (Read in this order, a release between the two only counts one more.)
    let released = RELEASED.load(Relaxed);
    let alive = CREATED.load(Relaxed).saturating_sub(released);
    let now = now_ms() + 1;
    let since = match REMAKE_SINCE.compare_exchange(0, now, Relaxed, Relaxed) {
        Ok(_) => now,
        Err(since) => since,
    };
    // Ray reconstruction's own feature stands beside Super Resolution's.
    let beside = u64::from(crate::rr::wanted());
    let waits = one_more_waits(alive.saturating_sub(beside), now.saturating_sub(since), remake_wait_ms());
    if waits && since == now {
        tracing::info!(alive, "DLSS: a new feature waits for the ones before it to go (LEONIDA_DLSS_REMAKE_WAIT_MS)");
    }
    if !waits {
        REMAKE_SINCE.store(0, Relaxed);
    }
    waits
}

/// A context the title made.
struct Context {
    flags: u32,
    max_render: [u32; 2],
    max_upscale: [u32; 2],
    feature: Mutex<Option<Arc<Feature>>>,
    /// DLSS Ray Reconstruction's feature (`crate::rr`), beside Super
    /// Resolution's: a frame without guides goes to the other.
    rr_feature: Mutex<Option<Arc<Feature>>>,
    /// Includes dispatches for which the title's list or inputs were unavailable.
    dispatches: AtomicU64,
    /// What the last feature that could not be made was asked for (render
    /// and output size, auto exposure, model): not tried again as long as the
    /// title and the menu ask the same.
    refused: Mutex<Option<([u32; 2], [u32; 2], bool, u32)>>,
    /// The feature let go for another model of the menu's, until no list holds it.
    outgoing: model::Outgoing,
    /// The last picture ray reconstruction made ([`RrPicture`]).
    last_rr: Mutex<Option<RrPicture>>,
    /// Made for FSR: the runtime's side ([`crate::fsr`]); none, for DLSS.
    /// Made late where FSR takes over from XeSS.
    fsr: OnceLock<crate::fsr::Context>,
    /// Made for XeSS ([`crate::xess`]): it answers until it fails
    /// ([`Context::leaves_xess`]).
    xess: Option<crate::xess::Context>,
}

impl Context {
    /// The XeSS side, while it answers.
    fn xess(&self) -> Option<&crate::xess::Context> {
        self.xess.as_ref().filter(|_| ready(XESS))
    }

    /// XeSS failed (`why`), as this context was dispatched: the upscaler the
    /// card has by default takes over from this frame on, at the same sizes,
    /// so with no frame reset. With none, the title's own is asked for
    /// ([`lost`]) and the output keeps what it had until then.
    fn leaves_xess(&self, xess: &crate::xess::Context, why: &str) {
        crate::xess::give_up(why);
        xess.leave();
        let to = takes_over(ready);
        if to == FSR {
            let (fsr, _) = crate::fsr::create(crate::ffx::Library::Amd, &xess.title);
            let _ = self.fsr.set(fsr);
        }
        now_answers(to);
    }
}

/// The upscaler that takes over from XeSS in a context the title keeps.
fn takes_over(ready: impl Fn(u32) -> bool) -> u32 {
    answering(DEFAULT, ready)
}

/// The title's context is answered by `upscaler` now, at the scale the title
/// was told: nothing of what was taken waits for a frame reset. (Its own is not
/// one a context has: that takes the reset.)
fn now_answers(upscaler: u32) {
    let taken = TAKEN.load(Relaxed);
    if upscaler != OWN && taken != NOT_TAKEN {
        let now = u64::from(upscaler) << UPSCALER_SHIFT | u64::from(taken as u32);
        let _ = TAKEN.compare_exchange(taken, now, Relaxed, Relaxed);
        tracing::info!(upscaler = name(upscaler), "upscaler: takes over from XeSS");
    }
}

/// Since the start: features made and released, the detour's answers that
/// were not the title's.
static CREATED: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);
static FORCED: AtomicU64 = AtomicU64::new(0);
/// Since the last report: evaluations, failed evaluations or creations,
/// resets asked, dispatches with nothing recorded (no host list or
/// resource), dispatches without an exposure texture, queries by type
/// (phase count, jitter, memory, other), and descriptions not known.
static EVALUATED: AtomicU64 = AtomicU64::new(0);
static FAILED: AtomicU64 = AtomicU64::new(0);
static RESETS: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static NO_EXPOSURE: AtomicU64 = AtomicU64::new(0);
static QUERIES: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
/// The last dispatch's render and output size.
static SIZES: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];

/// The render size of the upscaler's latest dispatch (none before the first).
pub(crate) fn last_render_size() -> Option<[u32; 2]> {
    let [w, h] = [SIZES[0].load(Relaxed), SIZES[1].load(Relaxed)];
    (w != 0 && h != 0).then_some([w, h])
}
/// The jitter passed since the last report: x and y, least and most.
static JITTER: Mutex<Option<[f32; 4]>> = Mutex::new(None);
/// Diagnostics: the pre-exposure passed since the last report, least and
/// most, and how many were not finite.
#[cfg(feature = "diagnostics")]
static PRE_EXPOSURE: Mutex<Option<([f32; 2], u64)>> = Mutex::new(None);

/// Diagnostics: what a dispatch asks, as far as it stays the same from
/// frame to frame: the five resources (colour, depth, motion vectors,
/// exposure, output), the render and output sizes, a reset, and whether
/// the pre-exposure and the frame's time are finite and above 0.
#[cfg(feature = "diagnostics")]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Asked {
    resources: [usize; 5],
    sizes: [u32; 4],
    reset: bool,
    sound: [bool; 2],
}

/// Diagnostics: a line at each dispatch that asks something other than the
/// one before it ([`Asked`]), the first 200: the log then has the frame at
/// which the title changed a resource, asked a reset or passed a value no
/// evaluation can use (a picture that goes black and stays so after a
/// change of scene is one of these, or is not the upscaler's).
#[cfg(feature = "diagnostics")]
fn asked(now: Asked, pre_exposure: f32, frame_ms: f32) {
    static LAST: Mutex<Option<Asked>> = Mutex::new(None);
    static SAID: AtomicU64 = AtomicU64::new(0);
    {
        let mut p = PRE_EXPOSURE.lock().unwrap_or_else(|e| e.into_inner());
        let p = p.get_or_insert(([f32::MAX, f32::MIN], 0));
        if pre_exposure.is_finite() {
            p.0 = [p.0[0].min(pre_exposure), p.0[1].max(pre_exposure)];
        } else {
            p.1 += 1;
        }
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last == Some(now) {
        return;
    }
    let first = last.is_none();
    *last = Some(now);
    drop(last);
    if first || SAID.fetch_add(1, Relaxed) >= 200 {
        return;
    }
    let [colour, depth, vectors, exposure, output] = now.resources;
    tracing::debug!(
        frame = crate::frame::current(),
        colour = format_args!("{colour:#x}"),
        depth = format_args!("{depth:#x}"),
        motion_vectors = format_args!("{vectors:#x}"),
        exposure = format_args!("{exposure:#x}"),
        output = format_args!("{output:#x}"),
        render = format_args!("{}x{}", now.sizes[0], now.sizes[1]),
        upscale = format_args!("{}x{}", now.sizes[2], now.sizes[3]),
        reset = now.reset,
        pre_exposure,
        frame_ms,
        "upscaler: a dispatch asks other than the one before it"
    );
}

fn header_type(desc: *const u8) -> u64 {
    // SAFETY: the title passes a description, its type first.
    unsafe { desc.cast::<u64>().read_unaligned() }
}

fn read<T: Copy>(desc: *const u8, offset: usize) -> T {
    // SAFETY: a field of the description the title passed, by the layout
    // of `ffx_upscale.h`.
    unsafe { desc.add(offset).cast::<T>().read_unaligned() }
}

/// `ffxCreateContext(context, description, allocator)`: a context for the
/// upscaler taken ([`upscaler_of`]), fixed for its life; with the title's
/// own taken (the title took the FidelityFX path itself), for the default.
/// A context is written whatever the runtime answered: the title does not
/// test the result (`gctx_ffx_fsr_create_context_q`).
pub extern "system" fn create_context(context: *mut *mut c_void, desc: *const u8, _alloc: *const c_void) -> u32 {
    let _zone = leonida_tracy::zone!("upscaler: create context");
    if context.is_null() || desc.is_null() {
        return FFX_PARAMETER;
    }
    if header_type(desc) != CREATE_UPSCALE {
        once_unknown("create", header_type(desc));
        return FFX_UNKNOWN_DESCTYPE;
    }
    let upscaler = match upscaler_of(taken()) {
        OWN => [DLSS, FSR, DITTO].into_iter().find(|&u| ready(u)).unwrap_or(DLSS),
        u => u,
    };
    let title = crate::fsr::describe(desc);
    let (upscaler, xess) = match upscaler {
        XESS => match crate::xess::create(&title) {
            Ok(xess) => (XESS, Some(xess)),
            Err(why) => {
                crate::xess::give_up(&why);
                // (Its own last: with it, what the title has of this context is DLSS's, which records nothing.)
                let to = takes_over(ready);
                now_answers(to);
                (to, None)
            }
        },
        u => (u, None),
    };
    let (fsr, code) = match upscaler {
        FSR | DITTO => {
            let library = if upscaler == DITTO { crate::ffx::Library::Ditto } else { crate::ffx::Library::Amd };
            let (fsr, code) = crate::fsr::create(library, &title);
            (OnceLock::from(fsr), code)
        }
        _ => (OnceLock::new(), FFX_OK),
    };
    let ctx = Context {
        flags: read(desc, 0x10),
        max_render: [read(desc, 0x14), read(desc, 0x18)],
        max_upscale: [read(desc, 0x1C), read(desc, 0x20)],
        feature: Mutex::new(None),
        rr_feature: Mutex::new(None),
        dispatches: AtomicU64::new(0),
        refused: Mutex::new(None),
        outgoing: model::Outgoing::default(),
        last_rr: Mutex::new(None),
        fsr,
        xess,
    };
    crate::indirect::upscaler_made(ctx.max_render, ctx.max_upscale);
    crate::rr::gbuffer::try_again();
    crate::upscaler_clean::prepare();
    tracing::info!(
        upscaler = name(upscaler),
        flags = format_args!("{:#x}", ctx.flags),
        hdr = ctx.flags & FFX_HDR != 0,
        depth_inverted = ctx.flags & FFX_DEPTH_INVERTED != 0,
        auto_exposure = ctx.flags & FFX_AUTO_EXPOSURE != 0,
        max_render = format_args!("{}x{}", ctx.max_render[0], ctx.max_render[1]),
        max_upscale = format_args!("{}x{}", ctx.max_upscale[0], ctx.max_upscale[1]),
        "upscaler: the title made its FidelityFX context"
    );
    // SAFETY: the title's slot for the context.
    unsafe { context.write(Box::into_raw(Box::new(ctx)).cast()) };
    code
}

/// `ffxDestroyContext(context, allocator)`.
pub extern "system" fn destroy_context(context: *mut *mut c_void, _alloc: *const c_void) -> u32 {
    if context.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let ctx = unsafe { context.read() };
    if ctx.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: made by `create_context`; the title destroys it once.
    let ctx = unsafe { Box::from_raw(ctx.cast::<Context>()) };
    crate::indirect::upscaler_gone(ctx.max_render);
    drop(ctx);
    crate::upscaler_clean::release();
    // SAFETY: the title's slot.
    unsafe { context.write(std::ptr::null_mut()) };
    tracing::debug!("upscaler: the title destroyed its FidelityFX context");
    FFX_OK
}

/// FSR's Halton number (`ffx_fsr3upscaler.cpp` `halton`).
fn halton(index: i32, base: i32) -> f32 {
    let (mut f, mut result) = (1.0f32, 0.0f32);
    let mut current = index;
    while current > 0 {
        f /= base as f32;
        result += f * (current % base) as f32;
        current = (current as f32 / base as f32).floor() as i32;
    }
    result
}

/// `ffxQuery(context, description)`: on an FSR context the runtime's
/// answer ([`crate::fsr::query`]), else answered here.
pub extern "system" fn query(context: *mut *mut c_void, desc: *mut u8) -> u32 {
    if desc.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let ctx = if context.is_null() { std::ptr::null_mut() } else { unsafe { context.read() } };
    let mut by_dlss = upscaler_of(TAKEN.load(Relaxed)) == DLSS;
    if !ctx.is_null() {
        // SAFETY: made by `create_context`, alive until the title destroys
        // it.
        let ctx = unsafe { &*ctx.cast::<Context>() };
        by_dlss = ctx.fsr.get().is_none() && ctx.xess().is_none();
        if let Some(fsr) = ctx.fsr.get()
            && let Some(code) = crate::fsr::query(fsr, desc)
        {
            let i = match header_type(desc) {
                QUERY_PHASE_COUNT => 0,
                QUERY_JITTER_OFFSET => 1,
                _ => 2,
            };
            QUERIES[i].fetch_add(1, Relaxed);
            return code;
        }
    }
    let desc = desc.cast_const();
    match header_type(desc) {
        QUERY_PHASE_COUNT => {
            QUERIES[0].fetch_add(1, Relaxed);
            let render: u32 = read(desc, 0x10);
            let display: u32 = read(desc, 0x14);
            let out: *mut i32 = read(desc, 0x18);
            if render == 0 || out.is_null() {
                return FFX_PARAMETER;
            }
            let count = phase_count(render, display).max(least_phases(by_dlss, crate::rr::wanted()));
            // SAFETY: the title's out pointer.
            unsafe { out.write(count) };
            FFX_OK
        }
        QUERY_JITTER_OFFSET => {
            QUERIES[1].fetch_add(1, Relaxed);
            let index: i32 = read(desc, 0x10);
            let count: i32 = read(desc, 0x14);
            let (x, y): (*mut f32, *mut f32) = (read(desc, 0x18), read(desc, 0x20));
            if count <= 0 || x.is_null() || y.is_null() {
                return FFX_PARAMETER;
            }
            let i = index.rem_euclid(count) + 1;
            // SAFETY: the title's out pointers.
            unsafe {
                x.write(halton(i, 2) - 0.5);
                y.write(halton(i, 3) - 0.5);
            }
            FFX_OK
        }
        QUERY_GPU_MEMORY => {
            QUERIES[2].fetch_add(1, Relaxed);
            let out: *mut u64 = read(desc, 0x10);
            if out.is_null() {
                return FFX_PARAMETER;
            }
            // SAFETY: `FfxApiEffectMemoryUsage`: total, aliasable.
            unsafe {
                out.write_unaligned(0);
                out.add(1).write_unaligned(0);
            }
            FFX_OK
        }
        other => {
            QUERIES[3].fetch_add(1, Relaxed);
            once_unknown("query", other);
            FFX_UNKNOWN_DESCTYPE
        }
    }
}

/// Jitter phases for a render width and an output width: 8 times the ratio
/// of the pixel areas, rounded up. NVIDIA's DLSS guide lists 18 for Quality,
/// 24 for Balanced and 32 for Performance; rounded down, Quality had 17 and
/// Balanced 23. In whole numbers, so an exact ratio stays exact.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn phase_count(render: u32, display: u32) -> i32 {
    let phases = (8 * u128::from(display).pow(2)).div_ceil(u128::from(render).pow(2));
    i32::try_from(phases).unwrap_or(i32::MAX)
}

/// The fewest jitter phases, whatever the ratio: NVIDIA asks for 16 at least with DLSS (DLSS Programming Guide 310.6.0,
/// section 2.2; the ratio gives 8 at DLAA) and for 32 at least with Ray Reconstruction (its Integration Guide, section 3.6;
/// 18 at Quality). The others name none.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn least_phases(by_dlss: bool, ray_reconstruction: bool) -> i32 {
    match (by_dlss, ray_reconstruction) {
        (false, _) => 1,
        (true, false) => 16,
        (true, true) => 32,
    }
}

fn once_unknown(call: &str, kind: u64) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::warn!(call, kind = format_args!("{kind:#x}"), "DLSS: a FidelityFX description of a kind not answered (said once)");
    }
}

fn once_failed(what: &str, result: u32) {
    FAILED.fetch_add(1, Relaxed);
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Relaxed) {
        tracing::error!(
            what,
            result = %result_text(result),
            "DLSS: a call failed; the title's upscaled picture is not written (said once; counted)"
        );
    }
}

/// The perf-quality value for a render-to-output ratio. A size on the
/// title's grid ([`GRID`]) lies a little to either side of its mode's
/// ratio.
fn perf_quality(ratio: f32) -> i32 {
    match ratio {
        r if r >= 0.98 => 5,  // DLAA
        r if r >= 0.65 => 2,  // MaxQuality (0.667)
        r if r >= 0.57 => 1,  // Balanced (0.58)
        r if r >= 0.49 => 0,  // MaxPerf (0.5)
        _ => 3,               // UltraPerformance (0.333)
    }
}

/// [`perf_quality`] of a feature's sizes.
fn perf_quality_of(render: [u32; 2], output: [u32; 2]) -> i32 {
    perf_quality(render[0] as f32 / output[0].max(1) as f32)
}

/// The last feature made: its render and output sizes, its perf-quality
/// value ([`perf_quality`]) and its preset, for the F3 panel
/// (`crate::overlay::panel`); `None` before the first.
static FEATURE: std::sync::Mutex<Option<Made>> = std::sync::Mutex::new(None);

/// A feature as it was made: what [`FEATURE`] keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Made {
    pub(crate) render: [u32; 2],
    pub(crate) output: [u32; 2],
    /// [`perf_quality`]'s value: 5 DLAA, 2 quality, 1 balanced, 0 performance, 3 ultra performance.
    pub(crate) quality: i32,
    /// The preset's letter (`M`), or its number past the letters.
    pub(crate) preset: String,
}

fn note_feature(render: [u32; 2], output: [u32; 2], quality: i32, preset: u32) {
    *FEATURE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Made { render, output, quality, preset: preset_name(preset) });
}

/// The last feature made, once one was.
pub(crate) fn last_feature() -> Option<Made> {
    FEATURE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Makes a feature on `list` for a render size up to `render` and an output
/// of `output`.
fn make_feature(
    ngx: &Ngx,
    ctx: &Context,
    list: *mut c_void,
    render: [u32; 2],
    output: [u32; 2],
    auto_exposure: bool,
    rr: bool,
) -> Option<Feature> {
    let _zone = leonida_tracy::zone!("upscaler: make the feature");
    let mut params = std::ptr::null_mut();
    // SAFETY: the export; it writes the map's pointer.
    let result = unsafe { (ngx.allocate)(&mut params) };
    if !succeeded(result) || params.is_null() {
        once_failed("allocating a parameter map", result);
        return None;
    }
    let map = Map { params, layout: ngx.layout };
    let quality = perf_quality_of(render, output);
    let mut flags = 0;
    if ctx.flags & FFX_HDR != 0 {
        flags |= DLSS_IS_HDR;
    }
    if ctx.flags & FFX_DISPLAY_RESOLUTION_MV == 0 {
        flags |= DLSS_MV_LOW_RES;
    }
    if ctx.flags & FFX_MV_JITTERED != 0 {
        flags |= DLSS_MV_JITTERED;
    }
    if ctx.flags & FFX_DEPTH_INVERTED != 0 {
        flags |= DLSS_DEPTH_INVERTED;
    }
    if auto_exposure {
        flags |= DLSS_AUTO_EXPOSURE;
    }
    map.set_u32(c"CreationNodeMask", 1);
    map.set_u32(c"VisibilityNodeMask", 1);
    map.set_u32(c"Width", render[0]);
    map.set_u32(c"Height", render[1]);
    map.set_u32(c"OutWidth", output[0]);
    map.set_u32(c"OutHeight", output[1]);
    map.set_i32(c"PerfQualityValue", quality);
    map.set_i32(c"DLSS.Feature.Create.Flags", flags);
    map.set_i32(c"DLSS.Enable.Output.Subrects", 0);
    map.set_i32(c"FreeMemOnReleaseFeature", 1);
    let preset = model::now(false, quality);
    for hint in [
        c"DLSS.Hint.Render.Preset.DLAA",
        c"DLSS.Hint.Render.Preset.Quality",
        c"DLSS.Hint.Render.Preset.Balanced",
        c"DLSS.Hint.Render.Preset.Performance",
        c"DLSS.Hint.Render.Preset.UltraPerformance",
        c"DLSS.Hint.Render.Preset.UltraQuality",
    ] {
        map.set_u32(hint, preset);
    }
    // Ray reconstruction's own presets (D, E, F): E at every quality,
    // unless LEONIDA_DLSS_RR_PRESET asks another.
    let model = if rr { model::now(true, quality) } else { preset };
    if rr {
        // One network for upscaling and denoising; roughness packed in the
        // normals' alpha; depth as the hardware wrote it.
        map.set_i32(c"DLSS.Denoise.Mode", 1);
        map.set_u32(c"DLSS.Roughness.Mode", 1);
        map.set_u32(c"DLSS.Use.HW.Depth", 1);
        for hint in [
            c"RayReconstruction.Hint.Render.Preset.DLAA",
            c"RayReconstruction.Hint.Render.Preset.UltraQuality",
            c"RayReconstruction.Hint.Render.Preset.Quality",
            c"RayReconstruction.Hint.Render.Preset.Balanced",
            c"RayReconstruction.Hint.Render.Preset.Performance",
            c"RayReconstruction.Hint.Render.Preset.UltraPerformance",
        ] {
            map.set_u32(hint, model);
        }
    }
    let mut handle = std::ptr::null_mut();
    // (What the feature takes of the card is in no pool of the account:
    // the system's figures around its making say it.)
    let memory = |when| {
        if let Some(host) = crate::host::host() {
            host.log_video_memory(when);
        }
    };
    memory("right before the DLSS feature is made");
    // The card's own memory in use by the system's count around the
    // creation: what the feature takes (NGX allocates it then), said with
    // the feature (other threads may allocate meanwhile: an estimate).
    let own_used = || crate::host::host().and_then(|h| h.video_memory_groups()).map(|[own, _]| own[1]);
    let before = own_used();
    // SAFETY: an open host list, a map of the core's and its out pointer.
    let kind = if rr { NGX_FEATURE_RAY_RECONSTRUCTION } else { NGX_FEATURE_SUPER_SAMPLING };
    let result = unsafe { (ngx.create)(list, kind, params, &mut handle) };
    let took = before.zip(own_used()).map(|(b, a)| a as i64 - b as i64);
    FEATURE_COST.fetch_max(took.unwrap_or(0).max(0) as u64, Relaxed);
    memory("right after the DLSS feature is made");
    if !succeeded(result) || handle.is_null() {
        // SAFETY: a map from `allocate`.
        unsafe { (ngx.destroy)(params) };
        if rr {
            crate::rr::broke("its feature was not made: ", result_text(result));
        } else {
            once_failed("creating the feature", result);
        }
        return None;
    }
    CREATED.fetch_add(1, Relaxed);
    model::made(rr, model);
    note_feature(render, output, quality, preset);
    let held = features_bytes(ngx, rr);
    FEATURE_BYTES.store(held.unwrap_or_default(), Relaxed);
    tracing::info!(
        render = format_args!("{}x{}", render[0], render[1]),
        output = format_args!("{}x{}", output[0], output[1]),
        perf_quality = quality,
        preset = preset_name(preset),
        flags = format_args!("{flags:#x}"),
        ray_reconstruction = rr,
        ray_reconstruction_preset = rr.then(|| preset_name(model)),
        others_alive = CREATED.load(Relaxed).saturating_sub(RELEASED.load(Relaxed) + 1),
        "DLSS: feature made"
    );
    tracing::info!(
        card_mb = took.map(|t| t >> 20),
        ngx_mb = held.map(|b| b >> 20),
        "DLSS: the feature's cost on the card (card_mb: the card's own memory in use by the system's count, after \
         its making less before; ngx_mb: what NGX says its features hold)"
    );
    Some(Feature {
        handle: handle as usize,
        params: params as usize,
        history: History::default(),
        render,
        output,
        quality,
        model,
        auto_exposure,
        camera: Mutex::new([[[0.0; 4]; 4]; 2]),
        seen: Mutex::new(None),
    })
}

/// The last picture ray reconstruction made: the context's dispatch, the
/// presents so far, and the texture it is in.
///
/// Super Resolution's feature is not kept while ray reconstruction answers, or
/// has had no picture for a while ([`stays_beside`]). A single frame without
/// guides made it again, a stall and a picture with no history, and ray
/// reconstruction's own history began again behind it. Where
/// the miss is that short, nothing is recorded and the output keeps the last
/// picture ([`Self::stays`]). Adapted from a GPL-3.0-or-later port
/// (docs/credits.md).
#[derive(Clone, Copy)]
struct RrPicture {
    dispatch: u64,
    present: u64,
    output: usize,
}

/// The room a card has to have under its target for Super Resolution's feature to stay beside ray
/// reconstruction's: what it takes itself (85 MB at 1920x1080, 400 at 3840x2160), and some for the
/// title to grow into.
const BESIDE_ROOM: u64 = 512 << 20;

/// Whether Super Resolution's feature is kept while ray reconstruction answers, on a card that uses
/// `used` bytes of its `target`: made anew at each return, a map or a menu closed cost a frame of some
/// 60 ms. A card without the room (one of 8 GB as a rule) lets it go as before, and so does one whose
/// figures are not known.
fn stays_beside(figures: Option<(u64, u64)>) -> bool {
    figures.is_some_and(|(used, target)| used.saturating_add(BESIDE_ROOM) <= target)
}

/// Frames held so far.
static RR_HELD: AtomicU64 = AtomicU64::new(0);

impl RrPicture {
    /// Whether the picture stays for `dispatch`: within `most` dispatches of
    /// it, and two presents whatever `most` is (a loading screen presents
    /// hundreds of frames between two dispatches), in the same texture, and
    /// with no Super Resolution that goes on from the frame before (`sr_there`) to
    /// upscale the frame instead.
    fn stays(self, most: u64, dispatch: u64, present: u64, output: usize, sr_there: bool) -> bool {
        !sr_there
            && output == self.output
            && dispatch.checked_sub(self.dispatch).is_some_and(|n| (1..=most).contains(&n))
            && present.checked_sub(self.present).is_some_and(|n| n <= 2)
    }
}

/// `LEONIDA_RR_HOLD_FRAMES` (8; 0: never, at most 60), read once.
fn rr_hold_frames() -> u64 {
    static FRAMES: OnceLock<u64> = OnceLock::new();
    *FRAMES.get_or_init(|| {
        std::env::var("LEONIDA_RR_HOLD_FRAMES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8).min(60)
    })
}

const RR_PRESET_E: u32 = 5;
const RR_PRESET_F: u32 = 6;
/// The first driver with the model F of ray reconstruction, in hundredths (580.00).
const RR_PRESET_F_MIN_DRIVER: u32 = 58_000;

/// Ray reconstruction's preset hint: `LEONIDA_DLSS_RR_PRESET` (`D`, `E`, `F`,
/// a number, `0` for NGX's own), else E.
fn rr_preset() -> u32 {
    let asked = std::env::var("LEONIDA_DLSS_RR_PRESET").ok();
    let (preset, fallback) =
        rr_preset_for(asked.as_deref(), || crate::host::host().and_then(|h| h.nvidia_driver_version()));
    if let Some(version) = fallback {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(
                "DLSS Ray Reconstruction: NVIDIA driver {}.{:02} is below 580.00, preset E is asked instead of F",
                version / 100,
                version % 100
            );
        });
    }
    preset
}

/// The hint for what is asked and the driver's version if it forced E instead of F.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn rr_preset_for(asked: Option<&str>, driver: impl FnOnce() -> Option<u32>) -> (u32, Option<u32>) {
    let preset = asked.filter(|v| !v.trim().is_empty()).and_then(|v| parse_preset(Some(v)).ok()).unwrap_or(RR_PRESET_E);
    if preset != RR_PRESET_F {
        return (preset, None);
    }
    match driver() {
        Some(v) if v != 0 && v < RR_PRESET_F_MIN_DRIVER => (RR_PRESET_E, Some(v)),
        _ => (RR_PRESET_F, None),
    }
}

/// A title resource's host copy, made readable as a draw's shader view is
/// (`draw.rs` `readable`): the title hands its upscaler inputs in a layout
/// shaders read them in.
fn input(list: &crate::host::HostList, resource: This) -> Option<*mut c_void> {
    input_resource(list, resource).map(ID3D12Resource::as_raw)
}

/// As [`input`], the host copy itself (for [`crate::fsr`]).
pub(crate) fn input_resource<'a>(list: &crate::host::HostList, resource: This) -> Option<&'a ID3D12Resource> {
    const NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;
    if resource.is_null() {
        return None;
    }
    let aliased = crate::resource::alias_of(resource).is_some_and(|source| crate::texture::alias(list, resource, source));
    #[cfg(feature = "diagnostics")]
    if !aliased
        && let Some(t) = crate::resource::host_resource(resource)
        && crate::texture::title_written(t)
    {
        crate::texture::used(resource);
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = aliased;
    crate::list::uses(list, resource, NON_PIXEL_SHADER_RESOURCE);
    crate::resource::host_resource(resource)
}

/// Where an upscale dispatch names its reactive mask (the `FfxApiResource`
/// between the exposure and the transparency mask) and the state it says
/// the mask is in (that resource's `state`).
const REACTIVE_AT: usize = 0xD8;
const REACTIVE_STATE_AT: usize = REACTIVE_AT + std::mem::offset_of!(crate::ffx::Resource, state);
const _: () = assert!(REACTIVE_STATE_AT == 0x100);

/// The same of its transparency mask, the resource behind it: what is seen
/// through glass and water.
const GLASS_AT: usize = REACTIVE_AT + size_of::<crate::ffx::Resource>();
const GLASS_STATE_AT: usize = GLASS_AT + std::mem::offset_of!(crate::ffx::Resource, state);
const _: () = assert!(GLASS_AT == 0x108);

/// The legacy state DLSS reads the reactive mask in.
const NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;

/// `LEONIDA_DLSS_REACTIVE`'s value: `1` turns it on, anything else (or
/// nothing) leaves it off.
fn parse_reactive(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether the title's reactive mask goes to DLSS as the current colour's
/// bias mask (`LEONIDA_DLSS_REACTIVE=1`; off by default). Read once, said
/// once.
fn reactive_wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_reactive(std::env::var("LEONIDA_DLSS_REACTIVE").ok().as_deref());
        tracing::info!(
            on,
            "DLSS: the title's reactive mask {} (LEONIDA_DLSS_REACTIVE)",
            if on { "is given as the current colour's bias mask" } else { "is not given" }
        );
        on
    })
}

/// The legacy D3D12 state of a texture the title names in
/// `FfxApiResourceState` `state`, where a texture can be in it: read states
/// together (shader reads, copy source), or one write state alone (common,
/// unordered access, copy destination, render target, depth). None for no
/// state, a buffer's (indirect argument) or bits of none of these.
fn texture_state(state: u32) -> Option<u32> {
    const READS: u32 = crate::ffx::STATE_PIXEL_COMPUTE_READ | (1 << 4);
    const ALONE: u32 = (1 << 0) | crate::ffx::STATE_UNORDERED_ACCESS | (1 << 5) | (1 << 8) | (1 << 9);
    let reads = state != 0 && state & !READS == 0;
    let alone = state.is_power_of_two() && state & ALONE != 0;
    (reads || alone).then(|| crate::ffx::legacy_state(state))
}

/// What a dispatch does with a mask of the title's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaskPlan {
    /// Nothing given: the switch is off, the title names none, it has no
    /// host copy, or the title states it in a state no texture is in.
    Skip,
    /// Given as it stands: the title states it readable already, or it is a
    /// view placed in another texture in another format, whose copy (made by
    /// [`input_resource`]) no title barrier tracks and rests in common.
    AsIs,
    /// Moved from this legacy state to [`NON_PIXEL_SHADER_RESOURCE`] before
    /// its host copy is looked up, and back after DLSS's evaluations.
    Moved(u32),
}

fn mask_plan(on: bool, named: bool, has_host: bool, alias: bool, state: u32) -> MaskPlan {
    if !(on && named && has_host) {
        return MaskPlan::Skip;
    }
    let Some(before) = texture_state(state) else { return MaskPlan::Skip };
    if alias || before & NON_PIXEL_SHADER_RESOURCE != 0 { MaskPlan::AsIs } else { MaskPlan::Moved(before) }
}

/// A mask held readable for DLSS or a pass of ours: dropped, it goes back to the
/// state the title stated it in (also on an early return).
struct MaskHeld<'a> {
    list: &'a crate::host::HostList,
    resource: This,
    before: u32,
}

impl Drop for MaskHeld<'_> {
    fn drop(&mut self) {
        crate::barriers::title_transition(self.list, self.resource as usize, u32::MAX, NON_PIXEL_SHADER_RESOURCE, self.before);
    }
}

/// The host copy of a mask of the title's, by [`mask_plan`], and what puts
/// it back where it was moved for it; nothing unless `wanted`. Warned once
/// where the title states one in a state no texture is in.
fn mask_input<'a>(
    list: &'a crate::host::HostList,
    wanted: bool,
    resource: This,
    state: u32,
) -> (Option<&'a ID3D12Resource>, Option<MaskHeld<'a>>) {
    let named = wanted && !resource.is_null();
    let has_host = named && crate::resource::host_side(resource).is_some();
    let alias = has_host && crate::resource::alias_of(resource).is_some();
    let plan = mask_plan(wanted, named, has_host, alias, state);
    if has_host && texture_state(state).is_none() {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                state = format_args!("{state:#x}"),
                "DLSS: a mask of the title's is stated in a state no texture is in; not given (said once)"
            );
        }
    }
    let held = match plan {
        MaskPlan::Skip => return (None, None),
        MaskPlan::AsIs => None,
        MaskPlan::Moved(before) => {
            crate::barriers::title_transition(list, resource as usize, u32::MAX, before, NON_PIXEL_SHADER_RESOURCE);
            Some(MaskHeld { list, resource, before })
        }
    };
    match input_resource(list, resource) {
        Some(mask) => (Some(mask), held),
        // (`held`, dropped here, puts it back.)
        None => (None, None),
    }
}

/// The output's host copy: the title hands its upscaler an output in the
/// unordered access layout.
fn output(list: &crate::host::HostList, resource: This) -> Option<*mut c_void> {
    output_resource(list, resource).map(ID3D12Resource::as_raw)
}

/// As [`output`], the host copy itself (for [`crate::fsr`]).
pub(crate) fn output_resource<'a>(list: &crate::host::HostList, resource: This) -> Option<&'a ID3D12Resource> {
    const UNORDERED_ACCESS: u32 = 0x8;
    if resource.is_null() {
        return None;
    }
    crate::list::uses(list, resource, UNORDERED_ACCESS);
    crate::resource::host_resource(resource)
}

/// What the card's time in the feature's making and evaluation goes under
/// (`crate::cardzones`).
pub(crate) const CARD_UPSCALING: &str = "layer: DLSS upscaling";

/// `ffxDispatch(context, description)`: on an FSR context the runtime's
/// dispatch ([`crate::fsr::dispatch`]), else DLSS evaluated where the
/// title's list stands.
pub extern "system" fn dispatch(context: *mut *mut c_void, desc: *const u8) -> u32 {
    let _zone = leonida_tracy::zone!("upscaler: evaluate");
    if context.is_null() || desc.is_null() {
        return FFX_PARAMETER;
    }
    if header_type(desc) != DISPATCH_UPSCALE {
        once_unknown("dispatch", header_type(desc));
        return FFX_UNKNOWN_DESCTYPE;
    }
    // SAFETY: the title's slot, holding what `create_context` wrote.
    let ctx = unsafe { context.read() };
    if ctx.is_null() {
        return FFX_PARAMETER;
    }
    // SAFETY: made by `create_context`, alive until the title destroys it.
    let ctx = unsafe { &*ctx.cast::<Context>() };
    let title_list = read::<usize>(desc, 0x10) as This;
    // `FfxApiResource`: the resource first, 0x30 bytes each.
    let resource = |offset: usize| read::<usize>(desc, offset) as This;
    let (color, depth, vectors, exposure, out) =
        (resource(0x18), resource(0x48), resource(0x78), resource(0xA8), resource(0x138));
    // The title's reactive mask (what its history should not be kept for:
    // transparencies, particles, smoke) and the state it says it is in.
    let (reactive, reactive_state) = (resource(REACTIVE_AT), read::<u32>(desc, REACTIVE_STATE_AT));
    let glass = resource(GLASS_AT);
    // The title's jitter, motion vector scale and frame time, as the upscaler
    // and the frame generation behind it are given them: a value that is not
    // finite (or a zero scale, a negative time) would poison the history.
    let (jitter, scale, frame_ms) = sane_inputs(
        [read(desc, 0x168), read(desc, 0x16C)],
        [read(desc, 0x170), read(desc, 0x174)],
        read(desc, 0x190),
    );
    let mut jitter = jitter;
    if ctx.fsr.get().is_none() && ctx.xess().is_none() && NGX.get().is_some_and(|ngx| ngx.negate_jitter) {
        jitter = [-jitter[0], -jitter[1]];
    }
    let render: [u32; 2] = [read(desc, 0x178), read(desc, 0x17C)];
    let upscale: [u32; 2] = [read(desc, 0x180), read(desc, 0x184)];
    let pre_exposure: f32 = read(desc, 0x194);
    let reset = read::<u8>(desc, 0x198) != 0;
    let dispatch_flags: u32 = read(desc, 0x1AC);
    if dispatch_flags != 0 && ctx.fsr.get().is_none() {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(flags = format_args!("{dispatch_flags:#x}"), "upscaler: a dispatch has FidelityFX flags DLSS and XeSS have no input for (said once)");
        }
    }
    for (i, v) in render.iter().chain(&upscale).enumerate() {
        SIZES[i].store(*v, Relaxed);
    }
    crate::barriers::pictures(render, ctx.max_render, upscale);
    {
        let mut j = JITTER.lock().unwrap_or_else(|e| e.into_inner());
        let j = j.get_or_insert([f32::MAX, f32::MIN, f32::MAX, f32::MIN]);
        *j = [j[0].min(jitter[0]), j[1].max(jitter[0]), j[2].min(jitter[1]), j[3].max(jitter[1])];
    }
    {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::debug!(
                render = format_args!("{}x{}", render[0], render[1]),
                upscale = format_args!("{}x{}", upscale[0], upscale[1]),
                jitter = format_args!("{} {}", jitter[0], jitter[1]),
                motion_scale = format_args!("{} {}", scale[0], scale[1]),
                frame_ms,
                pre_exposure,
                reset,
                exposure_given = !exposure.is_null(),
                upscaler = match (ctx.fsr.get(), ctx.xess()) {
                    (Some(_), _) => "FSR",
                    (_, Some(_)) => "XeSS",
                    _ => "DLSS",
                },
                "upscaler: the title's first upscaler dispatch"
            );
        }
    }
    #[cfg(feature = "diagnostics")]
    asked(
        Asked {
            resources: [color, depth, vectors, exposure, out].map(|r| r as usize),
            sizes: [render[0], render[1], upscale[0], upscale[1]],
            reset,
            sound: [pre_exposure.is_finite() && pre_exposure > 0.0, frame_ms.is_finite() && frame_ms > 0.0],
        },
        pre_exposure,
        frame_ms,
    );
    if let Some(xess) = ctx.xess() {
        let given = crate::xess::Given {
            jitter,
            vectors_scale: scale,
            render,
            upscale,
            pre_exposure: usable_pre_exposure(pre_exposure),
            reset,
        };
        match crate::xess::dispatch(xess, desc, title_list, &given) {
            crate::xess::Outcome::Upscaled => return FFX_OK,
            crate::xess::Outcome::Nothing(_) => return FFX_ERROR,
            // This very frame goes to the next, behind whatever XeSS recorded.
            crate::xess::Outcome::Failed(why) => ctx.leaves_xess(xess, &why),
        }
    }
    if let Some(fsr) = ctx.fsr.get() {
        return crate::fsr::dispatch(fsr, ctx.flags, desc, title_list);
    }
    let Some(ngx) = NGX.get() else { return FFX_ERROR };
    let dispatch = ctx.dispatches.fetch_add(1, Relaxed).wrapping_add(1);
    // What ray reconstruction is given is noted as the title's lists are recorded, by the number of the upscale they come
    // ahead of. Lists another thread still records (`LEONIDA_LISTS_NOTED`) are recorded before that number goes on.
    if crate::rr::wanted() {
        crate::list::notes::before_an_end();
    }
    let upscale_no = crate::rr::begin_upscale();
    if reset {
        crate::rr::hit::cut(upscale_no);
    }
    let mut code = FFX_ERROR;
    let mut ran = false;
    let (title_depth, title_vectors) = (depth, vectors);
    crate::list::with_state(title_list, |list, state| {
        ran = true;
        let found = (input(list, color), input(list, depth), input(list, vectors), output(list, out));
        let (Some(color), Some(depth), Some(vectors), Some(out)) = found else {
            SKIPPED.fetch_add(1, Relaxed);
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(
                    colour = found.0.is_some(),
                    depth = found.1.is_some(),
                    motion_vectors = found.2.is_some(),
                    output = found.3.is_some(),
                    "DLSS: a dispatch recorded nothing; a resource the title named has no host copy (false), and the \
                     output keeps what it had (said once; counted)"
                );
            }
            return;
        };
        let exposure = input(list, exposure);
        if exposure.is_none() {
            NO_EXPOSURE.fetch_add(1, Relaxed);
        }
        // Readable until both evaluations (ray reconstruction's and its
        // Super Resolution fallback) are recorded.
        let (reactive_mask, mask_held) = mask_input(list, reactive_wanted(), reactive, reactive_state);
        let mask = reactive_mask.map(ID3D12Resource::as_raw);
        if mask.is_some() {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::info!("DLSS: the title's reactive mask is given (said once)");
            }
        }
        // With `LEONIDA_UPSCALER_CLEAN`, both without their broken texels, in
        // copies of ours, which the list holds.
        // SAFETY: the host textures of the title's colour and motion vectors,
        // alive while the title's resources are, through this call.
        let given = unsafe { (ID3D12Resource::from_raw_borrowed(&color), ID3D12Resource::from_raw_borrowed(&vectors)) };
        let cleaned = match given {
            (Some(colour), Some(vectors)) => crate::upscaler_clean::record(list, state, title_list, colour, vectors, render),
            _ => Default::default(),
        };
        let color = cleaned.colour.as_ref().map_or(color, ID3D12Resource::as_raw);
        let vectors = cleaned.vectors.as_ref().map_or(vectors, ID3D12Resource::as_raw);
        // With `LEONIDA_UPSCALER_FIREFLY_CLAMP`, the colour's lone
        // over-bright pixels clamped into a texture of ours, given in its place.
        let clamped = crate::firefly::settings().and_then(|_| {
            // SAFETY: the host texture of the title's colour, alive while
            // the title's resource is, through this call.
            let colour = unsafe { ID3D12Resource::from_raw_borrowed(&color) }?;
            crate::firefly::record(list, state, colour, render)
        });
        let color = clamped.as_ref().map_or(color, ID3D12Resource::as_raw);
        // With `reflection_sparkles` (`LEONIDA_UPSCALER_SPIKE_CLAMP`), the
        // colour's spikes over its own reprojected history bounded into a
        // texture of ours, given in its place (after the spatial clamp, where
        // that is on too). Off, it gives back what it had made.
        let spiked = crate::firefly::temporal::now().and_then(|_| {
            // SAFETY: host textures alive while the title's resources are,
            // through this call (the colour, or the spatial clamp's, which
            // `clamped` holds).
            let (colour, depth, vectors) = unsafe {
                (
                    ID3D12Resource::from_raw_borrowed(&color)?,
                    ID3D12Resource::from_raw_borrowed(&depth)?,
                    ID3D12Resource::from_raw_borrowed(&vectors)?,
                )
            };
            crate::firefly::temporal::record(
                list,
                state,
                &crate::firefly::temporal::Inputs {
                    colour,
                    depth,
                    vectors,
                    render,
                    vectors_scale: scale,
                    vectors_at_output: ctx.flags & FFX_DISPLAY_RESOLUTION_MV != 0,
                    depth_inverted: ctx.flags & FFX_DEPTH_INVERTED != 0,
                    reset,
                    pre_exposure: usable_pre_exposure(pre_exposure),
                },
            )
        });
        let color = spiked.as_ref().map_or(color, ID3D12Resource::as_raw);
        let _direct = list.list.section();
        let raw = list.list.as_raw();
        let wanted_render = feature_render(ctx.max_render, render, upscale);
        let title_auto = ctx.flags & FFX_AUTO_EXPOSURE != 0;
        let who = crate::brightness::who_for(model::now(false, perf_quality_of(wanted_render, upscale)));
        let auto_exposure_of = |rr: bool| finds_exposure(rr, title_auto, exposure.is_some(), who == crate::brightness::Who::Dlss);
        // DLSS Ray Reconstruction (`crate::rr`), where it is asked for and
        // this frame has its guides and camera; else Super Resolution.
        let rr_inputs = if crate::rr::wanted() {
            let planes: [f32; 2] = [read(desc, 0x19C), read(desc, 0x1A0)];
            let fov: f32 = read(desc, 0x1A4);
            let inverted = ctx.flags & FFX_DEPTH_INVERTED != 0;
            let found = crate::rr::inputs(render, planes, fov, inverted, upscale_no).and_then(|(guides, camera)| {
                let readable = guides.made_readable(list)?;
                let targets: [_; 3] = std::array::from_fn(|slot| guides.texture(list, slot));
                // SAFETY: live host textures.
                let size = |t: &ID3D12Resource| unsafe { t.GetDesc() };
                let sizes = targets.each_ref().map(|t| t.as_ref().map(size).map(|d| [d.Width, u64::from(d.Height)]));
                match targets {
                    [Some(a), Some(n), Some(s)] if crate::rr::gbuffer::guides_cover(sizes, render) => {
                        Ok(([a, n, s], guides.albedo_srgb, camera, camera.matrices(), readable))
                    }
                    _ => Err("a guide is missing or smaller than the scene"),
                }
            });
            crate::rr::fell_back(found.as_ref().err().copied());
            found.ok()
        } else {
            // Not asked for (any more): its feature goes, and so do the textures of its guides and
            // of its hit distance.
            drop(ctx.rr_feature.lock().unwrap_or_else(|e| e.into_inner()).take());
            crate::rr::idle();
            None
        };
        // The frame's depth, motion vectors and camera, for the frame
        // generated at its present.
        let generate_from = |reset: bool| {
            crate::dlssfg::dispatched(
                list,
                title_list,
                &crate::dlssfg::Dispatched {
                    depth: title_depth,
                    vectors: title_vectors,
                    render,
                    upscale,
                    vectors_scale: scale,
                    jitter,
                    reset,
                    planes: [read(desc, 0x19C), read(desc, 0x1A0)],
                    fov: read(desc, 0x1A4),
                    depth_inverted: ctx.flags & FFX_DEPTH_INVERTED != 0,
                    vectors_jittered: ctx.flags & FFX_MV_JITTERED != 0,
                    vectors_at_output: ctx.flags & FFX_DISPLAY_RESOLUTION_MV != 0,
                },
            );
        };
        // A frame or two without guides: the last picture stays.
        if rr_inputs.is_none() && crate::rr::wanted() {
            let last = *ctx.last_rr.lock().unwrap_or_else(|e| e.into_inner());
            let goes_on = |sr: &Arc<Feature>| !sr.history.needs_reset(dispatch, reset, now_ms());
            let sr_there = ctx.feature.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(goes_on);
            let present = crate::queue::presented();
            if last.is_some_and(|last| last.stays(rr_hold_frames(), dispatch, present, out as usize, sr_there)) {
                let held = RR_HELD.fetch_add(1, Relaxed) + 1;
                if held <= 5 || held.is_multiple_of(100) {
                    tracing::info!(held, "DLSS Ray Reconstruction: a frame without its guides, the last picture stays");
                }
                // The frame's depth and motion vectors for the frames generated behind it, as every frame's:
                // without them frame generation is switched off for this present and on again at the next, a
                // hitch of its own. As the first of a history: the picture is the one before's.
                generate_from(true);
                code = FFX_OK;
                return;
            }
        }
        // The feature for these sizes, made on this list if it is not yet.
        // NGX's creation records into the list (`make_feature`), failed or
        // not: the list's state is NGX's from then on.
        let made_here = std::cell::Cell::new(false);
        let take_feature = |rr: bool| {
            let auto_exposure = auto_exposure_of(rr);
            let mut slot = if rr { &ctx.rr_feature } else { &ctx.feature }.lock().unwrap_or_else(|e| e.into_inner());
            // Where the feature is to find the exposure, one made without it does not fit.
            let fits = slot.as_ref().is_some_and(|f| {
                f.output == upscale
                    && if rr { f.render == wanted_render } else { render[0] <= f.render[0] && render[1] <= f.render[1] }
                    && (f.auto_exposure || !auto_exposure)
            });
            // Nor, once it stands, one of another model than the menu's.
            let model = slot.as_ref().map(|f| (f.model, model::now(rr, f.quality))).filter(|&(made, now)| !model::stays(rr, made, now));
            if fits && model.is_none() {
                return (slot.clone(), None);
            }
            let asked = (wanted_render, upscale, auto_exposure, model::now(rr, perf_quality_of(wanted_render, upscale)));
            let mut refused = ctx.refused.lock().unwrap_or_else(|e| e.into_inner());
            if !rr && *refused == Some(asked) {
                return (None, slot.take());
            }
            // The context's own share of the one it replaces goes first; with no list left that
            // holds it, the feature too.
            if let (Some(old), Some((_, to))) = (&*slot, model) {
                ctx.outgoing.leaves(old, to);
            }
            let given_up = slot.take().filter(|old| Arc::strong_count(old) > 1);
            if ctx.outgoing.waits(remake_wait_ms()) || remake_waits() {
                return (None, given_up);
            }
            made_here.set(true);
            crate::cardzones::own(list, CARD_UPSCALING);
            let made = {
                let _held = lock();
                make_feature(ngx, ctx, raw, wanted_render, upscale, auto_exposure, rr)
            };
            // (One of another model than the last is made of that one again, at the next frame.)
            let another = made.is_none() && model::failed(rr, asked.3);
            if !rr {
                *refused = (made.is_none() && !another).then_some(asked);
            }
            let feature = made_on(list, made);
            slot.clone_from(&feature);
            (feature, given_up)
        };
        let rr_feature = rr_inputs.as_ref().and_then(|_| {
            let (feature, old) = take_feature(true);
            drop(old);
            feature
        });
        // Its old model is on its way out: the last picture stays, and no Super Resolution is made for a frame or two.
        if rr_inputs.is_some() && rr_feature.is_none() && ctx.outgoing.waits(remake_wait_ms()) {
            code = FFX_OK;
            return;
        }
        // The guides decoded for the frame, where the feature is there.
        let rr = rr_feature.zip(rr_inputs).and_then(|(feature, (targets, albedo_srgb, view, camera, [there, back]))| {
            // SAFETY: the host texture of the title's depth, alive while the title's resource is,
            // through this call.
            let depth_view = unsafe { ID3D12Resource::from_raw_borrowed(&depth) };
            // How far the reflections' rays went, with `LEONIDA_RR_HIT_DISTANCE` and where the title
            // left it (`crate::rr::hit`): a frame without goes on without.
            let given = crate::rr::hit::for_upscale(upscale_no, render);
            crate::barriers::record_textures(&list.list, &there);
            let decoded = crate::rr::record(list, targets.each_ref(), albedo_srgb, render, &camera, given);
            crate::barriers::record_textures(&list.list, &back);
            match decoded {
                Ok(mut outputs) => {
                    let inverted = ctx.flags & FFX_DEPTH_INVERTED != 0;
                    // With `LEONIDA_RR_WATER`, the water of this frame over what the G-buffer has.
                    crate::rr::water::overlay(list, &mut outputs, depth_view, inverted, &camera, upscale_no);
                    // With `LEONIDA_RR_SPECULAR_MOTION`, the motion of what the reflections show.
                    if crate::rr::motion::armed() {
                        // (The two masks may be one texture, which is readable then.)
                        let glass_state = read::<u32>(desc, GLASS_STATE_AT);
                        let (glass, glass_held) = match reactive_mask.filter(|_| glass == reactive) {
                            Some(mask) => (Some(mask), None),
                            None => mask_input(list, true, glass, glass_state),
                        };
                        let goes_on = !feature.history.needs_reset(dispatch, reset, now_ms());
                        let before = feature.seen.lock().unwrap_or_else(|e| e.into_inner()).replace((dispatch, view));
                        // SAFETY: the host texture of the title's motion vectors, alive as the depth is.
                        let vectors = unsafe { ID3D12Resource::from_raw_borrowed(&vectors) };
                        if let (Some(depth), Some(vectors)) = (depth_view, vectors) {
                            let inputs = crate::rr::motion::Inputs {
                                depth,
                                vectors,
                                glass,
                                to_pixels: scale,
                                as_known: inverted && ctx.flags & (FFX_DISPLAY_RESOLUTION_MV | FFX_MV_JITTERED) == 0,
                                camera: &view,
                                before: before.filter(|(at, _)| goes_on && at.wrapping_add(1) == dispatch).map(|b| b.1),
                            };
                            crate::rr::motion::record(list, &mut outputs, &inputs);
                        }
                        // Read: back in the title's state.
                        drop(glass_held);
                    }
                    // With `LEONIDA_RR_RAW_REFLECTIONS`, the panes of glass over all of that.
                    if crate::rr::raw::live() {
                        // SAFETY: as the depth.
                        let vectors = unsafe { ID3D12Resource::from_raw_borrowed(&vectors) };
                        crate::rr::raw::glass(list, &outputs, vectors, &camera, upscale_no);
                    }
                    Some((feature, outputs, camera))
                }
                Err(why) => {
                    crate::rr::broke(why, "");
                    None
                }
            }
        });
        let (feature, old) = match &rr {
            Some((feature, ..)) => {
                // Super Resolution's feature stays beside ray reconstruction's where the card
                // has room and it is one for these sizes; else it is made again for the frames
                // without guides.
                let beside = stays_beside(crate::cardmem::figures().map(|f| (f.used, f.target())));
                let fits = |sr: &Arc<Feature>| {
                    sr.output == upscale && render[0] <= sr.render[0] && render[1] <= sr.render[1]
                };
                let mut sr = ctx.feature.lock().unwrap_or_else(|e| e.into_inner());
                let old = if beside && sr.as_ref().is_some_and(fits) { None } else { sr.take() };
                drop(sr);
                (Some(feature.clone()), old)
            }
            None => take_feature(false),
        };
        // The context's share of a feature replaced goes outside the lock.
        drop(old);
        let Some(feature) = feature else {
            if ctx.outgoing.waits(remake_wait_ms()) {
                code = FFX_OK;
            }
            if made_here.get() || rr.is_some() {
                // A failed creation may have set heaps, a root signature or
                // a pipeline of NGX's: the title's next draw sets its own.
                state.after_foreign(list);
                crate::cardzones::own(list, crate::cardzones::AFTER_UPSCALER);
            }
            return;
        };
        crate::cardzones::own(list, "layer: upscaler (DLSS)");
        crate::cardzones::own(list, CARD_UPSCALING);
        let title_reset = reset;
        // How bright Super Resolution is to take the colour, where the title would have it found.
        let found = title_auto || exposure.is_none();
        let ours = if rr.is_none() && found && !feature.auto_exposure && who == crate::brightness::Who::Ours {
            // SAFETY: the host texture DLSS is given as its colour, alive through this call and readable.
            unsafe { ID3D12Resource::from_raw_borrowed(&color) }.and_then(|colour| {
                let fresh = feature.history.needs_reset(dispatch, title_reset, now_ms());
                crate::brightness::record(list, state, colour, render, usable_pre_exposure(pre_exposure), fresh)
            })
        } else {
            None
        };
        // One evaluation of `feature`, with ray reconstruction's guides and
        // camera where they are given.
        let evaluate = |feature: &Feature, guides: Option<(&crate::rr::Decoded, &[[[f32; 4]; 4]; 2])>| {
            let map = Map { params: feature.params as *mut Params, layout: ngx.layout };
            let _held = lock();
            if feature.history.skipped(dispatch) && !title_reset {
                // Said for the first few: a release build counts resets nowhere else.
                static SAID: AtomicU64 = AtomicU64::new(0);
                if SAID.fetch_add(1, Relaxed) < 3 {
                    tracing::info!(
                        dispatch,
                        "DLSS: history restarted, the upscaler did not get the dispatch before this one (said 3 times at most)"
                    );
                }
            }
            let now = now_ms();
            if feature.history.stale(now) && !title_reset && !feature.history.skipped(dispatch) {
                static SAID_GAP: AtomicU64 = AtomicU64::new(0);
                if SAID_GAP.fetch_add(1, Relaxed) < 3 {
                    tracing::info!(
                        dispatch,
                        "DLSS: history restarted, the upscaler had nothing for over a second (said 3 times at most)"
                    );
                }
            }
            let reset = feature.history.needs_reset(dispatch, title_reset, now);
            if let Some((outputs, camera)) = guides {
                let mut kept = feature.camera.lock().unwrap_or_else(|e| e.into_inner());
                *kept = *camera;
                map.set_resource(c"DLSS.Input.DiffuseAlbedo", outputs.albedo.as_raw());
                map.set_resource(c"DLSS.Input.SpecularAlbedo", outputs.specular.as_raw());
                map.set_resource(c"GBuffer.Normals", outputs.normal_roughness.as_raw());
                map.set_pointer(c"WorldToViewMatrix", kept[0].as_ptr().cast());
                map.set_pointer(c"ViewToClipMatrix", kept[1].as_ptr().cast());
                if crate::rr::hit::armed() {
                    // Null where this frame has none: the feature's parameters keep what an
                    // earlier evaluation set.
                    map.set_resource(
                        c"DLSSD.SpecularHitDistance",
                        outputs.hit.as_ref().map_or(std::ptr::null_mut(), |target| target.texture.as_raw()),
                    );
                }
                if crate::rr::motion::armed() {
                    // (As above.)
                    map.set_resource(
                        c"GBuffer.SpecularMvec",
                        outputs.motion.as_ref().map_or(std::ptr::null_mut(), |target| target.texture.as_raw()),
                    );
                }
            }
            map.set_resource(c"Color", color);
            map.set_resource(c"Output", out);
            map.set_resource(c"Depth", depth);
            map.set_resource(c"MotionVectors", vectors);
            let bright = ours.as_ref().filter(|_| guides.is_none()).map(ID3D12Resource::as_raw);
            map.set_resource(c"ExposureTexture", bright.or(exposure).unwrap_or(std::ptr::null_mut()));
            if reactive_wanted() {
                // Null where this frame has none: the feature's parameters
                // keep what an earlier evaluation set.
                map.set_resource(c"DLSS.Input.Bias.Current.Color.Mask", mask.unwrap_or(std::ptr::null_mut()));
            }
            map.set_f32(c"Jitter.Offset.X", jitter[0]);
            map.set_f32(c"Jitter.Offset.Y", jitter[1]);
            map.set_f32(c"MV.Scale.X", if scale[0] == 0.0 { 1.0 } else { scale[0] });
            map.set_f32(c"MV.Scale.Y", if scale[1] == 0.0 { 1.0 } else { scale[1] });
            map.set_i32(c"Reset", i32::from(reset));
            map.set_f32(c"Sharpness", 0.0);
            map.set_u32(c"DLSS.Render.Subrect.Dimensions.Width", render[0]);
            map.set_u32(c"DLSS.Render.Subrect.Dimensions.Height", render[1]);
            map.set_f32(c"DLSS.Pre.Exposure", usable_pre_exposure(pre_exposure));
            map.set_f32(c"DLSS.Exposure.Scale", exposure_scale(feature.auto_exposure, guides.is_some(), who));
            map.set_f32(c"FrameTimeDeltaInMsec", frame_ms);
            // SAFETY: an open host list, a live feature and its map.
            let result = unsafe { (ngx.evaluate)(raw, feature.handle as *const c_void, map.params, std::ptr::null()) };
            feature.history.evaluated(dispatch, result, now);
            (result, reset)
        };
        let (mut feature, mut result, mut reset) = {
            let guides = rr.as_ref().map(|(_, outputs, camera)| (outputs, camera));
            let (result, reset) = evaluate(&feature, guides);
            (feature, result, reset)
        };
        // NGX left the list in a state of its own.
        state.after_foreign(list);
        if let Some((_, decoded, _)) = &rr {
            if succeeded(result) {
                *ctx.last_rr.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(RrPicture { dispatch, present: crate::queue::presented(), output: out as usize });
                crate::rr::evaluated();
                crate::rr::hit::evaluated(&decoded.given);
                crate::rr::check::evaluated(upscale_no, decoded);
                crate::rr::raw::evaluated(upscale_no);
                crate::raw_shadows::took(true);
            } else {
                crate::raw_shadows::stopped();
                // Super Resolution upscales this frame and the next ones.
                crate::rr::broke("its evaluation failed: ", result_text(result));
                drop(ctx.rr_feature.lock().unwrap_or_else(|e| e.into_inner()).take());
                list.hold(Box::new(feature.clone()));
                let (sr, old) = take_feature(false);
                drop(old);
                if let Some(sr) = sr {
                    (result, reset) = evaluate(&sr, None);
                    state.after_foreign(list);
                    feature = sr;
                }
            }
        }
        // DLSS has read the mask: back in the title's state.
        drop(mask_held);
        // The list's run needs the feature: released only after it.
        list.hold(Box::new(feature));
        if succeeded(result) {
            if rr.is_none() {
                // Super Resolution upscaled it: the shadows go as before (`crate::raw_shadows`).
                crate::raw_shadows::took(false);
            }
            EVALUATED.fetch_add(1, Relaxed);
            RESETS.fetch_add(u64::from(reset), Relaxed);
            code = FFX_OK;
            crate::dlssnr::record(
                ngx,
                list,
                state,
                &crate::dlssnr::Inputs {
                    output: out,
                    depth,
                    vectors,
                    render,
                    vectors_scale: scale,
                    vectors_at_output: ctx.flags & FFX_DISPLAY_RESOLUTION_MV != 0,
                    depth_inverted: ctx.flags & FFX_DEPTH_INVERTED != 0,
                    hdr: ctx.flags & FFX_HDR != 0,
                    reset,
                    dispatch,
                },
            );
            crate::sharpen::record(list, state, out, ctx.flags & FFX_HDR != 0);
            generate_from(reset);
        } else {
            once_failed("evaluating", result);
        }
        crate::cardzones::own(list, crate::cardzones::AFTER_UPSCALER);
    });
    if !ran {
        SKIPPED.fetch_add(1, Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!(
                list = format_args!("{:#x}", title_list as usize),
                "DLSS: a dispatch recorded nothing; the list the title named has no host list, and the output keeps \
                 what it had (said once; counted)"
            );
        }
    }
    code
}

/// What `LEONIDA_DLSS_SANE_INPUTS` leaves of a dispatch's jitter, motion
/// vector scale and frame time: a jitter that is not finite is 0, a scale
/// that is not finite or is 0 is 1, a frame time that is not finite or is
/// negative is 16.667 ms. Every other value is passed as it is, to the bit.
fn sane_inputs(jitter: [f32; 2], scale: [f32; 2], frame_ms: f32) -> ([f32; 2], [f32; 2], f32) {
    let (sane, replaced) = sane_inputs_if(sane_inputs_on(), jitter, scale, frame_ms);
    counted(replaced);
    sane
}

/// [`sane_inputs`] for a switch already read: off, the inputs as they came.
fn sane_inputs_if(
    on: bool,
    jitter: [f32; 2],
    scale: [f32; 2],
    frame_ms: f32,
) -> (Sane, [u64; 3]) {
    if on { sanitized(jitter, scale, frame_ms) } else { ((jitter, scale, frame_ms), [0; 3]) }
}

/// Jitter, motion vector scale and frame time.
type Sane = ([f32; 2], [f32; 2], f32);

/// [`sane_inputs`] with the switch on: the inputs and, per field (jitter,
/// scale, frame time), how many values were replaced.
fn sanitized(jitter: [f32; 2], scale: [f32; 2], frame_ms: f32) -> (Sane, [u64; 3]) {
    let mut replaced = [0u64; 3];
    let jitter = jitter.map(|j| {
        if j.is_finite() {
            j
        } else {
            replaced[0] += 1;
            0.0
        }
    });
    let scale = scale.map(|s| {
        if s.is_finite() && s != 0.0 {
            s
        } else {
            replaced[1] += 1;
            1.0
        }
    });
    let frame_ms = if frame_ms.is_finite() && frame_ms >= 0.0 {
        frame_ms
    } else {
        replaced[2] += 1;
        16.667
    };
    ((jitter, scale, frame_ms), replaced)
}

/// `LEONIDA_DLSS_SANE_INPUTS`: on unless `0`, read once.
fn sane_inputs_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_DLSS_SANE_INPUTS"))
}

/// Values replaced since the last report, per field.
static REPLACED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// When the replaced values were last reported.
static REPORTED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// The least time between two reports of replaced values.
const REPORT_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Add a dispatch's replaced values to the counts, and report them (INFO)
/// if there are some and the last report was 60 s ago or more.
fn counted(replaced: [u64; 3]) {
    for (total, n) in REPLACED.iter().zip(replaced) {
        if n != 0 {
            total.fetch_add(n, Relaxed);
        }
    }
    if REPLACED.iter().all(|t| t.load(Relaxed) == 0) {
        return;
    }
    let now = std::time::Instant::now();
    let mut last = REPORTED.lock().unwrap_or_else(|e| e.into_inner());
    if !report_due(*last, now) {
        return;
    }
    *last = Some(now);
    drop(last);
    let [jitter, scale, frame_ms] = [0, 1, 2].map(|i| REPLACED[i].swap(0, Relaxed));
    tracing::info!(
        jitter,
        scale,
        frame_ms,
        "DLSS: inputs replaced by safe values since the last report \
         (LEONIDA_DLSS_SANE_INPUTS=0 turns this off)"
    );
}

/// Whether a report is due: none yet, or the last one 60 s ago or more.
fn report_due(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= REPORT_EVERY)
}

/// Whether a DLSS feature is made to find the exposure itself (`DLSS_AUTO_EXPOSURE`).
///
/// The title asks its FidelityFX upscaler to, and that request is passed on. Without it (`own` off)
/// Super Resolution averages a dark scene's black samples better (fewer dark specks on roads under
/// headlights, preset K), as long as it is told how bright the colour is: [`crate::brightness`]. Ray
/// Reconstruction always keeps the title's request.
fn finds_exposure(rr: bool, title: bool, given: bool, own: bool) -> bool {
    (rr || own) && (title || !given)
}

/// How much brighter than given DLSS takes the colour to be (`DLSS.Exposure.Scale`; its output keeps the
/// title's brightness), beside what the exposure's texture says ([`crate::brightness`]): 8 for Super Resolution
/// with `LEONIDA_DLSS_AUTO_EXPOSURE=0`, at which a night scene is bright enough for old samples to be dropped
/// behind what moves.
fn exposure_scale(auto: bool, rr: bool, who: crate::brightness::Who) -> f32 {
    if who == crate::brightness::Who::Night && !auto && !rr { 8.0 } else { 1.0 }
}

/// The title's pre-exposure as DLSS is given it: as it is where it is
/// finite and above 0, else 1. A NaN, an infinity, 0 or a negative value
/// darkens, blanks or flickers the picture DLSS returns; only an exact 0
/// was caught before.
fn usable_pre_exposure(pre_exposure: f32) -> f32 {
    if pre_exposure.is_finite() && pre_exposure > 0.0 { pre_exposure } else { 1.0 }
}

/// The render size a DLSS feature is made for: the context's largest render
/// size, no larger than the output (NGX refuses a feature that renders more
/// than it shows, which a context declared past its output asked for) and
/// no smaller than this dispatch's render size.
fn feature_render(max_render: [u32; 2], render: [u32; 2], output: [u32; 2]) -> [u32; 2] {
    std::array::from_fn(|i| max_render[i].min(output[i]).max(render[i]))
}

#[cfg(test)]
mod tests {
    #[test]
    fn dlss_gets_as_many_jitter_phases_as_nvidia_asks_for() {
        use super::{least_phases, phase_count};
        let told = |render, dlss, rr| phase_count(render, 2560).max(least_phases(dlss, rr));
        // DLAA, Quality, Performance: the others, DLSS, Ray Reconstruction.
        for (render, counts) in [(2560, [8, 16, 32]), (1707, [18, 18, 32]), (1280, [32, 32, 32])] {
            assert_eq!([told(render, false, false), told(render, true, false), told(render, true, true)], counts, "{render}");
            assert_eq!(told(render, false, true), counts[0], "Ray Reconstruction left on beside another upscaler");
        }
    }

    #[test]
    fn jitter_phases_are_rounded_up_as_nvidia_lists_them() {
        use super::phase_count;
        // Render widths for an output of 2560: Performance, Balanced, Quality, native.
        assert_eq!(phase_count(1280, 2560), 32);
        assert_eq!(phase_count(1485, 2560), 24);
        assert_eq!(phase_count(1707, 2560), 18);
        assert_eq!(phase_count(1712, 2560), 18);
        assert_eq!(phase_count(2560, 2560), 8);
        // Exact ratios stay exact, a hair over goes up, and nothing overflows.
        assert_eq!(phase_count(1280, 3840), 72);
        assert_eq!(phase_count(1478, 2560), 25);
        assert_eq!(phase_count(1, u32::MAX), i32::MAX);
    }

    #[test]
    fn a_short_miss_of_ray_reconstruction_keeps_its_last_picture() {
        let last = super::RrPicture { dispatch: 100, present: 200, output: 1 };
        assert!(last.stays(8, 101, 201, 1, false) && last.stays(8, 102, 202, 1, false));
        // Three presents on; one dispatch on, but behind a loading screen.
        assert!(!last.stays(8, 103, 203, 1, false) && !last.stays(60, 101, 410, 1, false));
        // Another texture, Super Resolution there, off, too many dispatches,
        // the picture of this very dispatch, a count that went back.
        assert!(!last.stays(8, 101, 201, 2, false) && !last.stays(8, 101, 201, 1, true));
        assert!(!last.stays(0, 101, 201, 1, false) && !last.stays(8, 109, 201, 1, false));
        assert!(!last.stays(8, 100, 200, 1, false) && !last.stays(8, 101, 199, 1, false));
    }

    /// Super Resolution's feature beside ray reconstruction's: on a card with room to spare alone.
    #[test]
    fn super_resolution_stays_beside_ray_reconstruction_where_there_is_room() {
        use super::stays_beside;
        let gb = |n: u64| n << 30;
        assert!(stays_beside(Some((gb(7), gb(11)))));
        // A card of 8 GB that is full, or over: as before.
        assert!(!stays_beside(Some((gb(7) - (256 << 20), gb(7)))) && !stays_beside(Some((gb(8), gb(7)))));
        assert!(!stays_beside(None) && !stays_beside(Some((u64::MAX, gb(7)))));
        // One kept that has had nothing for a while is no upscaler at hand: the last picture stays first.
        let sr = History::default();
        sr.evaluated(100, 1, 0);
        assert!(!sr.needs_reset(101, false, 10) && sr.needs_reset(140, false, 10));
    }

    use super::{History, Preset, asked_preset, newer_model_of, parse_negate_jitter, parse_preset, perf_quality, preset_for, preset_name, rr_preset_for};
    use super::{MaskPlan, mask_plan, parse_reactive, texture_state};

    #[test]
    fn the_reactive_mask_switch_is_on_for_1_only() {
        assert!(parse_reactive(Some("1")));
        assert!(parse_reactive(Some(" 1 ")));
        for off in [None, Some(""), Some("0"), Some("2"), Some("true"), Some("yes")] {
            assert!(!parse_reactive(off), "{off:?}");
        }
    }

    #[test]
    fn the_reactive_mask_dispatch_offsets_follow_the_other_resources() {
        // Each `FfxApiResource` 0x30 bytes, its state at 0x28: after the
        // exposure (0xA8), before the transparency mask (0x108).
        assert_eq!(std::mem::size_of::<crate::ffx::Resource>(), 0x30);
        assert_eq!(super::REACTIVE_AT, 0xA8 + 0x30);
        assert_eq!(super::REACTIVE_STATE_AT, 0xD8 + 0x28);
    }

    #[test]
    fn no_reactive_mask_gives_nothing() {
        const COMPUTE_READ: u32 = 1 << 2;
        // Off, none named, no host copy: nothing, whatever the state.
        assert_eq!(mask_plan(false, true, true, false, COMPUTE_READ), MaskPlan::Skip);
        assert_eq!(mask_plan(true, false, false, false, COMPUTE_READ), MaskPlan::Skip);
        assert_eq!(mask_plan(true, true, false, false, COMPUTE_READ), MaskPlan::Skip);
        // A state no texture is in: nothing, and nothing moved.
        for state in [0, 1 << 6, 1 << 7, (1 << 1) | (1 << 2), (1 << 0) | (1 << 8), 0x8000_0004] {
            assert_eq!(texture_state(state), None, "{state:#x}");
            assert_eq!(mask_plan(true, true, true, false, state), MaskPlan::Skip, "{state:#x}");
        }
    }

    #[test]
    fn a_reactive_mask_is_moved_only_out_of_a_state_dlss_cannot_read() {
        // Non-pixel shader resource already (alone or with other reads): as it stands.
        for state in [1 << 2, (1 << 2) | (1 << 3), (1 << 2) | (1 << 4)] {
            assert_eq!(mask_plan(true, true, true, false, state), MaskPlan::AsIs, "{state:#x}");
        }
        // A placed alias: its copy rests in common, never the title's state.
        assert_eq!(mask_plan(true, true, true, true, 1 << 1), MaskPlan::AsIs);
        // Else moved from the legacy state the title's names.
        for (state, legacy) in [(1 << 0, 0), (1 << 1, 0x8), (1 << 3, 0x80), (1 << 4, 0x800), (1 << 5, 0x400), (1 << 8, 0x4), (1 << 9, 0x10)] {
            assert_eq!(mask_plan(true, true, true, false, state), MaskPlan::Moved(legacy), "{state:#x}");
        }
    }
    use super::{feature_render, usable_pre_exposure};
    use super::{report_due, sane_inputs_if, sanitized};

    #[test]
    fn non_finite_inputs_are_replaced_and_counted_per_field() {
        let bad = ([f32::NAN, f32::INFINITY], [f32::NEG_INFINITY, 0.0], f32::NAN);
        let ((j, s, t), n) = sanitized(bad.0, bad.1, bad.2);
        assert_eq!((j, s, t), ([0.0, 0.0], [1.0, 1.0], 16.667));
        assert_eq!(n, [2, 2, 1]);
        let ((j, s, t), n) = sanitized([0.25, f32::NAN], [-0.0, f32::NAN], -1.0);
        assert_eq!((j, s, t), ([0.25, 0.0], [1.0, 1.0], 16.667));
        assert_eq!(n, [1, 2, 1]);
        assert_eq!(sanitized([0.0; 2], [1.0; 2], f32::INFINITY).1, [0, 0, 1]);
    }

    #[test]
    fn normal_inputs_pass_to_the_bit() {
        let jitter = [-0.4375, 0.062_5];
        let scale = [-1.0, 0.5];
        for frame in [0.0, 8.3, 16.667, 1000.0] {
            let ((j, s, t), n) = sanitized(jitter, scale, frame);
            assert_eq!(n, [0, 0, 0]);
            assert_eq!(j.map(f32::to_bits), jitter.map(f32::to_bits));
            assert_eq!(s.map(f32::to_bits), scale.map(f32::to_bits));
            assert_eq!(t.to_bits(), frame.to_bits());
        }
        // A negative scale (flipped vectors) and a zero jitter are the title's.
        assert_eq!(sanitized([0.0, -0.0], [-2.0, 3.0], 1.0).1, [0, 0, 0]);
    }

    #[test]
    fn with_the_switch_off_the_inputs_are_as_before() {
        let (j, s, t) = sane_inputs_if(false, [f32::NAN, 1.0], [0.0, f32::NAN], f32::NAN).0;
        assert!(j[0].is_nan() && j[1] == 1.0 && s[0] == 0.0 && s[1].is_nan() && t.is_nan());
        assert_eq!(sane_inputs_if(false, [f32::NAN; 2], [0.0; 2], f32::NAN).1, [0, 0, 0]);
        let (sane, n) = sane_inputs_if(true, [f32::NAN, 1.0], [0.0, f32::NAN], f32::NAN);
        assert_eq!((sane, n), (([0.0, 1.0], [1.0, 1.0], 16.667), [1, 2, 1]));
    }

    #[test]
    fn the_switch_is_on_by_default_and_off_for_0() {
        use std::ffi::OsStr;
        let on = |v: Option<&str>| {
            leonida_core::switch::value_on("LEONIDA_DLSS_SANE_INPUTS", v.map(OsStr::new))
                || v.is_none()
        };
        assert!(on(None));
        assert!(on(Some("1")));
        assert!(!on(Some("0")));
        assert!(!on(Some("0 ")));
    }

    #[test]
    fn a_report_is_due_at_most_once_in_60_s() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        assert!(report_due(None, t0));
        assert!(!report_due(Some(t0), t0 + Duration::from_secs(59)));
        assert!(report_due(Some(t0), t0 + Duration::from_secs(60)));
    }

    #[test]
    fn the_title_s_exposure_request_is_kept_unless_super_resolution_is_told_not_to() {
        use super::finds_exposure;
        for (title, given) in [(true, true), (true, false), (false, true), (false, false)] {
            assert!(!finds_exposure(false, title, given, false), "{title} {given}");
            // The switch brings back the title's request, or the missing texture's.
            let asked = title || !given;
            assert_eq!(finds_exposure(false, title, given, true), asked);
            assert_eq!(finds_exposure(true, title, given, false), asked);
            assert_eq!(finds_exposure(true, title, given, true), asked);
        }
    }

    #[test]
    fn the_colour_is_taken_as_brighter_only_where_super_resolution_does_not_find_the_exposure() {
        use super::exposure_scale;
        use crate::brightness::Who;
        assert_eq!([Who::Night, Who::Ours, Who::Dlss].map(|who| exposure_scale(false, false, who)), [8.0, 1.0, 1.0]);
        for (auto, rr) in [(true, false), (true, true), (false, true)] {
            assert_eq!(exposure_scale(auto, rr, Who::Night), 1.0, "{auto} {rr}");
        }
    }

    #[test]
    fn dlss_gets_a_finite_positive_pre_exposure_or_1() {
        assert_eq!(usable_pre_exposure(0.5), 0.5);
        assert_eq!(usable_pre_exposure(3.0), 3.0);
        for bad in [0.0, -0.0, -2.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(usable_pre_exposure(bad), 1.0, "{bad}");
        }
    }

    #[test]
    fn a_feature_renders_no_more_than_its_output_and_no_less_than_the_dispatch() {
        // The context's largest render size, under the output.
        assert_eq!(feature_render([1707, 960], [1280, 720], [2560, 1440]), [1707, 960]);
        // A context declared past its output: the output.
        assert_eq!(feature_render([3840, 2160], [1707, 960], [2560, 1440]), [2560, 1440]);
        // A dispatch past the context's largest: the dispatch's.
        assert_eq!(feature_render([1280, 720], [1707, 960], [2560, 1440]), [1707, 960]);
        // Native.
        assert_eq!(feature_render([2560, 1440], [2560, 1440], [2560, 1440]), [2560, 1440]);
    }

    const NGX_SUCCESS: u32 = 1;
    const NGX_FAIL: u32 = 0xBAD0_0000;

    /// `LEONIDA_DLSS_PATH` names the folder of `nvngx_dlss.dll`.
    #[test]
    #[ignore = "needs an NVIDIA RTX card and LEONIDA_DLSS_PATH"]
    fn ngx_says_what_a_feature_holds_on_the_card() {
        use super::*;
        println!("{}", prepare().expect("NGX"));
        let ngx = ngx().expect("NGX ready");
        assert_eq!({ let _held = lock(); features_bytes(ngx, false) }.unwrap_or_default(), 0, "no feature made yet");
        let ctx = Context {
            flags: FFX_HDR | FFX_DEPTH_INVERTED,
            max_render: [1712, 960],
            max_upscale: [2560, 1440],
            feature: Mutex::new(None),
            rr_feature: Mutex::new(None),
            dispatches: AtomicU64::new(0),
            refused: Mutex::new(None),
            outgoing: model::Outgoing::default(),
            last_rr: Mutex::new(None),
            fsr: OnceLock::new(),
            xess: None,
        };
        let host = crate::host::host().expect("a device");
        for (render, output) in [([1712, 960], [2560, 1440]), ([1920, 1080], [3840, 2160])] {
            let list = host.new_list().expect("a list");
            let made = {
                let _held = lock();
                make_feature(ngx, &ctx, list.list.as_raw(), render, output, false, false)
            };
            let feature = made_on(&list, made).expect("a feature");
            list.close();
            host.execute(&[&list]);
            let held = { let _held = lock(); features_bytes(ngx, false) }.expect("a count");
            println!("{render:?} to {output:?}: {} MB by NGX's count ({:?} said at its making)", held >> 20, card_bytes().map(|b| b >> 20));
            assert!((20 << 20..2 << 30).contains(&held), "{held}");
            assert_eq!(card_bytes(), Some(held));
            drop(feature);
        }
    }

    #[test]
    fn a_feature_lives_as_long_as_the_list_it_was_made_on_used_or_not() {
        let (list, _log) = crate::host::pix_test_support::mock_host_list();
        assert!(super::made_on::<u32>(&list, None).is_none());
        let made = super::made_on(&list, Some(7u32)).unwrap();
        let alive = std::sync::Arc::downgrade(&made);
        // The decode failed: the frame and the context let go of it, the list has not run.
        drop(made);
        assert_eq!(alive.strong_count(), 1);
        drop(list);
        assert_eq!(alive.strong_count(), 0);
    }

    #[test]
    fn a_third_feature_waits_for_the_first_to_go_and_never_for_ever() {
        use super::one_more_waits;
        // The first of all, and one that replaces another, as before.
        assert!(!one_more_waits(0, 0, 3000) && !one_more_waits(1, 0, 3000));
        // Changed again before that one went.
        assert!(one_more_waits(2, 0, 3000) && one_more_waits(3, 2999, 3000));
        assert!(!one_more_waits(1, 200, 3000), "it went");
        assert!(!one_more_waits(2, 3000, 3000), "held for good by a list that never runs");
        assert!(!one_more_waits(5, 0, 0), "the switch");
    }

    #[test]
    fn negate_jitter_flag_trims_environment_whitespace() {
        assert!(parse_negate_jitter(Some("negate")));
        assert!(parse_negate_jitter(Some(" negate \r\n")));
        assert!(!parse_negate_jitter(None));
        assert!(!parse_negate_jitter(Some("")));
        assert!(!parse_negate_jitter(Some("on")));
        assert!(!parse_negate_jitter(Some("negated")));
    }

    #[test]
    fn negate_jitter_word_ignores_case() {
        assert!(parse_negate_jitter(Some("NEGATE")));
        assert!(parse_negate_jitter(Some(" Negate\r")));
    }

    #[test]
    fn a_missed_dispatch_resets_history_once() {
        let history = History::default();
        assert!(history.needs_reset(1, false, 0));
        history.evaluated(1, NGX_SUCCESS, 0);
        assert!(!history.needs_reset(2, false, 0));
        // Dispatch 2 has no host list or input, so NGX never sees it.
        assert!(history.needs_reset(3, false, 0));
        history.evaluated(3, NGX_SUCCESS, 0);
        assert!(!history.needs_reset(4, false, 0));
    }

    #[test]
    fn a_failed_camera_cut_is_retried_on_the_next_evaluation() {
        let history = History::default();
        history.evaluated(1, NGX_SUCCESS, 0);
        assert!(history.needs_reset(2, true, 0));
        history.evaluated(2, NGX_FAIL, 0);
        assert!(history.needs_reset(3, false, 0));
        history.evaluated(3, NGX_FAIL, 0);
        assert!(history.needs_reset(4, false, 0));
        history.evaluated(4, NGX_SUCCESS, 0);
        assert!(!history.needs_reset(5, false, 0));
        assert!(History::default().needs_reset(5, false, 0));
    }

    #[test]
    fn only_a_history_a_dispatch_does_not_follow_counts_as_skipped() {
        let history = History::default();
        // A new feature and one whose evaluation failed have no history to skip from.
        assert!(!history.skipped(1));
        history.evaluated(1, NGX_SUCCESS, 0);
        assert!(!history.skipped(2));
        assert!(history.skipped(3));
        history.evaluated(3, NGX_FAIL, 0);
        assert!(!history.skipped(4));
    }

    #[test]
    fn a_history_left_for_over_a_second_restarts_once() {
        let history = History::default();
        history.evaluated(1, NGX_SUCCESS, 5_000);
        // The next dispatch within the second follows on.
        assert!(!history.stale(5_900));
        assert!(!history.needs_reset(2, false, 5_900));
        // A menu kept the title from upscaling for a second and a half.
        assert!(history.stale(6_500));
        assert!(history.needs_reset(2, false, 6_500));
        history.evaluated(2, NGX_SUCCESS, 6_500);
        assert!(!history.needs_reset(3, false, 6_530));
        // No history, nothing stale.
        assert!(!History::default().stale(1_000_000));
    }

    #[test]
    fn the_dlss_preset_is_a_letter_or_a_number_ngx_knows_else_refused() {
        // Unset or blank: K, nothing to say.
        for value in [None, Some(""), Some("  "), Some("\t")] {
            assert_eq!(parse_preset(value), Ok(11), "{value:?}");
        }
        assert_eq!(parse_preset(Some("L")), Ok(12));
        assert_eq!(parse_preset(Some(" k ")), Ok(11));
        assert_eq!(parse_preset(Some("13")), Ok(13));
        assert_eq!(parse_preset(Some("0")), Ok(0));
        assert_eq!(parse_preset(Some("15")), Ok(15));
        assert_eq!(asked_preset(Some(" Auto ")), Ok(Preset::ByMode));
        assert_eq!(asked_preset(None), Ok(Preset::Fixed(11)));
        assert_eq!(asked_preset(Some("m")), Ok(Preset::Fixed(13)));
        assert_eq!(asked_preset(Some("automatic")), Err("automatic"));
        // Refused, with the trimmed value for the warning: the caller asks K.
        assert_eq!(parse_preset(Some("Z")), Err("Z"));
        assert_eq!(parse_preset(Some(" z ")), Err("z"));
        assert_eq!(parse_preset(Some("KL")), Err("KL"));
        assert_eq!(parse_preset(Some("16")), Err("16"));
        assert_eq!(parse_preset(Some("99")), Err("99"));
        assert_eq!(parse_preset(Some("-1")), Err("-1"));
        assert_eq!(parse_preset(Some("1.5")), Err("1.5"));
    }

    #[test]
    fn ray_reconstruction_has_a_preset_of_its_own_and_f_needs_its_driver() {
        for raw in [None, Some(""), Some("  "), Some("E"), Some(" e "), Some("5"), Some("Z")] {
            assert_eq!(rr_preset_for(raw, || panic!("no probe needed")), (5, None), "{raw:?}");
        }
        for (raw, hint) in [("0", 0), ("d", 4), ("4", 4)] {
            assert_eq!(rr_preset_for(Some(raw), || panic!("no probe needed")), (hint, None));
        }
        for raw in ["F", " f ", "6"] {
            for (driver, expected) in [
                (None, (6, None)),
                (Some(0), (6, None)),
                (Some(58_000), (6, None)),
                (Some(62_140), (6, None)),
                (Some(57_999), (5, Some(57_999))),
            ] {
                assert_eq!(rr_preset_for(Some(raw), || driver), expected, "{raw} with {driver:?}");
            }
        }
    }

    #[test]
    fn the_pill_names_dlss_4_5_for_its_models_l_and_m_only() {
        assert!(!newer_model_of(None, || true), "K when unset");
        for value in ["M", " l ", "12", "13"] {
            assert!(newer_model_of(Some(value), || false), "{value:?}");
        }
        for value in [Some("K"), Some("J"), Some("0"), Some("11"), Some("O")] {
            assert!(!newer_model_of(value, || true), "{value:?}");
        }
        for made in [false, true] {
            assert_eq!(newer_model_of(Some("auto"), || made), made, "that of the last feature made");
        }
    }

    #[test]
    fn auto_takes_nvidia_s_model_for_the_quality_on_cards_made_for_it() {
        use crate::mfg::Arch;
        // DLAA, Quality, Balanced, Performance, Ultra Performance.
        let ratios = [1.0, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0];
        let names = |arch| ratios.map(|r| preset_name(preset_for(arch, perf_quality(r))));
        for arch in [Arch::Ada, Arch::Blackwell] {
            assert_eq!(names(arch), ["K", "K", "K", "M", "L"], "{arch:?}");
        }
        for arch in [Arch::AmpereTuring, Arch::Other] {
            assert_eq!(names(arch), ["K"; 5], "{arch:?}");
        }
        // One asked for holds at every quality.
        for r in ratios {
            assert_eq!(Preset::Fixed(5).at(perf_quality(r)), 5);
        }
    }
}

/// The report's line (diagnostics builds): what was counted since the last.
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) {
    crate::rr::report();
    crate::regeneration::report();
    if ![DLSS, FSR, DITTO, XESS].into_iter().any(ready) {
        return;
    }
    let per = |v: &AtomicU64| v.swap(0, Relaxed) as f64 / frames;
    let jitter = JITTER.lock().unwrap_or_else(|e| e.into_inner()).take();
    let jitter = jitter.map_or("none".to_owned(), |j| format!("x {:.3}..{:.3}, y {:.3}..{:.3}", j[0], j[1], j[2], j[3]));
    let s: Vec<u32> = SIZES.iter().map(|v| v.load(Relaxed)).collect();
    let pre = PRE_EXPOSURE.lock().unwrap_or_else(|e| e.into_inner()).take();
    let pre = pre.map_or("none".to_owned(), |(p, bad)| format!("{}..{}, {bad} not finite", p[0], p[1]));
    let (fsr, xess) = (crate::fsr::report(frames), crate::xess::report(frames));
    tracing::debug!(
        "  upscaler (LEONIDA_UPSCALER) per frame: DLSS {:.2} evaluated, {:.2} failed, {:.2} resets, {:.2} dispatches \
         with nothing recorded (no host list or resource), {:.2} without an exposure texture; {fsr}; {xess}; queries {:.2} \
         phase counts, {:.2} jitters, {:.2} memory, {:.2} other; jitter passed {jitter}; pre-exposure passed {pre}; \
         last render {}x{}, output {}x{}; since the start {} DLSS features made, {} released, {} mode picks answered \
         with FidelityFX",
        per(&EVALUATED),
        per(&FAILED),
        per(&RESETS),
        per(&SKIPPED),
        per(&NO_EXPOSURE),
        per(&QUERIES[0]),
        per(&QUERIES[1]),
        per(&QUERIES[2]),
        per(&QUERIES[3]),
        s[0],
        s[1],
        s[2],
        s[3],
        CREATED.load(Relaxed),
        RELEASED.load(Relaxed),
        FORCED.load(Relaxed),
    );
}

#[cfg(test)]
mod reset_later_tests {
    use super::{AMD, DLSS, FSR, NOT_TAKEN, OWN, XESS, Room, STANDS, due, feature_needs, no_room, reset_later_for, scale_of, waits_in};
    use std::ffi::OsStr;

    const NVIDIA: u32 = 0x10DE;

    #[test]
    fn unset_waits_on_amd_alone() {
        assert!(reset_later_for(None, Some(AMD)));
        assert!(!reset_later_for(None, Some(NVIDIA)));
        assert!(!reset_later_for(None, None));
        assert!(reset_later_for(Some(OsStr::new(" auto ")), Some(AMD)));
    }

    #[test]
    fn a_feature_of_another_kind_is_counted_by_the_output_or_as_measured() {
        let of = |upscaler: u32| u64::from(upscaler) << super::UPSCALER_SHIFT;
        let size = |w: u64, h: u64| w << 32 | h;
        let mb = |to, output, cost| feature_needs(of(OWN), of(to), output, cost) >> 20;
        assert_eq!([mb(DLSS, size(2560, 1440), 0), mb(FSR, size(3840, 2160), 0)], [400, 901]);
        assert_eq!(mb(DLSS, size(2560, 1440), 700 << 20), 700);
        // XeSS's own, whatever DLSS's was measured to take.
        assert_eq!([mb(XESS, size(2560, 1440), 700 << 20), mb(XESS, size(1920, 1080), 0)], [130, 73]);
        assert_eq!([mb(OWN, size(2560, 1440), 0), feature_needs(of(DLSS), of(DLSS), size(2560, 1440), 1)], [0, 0]);
    }

    /// The menu says which row waits for room: the upscaler's when it changes, else its mode's; and nothing of a
    /// choice taken, of one the card has room for, or before the title's first question.
    #[test]
    fn the_row_that_waits_for_room_is_the_one_that_changed() {
        let of = |upscaler: u32, scale: f32| u64::from(upscaler) << super::UPSCALER_SHIFT | u64::from(scale.to_bits());
        let (quality, native) = (of(DLSS, 0.667), of(DLSS, 1.0));
        assert_eq!(waits_in(native, quality, |_| true), Some(false));
        assert_eq!(waits_in(of(FSR, 1.0), quality, |_| true), Some(true));
        assert_eq!(waits_in(native, quality, |_| false), None);
        assert_eq!(waits_in(quality, quality, |_| true), None);
        assert_eq!(waits_in(native, NOT_TAKEN, |_| true), None);
    }

    #[test]
    fn a_choice_is_taken_once_it_stands_and_never_with_no_room() {
        let of = |scale: f32| u64::from(DLSS) << super::UPSCALER_SHIFT | u64::from(scale.to_bits());
        let (quality, balanced, performance, native) = (of(0.667), of(0.58), of(0.5), of(1.0));
        let (looks, began) = (std::cell::Cell::new(0), std::time::Instant::now());
        let at = |stands: u32, asked, fits: bool| {
            due(asked, quality, began + STANDS * stands, |asks| {
                assert!(!asks, "there at once, or refused at once");
                looks.set(looks.get() + 1);
                if fits { Room::There } else { Room::No }
            })
        };
        assert!(!at(0, balanced, true), "on the way to another");
        assert!(!at(1, performance, true), "the time counts from the last choice");
        assert!(at(2, performance, true) && at(3, performance, false) && looks.get() == 2, "one look at a choice");
        assert!(!at(3, native, false) && !at(9, native, true) && no_room(native) && !no_room(performance));
        assert!(!at(9, quality, true) && !no_room(native) && looks.get() == 3, "what was taken needs no look");
        assert!(!at(10, native, true) && at(11, native, true) && looks.get() == 4, "chosen again, looked at again");
        assert!(!at(12, quality, false));
        // Room that has to come is asked for once the choice stands, until it is there or refused.
        let asks = std::cell::Cell::new(0);
        let coming = |stands: u32, asked, then: Room| {
            due(asked, quality, began + STANDS * stands, |ask| {
                asks.set(asks.get() + u32::from(ask));
                if ask { then } else { Room::Coming }
            })
        };
        assert!(!coming(20, native, Room::There) && !no_room(native) && asks.get() == 0);
        assert!(!coming(21, native, Room::Coming) && !coming(22, native, Room::Coming) && !no_room(native) && asks.get() == 2);
        assert!(coming(23, native, Room::There) && coming(24, native, Room::No) && asks.get() == 3, "found is found");
        assert!(!coming(30, balanced, Room::No) && !coming(31, balanced, Room::No) && no_room(balanced));
        assert!(!coming(32, balanced, Room::There) && asks.get() == 4, "refused once");
        assert!(!at(33, quality, false));
        assert_eq!(scale_of(quality), Some(0.667));
        assert_eq!(scale_of(u64::from(OWN) << super::UPSCALER_SHIFT | 7), None);
    }

    #[test]
    fn set_values_hold_on_every_card() {
        for on in ["1", "on", "TRUE", " yes "] {
            assert!(reset_later_for(Some(OsStr::new(on)), Some(NVIDIA)), "{on}");
        }
        for off in ["0", "off", "False", " no "] {
            assert!(!reset_later_for(Some(OsStr::new(off)), Some(AMD)), "{off}");
        }
    }
}

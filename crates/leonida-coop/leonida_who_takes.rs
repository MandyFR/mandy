// Who takes the host's things away at a guest's: included into `hook.rs`. Written for Leonida.
//
// Of the cars made here for the host's streets two in three were gone a few seconds after, and made again: the log said that the
// title had taken them, which was no more than that they were not in its table any more. Whoever has the title take an entity
// away, its own code or ours, does it by one function, that puts it on a list; and the list is gone through by another, that
// some of the title's parts call at once. Both are listened to here: who called, for each entity. And how each of the host's
// things was is noted at every update, for afterwards nothing is left to look at.

pub(crate) const TAKE_AWAY_PROLOGUE: PrologueKey<14> = PrologueKey::new("take_away", 0x4f0f_58c9_272e_b3bf);
pub(crate) const TAKE_VEHICLE_NOW_PROLOGUE: PrologueKey<14> = PrologueKey::new("take_vehicle_now", 0x9156_eca3_28bb_720d);
static TAKE_AWAY_HOOK: [Mutex<Option<ActiveInlineHookN<14>>>; 2] = [const { Mutex::new(None) }; 2];
static TAKE_AWAY_TRAMP: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
type TakesAway = extern "system" fn(u64, u64) -> u64;

/// So many of the calls to it are kept, and of each the callers of the callers up to so many.
const TAKEN_KEPT: usize = 512;
const CALLERS: usize = 8;
/// One line for each that went, up to so many in ten seconds, and one that counts them all.
const WENT_SAID_MOST: u32 = 40;
const WENT_SAID_EVERY_MS: u64 = 10_000;

/// The title was asked to take `entity` away, which had `number`: by whom.
#[derive(Clone, Copy, Debug)]
struct AskedToGo {
    entity: u64,
    number: u32,
    ms: u64,
    /// It was taken off the list, or at once.
    now: bool,
    callers: [usize; CALLERS],
}

/// How one of the host's things was at the last update at which it was there.
#[derive(Clone, Copy, Debug)]
struct WasLike {
    entity: u64,
    number: u32,
    made_ms: u64,
    ms: u64,
    sort: u8,
    /// The state it had and the one asked for; its marks, if it is a vehicle.
    states: (u16, u16),
    marks: [u32; 2],
    at: [f32; 3],
    /// Where the host has it.
    host: [f32; 3],
    falls: f32,
    hidden: bool,
    driven: bool,
}

#[derive(Debug, Default)]
struct WhoTakes {
    asked: std::collections::VecDeque<AskedToGo>,
    ours: std::collections::VecDeque<(u64, u32, &'static std::panic::Location<'static>, u64)>,
    was: std::collections::BTreeMap<(bool, u32), WasLike>,
    by: std::collections::BTreeMap<String, u32>,
    said: u32,
    said_ms: u64,
    /// The host's cars that are wrecks here alone, by their number here, of which that was said.
    wrecks: std::collections::BTreeSet<u32>,
    /// Those the host has no more, or says no more of, since the last line: how many, within 100 m of this player, within 200,
    /// and how many of these the camera looked at.
    unsaid: [u32; 4],
}

static WHO_TAKES: Mutex<Option<WhoTakes>> = Mutex::new(None);

fn who_takes<R>(f: impl FnOnce(&mut WhoTakes) -> R) -> R {
    f(WHO_TAKES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

/// A measure, for who looks for why a car goes: nobody is listened to without `LEONIDA_ONLINE_WHO_TAKES=1`.
fn who_takes_is_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    cfg!(test) || leonida_is_asked_for(&ON, "LEONIDA_ONLINE_WHO_TAKES")
}

/// Once, in a session.
fn ensure_who_takes_hooks(base: u64, rvas: &RvaTable) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if !who_takes_is_asked() {
            return;
        }
        let all = [
            (rvas.fn_destroy_entity, &TAKE_AWAY_PROLOGUE, take_away_detour as *const () as usize),
            (rvas.fn_destroy_vehicle_now, &TAKE_VEHICLE_NOW_PROLOGUE, take_vehicle_now_detour as *const () as usize),
        ];
        for (i, (rva, key, detour)) in all.into_iter().enumerate().filter(|(_, one)| one.0 != 0) {
            let mut slot = TAKE_AWAY_HOOK[i].lock().unwrap_or_else(|e| e.into_inner());
            if install_inline_hook_n((base + rva) as usize, key, detour, &mut slot, &TAKE_AWAY_TRAMP[i]).is_ok() {
                tracing::info!("online: {} is listened to", key.name);
            }
        }
    });
}

extern "system" fn take_away_detour(entity: u64, how: u64) -> u64 {
    note_asked_to_go(entity, false);
    // SAFETY: the title's own function, as it was before the hook; one that is called has been put in.
    let original: TakesAway = unsafe { std::mem::transmute(TAKE_AWAY_TRAMP[0].load(Ordering::Acquire)) };
    original(entity, how)
}

extern "system" fn take_vehicle_now_detour(entity: u64, how: u64) -> u64 {
    note_asked_to_go(entity, true);
    // SAFETY: as above.
    let original: TakesAway = unsafe { std::mem::transmute(TAKE_AWAY_TRAMP[1].load(Ordering::Acquire)) };
    original(entity, how)
}

/// On whatever thread of the title's that is. (A function of its own: the callers are counted from it.)
#[inline(never)]
fn note_asked_to_go(entity: u64, now: bool) {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    let kind = trainer::safe_read::<u8>(entity as usize + ENTITY_KIND);
    if !crate::coop::is_active() || !matches!(kind, Some(2 | 3)) {
        return;
    }
    let mut frames = [std::ptr::null_mut(); CALLERS];
    // SAFETY: fills at most so many return addresses. (This one's own and the detour's are left out.)
    let n = unsafe { RtlCaptureStackBackTrace(2, CALLERS as u32, frames.as_mut_ptr(), std::ptr::null_mut()) };
    let mut callers = [0; CALLERS];
    callers.iter_mut().zip(&frames[..usize::from(n)]).for_each(|(to, from)| *to = *from as usize);
    let number = trainer::safe_read::<u32>(entity as usize + UPDATED_ID).unwrap_or(0);
    let ms = hook_monotonic_ms();
    who_takes(|w| {
        if w.asked.len() >= TAKEN_KEPT {
            w.asked.pop_front();
        }
        w.asked.push_back(AskedToGo { entity, number, ms, now, callers });
    });
}

/// This engine has the title take these away: who asked for that here.
#[track_caller]
fn note_we_ask(all: &[(u64, u32)]) {
    if !who_takes_is_asked() || all.is_empty() {
        return;
    }
    let (from, ms) = (std::panic::Location::caller(), hook_monotonic_ms());
    who_takes(|w| {
        w.ours.extend(all.iter().map(|(entity, number)| (*entity, *number, from, ms)));
        let more = w.ours.len().saturating_sub(TAKEN_KEPT);
        w.ours.drain(..more);
    });
}

/// How one of the host's things is, at an update at which it is there. `host`: where the host has it.
fn note_how_it_is(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, host: [f32; 3], now_ms: u64) {
    if !who_takes_is_asked() {
        return;
    }
    let entity = slot.ent_ptr;
    let number = entity_number(rvas, entity);
    let states = States::of(entity as usize).map_or((0, 0), |s| (s.has, s.asked));
    let part = if slot.is_veh { PartsOf::of(base, rvas).vehicle.map_or(0, |part_of| part_of(number)) } else { 0 };
    let marks = if part > 0x10000 { trainer::safe_read::<[u32; 2]>((part + 0x6A0) as usize).unwrap_or([0; 2]) } else { [0; 2] };
    let at = trainer::read_entity_basis_and_pos(entity, rvas).map_or([0.0; 3], |(.., at)| at);
    let hidden = slot.is_veh && OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).contains(&(entity, number));
    let driven = slot.is_veh && slot.veh_flags & crate::coop::WORLD_ENT_FLAG_HAS_DRIVER != 0;
    let sort = read_entity_pop_type(entity, rvas);
    who_takes(|w| {
        let was = w.was.get(&(slot.is_veh, slot.net_id)).filter(|was| (was.entity, was.number) == (entity, number));
        let passed = was.map_or(0, |was| now_ms.saturating_sub(was.ms));
        let falls = was.filter(|_| passed > 0).map_or(0.0, |was| (was.at[2] - at[2]) * 1_000.0 / passed as f32);
        let made_ms = was.map_or(now_ms, |was| was.made_ms);
        w.was.insert((slot.is_veh, slot.net_id), WasLike { entity, number, made_ms, ms: now_ms, sort, states, marks, at, host, falls, hidden, driven });
    });
}

/// One of the host's things goes here because the host has it no more, or says no more of it.
fn went_unsaid(base: u64, rvas: &RvaTable, at: [f32; 3], player: [f32; 3]) {
    if !who_takes_is_asked() {
        return;
    }
    let away = on_the_map(at, player);
    let looks = away < 200.0 && trainer::read_camera_mat34(base, rvas).is_some_and(|(_, ahead, _, eye)| is_looked_at((eye, ahead), at));
    who_takes(|w| {
        let is = [true, away < 100.0, away < 200.0, looks];
        w.unsaid.iter_mut().zip(is).for_each(|(n, is)| *n += u32::from(is));
    });
}

/// Whether a camera, by where it is and where it looks, has `at` in view.
fn is_looked_at((eye, ahead): ([f32; 3], [f32; 3]), at: [f32; 3]) -> bool {
    let to: [f32; 3] = std::array::from_fn(|i| at[i] - eye[i]);
    let far = to.iter().map(|v| v * v).sum::<f32>().sqrt().max(0.01);
    (0..3).map(|i| to[i] * ahead[i]).sum::<f32>() / far > 0.7
}

/// In words: an address in the title's code, or in this program.
fn in_words(base: u64, size: u64, at: usize) -> String {
    match (at as u64).checked_sub(base).filter(|rva| *rva < size) {
        Some(rva) => format!("title+{rva:#x}"),
        None => leonida_loader::locate(at),
    }
}

/// How large the title's image is, by its own header.
fn title_size(base: u64) -> u64 {
    let head = trainer::safe_read::<u32>((base + 0x3C) as usize).filter(|at| *at < 0x1000);
    let size = head.and_then(|at| trainer::safe_read::<u32>((base + u64::from(at) + 0x50) as usize));
    size.map_or(0x1000_0000, u64::from)
}

/// One of the host's things is not in the title's tables any more, and nothing here has let go of it: who took it, and how it
/// was. `player`: where this player is.
fn say_who_took(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, player: [f32; 3], now_ms: u64) {
    say_why_it_went(base, rvas, slot, player, None, now_ms);
}

/// This engine has one of the host's things go, to make it anew: it is a wreck here, or dead, and at the host's it is not.
fn say_it_is_made_anew(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, player: [f32; 3], now_ms: u64) {
    let is = if slot.is_veh { "this engine, for it is a wreck here alone" } else { "this engine, for they are dead here alone" };
    say_why_it_went(base, rvas, slot, player, Some(is), now_ms);
}

fn say_why_it_went(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, player: [f32; 3], by: Option<&str>, now_ms: u64) {
    if !who_takes_is_asked() {
        return;
    }
    let camera = trainer::read_camera_mat34(base, rvas).map(|(_, ahead, _, eye)| (eye, ahead));
    let hosts = crate::coop::leonida_hosts_place();
    if let Some(said) = who_took((base, title_size(base)), slot, (player, hosts), camera, by, now_ms) {
        tracing::info!(target: "leonida_coop::meter", "{said}");
    }
}

/// One of the host's cars is a wreck here, and none at the host's: said when that is first seen, with what it did then and what
/// stood nearest to it.
fn say_what_wrecked(base: u64, rvas: &RvaTable, slot: &CoopWorldSyncSlot, player: [f32; 3], now_ms: u64) {
    let number = entity_number(rvas, slot.ent_ptr);
    if !who_takes_is_asked() || !who_takes(|w| w.wrecks.insert(number)) {
        return;
    }
    let Some(was) = who_takes(|w| w.was.get(&(true, slot.net_id)).copied().filter(|was| was.number == number)) else { return };
    let beside = trainer::find_nearby_entities_in_pool(base, rvas, rvas.vehicle_pool, was.at, 12.0, &[slot.ent_ptr], 1);
    let beside = beside.first().map_or("no vehicle within 12 m of it".to_owned(), |(away, other)| {
        format!("{} {away:.1} m from it", if made_here(rvas, *other) { "one made for the session" } else { "one of this game's own" })
    });
    tracing::info!(
        target: "leonida_coop::meter",
        "online: the host's car {:#x} is a wreck here alone, {:.1} s after it was made: {:.1} m beside where the host has it and {:+.1} m over that, going \
         down at {:.1} m/s; the host's goes {:.1} m/s; {beside}; {:.0} m from this player; on fire {}",
        slot.net_id,
        now_ms.saturating_sub(was.made_ms) as f32 * 0.001,
        on_the_map(was.at, was.host),
        was.at[2] - was.host[2],
        was.falls,
        dist3m(slot.last_vel, [0.0; 3]),
        on_the_map(was.at, player),
        is_entity_on_fire_safe(base, rvas, slot.ent_ptr),
    );
}

/// That, in words, if it is to be said. `title`: where its image is, and how large; `camera`: where it is and where it looks.
fn who_took(
    title: (u64, u64),
    slot: &CoopWorldSyncSlot,
    (player, hosts): ([f32; 3], Option<[f32; 3]>),
    camera: Option<([f32; 3], [f32; 3])>,
    by: Option<&str>,
    now_ms: u64,
) -> Option<String> {
    who_takes(|w| {
        let Some(was) = w.was.remove(&(slot.is_veh, slot.net_id)) else { return None };
        let one = (was.entity, was.number);
        let ours = w.ours.iter().rev().find(|o| (o.0, o.1) == one).copied();
        let mut asked: Vec<AskedToGo> = w.asked.iter().filter(|a| (a.entity, a.number) == one).copied().collect();
        asked.truncate(3);
        let words = |a: &AskedToGo| a.callers.iter().take_while(|at| **at != 0).map(|at| in_words(title.0, title.1, *at)).collect::<Vec<_>>().join(" < ");
        w.wrecks.remove(&was.number);
        let by = match (&ours, asked.first()) {
            _ if by.is_some() => by.unwrap_or_default().to_owned(),
            (Some((.., from, _)), _) => format!("this engine at {}:{}", from.file().rsplit(['/', '\\']).next().unwrap_or_default(), from.line()),
            (None, Some(first)) => words(first),
            (None, None) => "nobody that was heard".to_owned(),
        };
        // (Counted by the nearest callers: that is the part of the title's that decides.)
        let short = by.split(" < ").take(3).collect::<Vec<_>>().join(" < ");
        *w.by.entry(short).or_default() += 1;
        w.said += 1;
        (w.said <= WENT_SAID_MOST).then(|| {
            let looks = camera.map(|camera| is_looked_at(camera, was.at));
            let apart = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[1] - b[1]);
            let when = asked.iter().map(|a| format!("{} {} ms before", if a.now { "taken" } else { "asked for" }, now_ms.saturating_sub(a.ms))).collect::<Vec<_>>();
            format!(
                "online: the host's {} {:#x} (here {:#x}, number {:#x}) was taken by {by}; {}; it was there {:.1} s, last {} ms before; {:.0} m from \
                 this player, {} m from the host, where the camera looks: {}; {:.1} m beside where the host has it and {:+.1} m over that, going \
                 down at {:.1} m/s; sort {}, states {:#x}/{:#x}, marks {:#x} {:#x}, out of sight {}, driven there {}",
                if slot.is_veh { "car" } else { "passer-by" },
                slot.net_id,
                was.entity,
                was.number,
                if when.is_empty() { "asked for by nobody".to_owned() } else { when.join(", ") },
                was.ms.saturating_sub(was.made_ms) as f32 * 0.001,
                now_ms.saturating_sub(was.ms),
                apart(was.at, player),
                hosts.map_or("?".to_owned(), |hosts| format!("{:.0}", apart(was.at, hosts))),
                looks.map_or("?".to_owned(), |l| l.to_string()),
                apart(was.at, was.host),
                was.at[2] - was.host[2],
                was.falls,
                was.sort,
                was.states.0,
                was.states.1,
                was.marks[0],
                was.marks[1],
                was.hidden,
                was.driven,
            )
        })
    })
}

/// Every ten seconds: how many went, and by whom.
fn count_who_took(now_ms: u64) {
    let said = who_takes(|w| {
        if now_ms.saturating_sub(w.said_ms) < WENT_SAID_EVERY_MS {
            return None;
        }
        (w.said_ms, w.said) = (now_ms, 0);
        w.was.retain(|_, was| now_ms.saturating_sub(was.ms) < 60_000);
        let mut by: Vec<_> = std::mem::take(&mut w.by).into_iter().collect();
        by.sort_by_key(|one| std::cmp::Reverse(one.1));
        let [all, in_100, in_200, looked] = std::mem::take(&mut w.unsaid);
        (!by.is_empty() || all > 0).then(|| {
            let taken = by.iter().map(|(who, n)| format!("{n} by {who}")).collect::<Vec<_>>().join("; ");
            let taken = if taken.is_empty() { "nobody" } else { &taken };
            format!("{taken}. And {all} went for the host has them no more, {in_100} within 100 m of this player, {in_200} within 200, {looked} of these where the camera looks")
        })
    });
    if let Some(said) = said {
        tracing::info!(target: "leonida_coop::meter", "online, who took the host's things here in the last 10 s: {said}");
    }
}

#[cfg(test)]
mod leonida_who_takes_tests {
    use super::*;

    use super::fake_title::{BASE, Kind, title};

    /// Three cars of the host's go: one that the title took by a part of its own, one that this engine had taken, and one that
    /// nobody was heard of. The log has each with who it was and how it was.
    #[test]
    fn the_log_says_who_took_what_is_gone() {
        const HERE: [f32; 3] = [100.0, 100.0, 20.0];
        let t = title();
        t.player(HERE);
        *WHO_TAKES.lock().unwrap() = None;
        let slots: Vec<CoopWorldSyncSlot> = [0x51A1_0001, 0x51A1_0002, 0x51A1_0003].iter().enumerate().map(|(i, id)| {
            let mut slot = leonida_streets_tests::slot(*id, HERE);
            slot.ent_ptr = t.make(Kind::Vehicle, [HERE[0] + 10.0 * (i + 1) as f32, HERE[1], HERE[2] - 3.0]);
            slot
        }).collect();
        for ms in [10_000, 10_016, 12_500] {
            slots.iter().for_each(|slot| note_how_it_is(BASE, &t.table, slot, HERE, ms));
        }
        let number = |i: usize| entity_number(&t.table, slots[i].ent_ptr);
        let callers = [BASE as usize + 0x1234, BASE as usize + 0x5678, 0, 0, 0, 0, 0, 0];
        who_takes(|w| w.asked.push_back(AskedToGo { entity: slots[0].ent_ptr, number: number(0), ms: 12_400, now: false, callers }));
        let line = line!() + 1;
        note_we_ask(&[(slots[1].ent_ptr, number(1))]);
        let took = |i: usize, ms: u64| who_took((BASE, 0x1_0000), &slots[i], (HERE, Some([HERE[0] + 810.0, HERE[1], HERE[2]])), None, None, ms);
        let said: Vec<String> = (0..3).map(|i| took(i, 12_520).expect("one line for each")).collect();
        let has = |i: usize, words: &[&str]| words.iter().for_each(|w| assert!(said[i].contains(w), "{w}: {}", said[i]));
        has(0, &["car 0x51a10001", "taken by title+0x1234 < title+0x5678; asked for 120 ms before", "it was there 2.5 s, last 20 ms before"]);
        has(0, &["10 m from this player, 800 m from the host", "-3.0 m over that"]);
        has(1, &[&format!("taken by this engine at leonida_who_takes.rs:{line}")]);
        has(2, &["taken by nobody that was heard; asked for by nobody"]);
        // (Once: it is made anew, and that one is another.)
        assert!(took(0, 12_540).is_none());
        who_takes(|w| assert_eq!(w.by.values().copied().collect::<Vec<_>>(), [1, 1, 1]));
        // One that this engine makes anew is not the title's doing.
        note_how_it_is(BASE, &t.table, &slots[0], HERE, 13_000);
        let anew = who_took((BASE, 0x1_0000), &slots[0], (HERE, None), None, Some("this engine, for it is a wreck here alone"), 13_010).unwrap();
        assert!(anew.contains("was taken by this engine, for it is a wreck here alone"), "{anew}");
        *WHO_TAKES.lock().unwrap() = None;
    }

    #[test]
    #[ignore = "reads the title's executable"]
    fn the_two_are_where_the_table_has_them() {
        let path = std::env::var("LEONIDA_TITLE_EXE").expect("LEONIDA_TITLE_EXE");
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        assert_eq!(place_hook_tests::in_file(&file, table.fn_destroy_entity, &TAKE_AWAY_PROLOGUE), Ok(()));
        assert_eq!(place_hook_tests::in_file(&file, table.fn_destroy_vehicle_now, &TAKE_VEHICLE_NOW_PROLOGUE), Ok(()));
    }
}

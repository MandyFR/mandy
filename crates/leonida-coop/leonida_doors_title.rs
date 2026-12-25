// The doors of the world in the title: which there are around this PC's player, how far each stands open, and one that a
// friend moves. Included into `hook.rs`; whose word counts is in `leonida-mp` (`doors/keep.rs`), the way to the others in
// `leonida_doors.rs`. Written for Leonida.
//
// The title has some thousands of objects and a few dozen doors among them. They are not gone through at every update: a
// sixtieth of them is, so that each is looked at once a second, and of those only what stands within sixty metres is asked
// whether it is a door. The doors found are then read fifteen times a second.
//
// A door is moved by the title's own call for it, which opens none that is locked. It is not even asked for one that is
// locked here, or whose lock could not be read, and no lock is ever changed. The title brings the door to where it was
// said to be with its own movement; `LEONIDA_ONLINE_DOORS=placed` puts it there bit by bit, to compare.

use menyoo_mp_proto::doors::keep::{Here as DoorHere, Move as DoorMove, WATCHED as DOORS_WATCHED};

/// How far around the player doors are looked for, and how far one goes before it is let go.
const DOORS_WITHIN_M: f32 = 60.0;
const DOORS_LEAVE_M: f32 = 70.0;
const DOORS_READ_EVERY_MS: u64 = 66;
/// How near a player is to the middle of a door they stand in, on foot and in a vehicle.
const IN_A_DOOR_M: f32 = 2.0;
const DRIVES_THROUGH_M: f32 = 5.0;

/// In a door's component: what the title keeps of the door; and in that, its number and its flags, as
/// [`step_host_door_sync`] reads them, and how far it stands open now, a 16-bit float from -1 to 1.
const DOOR_DATA: u64 = 0x40;
const DOOR_KEY: u64 = 0x10;
const DOOR_FLAGS: u64 = 0x34;
const DOOR_OPENING: u64 = 0xEA;
/// The flags of a door that is locked, or that the title refuses to move.
const DOOR_HELD: u32 = 0x0038_0001;

/// The slots of the title's objects looked at in one update, of `all`.
fn object_slots_an_update(all: u32) -> u32 {
    (all / 60).max(64).min(all)
}

/// Whether the flags of a door say that it is free, and leave no doubt.
fn door_is_free(flags: u32) -> bool {
    flags & DOOR_HELD == 0
}

/// `LEONIDA_ONLINE_DOORS=placed`: a door is put where it is to be at every update, and not moved there by the title.
fn doors_are_placed() -> bool {
    static PLACED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PLACED.get_or_init(|| std::env::var("LEONIDA_ONLINE_DOORS").is_ok_and(|v| v.trim() == "placed"))
}

/// The title's calls for a door: its component by the object's number, and to have it stand open so far: at once or not,
/// and why.
#[derive(Clone, Copy)]
struct DoorCalls {
    component_of: extern "system" fn(u32) -> u64,
    open_to: extern "system" fn(u64, f32, u8, u8),
    to_side: Option<OpenToSide>,
}

/// What the call above comes down to once the title has chosen the side: `(component, as asked, as it is to be, at once,
/// how, why, 0, a speed)`. The call itself has many a door open away from this PC's player, whatever side it is asked for:
/// a friend's door opened to the other side for whoever stood across from them.
type OpenToSide = extern "system" fn(u64, f32, f32, u8, u8, u8, i32, *const trainer::Vec4A);
const OPEN_TO_SIDE: PrologueKey<34> = PrologueKey::new("door_open_to_side", 0x0cd2_d116_5699_b6cb);
/// How: as the call above gives it.
const BY_COMMAND: u8 = 2;

impl DoorCalls {
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        let at = |rva: u64| (rva != 0).then_some((base + rva) as usize);
        let (component, open) = (at(rvas.fn_get_door_comp)?, at(rvas.fn_door_set_open_ratio)?);
        let to_side = || {
            let at = at(rvas.leonida_rva(OPEN_TO_SIDE.name))?;
            let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| OPEN_TO_SIDE.matches(&code));
            // SAFETY: the title's own function, its first bytes just compared; or one of the tests.
            known.then(|| unsafe { std::mem::transmute::<usize, OpenToSide>(at) })
        };
        #[cfg(not(test))]
        let to_side = || {
            static FOUND: std::sync::OnceLock<Option<OpenToSide>> = std::sync::OnceLock::new();
            *FOUND.get_or_init(to_side)
        };
        // SAFETY: the title's own functions, as the engine calls them for a story's doors.
        unsafe {
            Some(Self {
                component_of: std::mem::transmute::<usize, extern "system" fn(u32) -> u64>(component),
                open_to: std::mem::transmute::<usize, extern "system" fn(u64, f32, u8, u8)>(open),
                to_side: to_side(),
            })
        }
    }

    /// A free door goes to `to`, and to that side.
    fn brings(&self, door: &DoorRead, to: f32, at_once: bool) {
        match self.to_side {
            Some(f) => {
                let still = trainer::Vec4A([0.0; 4]);
                f(door.component, to, to, u8::from(at_once), BY_COMMAND, 0, 0, &still);
            }
            None => (self.open_to)(door.data, to, u8::from(at_once), 0),
        }
    }
}

/// A door found: the object, its number, the door's own number, and how far it is from the player.
#[derive(Clone, Copy)]
struct KnownDoor {
    object: u64,
    number: u32,
    key: u64,
    away_m: f32,
    /// Where the title is bringing it.
    asked: Option<f32>,
    /// For the log: where it was asked to go last, and since when, until it is known whether it went.
    waits: Option<(f32, u64)>,
}

/// What the title has of it now.
struct DoorRead {
    component: u64,
    data: u64,
    pos: [f32; 3],
    /// How far it stands open; none when it is not free, or that is not sure.
    open: Option<f32>,
}

impl KnownDoor {
    /// None: the object is gone, or another is there.
    fn read(&self, reader: &mut trainer::FastSafeReader, rvas: &RvaTable, calls: &DoorCalls) -> Option<DoorRead> {
        let number = reader.read::<u32>((self.object + rvas.ped_entity_id) as usize)?;
        let component = (number == self.number).then(|| (calls.component_of)(number)).filter(|c| *c > 0x10000)?;
        let data = reader.read::<u64>((component + DOOR_DATA) as usize).filter(|d| *d > 0x10000)?;
        reader.read::<u64>((data + DOOR_KEY) as usize).filter(|key| *key == self.key)?;
        let pos = trainer::unpack_sector_pos(reader.read((self.object + rvas.ped_pos_packed) as usize)?);
        let free = reader.read::<u32>((data + DOOR_FLAGS) as usize).is_some_and(door_is_free);
        let open = reader.read::<u16>((data + DOOR_OPENING) as usize).map(f16_bits_to_f32);
        let open = open.filter(|open| free && open.abs() <= 1.05);
        Some(DoorRead { component, data, pos, open })
    }
}

#[derive(Default)]
struct DoorWatch {
    /// The slot of the title's objects that is looked at next.
    next: u32,
    known: Vec<KnownDoor>,
    read_ms: u64,
    reader: Option<trainer::FastSafeReader>,
    here: Vec<DoorHere>,
    moves: Vec<DoorMove>,
    /// For the log: the doors not free at the last look, and how often one was moved for a friend.
    not_free: usize,
    moved: u64,
    logged_ms: u64,
    /// The doors that came to where they were asked to be, and those that did not.
    came: u32,
    stayed: u32,
}

/// Of so many doors the log says how each one went.
const DOORS_TOLD: u32 = 40;
/// A door that is not where it was asked to be by then does not go there.
const DOOR_GOES_MS: u64 = 3_000;

static DOOR_WATCH: Mutex<Option<DoorWatch>> = Mutex::new(None);

impl DoorWatch {
    /// The next few of the title's objects: the doors among them that are near `at`.
    fn walk(&mut self, base: u64, rvas: &RvaTable, calls: &DoorCalls, at: [f32; 3]) -> Option<()> {
        let reader = self.reader.get_or_insert_with(trainer::FastSafeReader::new);
        let pool = reader.read::<u64>((base + rvas.object_pool) as usize).filter(|p| *p > 0x10000)?;
        let storage = reader.read::<u64>((pool + rvas.pool_storage) as usize).filter(|p| *p > 0x10000)?;
        let flags = reader.read::<u64>((pool + rvas.pool_flags) as usize).filter(|p| *p > 0x10000)?;
        let size = reader.read::<u32>((pool + rvas.pool_elem_size) as usize).filter(|n| (64..=32_768).contains(n))?;
        let all = reader.read::<u32>((pool + rvas.pool_max_count) as usize).filter(|n| (1..=32_768).contains(n))?;
        let valid = reader.read::<u32>((pool + 0x30) as usize).unwrap_or(0);
        for _ in 0..object_slots_an_update(all) {
            let slot = u64::from(if self.next < all { self.next } else { 0 });
            self.next = slot as u32 + 1;
            if !is_fw_pool_slot_active(reader.read::<u32>((flags + slot * 4) as usize)?, valid) {
                continue;
            }
            let object = storage + slot * u64::from(size);
            let Some(pos) = reader.read((object + rvas.ped_pos_packed) as usize).map(trainer::unpack_sector_pos) else {
                continue;
            };
            let away_m = distance_m(pos, at);
            if !is_within(away_m, DOORS_WITHIN_M) || reader.read::<u64>(object as usize).unwrap_or(0) <= 0x10000 {
                continue;
            }
            let number = reader.read::<u32>((object + rvas.ped_entity_id) as usize).unwrap_or(0);
            if number == 0 || self.known.iter().any(|k| k.number == number && k.object == object) {
                continue;
            }
            let component = (calls.component_of)(number);
            if component <= 0x10000 {
                continue;
            }
            let data = reader.read::<u64>((component + DOOR_DATA) as usize).filter(|d| *d > 0x10000);
            let key = data.and_then(|d| reader.read::<u64>((d + DOOR_KEY) as usize)).unwrap_or(0);
            // (One with no number of its own is not to be told from another in a friend's game.)
            if key == 0 || self.known.iter().any(|k| k.key == key) {
                continue;
            }
            let door = KnownDoor { object, number, key, away_m, asked: None, waits: None };
            if self.known.len() < DOORS_WATCHED {
                self.known.push(door);
            } else if let Some(farthest) = self.known.iter_mut().max_by(|a, b| a.away_m.total_cmp(&b.away_m))
                && farthest.away_m > away_m
            {
                *farthest = door;
            }
        }
        Some(())
    }

    /// All the doors known, as they are: those that are free go to the session.
    fn read(&mut self, rvas: &RvaTable, calls: &DoorCalls, at: [f32; 3], now_ms: u64) {
        let Self { known, reader, here, not_free, came, stayed, .. } = self;
        let reader = reader.get_or_insert_with(trainer::FastSafeReader::new);
        here.clear();
        *not_free = 0;
        known.retain_mut(|door| {
            let Some(now) = door.read(reader, rvas, calls) else { return false };
            door.away_m = distance_m(now.pos, at);
            if !is_within(door.away_m, DOORS_LEAVE_M) {
                return false;
            }
            match now.open {
                Some(open) => here.push(DoorHere { key: door.key, pos: now.pos, open }),
                None => *not_free += 1,
            }
            if let Some((to, since)) = door.waits {
                let (is, took) = (now.open.unwrap_or(f32::NAN), now_ms.saturating_sub(since));
                let there = (is - to).abs() < 0.05;
                if there || took >= DOOR_GOES_MS {
                    door.waits = None;
                    *(if there { &mut *came } else { &mut *stayed }) += 1;
                    if *came + *stayed <= DOORS_TOLD {
                        tracing::info!("online: door {:#x} was to be at {to:.2} and is at {is:.2} after {took} ms", door.key);
                    }
                }
            }
            true
        });
    }

    /// The free door nearest to the player is opened, or shut when it stands open, as by the title: nobody ordered it, so
    /// it is this player's and goes to the others.
    fn push_the_nearest(&mut self, rvas: &RvaTable, calls: &DoorCalls, now_ms: u64) {
        let reader = self.reader.get_or_insert_with(trainer::FastSafeReader::new);
        let mut free = |door: &mut KnownDoor| door.read(reader, rvas, calls).and_then(|now| Some((now.data, now.pos, now.open?)));
        let mut near: Vec<_> = self.known.iter_mut().filter_map(|door| free(door).map(|now| (door, now))).collect();
        near.sort_by(|a, b| a.0.away_m.total_cmp(&b.0.away_m));
        let Some((door, (data, pos, open))) = near.into_iter().next() else {
            tracing::info!("online: no free door to push here: {} around, {} not free", self.known.len(), self.not_free);
            return;
        };
        let to = if open.abs() > 0.05 { 0.0 } else { 0.9 };
        let [x, y, z] = pos;
        tracing::info!(
            "online: door {:#x}, {:.1} m away at ({x:.1}, {y:.1}, {z:.1}), stands at {open:.2} and is pushed to {to:.2}",
            door.key,
            door.away_m
        );
        door.waits = Some((to, now_ms));
        (calls.open_to)(data, to, 0, 0);
    }

    fn log(&mut self, now_ms: u64, held: Option<u32>) {
        if now_ms.saturating_sub(self.logged_ms) < 60_000 || (self.known.is_empty() && self.moved == 0) {
            return;
        }
        self.logged_ms = now_ms;
        let (all, left, moved) = (self.known.len(), self.not_free, self.moved);
        tracing::info!(
            "online: {all} doors around, {left} of them locked or not known to be free; moved for the others {moved} times so \
             far; {} came to where they were to be, {} did not; {} entities held by scripts",
            self.came,
            self.stayed,
            held.map_or("?".to_owned(), |n| n.to_string())
        );
    }
}

fn distance_m(a: [f32; 3], b: [f32; 3]) -> f32 {
    menyoo_mp_proto::vec3_dist(a, b)
}

/// (What is no number is not near.)
fn is_within(away_m: f32, most_m: f32) -> bool {
    away_m <= most_m
}

static PUSH: AtomicBool = AtomicBool::new(false);

/// For a test with no hand on the game: the free door nearest to the player is pushed, and the log says how that went.
pub fn leonida_push_a_door() {
    PUSH.store(true, Ordering::Release);
}

/// The doors around this PC's player, who is `at`: before what is said to the others in an update.
fn look_at_doors(base: u64, rvas: &RvaTable, at: [f32; 3]) {
    let mut watch = DOOR_WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if !crate::coop::leonida_doors_on() {
        *watch = None;
        return;
    }
    // (While the title loads another world its objects are left alone.)
    if COOP_TRANSITION_SETTLE_TICKS.load(Ordering::Relaxed) != 0 {
        return;
    }
    let Some(calls) = DoorCalls::of(base, rvas) else { return };
    let watch = watch.get_or_insert_default();
    let _ = watch.walk(base, rvas, &calls, at);
    let now_ms = hook_monotonic_ms();
    if now_ms.saturating_sub(watch.read_ms) >= DOORS_READ_EVERY_MS {
        watch.read_ms = now_ms;
        watch.read(rvas, &calls, at, now_ms);
        crate::coop::leonida_doors_seen(&watch.here, at);
        if PUSH.swap(false, Ordering::AcqRel) {
            watch.push_the_nearest(rvas, &calls, now_ms);
        }
        watch.log(now_ms, held_by_scripts(base, rvas));
    }
}

/// How many entities scripts hold: the title has room for 400, and ends when that is full. The doors take none of it.
fn held_by_scripts(base: u64, rvas: &RvaTable) -> Option<u32> {
    let pool = trainer::safe_read::<u64>((base + Some(rvas.g_script_entity_ext_pool).filter(|p| *p != 0)?) as usize)?;
    trainer::safe_read::<u32>((pool + rvas.pool_active_count) as usize)
}

/// The doors that others move, after what they said was heard: each is looked at again first, and one that is locked by
/// now stays as it is.
fn move_doors(base: u64, rvas: &RvaTable, at: [f32; 3], drives: bool) {
    let mut watch = DOOR_WATCH.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(watch), Some(calls)) = (watch.as_mut(), DoorCalls::of(base, rvas)) else { return };
    let DoorWatch { known, reader, moves, moved, .. } = watch;
    moves.clear();
    crate::coop::leonida_doors_moves(at, if drives { DRIVES_THROUGH_M } else { IN_A_DOOR_M }, |m| moves.push(m));
    let reader = reader.get_or_insert_with(trainer::FastSafeReader::new);
    for m in moves.iter() {
        let Some(door) = known.iter_mut().find(|k| k.key == m.key) else { continue };
        if let Some(now) = door.read(reader, rvas, &calls).filter(|now| now.open.is_some()) {
            *moved += u64::from(m.last);
            if doors_are_placed() {
                calls.brings(&now, m.open, true);
            } else if door.asked != Some(m.to) {
                door.asked = Some(m.to);
                door.waits = Some((m.to, hook_monotonic_ms()));
                calls.brings(&now, m.to, false);
            }
        }
        door.asked = door.asked.filter(|_| !m.last);
    }
}

#[cfg(test)]
mod leonida_doors_title_tests {
    use super::fake_title::{BASE, Did, Kind, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];

    fn at(x: f32) -> [f32; 3] {
        [HERE[0] + x, HERE[1], HERE[2]]
    }

    fn looked(watch: &mut DoorWatch, t: &fake_title::Title, from: [f32; 3]) -> Vec<(u64, f32)> {
        let calls = DoorCalls::of(BASE, &t.table).expect("the calls");
        assert!(watch.walk(BASE, &t.table, &calls, from).is_some());
        watch.read(&t.table, &calls, from, 0);
        watch.here.iter().map(|h| (h.key, h.open)).collect()
    }

    #[test]
    fn the_free_doors_around_are_known_and_nothing_else_is() {
        let t = title();
        let mut watch = DoorWatch::default();
        let near = t.door(at(5.0), 11);
        t.make(Kind::Object, at(3.0));
        t.door(at(80.0), 12);
        t.door(at(2.0), 0);
        let locked = t.door(at(8.0), 13);
        t.lock(locked, 1);
        fake_title::set_opening(near, -0.625);
        assert_eq!(looked(&mut watch, &t, HERE), [(11, -0.625)]);
        assert_eq!((watch.known.len(), watch.not_free), (2, 1));
        // Any mark on a lock that is not understood leaves the door alone.
        for flags in [0x0008_0000, 0x0010_0000, 0x0020_0000, 0x0008_0001, 0x0028_0001] {
            t.lock(locked, flags);
            assert_eq!(looked(&mut watch, &t, HERE).len(), 1, "{flags:#x}");
        }
        t.lock(locked, 0);
        assert_eq!(looked(&mut watch, &t, HERE).len(), 2, "free by now");
        // One goes, and another object has its slot.
        fake_title::remove(near);
        let other = t.make(Kind::Object, at(5.0));
        assert_eq!((other, looked(&mut watch, &t, HERE)), (near, vec![(13, 0.0)]));
        // The player walks away.
        assert!(looked(&mut watch, &t, at(-70.0)).is_empty() && watch.known.is_empty());
    }

    #[test]
    fn a_door_locked_since_is_not_moved() {
        let t = title();
        let door = t.door(at(5.0), 11);
        let mut watch = DoorWatch::default();
        looked(&mut watch, &t, HERE);
        let calls = DoorCalls::of(BASE, &t.table).unwrap();
        let mut reader = trainer::FastSafeReader::new();
        let mut open = || watch.known[0].read(&mut reader, &t.table, &calls).and_then(|r| r.open.map(|_| r.data));
        let data = open().expect("free");
        (calls.open_to)(data, 0.75, 0, 0);
        assert_eq!((fake_title::opening(door), t.did()), (0.75, vec![Did::Door(11, 0.75)]));
        t.lock(door, 1);
        assert!(open().is_none());
    }

    /// A door that the title opens away from this PC's player: it goes to the friend's side all the same.
    #[test]
    fn a_door_opens_to_the_side_a_friend_opened_it() {
        let t = title();
        let door = t.door(at(5.0), 51);
        fake_title::opens_away(door, true);
        let calls = DoorCalls::of(BASE, &t.table).expect("the calls");
        let mut known = KnownDoor { object: door, number: fake_title::number(door), key: 51, away_m: 5.0, asked: None, waits: None };
        let mut reader = trainer::FastSafeReader::new();
        for to in [-0.75, 0.75, 0.0] {
            let now = known.read(&mut reader, &t.table, &calls).expect("there");
            calls.brings(&now, to, false);
            assert_eq!(fake_title::opening(door), to);
        }
        // The title's own call has it on its own side; and does without the other.
        let data = known.read(&mut reader, &t.table, &calls).expect("there").data;
        (calls.open_to)(data, -0.75, 0, 0);
        assert_eq!(fake_title::opening(door), 0.75);
        let old = DoorCalls { to_side: None, ..calls };
        old.brings(&known.read(&mut reader, &t.table, &calls).expect("there"), 0.0, false);
        assert_eq!(fake_title::opening(door), 0.0);
    }

    /// The nearest door that is free, and no locked one before it; and what came of it is known.
    #[test]
    fn a_test_pushes_the_nearest_free_door() {
        let t = title();
        let (locked, near, far) = (t.door(at(2.0), 41), t.door(at(5.0), 42), t.door(at(9.0), 43));
        t.lock(locked, 1);
        let calls = DoorCalls::of(BASE, &t.table).expect("the calls");
        let mut watch = DoorWatch::default();
        looked(&mut watch, &t, HERE);
        watch.push_the_nearest(&t.table, &calls, 1_000);
        looked(&mut watch, &t, HERE);
        watch.push_the_nearest(&t.table, &calls, 2_000);
        assert_eq!(t.did(), [Did::Door(42, 0.9), Did::Door(42, 0.0)], "opened, and shut again");
        watch.read(&t.table, &calls, HERE, 2_100);
        assert_eq!((watch.came, watch.stayed), (2, 0));
        // One that something holds back.
        watch.push_the_nearest(&t.table, &calls, 3_000);
        fake_title::set_opening(near, 0.3);
        watch.read(&t.table, &calls, HERE, 5_900);
        assert_eq!((watch.came, watch.stayed), (2, 0), "it may still go");
        watch.read(&t.table, &calls, HERE, 6_000);
        assert_eq!((watch.came, watch.stayed), (2, 1));
        // None is left that is free.
        t.did();
        let _ = [near, far].map(|door| t.lock(door, 1));
        watch.push_the_nearest(&t.table, &calls, 7_000);
        assert_eq!(t.did(), []);
    }

    /// A friend opens a door, half at first: the title is asked to bring it there, once for each place they say, and has it
    /// to itself again. Of one that is locked here by then, nothing is asked.
    #[test]
    fn the_title_moves_a_door_to_where_a_friend_has_it() {
        let t = title();
        let (door, locked) = (t.door(at(5.0), 21), t.door(at(6.0), 22));
        *DOOR_WATCH.lock().unwrap() = Some(DoorWatch::default());
        let read = || {
            let mut watch = DOOR_WATCH.lock().unwrap();
            let watch = watch.as_mut().unwrap();
            looked(watch, &t, HERE);
            crate::coop::leonida_doors_seen(&watch.here, HERE);
        };
        read();
        t.lock(locked, 1);
        for (seq, open, still) in [(1, 0.5, false), (2, 1.0, true)] {
            crate::coop::leonida_door_said(seq, &[(21, open), (22, open)], still);
            for _ in 0..60 {
                move_doors(BASE, &t.table, HERE, false);
                std::thread::sleep(Duration::from_millis(5));
            }
            read();
            assert_eq!(t.did(), [Did::Door(21, open)], "asked once");
        }
        assert_eq!([door, locked].map(fake_title::opening), [1.0, 0.0]);
        *DOOR_WATCH.lock().unwrap() = None;
        crate::coop::leonida_door_said(0, &[], true);
    }

    /// No door asks the title for a script handle: it keeps 400 of them, one for each entity asked, and ends the game when
    /// they are all taken.
    #[test]
    fn the_doors_take_none_of_the_titles_script_handles() {
        extern "system" fn handle(_: u64, _: *mut trainer::ScriptHandle, _: u32) {
            ASKED.fetch_add(1, Ordering::SeqCst);
        }
        static ASKED: AtomicU64 = AtomicU64::new(0);
        let mut t = title();
        t.table.fn_get_script_handle_for_entity = handle as *const () as u64 - BASE;
        let door = t.door(at(5.0), 31);
        *DOOR_WATCH.lock().unwrap() = Some(DoorWatch::default());
        for _ in 0..4 {
            let mut watch = DOOR_WATCH.lock().unwrap();
            let watch = watch.as_mut().unwrap();
            looked(watch, &t, HERE);
            crate::coop::leonida_doors_seen(&watch.here, HERE);
        }
        crate::coop::leonida_door_said(1, &[(31, 1.0)], true);
        for _ in 0..60 {
            move_doors(BASE, &t.table, HERE, false);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((fake_title::opening(door), ASKED.load(Ordering::SeqCst)), (1.0, 0));
        *DOOR_WATCH.lock().unwrap() = None;
        crate::coop::leonida_door_said(0, &[], true);
    }

    /// Of a title with all its objects, a sixtieth at each update; and what that and the reading of the doors take.
    #[test]
    fn no_update_goes_through_all_the_titles_objects() {
        assert_eq!([0, 40, 1_000, 6_000, 30_000].map(object_slots_an_update), [0, 40, 64, 100, 500]);
        const ALL: usize = 6_000;
        const EACH: usize = 0x200;
        static DATA: [[AtomicU64; 48]; 64] = [const { [const { AtomicU64::new(0) }; 48] }; 64];
        extern "system" fn component_of(number: u32) -> u64 {
            DATA.get((number as usize).wrapping_sub(1)).map_or(0, |d| d.as_ptr() as u64)
        }
        extern "system" fn open_to(_: u64, _: f32, _: u8, _: u8) {}
        for (i, d) in DATA.iter().enumerate() {
            // The component, and what the title keeps of the door behind it: a quarter open.
            d[8].store(&raw const d[16] as u64, Ordering::SeqCst);
            d[18].store(1_000 + i as u64, Ordering::SeqCst);
            d[16 + 0xE8 / 8].store(0x3400 << 16, Ordering::SeqCst);
        }
        let mut t = title();
        let mut objects = vec![0u8; ALL * EACH];
        let flags = vec![1u32; ALL];
        for i in 0..ALL {
            // One in a hundred is a door, all of them within the sixty metres: more than there are of either.
            let pos = trainer::pack_sector_pos(at((i % 50) as f32));
            let slot = &mut objects[i * EACH..][..EACH];
            let number = if i % 100 == 0 { 1 + i as u32 / 100 } else { 1_000 + i as u32 };
            slot[..8].copy_from_slice(&BASE.wrapping_mul(2).to_le_bytes());
            slot[t.table.ped_entity_id as usize..][..4].copy_from_slice(&number.to_le_bytes());
            for (n, v) in pos.into_iter().enumerate() {
                slot[t.table.ped_pos_packed as usize + 4 * n..][..4].copy_from_slice(&v.to_le_bytes());
            }
        }
        let head: Box<[u64; 8]> =
            Box::new([objects.as_ptr() as u64, EACH as u64, ALL as u64, flags.as_ptr() as u64, 0, 0, 0, 0]);
        let pool: Box<u64> = Box::new(head.as_ptr() as u64);
        t.table.object_pool = &raw const *pool as u64 - BASE;
        let calls = DoorCalls { component_of, open_to, to_side: None };
        let mut watch = DoorWatch::default();
        let mut updates = 0;
        while watch.known.len() < 60 {
            updates += 1;
            assert!(updates <= 60, "each object once a second: {} doors", watch.known.len());
            watch.walk(BASE, &t.table, &calls, HERE).expect("the objects");
        }
        let time = |n: u32, work: &mut dyn FnMut()| {
            let from = Instant::now();
            (0..n).for_each(|_| work());
            from.elapsed().as_nanos() as u64 / u64::from(n)
        };
        let walk = time(6_000, &mut || {
            let _ = watch.walk(BASE, &t.table, &calls, HERE);
        });
        let read = time(1_500, &mut || watch.read(&t.table, &calls, HERE, 0));
        assert!(watch.here.len() == 60 && watch.here.iter().all(|h| h.open == 0.25));
        println!("{walk} ns an update for 100 of 6000 objects, {read} ns for 60 doors, every fourth update");
        assert!(walk + read / 4 < 500_000, "{walk} and {read} ns");
    }
}

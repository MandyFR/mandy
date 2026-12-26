// A title of our own for this module's tests: pools, entities and the few calls the engine makes of them, so that what is
// done to a game can be looked at without one. Included into `hook.rs` for tests alone. Written for Leonida.
//
// Nothing of it is the title's: the places in an entity are those the tests' own table names.

#[cfg(test)]
pub(crate) mod fake_title {
    use super::*;

    /// Low enough for every function and every block of memory here to be over it.
    pub(crate) const BASE: u64 = 0x2_0000;
    const SLOTS: usize = 700;
    /// The script handles it has room for.
    const HANDLES: u32 = 400;
    /// Bytes of an entity, of what goes with it (a character's seat, a vehicle's seats), and its places.
    const EACH: usize = 0x200;
    const BESIDE: usize = 0xA00;
    const RIGHT: usize = 0x40;
    const PLACE: usize = 0x70;
    const NUMBER: usize = 0x9C;
    const INSTANCE: usize = 0xB0;
    const PROOFS: usize = 0x100;
    /// The part it is in was made.
    const HAS_PROOFS: usize = 0x118;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Kind {
        Ped = 0,
        Vehicle = 1,
        Object = 2,
    }
    const KINDS: [Kind; 3] = [Kind::Ped, Kind::Vehicle, Kind::Object];

    /// One of the title's pools: its head as [`table`] names it, its flags, its entities and what is beside them.
    #[repr(C, align(16))]
    struct Pool {
        head: [u64; 8],
        flags: [u32; SLOTS],
        entities: [[u8; EACH]; SLOTS],
        beside: [[u8; BESIDE]; SLOTS],
    }

    #[repr(C, align(16))]
    struct Memory {
        pools: [Pool; 3],
        /// Pointers of the title's: the three pools, the player's character and vehicle.
        points: [u64; 8],
        /// The time of day in hours, minutes and seconds; how many weathers there are, and the one that comes.
        world: [i32; 5],
        /// The points nothing parks around, as the title keeps them, how many there are and how many there can be.
        orders: [[u32; 24]; 16],
        orders_taken: u32,
        orders_room: u32,
        /// The script handles: a pool's head, of which only how many are taken and can be is read.
        handles: [u32; 12],
        handles_at: u64,
        calls: [u64; 128],
    }

    /// What was asked of the title, in order.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum Did {
        Deleted(u64),
        Out(u64),
        Froze(u64),
        Freed(u64),
        Moved(u64, [f32; 3]),
        Ragdoll(u64, bool),
        Gravity(f32),
        Speed(f32),
        Stars(i32),
        Radio(u32),
        Door(u64, f32),
        /// A character was told to be loose, for so long; and stood up at once.
        Loose(i32, i32),
        StoodUp,
        MayGoLoose(bool),
        /// What was done with a parachute.
        Air(&'static str),
        /// A character got its looks, and its place in the world.
        Looks(u64),
        Joins(u64),
    }

    pub(crate) struct Title {
        pub(crate) table: RvaTable,
        _alone: std::sync::MutexGuard<'static, ()>,
    }

    static DID: Mutex<Vec<Did>> = Mutex::new(Vec::new());
    /// How high the ground is, once it is there.
    static GROUND: Mutex<Option<f32>> = Mutex::new(None);
    /// And how far from where it is, if not everywhere.
    static GROUND_AROUND: Mutex<Option<([f32; 3], f32)>> = Mutex::new(None);
    /// The title takes nothing away it is asked to.
    static KEEPS: AtomicBool = AtomicBool::new(false);
    /// It takes its time: what it was asked for is marked and stays in its tables.
    static LATER: AtomicBool = AtomicBool::new(false);
    /// Somebody the next vehicle takes along when it is taken away.
    static ALONG: AtomicU64 = AtomicU64::new(0);
    /// Beside a vehicle: the part each has, with the title's mark that it goes; the part a wagon has, with the wagon after
    /// it and the one before; and whether each of the two is there.
    const VEHICLE_PART: usize = 0x200;
    const GOING: usize = VEHICLE_PART + 0x6A4;
    const TRAIN_PART: usize = 0x180;
    const PARTS_GONE: usize = 0x1F0;
    const HAS_TRAIN_PART: usize = 0x1F4;
    const RAILS: usize = 0xFA;
    /// In an entity: a character's health and a vehicle's engine, with what they can be at the most; and whether the title
    /// was told that nothing runs into it, and that it is not to be seen.
    const HEALTH: usize = 0x120;
    const HOLLOW: usize = 0x1F0;
    const UNSEEN: usize = 0x1F4;
    const HAS_HANDLE: usize = 0x1F8;
    /// Beside a character: whether it is an animal.
    const IS_ANIMAL: usize = 0x1F8;
    /// So many times more the title puts nobody into a seat, and says nothing.
    static SEATS_NOBODY: AtomicU32 = AtomicU32::new(0);
    /// How fast it goes, and its body, which is in the physics by the entity's own number.
    const SPEED: usize = 0x140;
    const BODY: usize = 0x1D8;
    /// Beside a character: the part whose two lowest bits at 0x14 say that they are going.
    const PED_PART: usize = 0x300;
    static NEXT_NUMBER: AtomicU32 = AtomicU32::new(1);

    fn memory() -> *mut Memory {
        static AT: OnceLock<usize> = OnceLock::new();
        // SAFETY: plain numbers, for which all zero is a value; never freed.
        *AT.get_or_init(|| Box::into_raw(unsafe { Box::<Memory>::new_zeroed().assume_init() }) as usize) as *mut Memory
    }

    fn did(what: Did) {
        DID.lock().unwrap_or_else(|e| e.into_inner()).push(what);
    }

    fn at<T: Copy>(from: u64, off: usize) -> T {
        trainer::safe_read::<T>(from as usize + off).expect("memory of the tests")
    }

    fn put<T: Copy>(to: u64, off: usize, what: T) {
        assert!(trainer::safe_write::<T>(to as usize + off, what), "memory of the tests");
    }

    /// The pool and the slot of an entity.
    fn slot(entity: u64) -> (Kind, usize) {
        for kind in KINDS {
            // SAFETY: a place in the block that is never freed.
            let first = unsafe { &raw const (*memory()).pools[kind as usize].entities } as u64;
            if (first..first + (SLOTS * EACH) as u64).contains(&entity) {
                return (kind, (entity - first) as usize / EACH);
            }
        }
        panic!("{entity:#x} is no entity");
    }

    fn beside(entity: u64) -> u64 {
        let (kind, i) = slot(entity);
        // SAFETY: as above.
        unsafe { &raw const (*memory()).pools[kind as usize].beside[i] as u64 }
    }

    fn flag(entity: u64) -> u64 {
        let (kind, i) = slot(entity);
        // SAFETY: as above.
        unsafe { &raw const (*memory()).pools[kind as usize].flags[i] as u64 }
    }

    /// Who had each number last.
    static NUMBERS: Mutex<std::collections::BTreeMap<u32, u64>> = Mutex::new(std::collections::BTreeMap::new());

    fn by_number(number: u32) -> Option<u64> {
        let e = *NUMBERS.lock().unwrap_or_else(|e| e.into_inner()).get(&number)?;
        (at::<u32>(e, NUMBER) == number && at::<u32>(flag(e), 0) != 0).then_some(e)
    }

    /// (As the title's are: the place in the table, above it what it is, and above that how often the place was given. Some of
    /// the title's calls, and of the engine's, take none that says another sort.)
    fn give_number(entity: u64) {
        let next = NEXT_NUMBER.fetch_add(1, Ordering::SeqCst);
        let sort = match slot(entity).0 {
            Kind::Vehicle => 2,
            Kind::Ped => 3,
            Kind::Object => 4,
        };
        let number = next & 0x1_FFFF | sort << 17 | (next >> 17) << 22;
        put(entity, NUMBER, number);
        NUMBERS.lock().unwrap_or_else(|e| e.into_inner()).insert(number, entity);
    }

    fn entity_at(kind: Kind, i: usize) -> u64 {
        // SAFETY: as above.
        unsafe { &raw const (*memory()).pools[kind as usize].entities[i] as u64 }
    }

    // ---- The title's calls ----

    extern "system" fn delete(entity: u64) {
        did(Did::Deleted(entity));
        if !KEEPS.load(Ordering::SeqCst) {
            remove(entity);
        }
    }

    extern "system" fn delete_with(entity: u64, _how: u8) {
        delete(entity);
    }

    /// A vehicle, as the title does it: once each, and of a train all there is, by a part it does not look for.
    extern "system" fn delete_vehicle(vehicle: u64) {
        if !(12..=14).contains(&at::<u8>(vehicle, RAILS)) {
            return delete_marked(vehicle);
        }
        let part = |wagon: u64| {
            let part = train_part_of(number(wagon));
            assert!(part != 0, "the title reads a train's part that is not there: this is where the game ended");
            part
        };
        let mut wagon = vehicle;
        while at::<u64>(part(wagon), 0x28) != 0 {
            wagon = at(part(wagon), 0x28);
        }
        while wagon != 0 {
            let next = at::<u64>(part(wagon), 0x20);
            delete_marked(wagon);
            wagon = next;
        }
    }

    /// A character, as the title does it: by a part it does not look for.
    extern "system" fn delete_ped(ped: u64) {
        assert!(ped_part_of(number(ped)) != 0, "the title marks a part of a character that is not there");
        assert_ne!(at::<u16>(ped, 0xC0), 0, "the title puts it in the world without its parts: this is where the game ended");
        if !KEEPS.load(Ordering::SeqCst) {
            put(beside(ped), PED_PART + 0x14, 1u32);
        }
        delete(ped);
    }

    extern "system" fn ped_part_of(number: u32) -> u64 {
        let there = |p: &u64| slot(*p).0 == Kind::Ped && at::<u32>(beside(*p), PARTS_GONE) == 0;
        by_number(number).filter(there).map_or(0, |p| beside(p) + PED_PART as u64)
    }

    /// A character's own part is there.
    pub(crate) fn has_all_parts(ped: u64) -> bool {
        ped_part_of(number(ped)) != 0
    }

    fn delete_marked(vehicle: u64) {
        let marks = at::<u32>(beside(vehicle), GOING);
        if marks & 1 != 0 {
            return;
        }
        if !KEEPS.load(Ordering::SeqCst) {
            put(beside(vehicle), GOING, marks | 1);
        }
        let along = ALONG.swap(0, Ordering::SeqCst);
        if along != 0 {
            put(beside(along), PARTS_GONE, 1u32);
        }
        if LATER.load(Ordering::SeqCst) { did(Did::Deleted(vehicle)) } else { delete(vehicle) }
    }

    extern "system" fn vehicle_part_of(number: u32) -> u64 {
        let there = |v: &u64| slot(*v).0 == Kind::Vehicle && at::<u32>(beside(*v), PARTS_GONE) == 0;
        by_number(number).filter(there).map_or(0, |v| beside(v) + VEHICLE_PART as u64)
    }

    extern "system" fn train_part_of(number: u32) -> u64 {
        let there = |v: &u64| {
            let its = beside(*v);
            slot(*v).0 == Kind::Vehicle && at::<u32>(its, PARTS_GONE) == 0 && at::<u32>(its, HAS_TRAIN_PART) != 0
        };
        by_number(number).filter(there).map_or(0, |v| beside(v) + TRAIN_PART as u64)
    }

    /// A character's seat: a vehicle at 0x898, and whether it sits at 0x10. The title makes it for who has none, and goes by
    /// another part of theirs to do so without a look: the game ends where that one is gone.
    extern "system" fn seat_of(ped: u64) -> u64 {
        assert_ne!(ped_part_of(at::<u32>(ped, NUMBER)), 0, "the title follows a part that is not there: the game ends");
        beside(ped)
    }

    /// The same, looked up: 0 for who has none.
    extern "system" fn seat_by_number(number: u32) -> u64 {
        by_number(number).filter(|p| slot(*p).0 == Kind::Ped && at::<u32>(beside(*p), PARTS_GONE) == 0).map_or(0, beside)
    }

    /// An animal's own part. (It has none for a seat.)
    extern "system" fn animal_part_of(number: u32) -> u64 {
        let is = |p: &u64| slot(*p).0 == Kind::Ped && at::<u32>(beside(*p), IS_ANIMAL) != 0;
        by_number(number).filter(is).map_or(0, |p| beside(p) + IS_ANIMAL as u64)
    }

    /// The title seats who has a part for it in a seat that is free, and says nothing if it does not.
    extern "system" fn seats_one(ped: u64, vehicle: u64, _any: u8, seat: i32) {
        let refuses = SEATS_NOBODY.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok();
        let taken = ped_in_seat(beside(vehicle) + 0x40, seat) != 0;
        if refuses || taken || !(0..4).contains(&seat) || at::<u32>(beside(ped), IS_ANIMAL) != 0 {
            return;
        }
        put(beside(ped), 0x10, 0x20u8);
        put(beside(ped), 0x898, vehicle);
        put(beside(vehicle), 0x100 + 8 * seat as usize, ped);
    }

    /// (It goes by a part of theirs, and on with a way out that has begun by the vehicle that is out of, without a look.)
    extern "system" fn get_out(seat: u64, _how: u64) {
        for i in 0..SLOTS {
            let ped = entity_at(Kind::Ped, i);
            if beside(ped) == seat {
                if at::<u64>(seat, 0x898) != 0 {
                    assert_ne!(seating_part_of(number(ped)), 0, "the title marks a part that is not there");
                    let of = at::<u32>(seat, WAY_OUT_OF) as usize;
                    let there = of < SLOTS && at::<u32>(flag(entity_at(Kind::Vehicle, of)), 0) != 0;
                    assert!(at::<i32>(seat, WAY_OUT) == -1 || there, "the title follows a vehicle that is not there");
                }
                if at::<u8>(seat, 0x10) & 0x20 != 0 {
                    did(Did::Out(ped));
                }
                stand_up(ped);
            }
        }
    }

    /// In the part with a character's seat, where their way out is, as [`super`] has it. And whether they are whole.
    const WAY_OUT: usize = 0x910;
    const WAY_OUT_OF: usize = 0x928;
    const NOT_WHOLE: usize = 0x930;

    extern "system" fn seating_part_of(number: u32) -> u64 {
        by_number(number).filter(|ped| at::<u32>(beside(*ped), NOT_WHOLE) == 0).map_or(0, beside)
    }

    pub(crate) fn take_seating_part(ped: u64) {
        put(beside(ped), NOT_WHOLE, 1u32);
    }

    pub(crate) fn give_seating_part(ped: u64) {
        put(beside(ped), NOT_WHOLE, 0u32);
    }

    /// `None`: out of one that is not there any more.
    pub(crate) fn begins_to_get_out(ped: u64, of: Option<u64>) {
        put(beside(ped), WAY_OUT, 1i32);
        put(beside(ped), WAY_OUT_OF, of.map_or(0x1_FFFF, |veh| slot(veh).1 as u32));
    }

    pub(crate) fn is_out(ped: u64) {
        stand_up(ped);
    }

    /// A vehicle's seats: their characters from 0x100 on.
    extern "system" fn seats_of(number: u32) -> u64 {
        by_number(number).map_or(0, beside)
    }

    extern "system" fn ped_in_seat(seats: u64, seat: i32) -> u64 {
        if (0..4).contains(&seat) { at::<u64>(seats - 0x40, 0x100 + 8 * seat as usize) } else { 0 }
    }

    extern "system" fn proofs_of(entity: u64) -> u64 {
        put(entity, HAS_PROOFS, 1u32);
        entity + PROOFS as u64
    }

    extern "system" fn proofs_by_number(number: u32) -> u64 {
        by_number(number).filter(|e| at::<u32>(*e, HAS_PROOFS) != 0).map_or(0, |e| e + PROOFS as u64)
    }

    extern "system" fn set_proof(proofs: u64, bit: u32, on: u8) {
        let was = at::<u32>(proofs, 0x10);
        put(proofs, 0x10, if on != 0 { was | 1 << bit } else { was & !(1 << bit) });
    }

    extern "system" fn freeze(entity: u64) {
        did(Did::Froze(entity));
    }

    extern "system" fn unfreeze(entity: u64) {
        did(Did::Freed(entity));
    }

    extern "system" fn collides(entity: u64, on: u8, _: u8, _: u8) {
        put(entity, HOLLOW, u32::from(on == 0));
    }

    fn handles() -> u64 {
        // SAFETY: a place in the block that is never freed.
        unsafe { &raw const (*memory()).handles as u64 }
    }

    /// 0: the handle there is; 2: one is made, and with no room left the title ends the game.
    extern "system" fn handle_of(entity: u64, to: *mut trainer::ScriptHandle, how: u32) {
        if at::<u32>(entity, HAS_HANDLE) == 0 {
            if how != 2 {
                return;
            }
            let taken = at::<u32>(handles(), 40);
            assert!(taken < HANDLES, "no handle is left: this is where the game ended");
            put(handles(), 40, taken + 1);
            put(entity, HAS_HANDLE, 1u32);
        }
        // SAFETY: what the engine gives the title.
        unsafe { (*to).0 = [entity, 1] };
    }

    /// So many handles are taken by others.
    pub(crate) fn take_handles(taken: u32) {
        put(handles(), 40, taken);
    }

    extern "system" fn speed_at(to: *mut trainer::Vec4A, body: u32, _: *const trainer::Vec4A) {
        let goes = by_number(body).map_or([0.0; 3], |e| at::<[f32; 3]>(e, SPEED));
        // SAFETY: what the engine gives the title.
        unsafe { (*to).0 = [goes[0], goes[1], goes[2], 0.0] };
    }

    /// The same by an entity's handle, as the title has it for its scripts.
    extern "system" fn speed_by_handle(to: *mut [f32; 4], handle: *const trainer::ScriptHandle, _: i32) {
        // SAFETY: what the engine gives the title.
        let goes = at::<[f32; 3]>(unsafe { (*handle).0[0] }, SPEED);
        // SAFETY: as above.
        unsafe { *to = [goes[0], goes[1], goes[2], 0.0] };
    }

    extern "system" fn is_tyre_burst(_: *const trainer::ScriptHandle, _: i32, _: u8) -> u8 {
        0
    }

    extern "system" fn moves(number: u32) -> u64 {
        by_number(number).unwrap_or(0)
    }

    pub(crate) fn set_speed_of(entity: u64, to: [f32; 3]) {
        put(entity, SPEED, to);
        has_its_body(entity);
    }

    /// The state an entity has and the one it is to have; 0: none.
    pub(crate) fn has_state(entity: u64, has: u16, asked: u16) {
        put(entity, 0xC0, has);
        put(entity, 0xC2, asked);
    }

    /// Of a character: whether it is being put in the world (1), and is there (2).
    pub(crate) fn set_in_the_world(ped: u64, marks: u8) {
        put(beside(ped), PED_PART + 0x158, marks);
    }

    fn has_its_body(entity: u64) {
        put(entity, BODY, number(entity));
        put(entity, INSTANCE, entity + BODY as u64 - BODY_NUMBER);
    }

    /// (With a wagon the title goes on to the one before it by a part of each, without a look.)
    extern "system" fn shows(handle: *const trainer::ScriptHandle, on: u8) {
        // SAFETY: as above.
        let entity = unsafe { (*handle).0[0] };
        let mut wagon = entity;
        while wagon != 0 && slot(wagon).0 == Kind::Vehicle && (12..=14).contains(&at::<u8>(wagon, RAILS)) {
            let part = train_part_of(number(wagon));
            assert_ne!(part, 0, "the title follows a train's part that is not there");
            wagon = at(part, 0x28);
        }
        put(entity, UNSEEN, u32::from(on == 0));
    }

    /// Its body is taken out of the physics, as those far from the player are.
    pub(crate) fn leaves_the_physics(entity: u64) {
        put(entity, BODY, 0u32);
    }

    pub(crate) fn set_instance(entity: u64, to: u64) {
        put(entity, INSTANCE, to);
    }

    extern "system" fn health_of(ped: u64, makes: u8) -> u64 {
        if at::<u32>(beside(ped), PARTS_GONE) != 0 {
            assert_eq!(makes, 0, "the title makes a part by one that is not there: the game ends");
            return 0;
        }
        ped + HEALTH as u64
    }

    /// Beside a character: whether they never fall off what they ride, and the weapon in their hand. Beside a vehicle:
    /// whether it is unlocked.
    const STAYS_ON: usize = 0x1E0;
    const IN_HAND: usize = 0x1E4;
    const UNLOCKED: usize = 0x1E8;

    extern "system" fn may_fall_off(ped: u64, how: u32) {
        put(seat_of(ped), STAYS_ON, how);
    }

    extern "system" fn takes_in_hand(ped: u64, weapon: u32, _: u8, _: i32, _: u8, _: u8, _: u32) {
        put(seat_of(ped), IN_HAND, weapon);
    }

    extern "system" fn unlocks(handle: *const trainer::ScriptHandle, unlocked: u32) {
        // SAFETY: what the engine gives the title.
        let vehicle = unsafe { (*handle).0[0] };
        assert_ne!(vehicle_part_of(number(vehicle)), 0, "the title makes a part by one that is not there: the game ends");
        put(beside(vehicle), UNLOCKED, unlocked);
    }

    extern "system" fn fights_as(ped: u64, _: u32, _: u8) {
        seat_of(ped);
    }

    extern "system" fn aims_as(ped: u64, _: i32) {
        seat_of(ped);
    }

    /// The title's calls that make a part for who has none, for the tests that are about them; and one weapon it knows.
    pub(crate) fn makes_parts(table: &mut RvaTable) {
        let of = |f: *const ()| f as u64 - BASE;
        table.fn_set_ped_can_be_knocked_off_vehicle = of(may_fall_off as *const ());
        table.fn_equip_ped_weapon = of(takes_in_hand as *const ());
        table.fn_veh_set_lock_flag = of(unlocks as *const ());
        table.fn_set_ped_combat_attributes = of(fights_as as *const ());
        table.fn_set_ped_accuracy_direct = of(aims_as as *const ());
        table.weapon_unarmed_human = 0xF157;
    }

    /// Whether they stay on what they ride, and what is in their hand.
    pub(crate) fn rides_with(ped: u64) -> (bool, u32) {
        (at::<u32>(beside(ped), STAYS_ON) != 0, at::<u32>(beside(ped), IN_HAND))
    }

    pub(crate) fn is_unlocked(vehicle: u64) -> bool {
        at::<u32>(beside(vehicle), UNLOCKED) != 0
    }

    extern "system" fn is_dead(number: u32) -> u8 {
        u8::from(by_number(number).is_some_and(|ped| health(ped) <= 0.0))
    }

    /// Whether somebody hurt takes the health they are given. (Whoever has next to none left does not, in the title.)
    static TAKES_HEALTH: AtomicBool = AtomicBool::new(true);

    pub(crate) fn takes_health_back(on: bool) {
        TAKES_HEALTH.store(on, Ordering::SeqCst);
    }

    extern "system" fn set_health(health: u64, to: f32, _: u32) {
        if to < at::<f32>(health, 0x40) || TAKES_HEALTH.load(Ordering::SeqCst) {
            put(health, 0x40, to);
        }
    }

    extern "system" fn engine_of(number: u32) -> u64 {
        by_number(number).map_or(0, |v| v + HEALTH as u64)
    }

    extern "system" fn ragdoll_of(number: u32) -> u64 {
        by_number(number).unwrap_or(0)
    }

    extern "system" fn can_ragdoll(ped: u64, can: u8) {
        did(Did::Ragdoll(ped, can != 0));
    }

    extern "system" fn move_ped(ped: u64, to: *const trainer::Vec4A, _: f32, _: u8, _: u8, _: u8, _: u8) {
        // SAFETY: what the engine gives the title.
        let [x, y, z, _] = unsafe { (*to).0 };
        did(Did::Moved(ped, [x, y, z]));
        set_place(ped, [x, y, z]);
        AFRESH.fetch_add(1, Ordering::SeqCst);
    }

    /// How often a character was put somewhere the way that begins it anew.
    static AFRESH: AtomicU32 = AtomicU32::new(0);
    /// Not one that hangs where it is, whatever speed it is given.
    static TAKES_SPEED: AtomicBool = AtomicBool::new(true);

    pub(crate) fn afresh() -> u32 {
        AFRESH.load(Ordering::SeqCst)
    }

    pub(crate) fn takes_speed(on: bool) {
        TAKES_SPEED.store(on, Ordering::SeqCst);
    }

    /// The title follows an entity's body, once there is any.
    fn follows_its_body(body: u64) {
        assert!(body == 0 || trainer::safe_read::<u64>(body as usize).is_some(), "the title follows a body that leads nowhere: the game ends");
    }

    extern "system" fn move_other(entity: u64, to: *const trainer::Mat34V, _: u8, _: u8, _: u8) {
        follows_its_body(at::<u64>(entity, INSTANCE));
        // SAFETY: as above.
        let to = unsafe { &*to };
        for (i, axis) in [to.right, to.forward, to.up].iter().enumerate() {
            put(entity, RIGHT + 0x10 * i, [axis[0], axis[1], axis[2]]);
        }
        let to = trainer::unpack_sector_pos(to.pos_packed);
        did(Did::Moved(entity, to));
        set_place(entity, to);
    }

    /// Turns one where it is, in degrees.
    pub(crate) fn turn_to(entity: u64, heading: f32, pitch: f32, roll: f32) {
        let (right, ahead, up) = super::build_basis_from_yaw_pitch_roll(heading, pitch, roll);
        [right, ahead, up].into_iter().enumerate().for_each(|(i, axis)| put(entity, RIGHT + 0x10 * i, axis));
    }

    /// Whether a vehicle blew up: the title's mark of that, in a part of its own.
    pub(crate) fn set_wreck(vehicle: u64, is: bool) {
        let mut all = WRECKS.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|w| *w != number(vehicle));
        if is {
            all.push(number(vehicle));
        }
    }

    /// Whether its ignition is on: a mark in the part its engine is in.
    pub(crate) fn set_ignition(vehicle: u64, on: bool) {
        put(vehicle, HEALTH + 0x10, if on { 0x4004u32 } else { 0x2000 });
    }

    /// The numbers of those that blew up.
    static WRECKS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    /// The part of one that is whole, and of one that blew up.
    static BLOWN: [[u8; 0x80]; 2] = {
        let mut parts = [[0; 0x80]; 2];
        parts[1][0x60] = 1;
        parts
    };

    extern "system" fn blown(number: u32) -> u64 {
        let is = WRECKS.lock().unwrap_or_else(|e| e.into_inner()).contains(&number);
        by_number(number).map_or(0, |_| BLOWN[usize::from(is)].as_ptr() as u64)
    }

    extern "system" fn set_position(entity: u64, to: *const trainer::Vec4A, _: u8, _: u8, _: u8) {
        // SAFETY: as above.
        let [x, y, z, _] = unsafe { (*to).0 };
        did(Did::Moved(entity, [x, y, z]));
        set_place(entity, [x, y, z]);
    }

    extern "system" fn set_gravity(to: f32) {
        did(Did::Gravity(to));
    }

    extern "system" fn set_speed(to: f32) {
        did(Did::Speed(to));
    }

    fn world(i: usize) -> u64 {
        // SAFETY: a place in the block that is never freed.
        unsafe { &raw const (*memory()).world[i] as u64 }
    }

    extern "system" fn set_clock(hour: i32, minute: i32, second: i32) {
        [hour, minute, second].into_iter().enumerate().for_each(|(i, v)| put(world(i), 0, v));
    }

    extern "system" fn set_weather(to: i32, _: u32) {
        put(world(4), 0, to);
    }

    static STARS: [AtomicI32; 2] = [const { AtomicI32::new(0) }; 2];

    extern "system" fn stars_of(_number: u32) -> u64 {
        &raw const STARS as u64
    }

    extern "system" fn set_stars(_ped: u64, to: i32, _: u8, _: u8, _: u8) {
        did(Did::Stars(to));
        STARS[1].store(to, Ordering::SeqCst);
    }

    extern "system" fn set_radio(to: *const [u32; 16]) -> u8 {
        // SAFETY: what the engine gives the title.
        let to = unsafe { *to };
        did(Did::Radio(to.into_iter().find(|v| *v == 77).unwrap_or(0)));
        1
    }

    /// A ray hits the ground, if it goes through it.
    extern "system" fn ray(ray: *const WorldProbeRaySegment, hit: *mut WorldProbeRaycastResult, _: *const u8, _: u32, _: u64) -> i32 {
        let Some(z) = *GROUND.lock().unwrap_or_else(|e| e.into_inner()) else { return 0 };
        // SAFETY: as above.
        let (ray, hit) = unsafe { (&*ray, &mut *hit) };
        let around = *GROUND_AROUND.lock().unwrap_or_else(|e| e.into_inner());
        let is_far = around.is_some_and(|(at, far)| (ray.start[0] - at[0]).hypot(ray.start[1] - at[1]) > far);
        if is_far || !(ray.end[2]..=ray.start[2]).contains(&z) {
            return 0;
        }
        hit.hit_pos = [ray.start[0], ray.start[1], z, 0.0];
        1
    }

    /// A door's component: what the title keeps of the door is at 0x40, with its number, its flags and how far it stands
    /// open as [`super`] has them.
    extern "system" fn door_of(number: u32) -> u64 {
        by_number(number).map(beside).filter(|b| at::<u64>(*b, 0x40) != 0).unwrap_or(0)
    }

    extern "system" fn open_to(data: u64, open: f32, _: u8, why: u8) {
        assert_eq!(why, 0, "as the title gives it");
        // (One that opens away from the player, who is always on the same side of it here.)
        let open = if at::<u32>(data, OPENS_AWAY) != 0 { open.abs() } else { open };
        did(Did::Door(at(data, 0x10), open));
        put(data, 0xEA, half(open));
    }

    const OPENS_AWAY: usize = 0xF8;

    pub(crate) fn opens_away(door: u64, away: bool) {
        put(beside(door) + 0x100, OPENS_AWAY, u32::from(away));
    }

    extern "system" fn open_to_side(
        component: u64,
        asked: f32,
        to: f32,
        _: u8,
        how: u8,
        why: u8,
        none: i32,
        speed: *const trainer::Vec4A,
    ) {
        // SAFETY: what the engine gives the title.
        let still = unsafe { (*speed).0 } == [0.0; 4];
        assert!((how, why, none, asked == to && still) == (2, 0, 0, true), "as the title gives it");
        let data = at::<u64>(component, 0x40);
        did(Did::Door(at(data, 0x10), to));
        put(data, 0xEA, half(to));
    }

    /// A 16-bit float, for what it can hold.
    fn half(v: f32) -> u16 {
        let bits = v.to_bits();
        let exponent = ((bits >> 23) & 0xFF) as i32 - 112;
        let sign = (bits >> 16) & 0x8000;
        if exponent <= 0 { sign as u16 } else { (sign | (exponent as u32) << 10 | (bits >> 13) & 0x3FF) as u16 }
    }

    fn order(i: usize) -> u64 {
        // SAFETY: a place in the block that is never freed.
        unsafe { &raw const (*memory()).orders[i] as u64 }
    }

    fn orders_word(room: bool) -> u64 {
        // SAFETY: as above.
        unsafe { if room { &raw const (*memory()).orders_room as u64 } else { &raw const (*memory()).orders_taken as u64 } }
    }

    extern "system" fn parked_within(point: *const trainer::Vec4A, far: f32, parks: u8) -> u32 {
        assert!(point.is_aligned(), "the title reads it as one that is");
        // SAFETY: what the engine gives the title.
        let point = unsafe { (*point).0 };
        let taken = at::<u32>(orders_word(false), 0);
        let same = (0..taken as usize).find(|i| at::<[f32; 4]>(order(*i), 0x40) == point && at::<f32>(order(*i), 0x50) == far);
        if parks != 0 {
            if let Some(i) = same {
                let last = at::<[u32; 24]>(order(taken as usize - 1), 0);
                put(order(i), 0, last);
                put(orders_word(false), 0, taken - 1);
            }
            return 0;
        }
        if taken == at::<u32>(orders_word(true), 0) {
            return 0;
        }
        put(order(taken as usize), 0, 2u32);
        put(order(taken as usize), 0x40, point);
        put(order(taken as usize), 0x50, far);
        put(orders_word(false), 0, taken + 1);
        taken + 1
    }

    // ---- What has weight ----

    extern "system" fn set_velocity(body: u64, number: u32, to: *const trainer::Vec4A, _: u8) {
        follows_its_body(body);
        // SAFETY: what the engine gives the title.
        let [x, y, z, _] = unsafe { (*to).0 };
        if let Some(entity) = by_number(number).filter(|_| TAKES_SPEED.load(Ordering::SeqCst)) {
            set_speed_of(entity, [x, y, z]);
        }
    }

    /// The part with a character's body, its state at 0x4AC as [`super`] has it.
    extern "system" fn body_of(number: u32) -> u64 {
        by_number(number).filter(|e| slot(*e).0 == Kind::Ped).map_or(0, |e| beside(e) + 0x200)
    }

    /// The message that has a character loose for so long: here it is, until the test says otherwise.
    extern "system" fn be_loose(ped: u64, how: *const u8) -> u8 {
        // SAFETY: what the engine gives the title: a word, and the two times.
        let [_, least, most] = unsafe { std::ptr::read_unaligned(how as *const [i32; 3]) };
        did(Did::Loose(least, most));
        set_body(ped, 6);
        1
    }

    extern "system" fn go_loose_or_not(ped: u64, may: u8) {
        did(Did::MayGoLoose(may != 0));
        set_body(ped, if may != 0 { 2 } else { 0 });
    }

    /// What a character does says no to being left for standing up.
    static STAYS_DOWN: AtomicBool = AtomicBool::new(false);

    pub(crate) fn stays_down(on: bool) {
        STAYS_DOWN.store(on, Ordering::SeqCst);
    }

    extern "system" fn stands_at_once(ped: u64, _: u8, _: u8) {
        did(Did::StoodUp);
        if !STAYS_DOWN.load(Ordering::SeqCst) {
            set_body(ped, 2);
        }
    }

    pub(crate) fn set_body(ped: u64, state: u32) {
        put(beside(ped) + 0x200, 0x4AC, state);
    }

    /// Where a character was last sent on foot, and at which pace.
    static SENT: Mutex<Option<([f32; 3], f32)>> = Mutex::new(None);

    extern "system" fn walk_to(_: *const trainer::ScriptHandle, how: *const GoStraightRealParams) {
        // SAFETY: what the engine gives the title.
        let how = unsafe { &*how };
        *SENT.lock().unwrap() = Some(([how.pos[0], how.pos[1], how.pos[2]], how.move_blend));
    }

    extern "system" fn set_pace(_: u64, pace: f32) {
        if let Some((_, was)) = SENT.lock().unwrap().as_mut() {
            *was = pace;
        }
    }

    extern "system" fn stand_still(_: u64) {
        *SENT.lock().unwrap() = None;
    }

    /// `(speed along x)` of the walk it was last sent on: a walk, a run and a sprint as the title's.
    pub(crate) fn walks_at(entity: u64) -> f32 {
        let Some((to, pace)) = *SENT.lock().unwrap() else { return 0.0 };
        let speed = if pace <= 1.0 { 1.5 * pace } else { 1.5 + (pace - 1.0) * 2.4 };
        ((to[0] - place(entity)[0]) * 4.0).clamp(-speed, speed)
    }

    pub(crate) fn speed(entity: u64) -> [f32; 3] {
        at(entity, SPEED)
    }

    /// `s` seconds of the title for one that moves: it goes at its speed and falls, down to the `floor` where it is, its
    /// middle a metre over it.
    pub(crate) fn falls_for(entity: u64, s: f32, floor: impl Fn([f32; 3]) -> f32) {
        parachute_goes(entity, s);
        // (Who hangs on a parachute goes where it goes.)
        let on = Some(*HANGS_ON.lock().unwrap()).filter(|h| h.0 == entity && h.1 != 0).map(|h| h.1);
        let moves = on.unwrap_or(entity);
        let (mut is, mut goes) = (place(entity), speed(moves));
        goes[2] = if on.is_some() { goes[2] + (-4.5 - goes[2]) * s } else { goes[2] - 9.81 * s };
        if !TAKES_SPEED.load(Ordering::SeqCst) {
            goes = [0.0; 3];
        }
        if let Some(on) = on {
            is = place(on);
            is[2] -= UNDER_IT_M;
        }
        (0..3).for_each(|i| is[i] += goes[i] * s);
        let least = floor(is);
        if is[2] <= least {
            (is[2], goes[2]) = (least, 0.0);
            if at::<u32>(beside(entity), AIR) != 0 {
                over(entity);
                did(Did::Air("lands"));
            }
        }
        set_place(entity, is);
        set_speed_of(entity, goes);
        if let Some(on) = on {
            set_place(on, [is[0], is[1], is[2] + UNDER_IT_M]);
            set_speed_of(on, goes);
        }
    }

    // ---- The title's own fall ----

    /// Whether a character falls, and the updates since it began or came down; its fall's state, seven bits from the
    /// nineteenth on; the marks of a fall are where those of a jump are.
    const FALL: usize = 0x740;
    const FALL_SINCE: usize = 0x744;

    pub(crate) fn set_fall(ped: u64, falls: bool) {
        let was = at::<u32>(beside(ped), FALL) != 0;
        let since = if was == falls { at::<u32>(beside(ped), FALL_SINCE) + 1 } else { 0 };
        put(beside(ped), FALL, u32::from(falls));
        put(beside(ped), FALL_SINCE, since);
    }

    extern "system" fn tasks_of(number: u32) -> u64 {
        let Some(ped) = by_number(number).filter(|e| slot(*e).0 == Kind::Ped) else { return 0 };
        put(beside(ped) + 0x200, 0x660, beside(ped));
        put(beside(ped) + 0x200, 0x668, beside(ped));
        beside(ped) + 0x200
    }

    /// The parachute's, while there is one; and the fall: it begins for two updates, falls, and lands for twenty.
    extern "system" fn find_task(tasks: u64, which: u32) -> u64 {
        if which == 0x44 {
            put(tasks, CHUTE_TASK, find_task as *const () as u64);
            return if at::<u32>(tasks, AIR) == 0 { 0 } else { tasks + CHUTE_TASK as u64 };
        }
        let (falls, since) = (at::<u32>(tasks, FALL) != 0, at::<u32>(tasks, FALL_SINCE));
        let state = match (falls, since) {
            (true, 0..=1) => 0u32,
            (true, _) => 1,
            (false, ..=20) => 3,
            _ => return 0,
        };
        assert_eq!(which, 0x1B6);
        put(tasks + 0x750, 0xD0, state << 18);
        tasks + 0x750
    }

    /// The part with those marks, 0xE40 and 0xE58 in it as [`super`] reads them.
    extern "system" fn marks_of(number: u32) -> u64 {
        let ped = by_number(number).unwrap_or(0);
        if ped == 0 {
            return 0;
        }
        put(beside(ped) + 0x828, 0, u64::from(at::<u32>(beside(ped), FALL)) << 3);
        put(beside(ped) + 0x828, 0x18, 0u64);
        beside(ped) + 0x828 - 0xE40
    }

    // ---- Parachutes ----

    /// How a character is in the air, as [`super::own_air`] tells it, behind it; its task, and where that steers to.
    const AIR: usize = 0x700;
    const CHUTE_TASK: usize = 0x710;
    const STEERED: usize = 0x720;

    pub(crate) fn set_air(ped: u64, air: u8) {
        put(beside(ped), AIR, u32::from(air));
    }

    // What the title does with a parachute from one update to the next, as its own code has it. Who is marked to show the pack
    // and is lent one the way that has it made gets the pack, once it is loaded; who has the pack, the parachute that opens,
    // once that is loaded; and who is told to open goes on falling free until that one is there, is hung on it, and it opens.

    /// One that hangs on something, and on what.
    static HANGS_ON: Mutex<(u64, u64)> = Mutex::new((0, 0));
    /// The part with what is worn, one for all: the marks, the sorts, what opens and the pack.
    static WORN: [AtomicU32; 64] = [const { AtomicU32::new(0) }; 64];
    const MARKS: usize = 0x10 / 4;
    const SORTS: usize = 0x7C / 4;
    const CANOPY: usize = 0x90 / 4;
    const PACK: usize = 0xA8 / 4;
    const NONE: u32 = 0x1_FFFF;
    static MAKES_PACKS: AtomicBool = AtomicBool::new(true);
    const UNDER_IT_M: f32 = 6.0;

    #[derive(Clone, Copy)]
    struct Chute {
        /// Who it is made for; and what opens, an object.
        ped: u64,
        canopy: u64,
        open: bool,
        loads_ms: f32,
        /// So long until the pack, and until what opens, is there: once it is being loaded.
        pack_in: Option<f32>,
        canopy_in: Option<f32>,
        /// How long it is as it is now; and so many jumps are over by themselves before long, as was seen.
        for_ms: f32,
        ends: u32,
    }

    impl Chute {
        const NEW: Self =
            Self { ped: 0, canopy: 0, open: false, loads_ms: 300.0, pack_in: None, canopy_in: None, for_ms: 0.0, ends: 0 };
    }

    static CHUTE: Mutex<Chute> = Mutex::new(Chute::NEW);

    fn there(what: usize) -> bool {
        WORN[what].load(Ordering::SeqCst) != NONE
    }

    fn is_now(ped: u64, c: &mut Chute, air: u8) {
        c.for_ms = 0.0;
        set_air(ped, air);
    }

    fn loaded(left: &mut Option<f32>, takes_ms: f32, ms: f32) -> bool {
        let still = left.get_or_insert(takes_ms);
        *still -= ms;
        let is = *still <= 0.0;
        if is {
            *left = None;
        }
        is
    }

    fn parachute_goes(ped: u64, s: f32) {
        let mut c = CHUTE.lock().unwrap();
        if c.ped != ped || ped == 0 {
            return;
        }
        let ms = s * 1_000.0;
        c.for_ms += ms;
        let takes_ms = c.loads_ms;
        if c.pack_in.is_some() && loaded(&mut c.pack_in, takes_ms, ms) {
            WORN[PACK].store(0x20_0001, Ordering::SeqCst);
        } else if there(PACK) && !there(CANOPY) && loaded(&mut c.canopy_in, takes_ms, ms) {
            WORN[CANOPY].store(0x20_0002, Ordering::SeqCst);
        } else if !there(PACK) {
            WORN[CANOPY].store(NONE, Ordering::SeqCst);
        }
        let hangs = *HANGS_ON.lock().unwrap() != (0, 0);
        match air(ped) {
            // (Who has none on is not jumping any longer at the next look.)
            1 if WORN[SORTS].load(Ordering::SeqCst) == 0 => is_now(ped, &mut c, 0),
            1 if c.ends > 0 && c.for_ms > 600.0 => {
                (c.ends, c.open) = (c.ends - 1, false);
                is_now(ped, &mut c, 0);
                did(Did::Air("is over"));
            }
            1 if c.open && there(CANOPY) && !hangs => {
                let [x, y, z] = place(ped);
                set_place(c.canopy, [x, y, z + UNDER_IT_M]);
                set_speed_of(c.canopy, speed(ped));
                *HANGS_ON.lock().unwrap() = (ped, c.canopy);
            }
            1 if c.open && hangs => {
                is_now(ped, &mut c, 2);
                did(Did::Air("opens"));
            }
            2 if c.for_ms > 800.0 => is_now(ped, &mut c, 3),
            _ => {}
        }
    }

    /// It hangs on nothing any more, and its parachute is gone; the pack is not.
    fn over(ped: u64) {
        let mut c = CHUTE.lock().unwrap();
        c.open = false;
        *HANGS_ON.lock().unwrap() = (0, 0);
        WORN[CANOPY].store(NONE, Ordering::SeqCst);
        is_now(ped, &mut c, 0);
    }

    pub(crate) fn hang(ped: u64, on: u64) {
        *HANGS_ON.lock().unwrap() = (ped, on);
    }

    extern "system" fn carried_by(number: u32) -> u64 {
        let (ped, on) = *HANGS_ON.lock().unwrap();
        if by_number(number) == Some(ped) { on } else { 0 }
    }

    extern "system" fn wears(_number: u32) -> u8 {
        u8::from(WORN[SORTS].load(Ordering::SeqCst) & 0xE != 0)
    }

    extern "system" fn puts_on(ped: u64, shown: u8, looks: u32, sort: u32) {
        assert!(looks == 0 && sort == 8, "the one the title lends: {looks} {sort}");
        let mut c = CHUTE.lock().unwrap();
        c.ped = ped;
        if WORN[SORTS].fetch_or(sort, Ordering::SeqCst) == 0 {
            did(Did::Air("is lent one"));
        }
        let made = shown != 0 && WORN[MARKS].load(Ordering::SeqCst) & 1 != 0 && MAKES_PACKS.load(Ordering::SeqCst);
        if made && !there(PACK) {
            let takes_ms = c.loads_ms;
            c.pack_in.get_or_insert(takes_ms);
        }
    }

    extern "system" fn takes_off(ped: u64, how: u8) {
        assert!(how == 1 && air(ped) == 0, "once it stands");
        WORN[PACK].store(NONE, Ordering::SeqCst);
        WORN[CANOPY].store(NONE, Ordering::SeqCst);
        did(Did::Air("is taken off"));
    }

    extern "system" fn worn(_number: u32) -> u64 {
        WORN.as_ptr() as u64
    }

    pub(crate) fn makes_packs(on: bool) {
        MAKES_PACKS.store(on, Ordering::SeqCst);
    }

    /// The pack takes so long, and then what opens as long again.
    pub(crate) fn loads_a_parachute_in(ms: f32) {
        CHUTE.lock().unwrap().loads_ms = ms;
    }

    pub(crate) fn ends_jumps(times: u32) {
        CHUTE.lock().unwrap().ends = times;
    }

    pub(crate) fn air(ped: u64) -> u8 {
        at::<u32>(beside(ped), AIR) as u8
    }

    pub(crate) fn steered(ped: u64) -> [f32; 3] {
        at(beside(ped), STEERED)
    }

    /// The title looks at none of this: a character without tasks ends the game.
    extern "system" fn air_state(ped: u64) -> i32 {
        assert_ne!(at::<u64>(beside(ped) + 0x200, 0x660), 0, "it was looked at first");
        at::<i32>(beside(ped), AIR) - 1
    }

    /// (The title's command has it opened at once.)
    extern "system" fn jumps(handle: *const trainer::ScriptHandle) {
        // SAFETY: what the engine gives the title.
        let ped = unsafe { (*handle).0[0] };
        let mut c = CHUTE.lock().unwrap();
        (c.ped, c.open) = (ped, true);
        is_now(ped, &mut c, 1);
        did(Did::Air("jumps"));
    }

    extern "system" fn free_fall(ped: u64, on: u8, _: u16) {
        if on == 0 && air(ped) != 0 {
            over(ped);
            did(Did::Air("stops"));
        }
    }

    /// (Only who falls free can open; and one that is open is cut.)
    extern "system" fn opens(ped: u64, on: u8, _: u16) {
        if on != 0 {
            CHUTE.lock().unwrap().open |= air(ped) == 1;
            return;
        }
        if air(ped) >= 2 {
            over(ped);
            set_air(ped, 1);
            did(Did::Air("is cut"));
        }
        CHUTE.lock().unwrap().open = false;
    }

    extern "system" fn steers(task: u64, whom: u64, to: *const trainer::Vec4A) {
        assert!(whom == 0 && to.is_aligned(), "as the title reads it");
        // SAFETY: what the engine gives the title.
        let [x, y, z, _] = unsafe { (*to).0 };
        put(task - CHUTE_TASK as u64, STEERED, [x, y, z]);
    }

    // ---- What the tests do ----

    /// The points nothing parks around, and how far.
    pub(crate) fn orders_given() -> Vec<([f32; 3], f32)> {
        (0..at::<u32>(orders_word(false), 0) as usize).map(|i| (at(order(i), 0x40), at(order(i), 0x50))).collect()
    }

    pub(crate) fn forget_orders() {
        put(orders_word(false), 0, 0u32);
    }

    pub(crate) fn room_for_orders(room: u32) {
        put(orders_word(true), 0, room);
    }

    /// The title is taking this vehicle or character away already.
    pub(crate) fn mark_going(entity: u64) {
        let mark = if slot(entity).0 == Kind::Ped { PED_PART + 0x14 } else { GOING };
        put(beside(entity), mark, 1u32);
    }

    /// Nothing is left of it but its place in the tables; or of a wagon but what every vehicle has.
    pub(crate) fn take_parts(vehicle: u64) {
        put(beside(vehicle), PARTS_GONE, 1u32);
    }

    pub(crate) fn take_train_part(wagon: u64) {
        put(beside(wagon), HAS_TRAIN_PART, 0u32);
    }

    pub(crate) fn give_train_part(wagon: u64) {
        put(beside(wagon), HAS_TRAIN_PART, 1u32);
    }

    /// The kind of a vehicle that goes on rails: 12 to 14.
    pub(crate) fn set_rails(vehicle: u64, kind: u8) {
        put(vehicle, RAILS, kind);
    }

    /// How far a door stands open.
    pub(crate) fn opening(door: u64) -> f32 {
        f16_bits_to_f32(at(beside(door) + 0x100, 0xEA))
    }

    pub(crate) fn set_opening(door: u64, to: f32) {
        put(beside(door) + 0x100, 0xEA, half(to));
    }

    fn table() -> RvaTable {
        let mut table = places();
        table.leonida_set_rva("speed_at", speed_at as *const () as u64 - BASE);
        // SAFETY: a place in the block that is never freed.
        table.leonida_set_rva("script_handles", unsafe { &raw const (*memory()).handles_at as u64 } - BASE);
        table.leonida_set_rva("parked_within", parked_within as *const () as u64 - BASE);
        table.leonida_set_rva("parked_orders", order(0) - BASE);
        table.leonida_set_rva("parked_orders_taken", orders_word(false) - BASE);
        table.leonida_set_rva("parked_orders_room", orders_word(true) - BASE);
        table.leonida_set_rva("vehicle_component_of", vehicle_part_of as *const () as u64 - BASE);
        table.leonida_set_rva("door_open_to_side", open_to_side as *const () as u64 - BASE);
        table.leonida_set_rva("train_component_of", train_part_of as *const () as u64 - BASE);
        table.leonida_set_rva("update_entity_now", 1);
        table.leonida_set_rva("seating_component_of", seating_part_of as *const () as u64 - BASE);
        table
    }

    fn places() -> RvaTable {
        let of = |f: *const ()| f as u64 - BASE;
        // SAFETY: a place in the block that is never freed.
        let points = unsafe { &raw const (*memory()).points as u64 } - BASE;
        RvaTable {
            loaded: true,
            ped_pool: points,
            vehicle_pool: points + 8,
            object_pool: points + 16,
            local_player_ped: points + 24,
            current_vehicle: points + 32,
            g_loading_screen_ctx: points + 40,
            clock_datetime: world(0) - BASE,
            clock_hour: 0,
            clock_minute: 4,
            clock_second: 8,
            fn_clock_set_time: of(set_clock as *const ()),
            weather_struct: world(3) - BASE,
            weather_next_type: 4,
            fn_weather_set_now: of(set_weather as *const ()),
            pool_storage: 0,
            pool_elem_size: 8,
            pool_max_count: 16,
            pool_active_count: 40,
            fn_get_phys_sync_comp: of(moves as *const ()),
            fn_get_entity_velocity_inner: of(speed_by_handle as *const ()),
            fn_veh_is_tyre_burst: of(is_tyre_burst as *const ()),
            pool_flags: 24,
            ped_right_vec: RIGHT as u64,
            ped_forward_vec: RIGHT as u64 + 0x10,
            ped_up_vec: RIGHT as u64 + 0x20,
            ped_pos_packed: PLACE as u64,
            ped_entity_id: NUMBER as u64,
            entity_ph_inst: INSTANCE as u64,
            entity_type: 0x30,
            veh_class_byte: RAILS as u64,
            fn_delete_vehicle_helper: of(delete_vehicle as *const ()),
            fn_destroy_ped_deferred: of(delete_ped as *const ()),
            fn_get_ped_player_comp: of(ped_part_of as *const ()),
            fn_destroy_entity: of(delete_with as *const ()),
            fn_get_ped_seat_warp_comp: of(seat_of as *const ()),
            fn_get_ped_flags_comp: of(seat_by_number as *const ()),
            fn_get_animal_tuning_comp: of(animal_part_of as *const ()),
            fn_ped_detach_from_vehicle: of(get_out as *const ()),
            fn_get_veh_seat_mgr: of(seats_of as *const ()),
            fn_veh_get_ped_in_seat: of(ped_in_seat as *const ()),
            fn_get_or_create_damage_proof_comp: of(proofs_of as *const ()),
            fn_get_damage_proof_comp: of(proofs_by_number as *const ()),
            fn_set_damage_proof_comp_flag: of(set_proof as *const ()),
            fn_set_entity_collision: of(collides as *const ()),
            fn_get_script_handle_for_entity: of(handle_of as *const ()),
            fn_entity_set_visible: of(shows as *const ()),
            fn_get_ped_health_comp: of(health_of as *const ()),
            fn_health_comp_set_health: of(set_health as *const ()),
            fn_is_ped_dead: of(is_dead as *const ()),
            health_comp_cur_off: 0x40,
            health_comp_max_off: 0x38,
            fn_get_veh_damage_comp: of(engine_of as *const ()),
            fn_get_entity_damage_comp: of(blown as *const ()),
            fn_phys_freeze: of(freeze as *const ()),
            fn_phys_unfreeze: of(unfreeze as *const ()),
            fn_get_ped_ragdoll_comp: of(ragdoll_of as *const ()),
            fn_set_ped_can_ragdoll_direct: of(can_ragdoll as *const ()),
            fn_ped_teleport: of(move_ped as *const ()),
            fn_worldprobe_raycast_sync: of(ray as *const ()),
            fn_set_world_gravity: of(set_gravity as *const ()),
            fn_world_set_wind_or_scale: of(set_speed as *const ()),
            fn_get_wanted_comp_ex: of(stars_of as *const ()),
            wanted_level_off: 4,
            fn_set_wanted_level: of(set_stars as *const ()),
            fn_set_player_radio_station_spec: of(set_radio as *const ()),
            fn_get_door_comp: of(door_of as *const ()),
            fn_door_set_open_ratio: of(open_to as *const ()),
            fn_set_entity_velocity: of(set_velocity as *const ()),
            ..RvaTable::default()
        }
    }

    /// An empty world, one test at a time.
    pub(crate) fn title() -> Title {
        let alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the block is ours, and this test's alone for as long as it holds the lock.
        unsafe {
            let m = memory();
            std::ptr::write_bytes(m, 0, 1);
            (*m).calls = [move_other as *const () as u64; 128];
            (*m).calls[0x178 / 8] = set_position as *const () as u64;
            (*m).world = [12, 0, 0, 10, 0];
            (*m).orders_room = 16;
            (*m).handles_at = handles();
            (*m).handles[4] = HANDLES;
            for kind in KINDS {
                let pool = &raw mut (*m).pools[kind as usize];
                (*pool).head[0] = &raw const (*pool).entities as u64;
                (*pool).head[1] = EACH as u64;
                (*pool).head[2] = SLOTS as u64;
                (*pool).head[3] = &raw const (*pool).flags as u64;
                (*m).points[kind as usize] = &raw const (*pool).head as u64;
            }
        }
        DID.lock().unwrap_or_else(|e| e.into_inner()).clear();
        HAVE_A_PLACE.iter().for_each(|have| have.lock().unwrap_or_else(|e| e.into_inner()).clear());
        (0..2).for_each(|which| set_places(which, 0, 0));
        // (The next test's cars have the addresses and numbers of this one's: a car its player had left was spared there.)
        super::LEFT.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // (Nor is anything on its way that another one asked for.)
        super::asks_for_nothing();
        super::COOP_VEH_INFLIGHT_MAP.lock().unwrap_or_else(|e| e.into_inner()).clear();
        *GROUND.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *GROUND_AROUND.lock().unwrap_or_else(|e| e.into_inner()) = None;
        KEEPS.store(false, Ordering::SeqCst);
        WRECKS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        TAKES_HEALTH.store(true, Ordering::SeqCst);
        LATER.store(false, Ordering::SeqCst);
        ALONG.store(0, Ordering::SeqCst);
        SEATS_NOBODY.store(0, Ordering::SeqCst);
        the_models_are_there();
        *MODELS_HELD.lock().unwrap_or_else(|e| e.into_inner()) = (Vec::new(), 0, 0);
        TAKES_SPEED.store(true, Ordering::SeqCst);
        AFRESH.store(0, Ordering::SeqCst);
        *CHUTE.lock().unwrap_or_else(|e| e.into_inner()) = Chute::NEW;
        WORN.iter().for_each(|word| word.store(0, Ordering::SeqCst));
        [CANOPY, PACK].iter().for_each(|what| WORN[*what].store(NONE, Ordering::SeqCst));
        MAKES_PACKS.store(true, Ordering::SeqCst);
        *HANGS_ON.lock().unwrap_or_else(|e| e.into_inner()) = (0, 0);
        // What another test left of the engine's own notes.
        MADE_HERE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        COPIES_HERE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // (By address: a car of the next test's at the place of one that was hidden was in nobody's way.)
        OUT_OF_SIGHT.lock().unwrap_or_else(|e| e.into_inner()).clear();
        GIVES_PARTS_BACK.store(false, Ordering::SeqCst);
        ASKED_AWAY.lock().unwrap_or_else(|e| e.into_inner()).clear();
        // (By place: a car where another test had one taken away three times is kept out of sight instead.)
        ASKED.lock().unwrap_or_else(|e| e.into_inner()).clear();
        LOOSE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        SEEN.lock().unwrap_or_else(|e| e.into_inner()).clear();
        LENT.lock().unwrap_or_else(|e| e.into_inner()).clear();
        ANY_LENT.store(false, Ordering::SeqCst);
        THEIRS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        THROUGH.lock().unwrap_or_else(|e| e.into_inner()).clear();
        *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = Taken::NOTHING;
        CHARACTER_WAITS.store(false, Ordering::SeqCst);
        STAYS_DOWN.store(false, Ordering::SeqCst);
        *PENDING_WP_SETTLE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        HAS_PENDING_WP_SETTLE.store(false, Ordering::SeqCst);
        for mark in [&TELEPORT_FALL_SHIELD_UNTIL_US, &TELEPORT_FALL_SHIELD_PED, &WP_SETTLE_FROZEN_ENT] {
            mark.store(0, Ordering::SeqCst);
        }
        Title { table: table(), _alone: alone }
    }

    pub(crate) fn remove(entity: u64) {
        if at::<u32>(entity, HAS_HANDLE) != 0 {
            put(entity, HAS_HANDLE, 0u32);
            put(handles(), 40, at::<u32>(handles(), 40) - 1);
        }
        put(flag(entity), 0, 0u32);
    }

    /// The table of what scripts hold: its address, and in it how many there are.
    static HELD: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];

    pub(crate) fn set_held_by_scripts(held: u32) {
        HELD[1 + 5].store(u64::from(held), Ordering::SeqCst);
    }

    /// The title's tables of the places that what it is asked for takes, of vehicles and of people: the address of each, and in
    /// it how many places there are and how many are taken.
    static PLACES: [[AtomicU64; 9]; 2] = [const { [const { AtomicU64::new(0) }; 9] }; 2];
    /// Which vehicles and which people have one.
    static HAVE_A_PLACE: [Mutex<Vec<u64>>; 2] = [const { Mutex::new(Vec::new()) }; 2];

    /// `which`: 0 of vehicles, 1 of people.
    pub(crate) fn set_places(which: usize, taken: u32, room: u32) {
        PLACES[which][1 + 2].store(u64::from(room), Ordering::SeqCst);
        PLACES[which][1 + 5].store(u64::from(taken), Ordering::SeqCst);
    }

    /// How many places are taken by what it was asked for, and how many there are. (One that is gone has none any more.)
    pub(crate) fn places_taken(which: usize) -> (u32, u32) {
        let mut have = HAVE_A_PLACE[which].lock().unwrap_or_else(|e| e.into_inner());
        have.retain(|one| at::<u32>(flag(*one), 0) != 0);
        PLACES[which][1 + 5].store(have.len() as u64, Ordering::SeqCst);
        (have.len() as u32, PLACES[which][1 + 2].load(Ordering::SeqCst) as u32)
    }

    pub(crate) fn takes_a_place(which: usize, entity: u64) -> u64 {
        HAVE_A_PLACE[which].lock().unwrap_or_else(|e| e.into_inner()).push(entity);
        entity
    }

    /// How many vehicles it was asked for and has not made.
    pub(crate) fn vehicles_asked_for() -> usize {
        VEHICLES_ASKED.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// So many vehicles, or people, are in the title's table, whoever they are.
    pub(crate) fn set_taken(rvas: &RvaTable, vehicles: bool, taken: u32) {
        let pool = at::<u64>(BASE + if vehicles { rvas.vehicle_pool } else { rvas.ped_pool }, 0);
        put(pool, rvas.pool_active_count as usize, taken);
    }

    pub(crate) fn place(entity: u64) -> [f32; 3] {
        trainer::unpack_sector_pos(at(entity, PLACE))
    }

    pub(crate) fn set_place(entity: u64, to: [f32; 3]) {
        put(entity, PLACE, trainer::pack_sector_pos(to));
    }

    fn stand_up(ped: u64) {
        // SAFETY: a place in the block that is never freed.
        let points = unsafe { &raw const (*memory()).points as u64 };
        if at::<u64>(points, 24) == ped {
            put(points, 32, 0u64);
        }
        let seat = beside(ped);
        put(seat, 0x10, 0u8);
        put(seat, 0x898, 0u64);
        put(seat, WAY_OUT, -1i32);
        for i in 0..SLOTS {
            let seats = beside(entity_at(Kind::Vehicle, i));
            for s in 0..4 {
                if at::<u64>(seats, 0x100 + 8 * s) == ped {
                    put(seats, 0x100 + 8 * s, 0u64);
                }
            }
        }
    }

    /// What the title says an entity is, where the engine reads it.
    pub(crate) fn set_model(entity: u64, model: u64) {
        let kind: &'static mut [u64; 64] = Box::leak(Box::new([0; 64]));
        kind[0x60 / 8] = model;
        put(entity, 0x20, kind.as_ptr() as u64);
    }

    /// How big it is: the corners of its model.
    pub(crate) fn set_size(entity: u64, (low, high): ([f32; 3], [f32; 3])) {
        if at::<u64>(entity, 0x20) == 0 {
            set_model(entity, 0xB16);
        }
        let model = at::<u64>(entity, 0x20);
        put(model, 0x30, low);
        put(model, 0x40, high);
    }

    /// Whether other things run into it, and whether it is seen.
    pub(crate) fn is_there_for_all(entity: u64) -> [bool; 2] {
        [HOLLOW, UNSEEN].map(|mark| at::<u32>(entity, mark) == 0)
    }

    fn health_at(entity: u64) -> usize {
        HEALTH + if slot(entity).0 == Kind::Ped { 0x40 } else { 0xA4 }
    }

    /// A character's health, or a vehicle's engine's.
    pub(crate) fn health(entity: u64) -> f32 {
        at(entity, health_at(entity))
    }

    pub(crate) fn set_health_to(entity: u64, to: f32) {
        put(entity, health_at(entity), to);
    }

    pub(crate) fn number(entity: u64) -> u32 {
        at(entity, NUMBER)
    }

    /// What keeps an entity from harm, one bit each.
    pub(crate) fn proofs(entity: u64) -> u32 {
        at(entity, PROOFS + 0x10)
    }

    pub(crate) fn set_proofs(entity: u64, bits: u32) {
        put(entity, HAS_PROOFS, 1u32);
        put(entity, PROOFS + 0x10, bits);
    }

    /// Another one at the same address.
    pub(crate) fn renumber(entity: u64) {
        give_number(entity);
    }

    extern "system" fn has_its_sort_set(entity: u64, sort: u32) {
        set_kind(entity, sort);
    }

    /// What the title takes it for: traffic (5), one it keeps (6), a mission's (7).
    pub(crate) fn set_kind(entity: u64, kind: u32) {
        put(entity, 0xE8, kind << 18);
    }

    pub(crate) fn sits_in(ped: u64) -> Option<u64> {
        Some(at::<u64>(beside(ped), 0x898)).filter(|v| *v != 0)
    }

    /// The title makes one: in the first free place, with a number of its own.
    fn made(kind: Kind, to: [f32; 3]) -> u64 {
        let entity = (0..SLOTS).map(|i| entity_at(kind, i)).find(|e| at::<u32>(flag(*e), 0) == 0).expect("room");
        for word in [PARTS_GONE, HAS_TRAIN_PART, IS_ANIMAL, GOING, PED_PART + 0x14] {
            put(beside(entity), word, 0u32);
        }
        if kind == Kind::Object {
            put(beside(entity), 0x40, 0u64);
        }
        if kind == Kind::Ped {
            put(beside(entity), WAY_OUT, -1i32);
            put(beside(entity), NOT_WHOLE, 0u32);
        }
        // SAFETY: a slot of the block, which nothing else uses.
        unsafe { std::ptr::write_bytes(entity as *mut u8, 0, EACH) };
        // SAFETY: a place in the block that is never freed.
        put(entity, 0, unsafe { &raw const (*memory()).calls as u64 });
        put(entity, 0x30, if kind == Kind::Ped { 3u8 } else { 2 });
        give_number(entity);
        has_its_body(entity);
        has_state(entity, 12, 12);
        if kind == Kind::Ped {
            set_in_the_world(entity, 3);
        }
        for i in 0..3 {
            put(entity, RIGHT + 0x14 * i, 1.0f32);
        }
        match kind {
            Kind::Ped => [0x38, 0x40].iter().for_each(|off| put(entity, HEALTH + off, 200.0f32)),
            Kind::Vehicle => [0xA4, 0xA8].iter().for_each(|off| put(entity, HEALTH + off, 1_000.0f32)),
            Kind::Object => {}
        }
        put(flag(entity), 0, 1u32);
        set_place(entity, to);
        entity
    }

    extern "system" fn model_number(_hash: u64, to: *mut u32, _: u32) {
        // SAFETY: the engine's own number.
        unsafe { *to = 1 };
    }

    /// Whether the models are still on their way: they are there once they are asked for and this is over.
    static MODELS_COME: AtomicBool = AtomicBool::new(false);
    /// The requests for a model that are held, and how many were let go.
    static MODELS_HELD: Mutex<(Vec<u32>, u32, u32)> = Mutex::new((Vec::new(), 0, 0));

    extern "system" fn model_is_there(_number: u32) -> u8 {
        u8::from(!MODELS_COME.load(Ordering::SeqCst))
    }

    extern "system" fn asks_for_a_model(to: *mut u32, _number: u32) -> *mut u32 {
        let mut held = MODELS_HELD.lock().unwrap_or_else(|e| e.into_inner());
        held.1 += 1;
        let request = held.1;
        held.0.push(request);
        // SAFETY: the engine's own word for it.
        unsafe { *to = request };
        to
    }

    extern "system" fn lets_a_model_go(request: *mut u32) {
        // SAFETY: as above.
        let is = unsafe { std::mem::take(&mut *request) };
        let mut held = MODELS_HELD.lock().unwrap_or_else(|e| e.into_inner());
        assert!(held.0.contains(&is), "a request that is not held is let go");
        held.0.retain(|one| *one != is);
        held.2 += 1;
    }

    pub(crate) fn models_held() -> usize {
        MODELS_HELD.lock().unwrap_or_else(|e| e.into_inner()).0.len()
    }

    pub(crate) fn models_let_go() -> u32 {
        MODELS_HELD.lock().unwrap_or_else(|e| e.into_inner()).2
    }

    pub(crate) fn the_models_are_there() {
        MODELS_COME.store(false, Ordering::SeqCst);
    }

    /// (The place is the last row of the matrix.)
    extern "system" fn begins_a_character(params: *mut u8, _model: *const u32, at: *const [f32; 16]) -> *mut u8 {
        // SAFETY: what the engine gives the title: room for the parameters, and a matrix.
        unsafe { params.add(0x100).cast::<[f32; 3]>().write_unaligned([(*at)[12], (*at)[13], (*at)[14]]) };
        params
    }

    extern "system" fn makes_a_character(params: *mut u8) -> u64 {
        // SAFETY: as [`begins_a_character`] left it.
        takes_a_place(1, made(Kind::Ped, unsafe { params.add(0x100).cast::<[f32; 3]>().read_unaligned() }))
    }

    /// The vehicles it was asked for and has not made yet: what for, whom to call back, and what was asked.
    static VEHICLES_ASKED: Mutex<Vec<VehicleAsked>> = Mutex::new(Vec::new());

    /// The title's copy of what it was asked: whom to call when it is made, when it is dropped, and to ask whether it is still
    /// wanted, each with what it was given to give back; and the parameters.
    struct VehicleAsked {
        calls: [([u64; 2], u64); 3],
        params: Vec<u8>,
    }

    extern "system" fn begins_a_vehicle(params: *mut super::VehCreationParams) -> *mut u8 {
        params.cast()
    }

    extern "system" fn ends_a_vehicle(_: *mut u8) {}

    extern "system" fn is_asked_for_a_vehicle(
        made: *const super::TitleCallback,
        failed: *const super::TitleCallback,
        params: *const super::VehCreationParams,
        wanted: *const super::TitleCallback,
    ) -> i32 {
        // SAFETY: what the engine gives the title: whom to call back with what, and the parameters.
        let calls = [made, failed, wanted].map(|of| unsafe {
            let [state, call, copy, _] = (*of).0;
            let mut kept = [0u64; 2];
            if call != 0 {
                std::mem::transmute::<u64, extern "system" fn(*mut u64, *const u64)>(copy)(kept.as_mut_ptr(), state as *const u64);
            }
            (kept, call)
        });
        // SAFETY: as above.
        let params = unsafe { (*params).0.to_vec() };
        let mut asked = VEHICLES_ASKED.lock().unwrap_or_else(|e| e.into_inner());
        asked.push(VehicleAsked { calls, params });
        asked.len() as i32
    }

    /// The title's turn: it makes the vehicles it was asked for, of the sort they were asked for as, and calls back. Then room
    /// is made for those that asked for it (+0x693): whatever touches one goes, unless it is of a mission's sort (4) or of the
    /// one that stays (6). (That is how `0x2363cb0`, `0xe44300` and `0x4d4da0` do it.)
    pub(crate) fn finishes_vehicles() {
        // (What is not wanted any more is dropped first, and whoever asked is told.)
        let all = std::mem::take(&mut *VEHICLES_ASKED.lock().unwrap_or_else(|e| e.into_inner()));
        let is_wanted = |one: &VehicleAsked| {
            let (state, call) = &one.calls[2];
            // SAFETY: the engine's own function, as it was given to the title.
            let asks = || unsafe { std::mem::transmute::<u64, extern "system" fn(*const u64, u64) -> u8>(*call) };
            *call == 0 || asks()(state.as_ptr(), 0) != 0
        };
        let (wanted, dropped): (Vec<_>, Vec<_>) = all.into_iter().partition(is_wanted);
        VEHICLES_ASKED.lock().unwrap_or_else(|e| e.into_inner()).extend(wanted);
        for one in dropped {
            let (state, call) = &one.calls[1];
            // SAFETY: as above.
            let is_dropped = unsafe { std::mem::transmute::<u64, extern "system" fn(*const u64, u64, u64)>(*call) };
            is_dropped(state.as_ptr(), 0, 0);
        }
        // (With a table of places: while ten are left, and the rest waits its turn, in the order they were asked for.)
        let (taken, places) = places_taken(0);
        let asked = {
            let mut all = VEHICLES_ASKED.lock().unwrap_or_else(|e| e.into_inner());
            let n = if places == 0 { all.len() } else { all.len().min(places.saturating_sub(taken + 10) as usize) };
            all.drain(..n).collect::<Vec<_>>()
        };
        let mut room = Vec::new();
        for VehicleAsked { calls: [(state, call), ..], params } in asked {
            let word = |at: usize| <[u8; 4]>::try_from(&params[at..at + 4]).unwrap();
            let row = |i: usize| -> [f32; 3] { std::array::from_fn(|k| f32::from_le_bytes(word(0x650 + 16 * i + 4 * k))) };
            let vehicle = takes_a_place(0, made(Kind::Vehicle, row(3)));
            (0..3).for_each(|i| put(vehicle, RIGHT + 0x10 * i, row(i)));
            set_kind(vehicle, u32::from_le_bytes(word(0x638)));
            set_model(vehicle, 11);
            if params[0x693] == 1 {
                room.push(vehicle);
            }
            // SAFETY: the engine's own function, as it was given to the title.
            let call: extern "system" fn(*const u64, u64, u64) = unsafe { std::mem::transmute(call as usize) };
            call(state.as_ptr(), 0, vehicle);
        }
        for vehicle in room {
            let all = (0..SLOTS).map(|i| entity_at(Kind::Vehicle, i)).filter(|e| at::<u32>(flag(*e), 0) != 0);
            let goes = |other: &u64| *other != vehicle && !matches!(at::<u32>(*other, 0xE8) >> 18 & 15, 4 | 6) && touches(vehicle, *other);
            // (It is taken away later in the picture: one that goes still has others go.)
            all.filter(goes).collect::<Vec<_>>().into_iter().for_each(mark_going);
        }
        let going = |e: &u64| at::<u32>(flag(*e), 0) != 0 && at::<u32>(beside(*e), GOING) != 0;
        (0..SLOTS).map(|i| entity_at(Kind::Vehicle, i)).filter(going).for_each(remove);
    }

    /// Whether two vehicles of 4.6 m by 1.9 m touch.
    fn touches(a: u64, b: u64) -> bool {
        let axes = |e: u64| [at::<[f32; 3]>(e, RIGHT), at::<[f32; 3]>(e, RIGHT + 0x10)];
        let (of_a, of_b, from, to) = (axes(a), axes(b), place(a), place(b));
        let along = |axis: [f32; 3], other: [f32; 3]| (axis[0] * other[0] + axis[1] * other[1]).abs();
        let reach = |of: [[f32; 3]; 2], axis: [f32; 3]| 0.95 * along(axis, of[0]) + 2.3 * along(axis, of[1]);
        let way = std::array::from_fn(|i| to[i] - from[i]);
        way[2].abs() < 1.6 && of_a.into_iter().chain(of_b).all(|axis| along(axis, way) <= reach(of_a, axis) + reach(of_b, axis))
    }

    extern "system" fn gives_looks(ped: u64, _: u32, _: u32) {
        did(Did::Looks(ped));
    }

    extern "system" fn joins_the_world(ped: u64, _: u32, _: u32, _: u32, _: u64, _: u8) {
        did(Did::Joins(ped));
    }

    impl Title {
        pub(crate) fn make(&self, kind: Kind, to: [f32; 3]) -> u64 {
            made(kind, to)
        }

        /// It makes a vehicle when it is asked for one, at its turn ([`finishes_vehicles`]), and has their sort set.
        pub(crate) fn makes_vehicles(&mut self) {
            self.makes_characters();
            VEHICLES_ASKED.lock().unwrap_or_else(|e| e.into_inner()).clear();
            let of = |f: *const ()| f as u64 - BASE;
            self.table.fn_veh_params_ctor = of(begins_a_vehicle as *const ());
            self.table.fn_veh_params_dtor = of(ends_a_vehicle as *const ());
            self.table.rainbo_veh_orig_target = of(is_asked_for_a_vehicle as *const ());
            self.table.fn_veh_set_pop_type = of(has_its_sort_set as *const ());
            // (One model, a vehicle's.)
            static MODELS: OnceLock<u64> = OnceLock::new();
            let kind_at = self.table.model_info_type_byte as usize;
            let table = *MODELS.get_or_init(|| {
                let record = Box::leak(Box::new([0u8; 0x200]));
                record[kind_at] = super::MODEL_KIND_VEHICLE;
                let records = Box::leak(Box::new([record.as_ptr() as u64; 2])).as_ptr() as u64;
                Box::leak(Box::new([records, 8])).as_ptr() as u64
            });
            self.table.model_info_array = table - BASE;
            self.table.model_info_stride = table + 8 - BASE;
        }

        /// It makes a character when it is told to: without looks, and not in the world yet.
        pub(crate) fn makes_characters(&mut self) {
            let of = |f: *const ()| f as u64 - BASE;
            self.table.fn_get_model_id_from_hash64 = of(model_number as *const ());
            self.table.fn_is_model_loaded_by_id = of(model_is_there as *const ());
            self.table.fn_ped_params_ctor = of(begins_a_character as *const ());
            self.table.fn_create_ped_direct = of(makes_a_character as *const ());
            // (One model, a character's: the table of them, which are used, and its record.)
            static MODELS: OnceLock<[u64; 2]> = OnceLock::new();
            let kind_at = self.table.model_info_type_byte as usize;
            let [table, used] = *MODELS.get_or_init(|| {
                let record = Box::leak(Box::new([0u8; 0x200]));
                record[kind_at] = 6;
                let records = Box::leak(Box::new([record.as_ptr() as u64; 2])).as_ptr() as u64;
                let bits = Box::leak(Box::new([!0u64])).as_ptr() as u64;
                [Box::leak(Box::new([records, 8])).as_ptr() as u64, Box::leak(Box::new([bits])).as_ptr() as u64]
            });
            self.table.model_info_bitset = used - BASE;
            self.table.model_info_array = table - BASE;
            self.table.model_info_stride = table + 8 - BASE;
            self.table.fn_set_ped_random_variation = of(gives_looks as *const ());
            self.table.fn_add_ped_to_world = of(joins_the_world as *const ());
        }

        /// A train of `wagons`, each linked to the next.
        pub(crate) fn train(&self, kind: u8, wagons: usize, place: impl Fn(usize) -> [f32; 3]) -> Vec<u64> {
            let all: Vec<u64> = (0..wagons).map(|i| self.make(Kind::Vehicle, place(i))).collect();
            for (i, wagon) in all.iter().enumerate() {
                set_rails(*wagon, kind);
                put(beside(*wagon), HAS_TRAIN_PART, 1u32);
                put(beside(*wagon), TRAIN_PART + 0x20, all.get(i + 1).copied().unwrap_or(0));
                put(beside(*wagon), TRAIN_PART + 0x28, if i == 0 { 0 } else { all[i - 1] });
            }
            all
        }

        /// The characters fall by the title's own fall ([`set_fall`]).
        pub(crate) fn has_falls(&mut self) {
            let of = |f: *const ()| f as u64 - BASE;
            self.table.leonida_set_rva("ped_tasks_of", of(tasks_of as *const ()));
            self.table.leonida_set_rva("find_task", of(find_task as *const ()));
            self.table.fn_get_ped_slot25_comp = of(marks_of as *const ());
        }

        /// The characters can jump out of an aeroplane. One that comes to the ground has landed ([`falls_for`]).
        pub(crate) fn has_parachutes(&mut self) {
            let of = |f: *const ()| f as u64 - BASE;
            for (name, f) in [
                ("ped_parachute_state", air_state as *const ()),
                ("task_parachute", jumps as *const ()),
                ("ped_set_free_fall", free_fall as *const ()),
                ("ped_open_parachute", opens as *const ()),
                ("ped_tasks_of", tasks_of as *const ()),
                ("find_task", find_task as *const ()),
                ("parachute_target", steers as *const ()),
                ("ped_wears_parachute", wears as *const ()),
                ("ped_put_on_parachute", puts_on as *const ()),
                ("entity_carried_by", carried_by as *const ()),
                ("ped_worn_part", worn as *const ()),
                ("ped_take_off_parachute", takes_off as *const ()),
                ("parachute_task_table", find_task as *const ()),
            ] {
                self.table.leonida_set_rva(name, of(f));
            }
            let canopy = self.make(Kind::Object, [0.0; 3]);
            CHUTE.lock().unwrap().canopy = canopy;
        }

        /// What it is asked for takes places in tables of so many, one for vehicles and one for people.
        pub(crate) fn has_places(&mut self, vehicles: u32, people: u32) {
            HAVE_A_PLACE.iter().for_each(|have| have.lock().unwrap_or_else(|e| e.into_inner()).clear());
            for (which, (name, room)) in [("places_vehicles_a", vehicles), ("places_people_a", people)].into_iter().enumerate() {
                set_places(which, 0, room);
                PLACES[which][0].store(&raw const PLACES[which][1] as u64, Ordering::SeqCst);
                self.table.leonida_set_rva(name, &raw const PLACES[which][0] as u64 - BASE);
            }
        }

        /// And of one part of a person, `which` of theirs, it has `room`: as many are taken as in the table for people.
        pub(crate) fn has_part_places(&mut self, which: u64, room: u32) {
            let block = |bytes: usize, fill: u64| Box::leak(vec![fill; bytes / 8].into_boxed_slice()).as_ptr() as u64;
            // (No part has a table but that one.)
            let (keeps, sorts, people) = (block(0x1000, 0), block(0x100, 0), block(0x150 * 80, !0));
            let (tables, list) = (block(0x20, 0), block(0x18 * 4, 0));
            put(keeps, 0x40, sorts);
            put(sorts, 0xA0, people);
            put(people, (0x150 * which + 0x134) as usize, 3i16);
            put(keeps, 0xF98, tables);
            put(tables, 0x10, tables + 0x10);
            put(tables, 0x18, list);
            put(list, 3 * 0x18, &raw const PLACES[1][1 + 5] as u64 - 0x10);
            put(list, 3 * 0x18 + 0x10, room);
            let at = Box::leak(Box::new(keeps)) as *const u64 as u64;
            self.table.leonida_set_rva("room_for_what_is_made", at - BASE);
        }

        /// The characters have bodies whose state can be read ([`set_body`]).
        pub(crate) fn has_what_scripts_hold(&mut self) {
            HELD[0].store(&raw const HELD[1] as u64, Ordering::SeqCst);
            self.table.g_script_entity_ext_pool = &raw const HELD[0] as u64 - BASE;
        }

        pub(crate) fn has_bodies(&mut self) {
            self.table.leonida_set_rva("body_component_of", body_of as *const () as u64 - BASE);
            self.table.leonida_set_rva("ped_may_go_loose", go_loose_or_not as *const () as u64 - BASE);
            self.table.fn_give_ped_nm_message = be_loose as *const () as u64 - BASE;
            self.table.nm_relax_task_hash = 1;
            self.table.fn_clear_ped_tasks_both = stands_at_once as *const () as u64 - BASE;
        }

        /// A character walks where it is sent ([`walks_at`]).
        pub(crate) fn can_walk(&mut self) {
            let of = |f: *const ()| f as u64 - BASE;
            self.table.fn_get_script_handle_for_entity = of(handle_of as *const ());
            self.table.fn_task_go_straight_to_coord_real = of(walk_to as *const ());
            self.table.fn_set_ped_desired_move_blend = of(set_pace as *const ());
            self.table.fn_clear_ped_tasks = of(stand_still as *const ());
            stand_still(0);
        }

        /// The next vehicle that is taken away takes this character along.
        pub(crate) fn takes_along(&self, ped: u64) {
            ALONG.store(ped, Ordering::SeqCst);
        }

        /// What it is asked for goes later: until then it is in the title's tables, marked.
        pub(crate) fn takes_its_time(&self, on: bool) {
            LATER.store(on, Ordering::SeqCst);
        }

        /// A door, shut and free, with its number.
        pub(crate) fn door(&self, to: [f32; 3], key: u64) -> u64 {
            let door = self.make(Kind::Object, to);
            let its = beside(door);
            put(its, 0x40, its + 0x100);
            put(its + 0x100, 0xEA, 0u16);
            put(its + 0x100, 0x10, key);
            put(its + 0x100, 0x34, 0u32);
            door
        }

        /// The flags the title has on its lock.
        pub(crate) fn lock(&self, door: u64, flags: u32) {
            put(beside(door) + 0x100, 0x34, flags);
        }

        /// The player, on foot.
        pub(crate) fn player(&self, to: [f32; 3]) -> u64 {
            let ped = self.make(Kind::Ped, to);
            put(BASE + self.table.local_player_ped, 0, ped);
            ped
        }

        pub(crate) fn sit(&self, ped: u64, vehicle: u64, seat: usize) {
            stand_up(ped);
            put(beside(ped), 0x10, 0x20u8);
            put(beside(ped), 0x898, vehicle);
            put(beside(vehicle), 0x100 + 8 * seat, ped);
            if at::<u64>(BASE + self.table.local_player_ped, 0) == ped {
                put(BASE + self.table.current_vehicle, 0, vehicle);
            }
        }

        /// No model is there before [`the_models_are_there`], and each is to be asked for.
        pub(crate) fn has_models_to_come(&mut self) {
            self.table.fn_request_model_by_id = asks_for_a_model as *const () as u64 - BASE;
            self.table.fn_release_model_request = lets_a_model_go as *const () as u64 - BASE;
            MODELS_COME.store(true, Ordering::SeqCst);
        }

        /// It puts characters into seats itself, but not the next `refuses` times it is asked.
        pub(crate) fn seats_people(&mut self, refuses: u32) {
            self.table.fn_set_ped_into_vehicle_direct = seats_one as *const () as u64 - BASE;
            SEATS_NOBODY.store(refuses, Ordering::SeqCst);
        }

        pub(crate) fn nth(&self, kind: Kind, i: usize) -> u64 {
            entity_at(kind, i)
        }

        pub(crate) fn is_an_animal(&self, ped: u64) {
            put(beside(ped), IS_ANIMAL, 1u32);
        }

        /// How many seats a vehicle has: as many as somebody sits in, if nothing is said.
        pub(crate) fn seats(&self, vehicle: u64, count: i8) {
            put(beside(vehicle), 0x42, count - 1);
        }

        /// What the title says of the vehicle the player is in.
        pub(crate) fn player_drives(&self) -> Option<u64> {
            Some(at::<u64>(BASE + self.table.current_vehicle, 0)).filter(|v| *v != 0)
        }

        pub(crate) fn ground(&self, z: Option<f32>) {
            *GROUND.lock().unwrap_or_else(|e| e.into_inner()) = z;
        }

        /// It has ground only so far from a place.
        pub(crate) fn ground_within(&self, around: Option<([f32; 3], f32)>) {
            *GROUND_AROUND.lock().unwrap_or_else(|e| e.into_inner()) = around;
        }

        pub(crate) fn keeps_all(&self, on: bool) {
            KEEPS.store(on, Ordering::SeqCst);
        }

        pub(crate) fn live(&self, entity: u64) -> bool {
            at::<u32>(flag(entity), 0) != 0
        }

        /// The title's loading screen is on, or gone.
        pub(crate) fn loads(&self, on: bool) {
            put(BASE + self.table.g_loading_screen_ctx, 0, u64::from(on));
        }

        pub(crate) fn clock(&self, hour: i32, minute: i32) {
            set_clock(hour, minute, 0);
        }

        pub(crate) fn time(&self) -> (i32, i32) {
            (at(world(0), 0), at(world(1), 0))
        }

        pub(crate) fn weather(&self, to: i32) {
            set_weather(to, 0);
        }

        pub(crate) fn weather_now(&self) -> i32 {
            at(world(4), 0)
        }

        /// The stars the title says the player has.
        pub(crate) fn stars(&self, now: i32) {
            STARS[1].store(now, Ordering::SeqCst);
        }

        /// What was asked of the title since the last look.
        pub(crate) fn did(&self) -> Vec<Did> {
            std::mem::take(&mut *DID.lock().unwrap_or_else(|e| e.into_inner()))
        }

        pub(crate) fn deleted(&self) -> Vec<u64> {
            let one = |d| if let Did::Deleted(e) = d { Some(e) } else { None };
            self.did().into_iter().filter_map(one).collect()
        }
    }
}

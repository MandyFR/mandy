// The fires of the made-up title (`leonida_fake_title.rs`): its list of them, and the calls that light one and put one
// out. Included into `hook.rs` for tests alone. Written for Leonida.

#[cfg(test)]
pub(crate) mod fake_fires {
    use super::fake_title::{BASE, Title};
    use super::*;

    const PLACES: usize = 64;

    #[repr(C, align(16))]
    struct List {
        /// Where the fires are, which places are taken, and how many there are (at 0x20).
        head: [u64; 5],
        taken: [u32; PLACES / 32],
        fires: [[u8; FIRE_EACH as usize]; PLACES],
    }

    /// How long one that a script lit has to burn still, in seconds.
    const FUEL: u64 = 0x190;

    static NEXT: AtomicU32 = AtomicU32::new(40);
    /// The title lights none for a script for now, and how often it was asked.
    static REFUSES: AtomicBool = AtomicBool::new(false);
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    /// The table of the title the list is in.
    static TABLE: Mutex<Option<RvaTable>> = Mutex::new(None);

    fn list() -> *mut List {
        static AT: OnceLock<usize> = OnceLock::new();
        // SAFETY: plain numbers, for which all zero is a value; never freed.
        *AT.get_or_init(|| Box::into_raw(unsafe { Box::<List>::new_zeroed().assume_init() }) as usize) as *mut List
    }

    fn place(i: usize) -> u64 {
        // SAFETY: a place in the block that is never freed.
        unsafe { &raw const (*list()).fires[i] as u64 }
    }

    fn put<T: Copy>(to: u64, off: u64, what: T) {
        assert!(trainer::safe_write::<T>((to + off) as usize, what));
    }

    fn at<T: Copy>(from: u64, off: u64) -> T {
        trainer::safe_read::<T>((from + off) as usize).expect("memory of the tests")
    }

    fn begin(pos: [f32; 3], by: u32, number: u32, marks: u32) -> u64 {
        // SAFETY: as above; one test at a time (`fake_title::title`).
        let taken = unsafe { &mut *(&raw mut (*list()).taken) };
        let i = (0..PLACES).find(|i| taken[i / 32] & 1 << (i % 32) == 0).expect("room for a fire");
        taken[i / 32] |= 1 << (i % 32);
        put(place(i), FIRE_AT, pos);
        put(place(i), FIRE_ON, NOBODY);
        put(place(i), FIRE_BY, by);
        put(place(i), FIRE_NUMBER, number);
        put(place(i), FIRE_MARKS, marks);
        place(i)
    }

    extern "system" fn light(new: *const NewFire) -> i32 {
        // SAFETY: what the engine gives the title.
        let new = unsafe { &*new };
        assert!(new.burns_s > 0.0, "for some time");
        ASKED.fetch_add(1, Ordering::SeqCst);
        // Nor does it light what flames, or anything, cannot harm.
        let proof = new.on != 0 && super::fake_title::proofs(new.on) & (FIRE | ANYTHING) != 0;
        if REFUSES.load(Ordering::SeqCst) || proof {
            return -1;
        }
        let on = TABLE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|_| new.on != 0).and_then(|t| {
            let pool = if at::<u8>(new.on, 0x30) == 3 { t.ped_pool } else { t.vehicle_pool };
            title_word(BASE, t, pool, new.on)
        });
        assert!(new.on == 0 || on.is_some(), "on somebody who is there");
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let at = if new.on == 0 { [new.at[0], new.at[1], new.at[2]] } else { super::fake_title::place(new.on) };
        let fire = begin(at, NOBODY, number, BURNS | A_SCRIPTS);
        put(fire, FIRE_ON, on.unwrap_or(NOBODY));
        put(fire, FUEL, if new.on == 0 { new.burns_s } else { f32::MAX });
        number as i32
    }

    /// The title burns what each was given: one a script lit on the ground is out once that is over.
    pub(crate) fn time_goes(s: f32) {
        for fire in burning().into_iter().filter(|f| at::<u32>(*f, FIRE_MARKS) & A_SCRIPTS != 0) {
            let left = at::<f32>(fire, FUEL) - s;
            put(fire, FUEL, left);
            if left <= 0.0 {
                end(fire);
            }
        }
    }

    extern "system" fn out(number: u32) {
        let all = burning().into_iter().filter(|f| at::<u32>(*f, FIRE_NUMBER) == number);
        all.filter(|f| at::<u32>(*f, FIRE_MARKS) & A_SCRIPTS != 0).for_each(|f| end(f));
    }

    extern "system" fn end(fire: u64) {
        let i = (fire - place(0)) as usize / FIRE_EACH as usize;
        put(fire, FIRE_MARKS, 0u32);
        // SAFETY: as above.
        unsafe { (*list()).taken[i / 32] &= !(1 << (i % 32)) };
    }

    fn burning() -> Vec<u64> {
        // SAFETY: as above.
        let taken = unsafe { (*list()).taken };
        (0..PLACES).filter(|i| taken[i / 32] & 1 << (i % 32) != 0).map(place).collect()
    }

    /// The list, empty, in the table of `title`.
    pub(crate) fn fires(title: &mut Title) {
        // SAFETY: as above.
        unsafe {
            std::ptr::write_bytes(list(), 0, 1);
            (*list()).head = [place(0), &raw const (*list()).taken as u64, 0, 0, PLACES as u64];
            title.table.leonida_set_rva("ground_fires", &raw const (*list()).head as u64 - BASE);
        }
        title.table.leonida_set_rva("light_ground_fire", light as *const () as u64 - BASE);
        title.table.leonida_set_rva("put_out_ground_fire", out as *const () as u64 - BASE);
        title.table.leonida_set_rva("end_ground_fire", end as *const () as u64 - BASE);
        *TABLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(title.table.clone());
        REFUSES.store(false, Ordering::SeqCst);
        ASKED.store(0, Ordering::SeqCst);
        *FLAMES.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub(crate) fn asked() -> usize {
        ASKED.load(Ordering::SeqCst)
    }

    pub(crate) fn burn_out_all() {
        burning().into_iter().for_each(|f| end(f));
    }

    pub(crate) fn refuses(on: bool) {
        REFUSES.store(on, Ordering::SeqCst);
    }

    /// The title lights one itself: `by` its word for who did, or nobody.
    pub(crate) fn begins(pos: [f32; 3], by: Option<u32>) -> u64 {
        begin(pos, by.unwrap_or(NOBODY), 0, BURNS)
    }

    /// The same on a thing, by the title's word for it.
    pub(crate) fn begins_on(pos: [f32; 3], by: Option<u32>, thing: u32) -> u64 {
        let fire = begins(pos, by);
        put(fire, FIRE_ON, thing);
        fire
    }

    pub(crate) fn goes_out(fire: u64) {
        end(fire);
    }

    /// How many burn on the thing the title has this word for.
    pub(crate) fn burn_on(thing: Option<u32>) -> usize {
        burning().into_iter().filter(|f| thing.is_some_and(|thing| at::<u32>(*f, FIRE_ON) == thing)).count()
    }

    /// Where they burn.
    pub(crate) fn places() -> Vec<[f32; 3]> {
        let mut all: Vec<[f32; 3]> = burning().into_iter().map(|f| at(f, FIRE_AT)).collect();
        all.sort_by(|a, b| a[0].total_cmp(&b[0]));
        all
    }
}

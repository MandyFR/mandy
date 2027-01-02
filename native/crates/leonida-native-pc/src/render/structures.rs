//! The recorder's part of [`super::super::rays`]: structures are built, brought up to date, made smaller, and bound.
use super::super::benches::{Held, Lent};
use super::super::field::ALIGN;
use super::super::rays::{self, ALLOW_COMPACTION, ALLOW_UPDATE, BOTTOM, Built, Geometry, Inputs, NOWHERE, PACKED_HEAD, Program as Step, SMALL_HEAD, TOP};
use super::super::records;
use super::super::steps::Does;
use super::super::suns_rays::suns;
use super::super::unbuilt;
use super::*;
use crate::system::pieces;

/// Room for builds to work in, at first: each context that records has some. A build that needs more gets it, and builds that do not fit beside each other run
/// one after the other.
const BENCH: u64 = 32 << 20;
/// The same on a card with little memory ([`super::super::card::small`]): there are eight of them, and what is left over is of use to nobody else.
const BENCH_SMALL: u64 = 8 << 20;
/// `LEONIDA_NATIVE_BUILDS_ROOM_MB`: so many MiB on every card.
fn bench_bytes() -> u64 {
    static SAID: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let said = *SAID.get_or_init(|| std::env::var("LEONIDA_NATIVE_BUILDS_ROOM_MB").ok().and_then(|v| v.trim().parse().ok()).filter(|mib| (1..=256).contains(mib)));
    begins_with(said, super::super::card::small())
}
fn begins_with(said: Option<u64>, small: bool) -> u64 {
    said.map_or(if small { BENCH_SMALL } else { BENCH }, |mib| mib.next_power_of_two() << 20)
}
/// Threads of a group of our programs, and what one thread of the unpacking of triangles does.
const THREADS: u32 = 64;
const TRIANGLES_A_THREAD: u32 = 2;

/// `LEONIDA_NATIVE_RAY_INPUTS_ANEW=0`: a structure's input that no buffer is announced for is not copied where another copy lies in the same 64 KiB.
fn inputs_anew() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| super::super::stays_on("LEONIDA_NATIVE_RAY_INPUTS_ANEW"))
}

/// Memory of the card's for what lies between the engine's data and a structure: unpacked triangles and corners, the builder's own notes, and
/// the sizes structures can be made smaller to. What one build wrote there is of no use to the next.
pub(super) struct Bench {
    buffer: ID3D12Resource,
    va: u64,
    bytes: u64,
    used: u64,
    /// It is the list's, and not this recorder's ([`super::super::benches`]).
    lent: Option<Arc<Lent>>,
}

/// A structure the engine wants built.
struct Job {
    of: Inputs,
    to: u64,
    /// It is there already and its corners moved.
    again: bool,
    /// The engine's buffer that takes the size it can be made smaller to (0: none).
    size_to: usize,
    of_file: bool,
}

/// One of our programs, with what it reads and writes.
struct Run {
    step: Step,
    words: Vec<u32>,
    from: [u64; 2],
    to: u64,
    /// The second thing it writes, if it does.
    beside: u64,
    groups: u32,
}

/// Builds that can run beside each other, and what has to run before them.
#[derive(Default)]
struct Batch {
    unpacking: Vec<Run>,
    /// What reads the same as the builds.
    beside: Vec<Run>,
    builds: Vec<Build>,
    /// What the card's list of places says once they are built.
    says: Vec<rays::Entry>,
}

/// So many entries of that list are written by one dispatch at the most: a piece of the tables' buffer has more room than that.
const SAID_AT_ONCE: usize = 4096;

struct Build {
    to: u64,
    of: Inputs,
    again: bool,
    /// Instances, where they are on the card.
    instances: u64,
    geometries: Vec<D3D12_RAYTRACING_GEOMETRY_DESC>,
    triangles: u32,
    notes: u64,
    /// The bytes it has, and those the driver asked for.
    bytes: [u64; 2],
    /// What is said of its smaller size, and the engine's buffer for that.
    size: Option<(Size, usize)>,
    /// Of geometry and built from nothing: whether nothing was built there since its memory was dealt out ([`unbuilt::builds`]).
    first: Option<bool>,
}

/// An address on the card as our programs take one: on 16 bytes, and what is left of it.
fn split(va: u64) -> (u64, u32) {
    (va & !15, (va & 15) as u32)
}

impl Renderer {
    /// Where a structure that was built is on the card, by its address there or the engine's, and what tells it from the one built there before.
    pub(crate) fn built(&self, root: u64) -> Option<(u64, u64)> {
        let at = if self.rays.holds(root) {
            root
        } else {
            let title = self.space.title_address(root);
            if title >= super::super::space::SPAN {
                return None;
            }
            self.space.va(title)
        };
        let (_, built) = self.rays.at(at)?;
        Some((at, built?.sum))
    }
}

impl Recorder {
    /// The engine builds structures: for each its record (its sizes, the buffer for its smaller size, what it is made of), where it goes, and
    /// whether it is there already (empty: none of them).
    ///
    /// # Safety
    /// As [`Recorder::begin`]; records of the engine's.
    pub(crate) unsafe fn build(&mut self, records: &[usize], to: &[u64], again: &[u8]) {
        let job = |(i, (&record, &to)): (usize, (&usize, &u64))| {
            let again = again.get(i).is_some_and(|&a| a != 0);
            // SAFETY: the caller's.
            let (of, size_to) = unsafe { (get::<Inputs>(record + 0x28), get::<usize>(record + 0x20)) };
            let small = !again && of.kind != TOP && of.flags & ALLOW_COMPACTION != 0;
            Job { of, to, again, size_to: if small { size_to } else { 0 }, of_file: false }
        };
        let jobs: Vec<Job> = records.iter().zip(to).enumerate().map(job).collect();
        // SAFETY: the caller's.
        unsafe { self.structures(&jobs) };
    }

    /// The engine unpacks structures of the game's files: they are built out of the geometry that came with them.
    ///
    /// # Safety
    /// As [`Self::build`].
    pub(crate) unsafe fn unpack(&mut self, to: &[u64], records: &[usize]) {
        let known = records.iter().zip(to).filter(|(record, to)| **record != 0 && **to != 0);
        // SAFETY: the caller's.
        let of = |record: usize, to| {
            // SAFETY: the caller's.
            let mut of = unsafe { get::<Inputs>(record + 0x28) };
            of.flags = self.shared().rays.flags_of_file(to, of.flags);
            of
        };
        let jobs: Vec<Job> = known.map(|(&record, &to)| Job { of: of(record, to), to, again: false, size_to: 0, of_file: true }).collect();
        // SAFETY: the caller's.
        unsafe { self.structures(&jobs) };
    }

    /// The engine makes structures smaller: from where, to where.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(crate) unsafe fn make_small(&mut self, from: &[u64], to: &[u64]) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if from.is_empty() || !self.shared().rays.on() || !self.begin() {
                return;
            }
            self.barriers();
            let r = self.shared();
            let mut list = self.list();
            self.mark(clock::STRUCTURES, || "structures for rays".into());
            self.tracker.memory();
            rays::before_builds(&list);
            self.emit(&list);
            self.step_waits();
            let (mut empty, mut says) = (Vec::new(), Vec::new());
            for (&from, &to) in from.iter().zip(to) {
                let (Some((_, Some(source))), Some((room, there))) = (r.rays.at(from), r.rays.at(to)) else {
                    r.why("a structure to be made smaller that was never built, or has no memory of ours");
                    continue;
                };
                if source.flags & ALLOW_COMPACTION == 0 || source.small {
                    r.why("a structure to be made smaller that was not built for it");
                    empty.push(to);
                    continue;
                }
                debug_assert!(room != 0);
                self.step(Does::Smaller, [0; 2]);
                // (Told the full size the engine makes that much room. Were it ever less, a whole copy would write past it.)
                let whole = r.rays.stays_whole(source.flags) && r.rays.at(from).is_some_and(|(full, _)| full <= room);
                let mode = if whole { D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_CLONE } else { D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT };
                list.CopyRaytracingAccelerationStructure(to, from, mode);
                r.rays.counts.whole.fetch_add(whole.into(), Relaxed);
                r.rays.made_small(from, to, &mut says);
                if let Some(open) = &self.open {
                    unbuilt::builds(open.number, to, there.is_none_or(|b| b.top));
                    suns().built(to, [room, 0], r.ends.all(), open.number, None);
                }
                r.rays.counts.made_small.fetch_add(1, Relaxed);
                if let Err(why) = self.grows_in_builds(&mut list, BUILD) {
                    return r.why(&why);
                }
            }
            rays::barrier_at_builds(&list, rays::AFTER);
            self.say(&list, says);
            self.tracker.memory();
            self.worked = true;
            // (Behind all of the above: work of its own may end this list for the next, where long ones are cut.)
            for to in empty {
                self.structures(&[Job { of: Inputs::of_nothing(BOTTOM), to, again: false, size_to: 0, of_file: false }]);
            }
        }
    }

    /// The frame is over. What was given back some frames ago ([`Rays::gone`](rays::Rays::gone)) is no structure any more for the lists that come.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(crate) unsafe fn strike_out(&mut self) {
        let r = self.shared();
        // SAFETY: the caller's, all the way down.
        unsafe {
            // (What is said here is said once: not before there is a list for it.)
            if !r.rays.goes() || !self.begin() {
                return;
            }
            let says = r.rays.gone();
            if says.is_empty() {
                return;
            }
            self.barriers();
            let list = self.list();
            self.mark(clock::STRUCTURES, || "structures for rays".into());
            self.tracker.memory();
            self.emit(&list);
            self.say(&list, says);
            self.tracker.memory();
            self.worked = true;
        }
    }

    /// Has the card write what its list of places is to say, where it is now in the list: behind a barrier, and with one to come.
    ///
    /// # Safety
    /// As [`Recorder::begin`], with a list open.
    unsafe fn say(&mut self, list: &ID3D12GraphicsCommandList7, says: Vec<rays::Entry>) {
        let r = self.shared();
        // (Nothing is said where the processor keeps that list.)
        for some in rays::in_no_order(says).chunks(SAID_AT_ONCE) {
            let (at, to) = self.room(size_of_val(some) as u64, 16);
            // SAFETY: room for them, in a buffer whose pieces stay until the card is through with the frame.
            unsafe {
                std::ptr::copy_nonoverlapping(some.as_ptr().cast::<u32>(), to, size_of_val(some) / 4);
                if let Err(why) = r.rays.say(list, r.views.tables.va + at, some.len() as u32) {
                    r.why(&why);
                }
            }
            self.state = 0;
            self.sets[1] = Set::default();
        }
    }

    /// The structure an entry of a table names. One that was never built, or is none of instances, is one with nothing in it.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn structure_of(&mut self, n: usize, i: usize, entry: u32) -> u64 {
        let r = self.shared();
        // SAFETY: the caller's.
        match unsafe { self.structure_named(n, i, entry) } {
            Some(at) if r.rays.traceable(at) => at,
            // (Nothing is shown there, or nobody built it. While a world loads the engine's programs name structures it has memory for and has never
            // had built: there is nothing in them.)
            other => {
                match other {
                    // (All get this one then.)
                    _ if !r.rays.on() => {}
                    Some(at) if r.rays.at(at).is_some() => _ = r.rays.counts.early.fetch_add(1, Relaxed),
                    Some(at) => r.why_of("a structure for rays where none has memory", || format!("{at:#x}")),
                    None => r.rays.nameless(|| self.traces(entry)),
                }
                r.rays.nothing
            }
        }
    }

    /// For the log: which program traces, by which entry of its table, and in which frame, to be compared with when a card was lost.
    pub(super) fn traces(&self, entry: u32) -> String {
        format!("{}, entry {entry}, frame {}", self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default(), self.r.ends.all())
    }

    /// Whether a program of `plan` would trace a structure that is named but not built. (Where none is named it gets the empty one, or on RDNA 2 waits
    /// as well.)
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn traces_unbuilt(&mut self, n: usize, roots: &Roots, plan: &Plan) -> bool {
        let r = self.shared();
        for v in plan.stages.iter().flat_map(|s| &s.structures) {
            // SAFETY: the caller's.
            let Some(at) = roots.table_at(v.slot).and_then(|i| unsafe { self.structure_named(n, i, v.entry) }) else {
                if r.rays.unnamed() {
                    r.why_of("work left out: no structure for rays is named for it", || format!("slot {}, {}", v.slot, self.traces(v.entry)));
                    return true;
                }
                continue;
            };
            if !r.rays.traceable(at) {
                r.why_of("work left out: its structure for rays is not built yet", || format!("{at:#x}, {}", self.traces(v.entry)));
                return true;
            }
        }
        false
    }

    /// The address in the record there, whether something is built at it or not.
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(super) unsafe fn structure_named(&mut self, n: usize, i: usize, entry: u32) -> Option<u64> {
        // SAFETY: the caller's; a record of ours has eight words.
        let at = unsafe {
            let record = self.cell(n, i, entry).record;
            if record == 0 { None } else { records::structure_of(&get::<records::Words>(record as usize)) }
        };
        at.filter(|&at| at != 0)
    }

    unsafe fn structures(&mut self, jobs: &[Job]) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if jobs.is_empty() || !self.shared().rays.on() || !self.begin() {
                return;
            }
            crate::engine::order::builds();
            self.barriers();
            let r = self.shared();
            let of = |instances: bool| jobs.iter().filter(move |j| (j.of.kind == TOP) == instances);
            if of(true).next().is_some() && of(false).next().is_some() {
                r.rays.counts.both_kinds.fetch_add(1, Relaxed);
            }
            let mut batch = Batch::default();
            for job in of(false).chain(of(true)) {
                // (Builds of a batch run beside each other: what instances name has to be built in one before theirs, whichever the call asks for first. The
                // list of places says it is there as soon as it is recorded. And instances are looked up in front of all the builds of a batch: where the card
                // keeps that list, in what it wrote behind those of the batch before.)
                if batch.builds.iter().any(|b| (b.of.kind == TOP) != (job.of.kind == TOP)) {
                    self.finish(&mut batch);
                }
                if let Err(why) = self.prepare(&mut batch, job) {
                    if r.rays.at(job.to).is_none() {
                        r.why_of(&why, || format!("{}: {} of {}{}", r.rays.whereabouts(job.to), if job.of.kind == TOP { "instances" } else { "geometries" }, job.of.count, if job.again { ", again" } else { "" }));
                    } else {
                        r.why(&why);
                    }
                    // Rays may come to it nevertheless: then there is nothing in it.
                    if let Some((room, None)) = r.rays.at(job.to)
                        && room >= r.rays.least
                        && job.of.count != 0
                    {
                        let _ = self.prepare(&mut batch, &Job { of: Inputs::of_nothing(job.of.kind), to: job.to, again: false, size_to: 0, of_file: false });
                    }
                }
            }
            self.finish(&mut batch);
            if listing::rays() {
                for job in jobs.iter().filter(|j| j.of.kind == TOP) {
                    let mut instances = vec![0u8; 64 * job.of.count as usize];
                    if r.space.read(r.space.title_address(job.of.at), instances.as_mut_ptr(), instances.len() as u64) {
                        listing::lay(format!("-top-{:x}.bin", job.to), instances);
                    }
                }
            }
            if listing::on() {
                let pipe = if self.compute_queue { Pipe::Async } else { Pipe::Compute };
                let what: Vec<String> = jobs.iter().map(|j| format!("{:#x}{} of {}", j.to, if j.again { " again" } else { "" }, j.of.count)).collect();
                self.write_down(pipe, &format!("structures {}", what.join(", ")), None, None, None);
            }
        }
    }

    /// Keeps all that rays can hit for files beside the frame's list, if it is wanted ([`listing::rays`]).
    ///
    /// # Safety
    /// As [`Recorder::begin`].
    pub(crate) unsafe fn keep_rays(&mut self) {
        // SAFETY: the caller's; buffers that live as long as the renderer.
        unsafe {
            if !listing::rays() || !self.begin() {
                return;
            }
            self.barriers();
            let (list, r) = (self.list(), self.shared());
            self.tracker.memory();
            self.tracker.emit(&list);
            for (end, buffer, bytes) in r.rays.all() {
                listing::keep(&list, &r.device, end.into(), buffer, 0, bytes);
            }
            listing::lay("-structures.txt".into(), r.rays.text().into_bytes());
            listing::lay("-past.txt".into(), r.rays.past().into_bytes());
            self.tracker.memory();
            self.worked = true;
        }
    }

    /// The card's address of bytes of the engine's (0: they are nowhere).
    fn on_card(&self, address: u64, len: u64) -> u64 {
        let space = &self.shared().space;
        let address = space.title_address(address);
        let missing = !space.backed(address, len) || inputs_anew() && space.only_copied(address, len);
        if address != 0 && missing && pieces::around(address as usize).is_none() {
            // (Streamed memory, and its buffer is gone: see [`Space::copy_for_now`](super::super::space::Space::copy_for_now). It is copied for each
            // build: that there is memory in the same 64 KiB says only that something of it was copied.)
            if let Err(why) = space.copy_for_now(address, len) {
                self.shared().why_of("a ray structure's input is gone", || why.clone());
                return 0;
            }
        } else {
            self.reach("a ray structure's input", address, len);
        }
        space.va(address)
    }

    /// Room on the bench, which was seen to have it.
    fn bench(&mut self, bytes: u64) -> u64 {
        let b = self.bench.as_mut().expect("a bench");
        let at = b.used;
        b.used = (at + bytes).next_multiple_of(256);
        debug_assert!(b.used <= b.bytes);
        b.va + at
    }

    /// Adds a job to those that can run beside each other. What is in the way of it runs first.
    unsafe fn prepare(&mut self, batch: &mut Batch, job: &Job) -> Result<(), String> {
        let r = self.shared();
        let all = &r.rays;
        let (room, before) = all.at(job.to).ok_or("a structure without memory of ours")?;
        let top = job.of.kind == TOP;
        // SAFETY: the caller's: geometry the engine has described.
        let mut geometries = unsafe { job.of.geometries() };
        let (mut bare, mut empty) = (Vec::new(), 0);
        for (i, g) in geometries.iter_mut().enumerate() {
            if let Some(none) = g.without_corners() {
                bare.push((i, std::mem::replace(g, none)));
            } else if g.is_none() {
                empty += 1;
            }
        }
        let sum = job.of.sum(&geometries);
        for (i, g) in &bare {
            // (What is built the same every frame is said once: it would use up the lines of all others.)
            if before.is_some_and(|b| b.sum == sum) {
                r.why("a geometry without corners, as it was built before");
                continue;
            }
            r.why_of("a geometry without corners is built of none", || {
                format!("{i} of {} for {:#x}: {}", job.of.count, job.to, g.lacks(r.is_there(g.corners_at())))
            });
        }
        if empty + bare.len() != 0 {
            all.counts.bare.fetch_add(bare.len() as u64, Relaxed);
            all.counts.empty.fetch_add(empty as u64, Relaxed);
            all.counts.beside_full.fetch_add(u64::from(empty + bare.len() < geometries.len()), Relaxed);
        }
        let again = job.again && before.is_some_and(|b| b.sum == sum && b.flags & ALLOW_UPDATE != 0 && all.may_be_updated(top, b.flags, job.of.wanted()));
        // What the build before this update left for it ([`rays::Stands`]).
        let stands = if again && rays::numbers_stay() { all.stands(job.to) } else { None };
        // (Asked now: what the engine was told once may have been for fewer instances.)
        let sizes = stands.map_or_else(|| all.sizes(&job.of, &geometries), |s| [0, 0, s.notes]);
        if !again && sizes[0] == 0 {
            return Err("a structure the device gives no size for".into());
        }
        if !again && sizes[0] > room {
            return Err("a structure that takes more than its memory".into());
        }
        let notes = sizes[if again { 2 } else { 1 }].max(256).next_multiple_of(256);
        // What may be brought up to date keeps the numbers of its corners unpacked, for that changes none of them.
        let keeps = !top && job.of.wanted() & ALLOW_UPDATE != 0 && rays::numbers_stay();
        let numbers_of = Geometry::numbers_of(&geometries);
        let standing = stands.and_then(|s| s.numbers).filter(|&(_, of)| of == numbers_of).map(|(at, _)| at);

        // Where everything is, before anything is written down of it.
        let instances = if top { self.on_card(job.of.at, 64 * u64::from(job.of.count)) } else { 0 };
        if top && job.of.count != 0 && instances == 0 {
            return Err("a structure whose instances are nowhere".into());
        }
        let mut places = Vec::with_capacity(geometries.len());
        for g in &geometries {
            let [mut numbers, corners] = g.bytes();
            if standing.is_some() && g.packed() {
                // (They are on the card already, and nobody looks at the engine's.)
                numbers = 0;
            }
            let numbers_at = if g.counts().0 != 0 && numbers != 0 { self.on_card(g.numbers_at(), numbers) } else { 0 };
            // (What says how to read small corners lies in front of them.)
            let head = if g.small() { SMALL_HEAD } else { 0 };
            let corners_at = match if corners != 0 { self.on_card(g.corners_at() - head, head + corners) } else { 0 } {
                0 => 0,
                at => at + head,
            };
            if numbers != 0 && g.counts().0 != 0 && numbers_at == 0 || corners != 0 && corners_at == 0 {
                return Err("a structure whose triangles are nowhere".into());
            }
            places.push([numbers_at, corners_at]);
        }

        // SAFETY: the caller's.
        let named = if top && crash::asked() { unsafe { self.look_at(job) } } else { Default::default() };
        let descriptions = if top { 64 * u64::from(job.of.count) } else { 0 };
        let [of_numbers, of_corners] = geometries.iter().map(Geometry::unpacked).fold([0; 2], |all, one| [all[0] + one[0], all[1] + one[1]]);
        let needs = notes + 512 + descriptions + if standing.is_some() { 0 } else { of_numbers } + of_corners;
        // SAFETY: the caller's.
        unsafe { self.make_room(batch, needs, job.to) }?;
        let triangles: u32 = geometries.iter().map(Geometry::triangles).sum();
        let mut build = Build { to: job.to, of: job.of, again, instances, geometries: Vec::with_capacity(geometries.len()), triangles, notes: 0, bytes: [room, sizes[0]], size: None, first: None };
        build.first = (!top && !again).then(|| before.is_none_or(|b| b.top));
        let mut kept = if top { 4 * u64::from(job.of.count) } else { all.bytes_beside(geometries.len() as u64, triangles.into()) };
        let behind = kept.next_multiple_of(ALIGN);
        if keeps && of_numbers != 0 {
            kept = behind + of_numbers;
        }
        let is = Built { flags: job.of.wanted(), sum, small: again && before.is_some_and(|b| b.small), top };
        let place = all.built(job.to, is, kept, top, &mut batch.says);
        // (The piece of the pool is the one it had, for it is as long as before. Were it another, the numbers would still be read from the old one in this frame,
        // and unpacked by the next update.)
        let own = (keeps && of_numbers != 0 && place != NOWHERE).then(|| all.pool() + u64::from(place) + behind);
        if keeps {
            let numbers = own.filter(|&own| standing.is_none_or(|at| at == own)).map(|own| (own, numbers_of));
            all.leaves_standing(job.to, rays::Stands { notes: sizes[2], numbers });
        }
        // The next one's place, where they stay.
        let mut numbers_go = standing.or(own);

        let mut first = 0;
        for (i, (g, &[mut numbers_at, mut corners_at])) in geometries.iter().zip(&places).enumerate() {
            let [numbers, corners] = g.unpacked();
            if numbers != 0 {
                let to = match &mut numbers_go {
                    Some(next) => {
                        *next += numbers;
                        *next - numbers
                    }
                    None => self.bench(numbers),
                };
                if standing.is_some() {
                    all.counts.stood.fetch_add(1, Relaxed);
                } else {
                    let (from, at) = split(numbers_at);
                    let end = self.end_of(g.numbers_at(), at);
                    let words = vec![g.triangles(), at, end, g.counts().1, u32::from(g.turned())];
                    batch.unpacking.push(Run { step: Step::Triangles, words, from: [from; 2], to, beside: 0, groups: g.triangles().div_ceil(THREADS * TRIANGLES_A_THREAD) });
                }
                numbers_at = to;
            } else if g.turned() && !g.packed() {
                r.why("a geometry whose triangles are turned and not packed");
            }
            if corners != 0 {
                let to = self.bench(corners);
                let (from, at) = split(corners_at - SMALL_HEAD);
                let end = self.end_of(g.corners_at() - SMALL_HEAD, at);
                let words = vec![g.counts().1, at, end, g.stride() as u32, 0];
                batch.unpacking.push(Run { step: Step::Corners, words, from: [from; 2], to, beside: 0, groups: g.counts().1.div_ceil(THREADS) });
                corners_at = to;
            }
            // (Rows of four floats, in the record itself.)
            let rows = match g.transform() {
                0 => [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
                // SAFETY: the caller's.
                at => unsafe { get(at as usize) },
            };
            let moved = if g.transform() == 0 {
                0
            } else {
                let (at, to) = self.room(48, 16);
                // SAFETY: room for them.
                unsafe { to.cast::<[f32; 12]>().write_unaligned(rows) };
                r.views.tables.va + at
            };
            build.geometries.push(g.for_builder([moved, numbers_at, corners_at], all.point.va));
            if place != NOWHERE {
                let ((from, at), (others, numbers_from)) = (split(corners_at), split(numbers_at));
                let here = if g.counts().1 == 0 { 0 } else { g.triangles() };
                let mut words: Vec<u32> = rows.iter().map(|f| f.to_bits()).collect();
                words.extend([here, first, i as u32, geometries.len() as u32]);
                words.extend([g.corners_format(), if g.small() { 12 } else { g.stride() as u32 }, at, g.counts().1]);
                words.extend([g.number_bytes(), numbers_from, place, triangles]);
                let of_nothing = r.nothing.va;
                let from = [if from == 0 { of_nothing } else { from }, if others == 0 { of_nothing } else { others }];
                batch.beside.push(Run { step: all.keeps(), words, from, to: all.pool(), beside: 0, groups: here.div_ceil(THREADS).max(1) });
            }
            first += g.triangles();
        }
        if top && job.of.count != 0 {
            let (table, [low, high, entries]) = all.places();
            let (from, at) = split(instances);
            let empty = all.left_at().1;
            let words = vec![job.of.count, at, place, low, high, entries, empty as u32, (empty >> 32) as u32];
            let beside = self.bench(descriptions);
            build.instances = beside;
            batch.unpacking.push(Run { step: Step::Instances, words, from: [from, table], to: all.pool(), beside, groups: job.of.count.div_ceil(THREADS) });
        }
        build.notes = self.bench(notes);
        if job.size_to != 0 {
            let size = if all.stays_whole(job.of.wanted()) { Size::Whole(room) } else { Size::Asked(self.bench(8)) };
            build.size = Some((size, job.size_to));
        } else if job.of_file && let Some(place) = all.gauged(job.to) {
            build.size = Some((Size::Gauged(self.bench(8), place), 0));
        }
        batch.builds.push(build);
        if let (true, Some(open)) = (top, &self.open) {
            let left = u64::from(job.of.count) - named.0.len() as u64;
            unbuilt::names(open.number, r.ends.all(), named.0, &named.1, left);
        }

        let c = &all.counts;
        if top {
            c.of_instances.fetch_add(1, Relaxed);
            c.of_none.fetch_add(u64::from(job.of.count == 0), Relaxed);
            c.instances.fetch_add(job.of.count.into(), Relaxed);
        } else {
            if again { &c.updated } else { &c.built }.fetch_add(1, Relaxed);
            c.anew.fetch_add(u64::from(job.again && !again), Relaxed);
            c.of_files.fetch_add(u64::from(job.of_file), Relaxed);
            c.triangles.fetch_add(triangles.into(), Relaxed);
        }
        Ok(())
    }

    /// What the instances of a structure name that the builder must not see ([`crash`]): read from the card's memory, slowly. The addresses they name; and
    /// those of them where no such structure lies any more.
    unsafe fn look_at(&self, job: &Job) -> (Vec<u64>, Vec<u64>) {
        let r = self.shared();
        let (mut names, mut others) = (Vec::new(), Vec::new());
        for i in 0..job.of.count {
            let mut d = [0u32; 16];
            // SAFETY: our own words; memory that was seen to be there.
            if !unsafe { r.space.read(r.space.title_address(job.of.at + 64 * u64::from(i)), d.as_mut_ptr().cast(), 64) } {
                r.why("instances that cannot be read");
                break;
            }
            let at = u64::from(d[14]) | u64::from(d[15]) << 32;
            if r.rays.holds(at) {
                names.push(at);
                if r.rays.is_anothers(at) {
                    others.push(at);
                }
            }
            let bad = match r.rays.at(at) {
                Some((_, Some(built))) if built.flags & !0x3f == 0 => None,
                Some((_, Some(_))) => Some("an instance of a structure with odd flags"),
                Some((_, None)) => Some("an instance of a structure nobody built"),
                None if at == 0 => Some("an instance of no structure"),
                None if r.rays.holds(at) => Some("an instance of a structure that was given back or never taken"),
                None => Some("an instance of a structure that is not ours"),
            };
            if let Some(why) = bad {
                r.why_of(why, || format!("{i} of {} for {:#x}: {d:x?}", job.of.count, job.to));
            }
            if d[..12].iter().any(|f| f & 0x7f80_0000 == 0x7f80_0000) {
                r.why_of("an instance that lies nowhere", || format!("{i} of {} for {:#x}: {d:x?}", job.of.count, job.to));
            }
        }
        (names, others)
    }

    /// How far a program of ours may read from an address of the engine's on, counted from the 16 bytes it lies in (`at` behind them).
    fn end_of(&self, address: u64, at: u32) -> u32 {
        let space = &self.shared().space;
        (space.room(space.title_address(address)) + u64::from(at)).min(0xffff_fff0) as u32 & !3
    }

    /// Sees to it that the bench has room for a build. (`to`: what is built there twice is built one after the other.)
    unsafe fn make_room(&mut self, batch: &mut Batch, bytes: u64, to: u64) -> Result<(), String> {
        let full = self.bench.as_ref().is_none_or(|b| b.used + bytes > b.bytes);
        if full || batch.builds.iter().any(|b| b.to == to) {
            // SAFETY: the caller's.
            unsafe { self.finish(batch) };
        }
        if self.bench.as_ref().is_none_or(|b| bytes > b.bytes) {
            let r = self.shared();
            if self.compute_queue {
                self.bench = Some(self.lent(bytes)?);
                return Ok(());
            }
            let bytes = bytes.next_power_of_two().max(bench_bytes());
            let buffer = rays::own_buffer(&r.device, bytes)?;
            // SAFETY: a plain query.
            let va = unsafe { buffer.GetGPUVirtualAddress() };
            let counts = &r.rays.counts;
            counts.bench_bytes.fetch_add(bytes, Relaxed);
            if let Some(old) = self.bench.replace(Bench { buffer, va, bytes, used: 0, lent: None }) {
                counts.bench_bytes.fetch_sub(old.bytes, Relaxed);
                r.rays.no_longer(old.buffer);
            } else {
                counts.benches.fetch_add(1, Relaxed);
            }
        }
        Ok(())
    }

    /// Room for a batch of a compute context: what the open list's last batch worked in, or a piece no list has.
    fn lent(&mut self, bytes: u64) -> Result<Bench, String> {
        let r = self.shared();
        let again = self.open.as_ref().and_then(|open| open.bench.as_ref()?.again(bytes));
        let lent = again.map_or_else(|| r.rays.lent.lend(&r.device, bytes, bench_bytes(), &self.last_bench), Ok)?;
        self.last_bench = Arc::downgrade(&lent);
        let of = lent.piece();
        Ok(Bench { buffer: of.buffer.clone(), va: of.va, bytes: of.bytes, used: 0, lent: Some(lent) })
    }

    /// The open list has what the batch works in until the card is through with it. (Said where a batch is recorded, and again where it goes on in another list.)
    pub(super) fn keeps_bench(&mut self) {
        if let (Some(lent), Some(open)) = (self.bench.as_ref().and_then(|b| b.lent.as_ref()), &mut self.open) {
            open.bench.get_or_insert_with(|| Held::new(&self.r.rays.lent, self.ctx)).keeps(lent);
        }
    }

    /// Programs of our own that make ready what builds read.
    ///
    /// # Safety
    /// See [`Self::begin`]; what the steps name lives as long as the list runs.
    unsafe fn run_steps(&mut self, list: &mut Borrowed, steps: &[Run]) -> Result<(), String> {
        let (r, mut last) = (self.shared(), None);
        for step in steps {
            // SAFETY: the caller's list; programs of ours, whose root signature has these parameters.
            unsafe {
                if last.is_none() {
                    list.SetComputeRootSignature(&r.rays.signature);
                    self.state = 0;
                    self.sets[1] = Set::default();
                }
                if last != Some(step.step) {
                    last = Some(step.step);
                    list.SetPipelineState(r.rays.program(step.step));
                }
                match step.step {
                    Step::Triangles => self.step(Does::Triangles, [step.words[0].into(), 0]),
                    Step::Corners => self.step(Does::Corners, [step.words[0].into(), 0]),
                    Step::Instances => self.step(Does::Instances, [step.words[0].into(), 0]),
                    Step::Positions | Step::Faces => self.step(Does::Notes, [step.words[12].into(), 0]),
                    Step::Places => {}
                }
                rays::starts(list, &step.words, step.from, [step.to, if step.beside != 0 { step.beside } else { step.to }, r.rays.left_at().0], step.groups)?;
                if self.grows_in_builds(list, DRAW)? {
                    last = None;
                }
            }
        }
        Ok(())
    }

    /// [`Self::grows`] in the middle of a batch: the next list begins with the wait that names builds as well ([`rays::before_builds`]).
    unsafe fn grows_in_builds(&mut self, list: &mut Borrowed, units: u32) -> Result<bool, String> {
        // SAFETY: the caller's.
        unsafe { self.grows_behind(list, units, rays::before_builds) }
    }

    /// What is recorded next is this step of it, for the report on a card that stands still there ([`super::super::steps`]).
    fn step(&mut self, does: Does, of: [u64; 2]) {
        if let Some(open) = &mut self.open {
            stood::step(open, does, of);
        }
    }

    fn step_waits(&mut self) {
        if let Some(open) = &mut self.open {
            stood::step_waits(open);
        }
    }

    /// What comes next of it waits for what is before ([`rays::barrier_at_builds`]).
    fn waits_here(&mut self, list: &ID3D12GraphicsCommandList7, named: D3D12_GLOBAL_BARRIER) {
        rays::barrier_at_builds(list, named);
        self.step_waits();
    }

    /// Records everything of a batch. What it worked in in a compute context is its list's from then on, and not the next batch's.
    unsafe fn finish(&mut self, batch: &mut Batch) {
        // SAFETY: the caller's.
        unsafe { self.record_batch(batch) };
        if self.compute_queue {
            self.bench = None;
        }
    }

    unsafe fn record_batch(&mut self, batch: &mut Batch) {
        let mut batch = std::mem::take(batch);
        if let Some(b) = &mut self.bench {
            b.used = 0;
        }
        if batch.builds.is_empty() {
            return;
        }
        let r = self.shared();
        let mut list = self.list();
        self.keeps_bench();
        self.mark(clock::STRUCTURES, || "structures for rays".into());
        self.tracker.memory();
        // (In front of the tracker's: what the card notes of this work stands behind both.)
        rays::before_builds(&list);
        self.emit(&list);
        self.step_waits();
        // SAFETY: the caller's list; buffers that live as long as it runs; programs of ours, whose root signature has these parameters.
        unsafe {
            if !batch.unpacking.is_empty() {
                // (One program after the other: none of them waits for another, and each writes a place of its own.)
                batch.unpacking.sort_by_key(|r| r.step as u8);
                if let Err(why) = self.run_steps(&mut list, &batch.unpacking) {
                    return r.why(&why);
                }
                self.waits_here(&list, rays::BEFORE);
                // (How many instances have nothing in them is told before anything is built of them, and nothing is built beside that: a card that stops there has
                // told it.)
                if batch.unpacking.iter().any(|r| r.step == Step::Instances) {
                    r.rays.tells(&list);
                    self.waits_here(&list, rays::BEFORE);
                }
                r.rays.counts.unpacked.fetch_add(batch.unpacking.iter().filter(|r| r.step != Step::Instances).count() as u64, Relaxed);
            }
            if let Err(why) = self.run_steps(&mut list, &batch.beside) {
                return r.why(&why);
            }
            let at_once = r.rays.at_once();
            if at_once.is_some() && !batch.beside.is_empty() {
                self.waits_here(&list, rays::BEFORE);
            }
            for (i, b) in batch.builds.iter().enumerate() {
                if at_once.is_some_and(|most| i != 0 && i % most == 0) {
                    self.waits_here(&list, rays::BETWEEN);
                }
                self.crumb(|| format!("build {:#x} kind {} of {} flags {:#x}{}", b.to, b.of.kind, b.of.count, b.of.wanted(), if b.again { " again" } else { "" }));
                let flags = if b.again { r.rays.again(b.of.wanted()) } else { b.of.wanted() };
                let count = if b.of.kind == TOP { b.of.count } else { b.geometries.len() as u32 };
                let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                    DestAccelerationStructureData: b.to,
                    Inputs: rays::inputs(b.of.kind, flags, count, b.instances, &b.geometries),
                    SourceAccelerationStructureData: if b.again { b.to } else { 0 },
                    ScratchAccelerationStructureData: b.notes,
                };
                let size = b.size.and_then(|(size, _)| match size {
                    Size::Asked(at) | Size::Gauged(at, _) => Some(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
                        DestBuffer: at,
                        InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE,
                    }),
                    Size::Whole(_) => None,
                });
                let does = if b.of.kind == TOP { Does::OfInstances } else if b.again { Does::Updates } else { Does::Builds };
                self.step(does, [count.into(), b.triangles.into()]);
                list.BuildRaytracingAccelerationStructure(&desc, size.as_ref().map(std::slice::from_ref));
                if let (Some(first), Some(open)) = (b.first, &self.open) {
                    unbuilt::builds(open.number, b.to, first);
                }
                // (Not of an update: it stands where what it brings up to date stood, over nobody else, and in traffic there are hundreds in a frame.)
                if let Some(open) = self.open.as_ref().filter(|_| b.of.kind == TOP || !b.again) {
                    suns().built(b.to, b.bytes, r.ends.all(), open.number, (b.of.kind == TOP).then_some(b.of.count));
                }
                if let Err(why) = self.grows_in_builds(&mut list, BUILD) {
                    return r.why(&why);
                }
            }
            self.waits_here(&list, rays::AFTER);
            self.say(&list, batch.says);
            for b in batch.builds.iter().filter(|b| b.of.kind == TOP) {
                suns().waited(b.to);
                if self.take_instances(&list, b.to, b.instances, b.of.count) {
                    self.state = 0;
                    self.sets[1] = Set::default();
                }
            }
            // The engine's processor reads the sizes some frames from now. Until then they say nothing.
            let mut copied = false;
            for (size, object) in batch.builds.iter().filter_map(|b| b.size) {
                if let Size::Gauged(at, to) = size {
                    if let (Some(gauge), Some(bench)) = (&r.rays.gauge, &self.bench) {
                        list.CopyBufferRegion(&gauge.buffer, to, &bench.buffer, at - bench.va, 8);
                        copied = true;
                    }
                    continue;
                }
                let address = r.space.title_address(self.arguments_in(object, 0));
                self.reach("a ray structure's size", address, 8);
                r.space.card_writes(address, 8);
                if let Some(p) = r.space.pointer(address) {
                    p.cast::<u64>().write_unaligned(0);
                }
                let (Some((buffer, to)), Some(bench)) = (r.space.place(address), &self.bench) else {
                    r.why("a structure's smaller size has nowhere to go");
                    continue;
                };
                if let Some(open) = &mut self.open {
                    stood::step(open, Does::Sizes, [0; 2]);
                }
                match size {
                    Size::Asked(at) | Size::Gauged(at, _) => list.CopyBufferRegion(buffer, to, &bench.buffer, at - bench.va, 8),
                    // (By the list too: what was in the engine's buffer before comes first, as with the card's answer.)
                    Size::Whole(bytes) => {
                        let at = buffer.GetGPUVirtualAddress() + to;
                        for (at, value) in [(at, bytes as u32), (at + 4, (bytes >> 32) as u32)] {
                            list.WriteBufferImmediate(1, &D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: at, Value: value }, None);
                        }
                    }
                }
                copied = true;
                if let Err(why) = self.grows(&mut list, COPY) {
                    return r.why(&why);
                }
            }
            if copied {
                rays::barrier(&list);
            }
        }
        self.tracker.memory();
        self.worked = true;
    }
}

/// The size the engine is told for a smaller copy of a structure.
#[derive(Clone, Copy)]
enum Size {
    /// The card's answer, at this place of the bench.
    Asked(u64),
    /// Its full one, so many bytes ([`rays::Rays::stays_whole`]).
    Whole(u64),
    /// The card's answer too, and where it goes in a buffer of ours: nobody tells the engine ([`rays::gauge`]).
    Gauged(u64, u64),
}

impl Renderer {
    /// Whether the title has memory for a corner at an address: what the card sees, or what the processor alone does yet (memory that was not shown to the card,
    /// or streamed memory whose buffer is gone).
    pub(super) fn is_there(&self, address: u64) -> bool {
        let at = self.space.title_address(address);
        at != 0 && (self.space.backed(at, 12) || super::super::files::copied(at, &mut [0; 12]))
    }
}

/// (The least a packed buffer is, for a source that says nothing.)
const _: () = assert!(PACKED_HEAD == 12 && NOWHERE == u32::MAX);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_card_gives_less_room_to_builds_unless_somebody_says_how_much() {
        assert_eq!([begins_with(None, false), begins_with(None, true)], [BENCH, BENCH_SMALL]);
        assert_eq!([begins_with(Some(12), false), begins_with(Some(32), true)], [16 << 20, 32 << 20]);
    }
}

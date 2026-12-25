//! More recording threads than the build has: what the layer changes in the
//! title for it, for one exact executable. The mechanism and the order are
//! in `apps/leonida` `subrender.rs`.
//!
//! The title records its parallel render phases on five threads. A thread's
//! TLS block has a flag byte (1 on a recording thread) and an index byte
//! (the thread's number), and the title's per-thread data are static tables
//! addressed by the index ("by worker", five elements) or by index + flag
//! ("by slot", six: the render thread's and the five). An added thread gets
//! an index byte the build never used, far enough up that its elements of
//! every table lie behind the title's own, and every table is moved to
//! where it has that room.

/// What a table is addressed by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// The TLS index byte plus the flag byte: six elements in the build.
    Slot,
    /// The TLS index byte: five elements in the build.
    Worker,
    /// The thread's number among the recording threads (0, 1, 2, ...).
    Thread,
    /// The number of tasks under way when a task is made.
    Rank,
}

/// What an added thread's element of a table starts as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Zero,
    /// Every byte 0xFF: the title's initialisers set the build's elements
    /// to -1, one by one.
    Ones,
    /// The bytes of the build's last element when the recording threads are
    /// first started: until then nothing has addressed that element by
    /// itself, so it holds what the title's initialisers and its "every
    /// element" code made of each.
    Copy,
}

/// A static table of the title's with an element per recording thread.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    /// Its offset in the image and its length there.
    pub rva: usize,
    pub len: usize,
    /// An element's size.
    pub stride: usize,
    /// Where in the table each row's first element lies: one row, or
    /// several the code reaches from the first one's address.
    pub rows: &'static [usize],
    pub by: By,
    pub fill: Fill,
    /// How many instructions of the build address it.
    pub sites: u32,
    /// Instructions that reach it from an address outside it.
    pub extra: &'static [u32],
    /// 32-bit displacements that reach it from a register holding the
    /// address of an object it lies in, which stays: where, and the value.
    pub fields: &'static [(u32, i32)],
    /// Offsets in an element of pointers into the element itself, which a
    /// copy of it has to have aimed at the copy.
    pub fix: &'static [usize],
}

/// Title code rewritten in place: where, and the code there.
#[derive(Debug, Clone, Copy)]
pub struct Site {
    pub rva: usize,
    pub old: Code,
}

/// What is done for the added threads' elements after a call of the
/// title's that finishes the build's last element of an array (its rcx).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// The same call with each added element's address.
    Call,
    /// The last element's bytes copied to each added one: the title makes
    /// the elements alike and copies them itself with memcpy (viewports).
    Copy,
}

/// A call in code that builds or rewrites an array by worker or by slot
/// element by element, written out five or six times: the one on the last
/// element.
#[derive(Debug, Clone, Copy)]
pub struct Built {
    pub call: crate::mips::CallSite,
    pub stride: usize,
    pub by: By,
    pub act: Act,
    /// Where the last element of each array the code has just finished
    /// lies from the call's rcx.
    pub rows: &'static [isize],
    /// The array among `tables` the added elements are in, where the
    /// call's rcx is not its last element (a temporary the title then
    /// stores from).
    pub into: Option<usize>,
}

/// The seven viewports the title allocates for "the thread's slot, or the
/// one after it while the thread has a current viewport", all alike: the
/// added threads' are allocated after the function that makes them and
/// copied from the last after the one that refreshes them.
#[derive(Debug, Clone, Copy)]
pub struct SlotViewports {
    /// The table of their pointers among `tables`.
    pub table: usize,
    pub create: usize,
    pub refresh: usize,
    /// `xmem_new16(size) -> address`, and a viewport's size.
    pub allocate: usize,
    pub size: usize,
}

/// The queue object of async compute, which ends with an event per slot:
/// it is made longer and the added slots' events are made after its
/// constructor.
#[derive(Debug, Clone, Copy)]
pub struct AsyncQueue {
    /// `mov ecx, size` before the allocation and `mov edx, size` before the
    /// sized free.
    pub alloc: Site,
    pub free: Site,
    pub size: usize,
    /// The call of its constructor (`this`).
    pub construct: crate::mips::CallSite,
    /// The events' offset in the object (by slot) and
    /// `frame_event_create_auto() -> handle`.
    pub events_at: usize,
    pub event_create: usize,
}

/// The particle manager's three arrays by worker, which lie inside the
/// object: the object is made longer and the arrays are used at its end.
#[derive(Debug, Clone, Copy)]
pub struct Particles {
    /// `mov ecx, size` before the allocation and `mov edx, size` before the
    /// sized free.
    pub alloc: Site,
    pub free: Site,
    pub size: usize,
    /// The constructor (`this`), which fills the arrays where the build has
    /// them.
    pub constructor: usize,
    /// Each array's offset in the object, its element's size and the byte
    /// its elements are filled with.
    pub arrays: [(usize, usize, u8); 3],
    /// The 32-bit displacements that address an array: offset in the image,
    /// and which array.
    pub uses: &'static [(usize, usize)],
}

/// Tasks in the ring of [`PhaseQueue`].
pub const PLACES: usize = 128;

/// Where `frame_run_render_phases` wakes a batch's recording threads and ends
/// the batch: with a null in the ring for each thread it woke, before it waits
/// for the batch's tasks in turn. All on the render thread.
#[derive(Debug, Clone, Copy)]
pub struct BatchWakes {
    /// The call that sets a thread's start event, at one of the batch's first
    /// tasks (rcx: the event).
    pub wake: crate::mips::CallSite,
    /// The call that locks the ring before each null is queued (rcx: the lock).
    pub lock: crate::mips::CallSite,
    /// The call that waits for a task to be done, the first thing waited for
    /// behind the nulls (rcx: its event).
    pub wait: crate::mips::CallSite,
    /// The index of the last task put in the ring, and how many threads were
    /// woken for the batch (`u32`).
    pub write: usize,
    pub woken: usize,
    /// The code those calls are taken to stand in, compared before one is
    /// replaced: the loop's entry up to the lock, the null queued behind it,
    /// the loop's end, what leads to the wait, and the function that waits.
    pub around: [Site; 5],
}

/// The ring of tasks `frame_run_render_phases` hands to the recording
/// threads, and the threads' two calls around taking one (in
/// `frame_subrender_worker_main`). Offsets in the image unless said.
#[derive(Debug, Clone, Copy)]
pub struct PhaseQueue {
    /// The call that locks the ring before its head is taken (rcx: the
    /// lock), and the call that records the task taken (rcx: the task, rdx
    /// and r8 the thread's contexts).
    pub lock_to_take: crate::mips::CallSite,
    pub exec: crate::mips::CallSite,
    /// 128 task pointers (null: the batch's end, one per thread); the index
    /// of the last one taken and how many are in it (`u32`).
    pub ring: usize,
    pub read: usize,
    pub count: usize,
    /// The tasks' records, 128, filled from the first on in the order of the
    /// phase list at every batch; the render thread waits for them and
    /// submits their lists in this order.
    pub tasks: usize,
    pub task_size: usize,
    /// In a record: the phase's address, and the task's number among the
    /// frame's (`u32`, counted on from batch to batch).
    pub phase_at: usize,
    pub number_at: usize,
    /// In a phase: the semaphore it waits for before it is recorded (0:
    /// none; its first word is its count, below 0 when released), its
    /// function and its number (`u32`).
    pub waits_at: usize,
    pub function_at: usize,
    pub id_at: usize,
    /// The transient pages left for every task: the oldest ones, as many as
    /// there are recording threads, have shares of their own, and a younger
    /// task has only these (`u32`). Dealt anew at each frame's start: a fifth
    /// of `pages` less 4.
    pub reserve: usize,
    /// The transient pool's pages, as the dealing counts them (`u32`, set
    /// when the title makes the pool).
    pub pages: usize,
    pub wakes: BatchWakes,
}

#[derive(Debug, Clone, Copy)]
pub struct Subrender {
    pub tables: &'static [Table],
    /// The table of wait semaphores among `tables`, and
    /// `frame_sema_create(initial) -> handle`.
    pub wait_semaphores: usize,
    pub semaphore_create: usize,
    /// Functions that change every slot when called off a recording thread
    /// (`leonida_loader` `replay`), each with 0 (it is run again for an
    /// added slot) or the dirty bits it sets in every slot while it stores
    /// to the first only (they are set in the added slots' words). And the
    /// table of the dirty words among `tables`: three rows of a word per
    /// slot.
    pub replay: &'static [(usize, u32)],
    pub dirty_words: usize,
    /// `frame_run_render_phases(list)`: its first call makes the recording
    /// threads.
    pub run_phases: usize,
    pub phase_queue: PhaseQueue,
    /// `mov [count], 5`: the immediate is the instruction's last four bytes.
    pub count: Site,
    /// In `frame_subrender_worker_main`, `mov byte [rax + flag], 1` with the
    /// thread's number in sil and its TLS block in rax; rsi is not read
    /// again.
    pub index_store: Site,
    /// In `frame_worker_tagged_wait_q`, `movzx r10d, byte [rax + index]`:
    /// r10 becomes the waiter's tag (less one) and its semaphore's number.
    pub tag_index: Site,
    /// `cmp reg, 4`: the highest rank that has a page reservation.
    pub rank_bounds: [Site; 3],
    /// `mov byte [g_rdev_async_compute_enabled_q], 1`.
    pub async_compute: Site,
    pub async_queue: AsyncQueue,
    /// `mov byte [mask], 0x1F`: a bit for each recording thread's context,
    /// which takes its "queue slot" (`ctx+0x12300`) from this mask when it
    /// is made; a context without one indexes with -1. The mask is a byte,
    /// so the recording threads are eight at most.
    pub context_slots: Site,
    /// A texture's state record has two pointers per queue slot, five of
    /// each (`first_use_rec` at +0, `worker_xrec` at +0x28): the six
    /// instructions that address them by the slot, in this order: in
    /// `gctx_record_first_use` the load of the first into r12, its store
    /// from r12 and the clearing of the second (record r13, slot rdi); in
    /// `gctx_worker_xrec_get_or_alloc` the load of the second into rbx, its
    /// store from rbx and the clearing of the first (record r14, slot r12).
    pub track_slots: [Site; 6],
    /// The local lights' shadow maps keep a view of each depth target for
    /// each of five recording threads (`[12 rows][5]` of {views, count}, 16
    /// bytes each, by the index byte): the two places in
    /// `rtgt_shadow_zcm_copy_map_q` that take this thread's view, `mov rax,
    /// [rax + rdx]` (rax 16 times the index byte, rdx the row) and the load
    /// of view rcx into r12 at the first, into r15 at the second.
    pub shadow_views: [Site; 2],
    /// In `tex_alloc_state_track`, the call that clears a record just
    /// allocated (rcx).
    pub track_made: crate::mips::CallSite,
    pub built: &'static [Built],
    pub slot_viewports: SlotViewports,
    /// Sizes of objects that end, or are made to end, with an array by
    /// worker (`mov ecx, size` at the allocation, `mov edx, size` at the
    /// sized free), and the size that holds the added elements.
    pub grown: &'static [(Site, u32)],
    /// A function that sets every element of a table (its number in
    /// `tables`) to -1, the build's five by name: the layer does it for the
    /// added ones after it.
    pub reset: (usize, usize),
    pub particles: Particles,
    /// Offsets of the flag and the index bytes in the TLS block.
    pub flag_at: usize,
    pub index_at: usize,
    /// The index bytes of the threads that can be added, in order.
    pub added: &'static [u8],
}

use leonida_core::title_code::Code;

use crate::mips::CallSite;

include!("subrender_table.rs");

pub(crate) const SUBRENDER: Subrender = Subrender {
    tables: TABLES,
    wait_semaphores: SEMAPHORE_TABLE,
    semaphore_create: 0x166_2430,
    replay: REPLAY,
    dirty_words: DIRTY_TABLE,
    run_phases: 0x43C_38A0,
    phase_queue: PhaseQueue {
        lock_to_take: CallSite { rva: 0x43C_42AC, target: 0x4E9_B640 },
        exec: CallSite { rva: 0x43C_430F, target: 0x43C_4370 },
        ring: 0x9C3_BA30,
        read: 0x9C3_BE4C,
        count: 0x9C3_BE50,
        tasks: 0x9C3_BE60,
        task_size: 0x30,
        phase_at: 0,
        number_at: 0x2C,
        waits_at: 0,
        function_at: 8,
        id_at: 0x1C,
        reserve: 0x9C3_D7EC,
        pages: 0xA94_3914,
        wakes: BatchWakes {
            wake: CallSite { rva: 0x43C_407A, target: 0x5930 },
            lock: CallSite { rva: 0x43C_3B41, target: 0x4E9_B640 },
            wait: CallSite { rva: 0x43C_3D58, target: 0x17_84D0 },
            write: 0x9C3_BE48,
            woken: 0x9C3_D7DC,
            around: [
                Site { rva: 0x43C_3B24, old: Code::new(29, 0xd6ff_1499_9057_e69f) },
                Site { rva: 0x43C_3B46, old: Code::new(85, 0xbfc5_3a66_1f74_92fa) },
                Site { rva: 0x43C_3BE1, old: Code::new(21, 0xa603_93dc_a662_a8bd) },
                Site { rva: 0x43C_3D3B, old: Code::new(29, 0xc7bb_71c0_a060_b6a2) },
                Site { rva: 0x17_84D0, old: Code::new(12, 0xd8c1_df08_8414_edda) },
            ],
        },
    },
    count: Site { rva: 0x43C_38DC, old: Code::new(10, 0x6dc8_ba75_407c_1309) },
    index_store: Site { rva: 0x43C_41DB, old: Code::new(7, 0x34fd_1310_ea52_a293) },
    tag_index: Site { rva: 0x3_7A5D, old: Code::new(8, 0x0a29_23ba_ebfa_23b0) },
    rank_bounds: [
        Site { rva: 0x55C_C060, old: Code::new(4, 0x7053_038a_6f1b_8738) },
        Site { rva: 0x55C_C066, old: Code::new(4, 0x705d_358a_6f24_30b3) },
        Site { rva: 0x4DE_B657, old: Code::new(4, 0x83f5_93da_401f_29f8) },
    ],
    async_compute: Site { rva: 0x19F_4F78, old: Code::new(7, 0x3086_c298_a42a_74a4) },
    context_slots: Site { rva: 0x247_0CE4, old: Code::new(7, 0xf1dd_65e3_d53f_9553) },
    track_slots: [
        Site { rva: 0x4DB_D74D, old: Code::new(5, 0x5235_c1a3_d899_403a) },
        Site { rva: 0x4DB_D7E0, old: Code::new(5, 0xe84e_6991_f28a_8178) },
        Site { rva: 0x4DB_D7E9, old: Code::new(9, 0x5d10_cd66_186a_f732) },
        Site { rva: 0x4DB_E4EF, old: Code::new(5, 0x9570_367f_6de2_fd8b) },
        Site { rva: 0x4DB_E572, old: Code::new(5, 0xa20a_7692_41ed_0529) },
        Site { rva: 0x4DB_E57C, old: Code::new(8, 0x4001_ac2a_bef6_634d) },
    ],
    shadow_views: [
        Site { rva: 0x106_4B45, old: Code::new(8, 0x31e1_9572_7115_65c9) },
        Site { rva: 0x106_5347, old: Code::new(8, 0x318f_9572_70cf_5ba1) },
    ],
    track_made: CallSite { rva: 0x48_D881, target: 0x5F4_0580 },
    async_queue: AsyncQueue {
        alloc: Site { rva: 0x247_89AC, old: Code::new(5, 0x82bc_93b9_91fd_1e5c) },
        free: Site { rva: 0x248_B607, old: Code::new(5, 0x34b5_eb23_cafc_23f5) },
        size: 0x860,
        construct: CallSite { rva: 0x247_89C8, target: 0x247_A670 },
        events_at: 0x830,
        event_create: 0x19E_CD00,
    },
    built: &[
        // `frame_viewport_ctor_q` on element 4 of a static array of
        // viewports by worker: a static initialiser's, and three a function
        // builds at its first call on the thread that makes it.
        Built { call: CallSite { rva: 0x325_219D, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x32B_2E09, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x32B_439B, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x106_5E98, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x354_C846, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        // The last write to element 4 where two of them are rewritten at
        // every call of their user.
        Built { call: CallSite { rva: 0x106_5707, target: 0x5F4_0560 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x1D_C3DE, target: 0x51D_1B40 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        // The render-phase objects' viewports by worker (post effects,
        // alpha, mirror, and the G-buffer's three arrays): element 4 in the
        // constructor, and in the method that rewrites all of them every
        // frame, where its last call sits on the second array's element.
        Built { call: CallSite { rva: 0x5D4_48D7, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x32B_5CB1, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x1D1_8650, target: 0x5F4_0560 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x5C0_C668, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x5C0_C6A4, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x5C0_C6E0, target: 0x51D_17A0 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x200_EC63, target: 0x535_5850 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x557_74CC, target: 0x535_5850 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0xCD_FE4D, target: 0x5F4_0560 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[0], into: None },
        Built { call: CallSite { rva: 0x65_4996, target: 0x51D_1B40 }, stride: 0x730, by: By::Worker, act: Act::Copy, rows: &[-0x23F0, 0, 0x23F0], into: None },
        // `desc_view_pool_alloc_thunk(&handle)` for slot 5's staging
        // descriptor: the handle comes back in a temporary.
        Built { call: CallSite { rva: 0x247_92E5, target: 0x6_DE60 }, stride: 8, by: By::Slot, act: Act::Call, rows: &[0], into: Some(STAGING_TABLE) },
    ],
    slot_viewports: SlotViewports { table: VIEWPORT_POINTERS_TABLE, create: 0x580_45B0, refresh: 0x249_3310, allocate: 0x4F9_7130, size: 0x730 },
    // The four render-phase objects, as long as index byte 25 needs.
    grown: &[
        (Site { rva: 0x1D8_86E7, old: Code::new(5, 0xb193_253f_a110_b8cd) }, 0xC260),
        (Site { rva: 0x32B_0B04, old: Code::new(5, 0x0335_5dc8_d6c6_d204) }, 0xC260),
        (Site { rva: 0x1D8_8669, old: Code::new(5, 0xaf3e_68e5_5893_383d) }, 0xC2A0),
        (Site { rva: 0x32B_9E34, old: Code::new(5, 0x2d3e_de4f_7422_45d4) }, 0xC2A0),
        (Site { rva: 0x1D8_85FF, old: Code::new(5, 0x558b_debb_bc64_87d7) }, 0xC290),
        (Site { rva: 0x329_B604, old: Code::new(5, 0x4cb7_4021_0394_e51a) }, 0xC290),
        (Site { rva: 0x1D8_81A5, old: Code::new(5, 0x6a9d_0fda_6a9b_b0c5) }, 0x1_1510),
        (Site { rva: 0x329_6154, old: Code::new(5, 0x5cb0_d759_c519_f7ec) }, 0x1_1510),
    ],
    reset: (0x51_1AF0, RESET_TABLE),
    particles: Particles {
        alloc: Site { rva: 0x15E_08D1, old: Code::new(5, 0xdf10_ce47_1bee_f65b) },
        free: Site { rva: 0x4AD_E444, old: Code::new(5, 0xfc2d_d4bc_e9b5_5622) },
        size: 0x2_B7B0,
        constructor: 0x58A_4210,
        arrays: [(0x2_95E8, 4, 0xFF), (0x2_95FC, 4, 0xFF), (0x2_9610, 1, 0)],
        uses: PARTICLE_USES,
    },
    flag_at: 0x1110,
    index_at: 0x1294,
    // Far enough up that an added thread's element lies behind everything
    // of the build's in the arrays that have rows or fields behind them
    // (the dirty words' three rows of six; a phase object's viewports with
    // its other fields after them), and five in a row because rows of five
    // and of six lie back to back: two index bytes 5, 6, 7, 10, 12 or 14
    // apart would share an element.
    added: &[21, 22, 23, 24, 25],
};

//! What a context of the engine draws and dispatches, recorded into lists of ours (`docs/PC_RENDER.md`, "The recorder").
//!
//! One recorder for each context of the engine, used by the thread that has the context. At a draw it reads the state passes stored in the
//! context ([`super::engine`]), compares it with what its list has, and sets what differs. The engine's bits say only which of its tables
//! changed; everything else is read again each time, so nothing can be forgotten because a bit was missed.
//!
//! **Lists.** A list of ours is one of the things a list of the engine's has its queue do (its *token*: the engine goes on taking, closing and
//! publishing those; [`super::submit`]). Before the engine puts a wait or a write into its list, ours is ended ([`Recorder::end`]): what is
//! drawn then comes behind it, in the next one.
//!
//! **Tables.** A program's word for a table says where the words of its entries lie ([`super::views`]). A ready table of the engine's is a
//! run of persistent records, whose words are always there. One the engine would put together for the draw becomes a run of words of ours:
//! the slot of each persistent view, the short address of constants and raw bytes in the engine's arena, and a slot of the ring for the few
//! other views made for one draw.
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::ab::ab_on;
use super::ends::Ends;
use super::engine::{self, Engine, Pipe, Roots, at, block};
use super::files_card::small::{Small, Taken};
use super::brought::Reader;
use super::fast::{Map, Rows};
use super::kept::Kept;
use super::path_tracing;
use super::card::{self, Intel};
use super::clock;
use super::crash;
use super::stood;
use super::layouts::{self, Bound, Range, Tracker};
use super::list_bias;
use super::listing;
use super::many;
use super::pipelines::{Made, Rectangles};
use super::plan::{Ask, Part, Plan, Reads, StagePlan};
use super::programs::{InTurn, Program, Programs};
use super::rays::Rays;
use super::rr;
use super::runaway;
use super::records::{Says, Words};
use super::resources::{self, Name, What};
use super::slow;
use super::space::{Space, Wants};
use super::targets::Targets;
use super::textures::{Shape, Tex, Textures};
use super::work;
use super::decode::BufferView;
use super::desc::Stage;
use super::unusual::Unusual;
use super::views::{BLOCK, Blocks, Mapped, NULL, RawView, SYSTEM, TITLE, Views, Visible, WORDS, short_word};
use crate::d3d::err;
use crate::title::get;

/// A piece of the tables' buffer a recorder writes words and constants to.
const PIECE: u64 = 64 << 10;
/// The most entries of a table whose words fit into one.
const MOST_WORDS: u32 = (PIECE / 4) as u32;
/// Zeros that stand for constants and raw bytes nobody bound, where [`nothing`] has no addresses alone.
const NOTHING: u64 = 1 << 20;
/// All that 32 bits reach from an address on.
const REACH: u64 = 4 << 30;
/// No slot, no place, no value.
const NONE: u32 = u32::MAX;
/// Bytes that are written down of what a program that is looked at reads.
const LOOKED: u64 = 4096;
/// Entries of a table whose layout does not say how many it has.
const UNSAID: u32 = 64;

/// What stands for constants and raw bytes nobody bound: on Intel's cards addresses for all that 32 bits reach, and no memory, as in the windows
/// ([`super::space`]) where nothing lies. What is read there is nought, and what is written is lost. A view by an address alone has no end for the card, and the
/// converter takes an offset out of all bounds for one just below 2 GiB: behind a buffer of [`NOTHING`] that is somebody else's memory, or none at all, and
/// the card is lost. (Every other card has real noughts, as before: Radeons are reported to have stopped with addresses alone. They are noughts only until
/// somebody writes there: a root view that names nothing gets them too where its program writes through it, and what is written stays for the rest of the run.
/// How often that happens is not known: the log counts such views together with those that are only read, "root views named nothing".)
fn nothing(device: &ID3D12Device) -> Result<Mapped, String> {
    // (They are written: nobody promises what is in new memory.)
    let noughts = || {
        Mapped::new(device, NOTHING).inspect(|m| {
            // SAFETY: the whole mapping, which is ours, and nothing on the card knows it yet.
            unsafe { std::ptr::write_bytes(m.cpu as *mut u8, 0, m.bytes as usize) }
        })
    };
    if card::intel().is_none() {
        return noughts();
    }
    only_addresses(device, REACH).or_else(|| {
        tracing::warn!("PC renderer: no {} GiB of addresses for what nobody bound; it has {} KiB of noughts", REACH >> 30, NOTHING >> 10);
        None
    }).map_or_else(noughts, Ok)
}

/// A buffer of so many bytes that has addresses and no memory.
fn only_addresses(device: &ID3D12Device, bytes: u64) -> Option<Mapped> {
    let desc = super::space::buffer_desc(bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation.
    unsafe { device.CreateReservedResource(&desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }.ok()?;
    let resource = made?;
    // SAFETY: a plain query. (Nobody writes it in place: it has no address for the processor.)
    Some(Mapped { va: unsafe { resource.GetGPUVirtualAddress() }, resource, cpu: 0, bytes, short: 0 })
}

/// A list of ours that is being recorded.
pub(crate) struct Open {
    pub(crate) list: ID3D12GraphicsCommandList7,
    /// Whatever the lists' keeper wants to know it by.
    pub(crate) number: usize,
    /// Its number in a frame that is written down ([`listing`]).
    pub(crate) name: u64,
    /// Its hold on the heap of views it was begun with ([`super::views`]).
    pub(super) heap: Option<super::views::Bound>,
    /// The kinds of its work, while the card's time is taken ([`clock`]).
    pub(crate) marks: Vec<u64>,
    /// What its markers stand for, while the runtime keeps its commands ([`crash`]).
    pub(crate) crumbs: Vec<crash::Crumb>,
    /// It builds structures for rays and draws nothing: it may run beside the lists it goes out with ([`super::submit`]).
    pub(crate) aside: bool,
    /// The kind of the engine's job all of it is of, if it is of one ([`crate::engine::order::recorded`]).
    pub(crate) job: Option<usize>,
    /// What the card notes of how far it is in it ([`stood`]).
    pub(crate) stood: stood::Stood,
}

/// The list a call records into, while it does so: a draw asks for it twice, and need not count that it has it. The list itself stays with the lists' keeper,
/// which has it reset when the card is through and never lets go of one ([`Lists`]); who ended it asks for the next one before recording on.
struct Borrowed {
    list: std::mem::ManuallyDrop<ID3D12GraphicsCommandList7>,
    /// Counted all the same (`LEONIDA_NATIVE_RENDER_LIST_COUNTED=1`).
    counted: bool,
}

impl Borrowed {
    #[inline]
    fn of(list: &ID3D12GraphicsCommandList7, counted: bool) -> Borrowed {
        // SAFETY: the same pointer. Only a counted one is ever released ([`Drop`]); the other is no owner.
        let list = if counted { list.clone() } else { unsafe { std::ptr::read(list) } };
        Borrowed { list: std::mem::ManuallyDrop::new(list), counted }
    }
}

impl std::ops::Deref for Borrowed {
    type Target = ID3D12GraphicsCommandList7;
    #[inline]
    fn deref(&self) -> &ID3D12GraphicsCommandList7 {
        &self.list
    }
}

impl Drop for Borrowed {
    #[inline]
    fn drop(&mut self) {
        if self.counted {
            // SAFETY: once, and nobody uses it after.
            unsafe { std::mem::ManuallyDrop::drop(&mut self.list) };
        }
    }
}

/// What the engine says of textures' states and of memory.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Said {
    /// It wants a texture in a state for the first time in its segment (`written`: shaders write it).
    First { object: usize, range: [u16; 3], written: bool },
    /// A barrier: the layouts before and after, the texture, the part.
    Texture { layouts: [u32; 2], object: usize, sub: [u32; 6] },
    /// Buffers, or all memory: what was written must be seen.
    Memory,
}

/// What the engine says outside a draw or dispatch of ours, from inside functions of its own that a recorder calls or that call one: it is
/// written down here, and the recorder reads it before the next thing it records.
#[derive(Default)]
pub(crate) struct Inbox(Mutex<Vec<Said>>, AtomicBool);

impl Inbox {
    pub(crate) fn put(&self, said: impl IntoIterator<Item = Said>) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).extend(said);
        self.1.store(true, Release);
    }
    /// Those that wait in the engine's block at `b`.
    ///
    /// # Safety
    /// As [`waiting`].
    pub(crate) unsafe fn put_waiting(&self, b: usize) {
        // SAFETY: the caller's.
        unsafe { waiting(b, &mut self.0.lock().unwrap_or_else(|e| e.into_inner())) };
        self.1.store(true, Release);
    }
    fn take(&self, said: &mut Vec<Said>) {
        // (Asked first: to exchange it takes the line from whoever has it, and waits for all this thread has written, before every draw.)
        if self.1.load(Relaxed) && self.1.swap(false, Acquire) {
            said.append(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()));
        }
    }
}

/// The barriers that wait in the engine's block at `b`: they are taken out of it and come behind what is in `said`.
///
/// # Safety
/// `b` is a block of a context of the engine's, on the thread that records into it.
pub(crate) unsafe fn waiting(b: usize, said: &mut Vec<Said>) {
    // SAFETY: the caller's; groups and records as the engine wrote them ([`block`]).
    unsafe {
        let groups = get::<u32>(b + block::GROUP_COUNT);
        if groups == 0 {
            return;
        }
        for g in 0..groups as usize {
            let group = b + block::GROUPS + 16 * g;
            let (kind, count, records) = (get::<u32>(group), get::<u32>(group + 4), get::<usize>(group + 8));
            if kind != 1 {
                said.push(Said::Memory);
                continue;
            }
            said.extend((0..count as usize).map(|i| {
                let record = records + 64 * i;
                Said::Texture { layouts: get(record + 16), object: get(record + 24), sub: get(record + 32) }
            }));
        }
        ((b + block::GROUP_COUNT) as *mut [u64; 2]).write([0; 2]);
        ((b + block::GROUP_ROOM) as *mut u64).write(0);
    }
}

/// Who keeps our lists and runs them in the engine's order ([`super::submit`]).
pub(crate) trait Lists: Send + Sync {
    /// `compute`: for the context of a compute queue.
    fn open(&self, compute: bool) -> Result<Open, String>;
    /// The list is closed and runs in front of the engine's list `token`.
    fn send(&self, open: Open, token: usize);
    /// Nothing in it is worth running.
    fn waste(&self, open: Open);
    /// The list is about to be given to somebody who has to have one of Direct3D's own ([`super::noted`]).
    fn plain(&self, _: &mut Open) {}
    /// Runs `f` when there is no list that was begun and that the card is not through with; none is begun meanwhile. An error: it did not come to
    /// that soon; so many were not sent yet, and so many the card had.
    fn still(&self, f: &mut dyn FnMut()) -> Result<(), [usize; 2]>;
    /// Whether the card is through with every list that was begun before `when`, and none of those is still being recorded.
    fn through(&self, when: Instant) -> bool;
    /// Runs `f` between two lists of every queue ([`super::submit::Submission::between`]). `false`: not now.
    fn between(&self, _f: &mut dyn FnMut(&[(ID3D12Fence, u64)])) -> bool {
        false
    }
}

/// Everything recorders share.
pub(crate) struct Renderer {
    pub(crate) device: ID3D12Device,
    pub(crate) engine: Engine,
    pub(crate) space: Arc<Space>,
    pub(crate) textures: Arc<Textures>,
    pub(crate) views: Arc<Views>,
    /// Pieces of the tables' buffer behind the persistent words.
    pieces: Blocks,
    pub(crate) programs: Programs,
    pub(crate) lists: Arc<dyn Lists>,
    pub(crate) ends: Ends,
    uploads: Uploads,
    queries: Queries,
    /// Indirect arguments: draws, indexed draws, dispatches, mesh draws.
    signatures: [ID3D12CommandSignature; 4],
    nothing: Mapped,
    /// What takes a mesh pipeline's place in a list ([`mesh_rest`]); none where mesh pipelines may stay.
    mesh_rest: Option<ID3D12PipelineState>,
    pub(crate) kept: Kept,
    pub(crate) rays: Rays,
    pub(super) hits: super::hits::Hits,
    estimate: Estimate,
    unusual: Mutex<Unusual<{ WATCHED.len() }>>,
    pub(crate) counts: Counts,
    whys: Mutex<HashMap<String, u64>>,
}

/// What the report on a lost card holds against the rest of the run ([`super::unusual`]), in the order of [`Renderer::totals`].
const WATCHED: [super::unusual::Of; 12] = [
    ("frames", 1),
    ("draws", 1),
    ("dispatches", 1),
    ("slots with another view for a texture", 1),
    ("those of them that showed one", 1),
    ("blocks of the ring of views", 1),
    ("pipelines made", 1),
    ("textures made", 1),
    ("textures released", 1),
    ("MiB of memory put behind addresses", 1 << 20),
    ("MiB of it given back", 1 << 20),
    ("structures for rays built or updated", 1),
];

/// Makes the numbers since the start ([`Counts`], for all recorders) and those a recorder has counted since it gave its own in ([`Tally`]). A line
/// of the processor's cache that several threads write costs each of them more than the work that is counted there.
macro_rules! counts {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        /// Since the start.
        #[derive(Default)]
        pub(crate) struct Counts {
            $($(#[$doc])* pub(crate) $name: AtomicU64,)*
        }

        #[derive(Default)]
        pub(crate) struct Tally {
            $($name: u64,)*
        }

        impl Counts {
            fn take(&self, tally: &mut Tally) {
                let t = std::mem::take(tally);
                $(if t.$name != 0 {
                    self.$name.fetch_add(t.$name, Relaxed);
                })*
            }
        }
    };
}

counts! {
    /// Calls with barriers, the layouts they change, and of those what a list began with and what copies did.
    barriers,
    changes,
    entered,
    handed,
    draws,
    /// Those that are tested against bounds of the depth ([`Made::bounded`]).
    bounded,
    dispatches,
    indirect,
    clears,
    /// Those of a depth or stencil through a view that only tests it: nothing is cleared.
    kept,
    copies,
    lists,
    wasted,
    /// Left out: no target or no program (those the engine has not made a pipeline for yet: it leaves them out too), a quad mask that
    /// leaves nothing.
    left_out,
    not_made,
    /// Of those, the dispatches.
    not_made_compute,
    /// Draws that waited for another thread to make their pipeline's object.
    met,
    masked,
    /// Tables put together for a draw, their words, and ready ones that needed words of their own.
    tables,
    table_words,
    ready_copied,
    /// Tables the engine has made itself, bound anew.
    ready,
    runs,
    /// Those that lie in a row already, and those another draw of the frame had copied.
    runs_in_place,
    runs_again,
    /// Those whose tables were the same as for an earlier draw: nothing was looked up.
    runs_kept,
    /// Entries of ready tables the engine has written.
    ready_written,
    /// Root views of the title's own that named nothing: their programs got noughts, and may read behind them ([`super::behind`]).
    rootless,
    /// Constants copied for a list, and their bytes.
    beside,
    beside_bytes,
    /// Constants of a program that were looked up, and those the list still had from the same entry of the same table.
    constants,
    constants_kept,
    /// Views of buffers made for one draw, and those of them that were copied into a run.
    own_views,
    own_copied,
    /// Those that a draw of the frame had made already, and constants in slots of which that is so.
    own_again,
    /// Copies of views that came for lasting slots since the open list's heap was made up ([`Recorder::newest`]).
    came,
    /// Dispatches left out because what they fill stands ([`super::again`]).
    stand,
}

/// Said once, and counted from there on ([`Renderer::why`]).
const ANOTHER_QUEUE: &str = "a list for a compute queue, though async compute is off";

impl Renderer {
    #[expect(clippy::too_many_arguments, reason = "the parts it is made of")]
    pub(crate) fn new(
        device: &ID3D12Device,
        engine: Engine,
        space: Arc<Space>,
        textures: Arc<Textures>,
        views: Arc<Views>,
        programs: Programs,
        lists: Arc<dyn Lists>,
    ) -> Result<Renderer, String> {
        let signature = |kind, stride| {
            let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: kind, ..Default::default() };
            let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: stride, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
            let mut s: Option<ID3D12CommandSignature> = None;
            // SAFETY: the description lives for the call.
            unsafe { device.CreateCommandSignature(&desc, None, &mut s) }.map_err(err("an indirect signature"))?;
            s.ok_or_else(|| "no indirect signature".to_owned())
        };
        let of = Arc::downgrade(&views);
        textures.on_birth(Box::new(move |object| {
            if let Some(views) = of.upgrade() {
                views.born(object);
            }
        }));
        let of = Arc::downgrade(&views);
        textures.on_twins(Box::new(move |object| {
            if let Some(views) = of.upgrade() {
                views.twins_changed(object);
            }
        }));
        let of = Arc::downgrade(&views);
        textures.on_sharing(Box::new(move |object| {
            if let Some(views) = of.upgrade() {
                views.shares(object);
            }
        }));
        let of = Arc::downgrade(&views);
        textures.on_rest(Box::new(move |object, stand_in| {
            if let Some(views) = of.upgrade() {
                views.rests(object, stand_in);
            }
        }));
        let of = Arc::downgrade(&space);
        textures.on_leaving(Box::new(move |address, len| {
            if let Some(space) = of.upgrade() {
                space.no_longer(address, len);
            }
        }));
        let (of, all) = (Arc::downgrade(&views), lists.clone());
        textures.on_want_of_room(Box::new(move |these| {
            all.still(&mut || {
                if let Some(views) = of.upgrade() {
                    views.let_go_of(these);
                }
            })
        }));
        Ok(Renderer {
            signatures: [
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, 16)?,
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED, 20)?,
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, 12)?,
                signature(D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, 12)?,
            ],
            pieces: Blocks::new((views.tables.bytes - WORDS) / PIECE),
            nothing: nothing(device)?,
            mesh_rest: mesh_rest::pipeline(device),
            kept: Kept::new(space.clone()),
            rays: Rays::new(device, space.mapper())?,
            hits: super::hits::Hits::new(device),
            estimate: Estimate::default(),
            unusual: Mutex::new(Unusual::new(WATCHED)),
            uploads: Uploads::new(device),
            queries: Queries::default(),
            device: device.clone(),
            engine,
            space,
            textures,
            views,
            programs,
            lists,
            ends: Ends::default(),
            counts: Counts::default(),
            whys: Mutex::default(),
        })
    }

    /// The texture of an object, if something was done with it so far or is now (`written`: shaders are to write it).
    pub(crate) fn texture(&self, object: usize, written: bool) -> Option<Arc<Tex>> {
        let there = self.textures.get(object);
        if !written {
            return there;
        }
        let tex = there.or_else(|| match resources::what(object) {
            Some(What::Texture { desc, .. }) if Shape::of(&desc).drawn() => self.textures.of(object, &desc),
            _ => None,
        })?;
        self.textures.to_be_written(object, &tex);
        Some(tex)
    }

    /// The texture of the API object `object` is one the card writes: what is in it is in ours, and not in the title's memory.
    pub(crate) fn draws(&self, object: usize) -> bool {
        let drawn = || matches!(resources::what(object), Some(What::Texture { desc, .. }) if Shape::of(&desc).drawn());
        match self.textures.get(object) {
            Some(t) => !t.depth() && t.title.samples == 1,
            None => drawn(),
        }
    }

    /// Counts why something was not drawn, or not as the engine wants it.
    pub(crate) fn why(&self, why: &str) {
        let mut n = self.whys.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = n.get_mut(why) {
            *c += 1;
        } else if n.len() < 200 {
            // (What is refused on a card that is gone is refused for that: no reason for the loss, though it is said before the loss is.)
            // SAFETY: a plain question to a device that lives.
            if unsafe { self.device.GetDeviceRemovedReason() }.is_ok() {
                tracing::warn!(why, "PC renderer: something is not drawn as the engine wants it (counted from here on)");
            } else {
                tracing::warn!(why, "PC renderer: something is not drawn as the engine wants it; the card was gone before that");
            }
            n.insert(why.to_owned(), 1);
        }
    }

    /// The same, and says the first few whole.
    pub(crate) fn why_of(&self, why: &str, what: impl FnOnce() -> String) {
        let first = self.whys.lock().unwrap_or_else(|e| e.into_inner()).get(why).is_none_or(|n| *n < 6);
        if first {
            tracing::info!(what = what(), why, "PC renderer: for example");
        }
        self.why(why);
    }

    /// The bytes at a title address as the card has them now, for people: 16 a line, as words and as numbers.
    fn bytes_at(&self, address: u64, len: u64) -> String {
        let len = len.min(LOOKED) & !3;
        let mut words = vec![0u32; (len / 4) as usize];
        // SAFETY: the room is that large. (Somebody may write the bytes meanwhile: they are for people to look at.)
        if !unsafe { self.space.read(address, words.as_mut_ptr().cast(), len) } {
            return "  no memory\n".into();
        }
        let mut text = String::new();
        for (i, row) in words.chunks(4).enumerate() {
            let hex: Vec<String> = row.iter().map(|w| format!("{w:08x}")).collect();
            let numbers: Vec<String> = row.iter().map(|&w| format!("{:.6e}", f32::from_bits(w))).collect();
            text.push_str(&format!("  {:4x}: {} | {}\n", 16 * i, hex.join(" "), numbers.join(" ")));
        }
        text
    }

    /// What a view's record says, for people.
    ///
    /// # Safety
    /// A record of the engine's, or 0.
    pub(crate) unsafe fn of_record(&self, record: u64) -> String {
        if record == 0 {
            return "-".into();
        }
        let of = |resource: Name| match resource.what() {
            Some(What::Buffer { address, bytes }) => format!("buffer {:#x}+{bytes:#x}", self.space.title_address(address)),
            Some(What::Texture { desc, .. }) => match self.textures.get(resource.object) {
                Some(t) => format!("tex{}", t.id),
                None => format!("file({}x{} format {})", desc[4], desc[6], desc[8]),
            },
            None => format!("nobody's {:#x}", resource.object),
        };
        // SAFETY: the caller's.
        unsafe {
            match self.views.read(record) {
                Some(Says::Constant { address, size }) => format!("{:#x}+{size:#x}", self.space.title_address(address)),
                Some(Says::Shader { resource, desc } | Says::Unordered { resource, desc }) => {
                    let words = desc.filter(|d| d[1] == 1 || self.textures.get(resource.object).is_none());
                    of(resource) + &words.map_or(String::new(), |d| format!("{d:x?}").replace(", ", ","))
                }
                Some(Says::Placed { resource, desc, .. }) => {
                    let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
                    let ours = || {
                        let object = self.textures.target_at(address).or_else(|| self.textures.copied_at(address))?;
                        self.textures.get(object).map(|t| format!("tex{}", t.id))
                    };
                    match ours().filter(|_| resource[0] != D3D12_RESOURCE_DIMENSION_BUFFER.0 as u32) {
                        Some(tex) => format!("{tex}@{address:#x}[{:x},{:x}]", desc[0], desc[1]),
                        None => format!("placed({}x{},f{},{address:#x})", resource[4], resource[6], desc[0]),
                    }
                }
                None => format!("nothing{:x?}", get::<[u32; 8]>(record as usize)).replace(", ", ","),
            }
        }
    }

    /// For the report on a card that stopped at an address: what of the renderer's lies there that has addresses without memory of its own, but for the space.
    pub(super) fn what_is(&self, va: u64) -> Option<String> {
        let nothing = va.wrapping_sub(self.nothing.va) < self.nothing.bytes;
        self.rays.what_is(va).or_else(|| nothing.then(|| format!("{:#x} bytes into what stands for constants and bytes nobody bound", va - self.nothing.va)))
    }

    /// Where the noughts lie that stand for what nobody bound, and what is behind them.
    pub(super) fn behind_the_noughts(&self) -> String {
        let all = self.space.stretches().into_iter().chain(self.rays.stretches()).chain(super::ours::stretches()).collect();
        super::behind::says(self.nothing.va, self.nothing.bytes, all)
    }

    /// A block of the ring for lists with this heap. `None`: lists may still read all of it, and what wanted one is left out.
    pub(super) fn block(&self, heap: &Visible) -> Option<u64> {
        let block = self.views.block(heap, &|when| self.lists.through(when));
        if block.is_none() {
            self.why("no room in the ring of views, as lists might still read all of it: what wanted some is left out");
        }
        block
    }

    /// For the report on a card that is lost: what might have been somebody else's while a list read it, as of now. (The same is in lines of the log, but those
    /// are written every 300 frames.)
    pub(super) fn as_of_now(&self) -> String {
        let unusual = super::stood::soon(&self.unusual).map(|u| u.told(self.totals())).unwrap_or_default();
        format!(
            "; just now: blocks of the ring of views {} (not handed out); pieces of the tables' buffer {} (handed out all the same); {}{unusual}",
            self.views.blocks.says(),
            self.pieces.says(),
            self.ends.line()
        )
    }

    /// What [`WATCHED`] names, since the start. (No lock: the report on a lost card asks.)
    fn totals(&self) -> [u64; WATCHED.len()] {
        let n = |v: &AtomicU64| v.load(Relaxed);
        let (c, t, rays) = (&self.counts, &self.textures.counts, &self.rays.counts);
        let [slots, showed, blocks] = self.views.so_far();
        [
            super::first_drawn::frames(),
            n(&c.draws),
            n(&c.dispatches),
            slots,
            showed,
            blocks,
            self.programs.pipelines.made_so_far(),
            n(&t.made),
            n(&t.released),
            n(&self.space.counts.backed),
            n(&self.space.counts.given_back),
            n(&rays.built) + n(&rays.updated),
        ]
    }

    /// The engine ended a frame. What is given back by the number of frames goes on if it counts ([`super::ends`]).
    pub(crate) fn frame(&self) {
        super::card::look();
        super::reserve::look();
        rr::frame();
        // (Whether it counts or not. A card that is lost before two more frames end does not come here: `hits::told` is for its report.)
        self.hits.frame();
        self.unusual.lock().unwrap_or_else(|e| e.into_inner()).frame(Instant::now(), self.totals());
        // (This too: what comes for a loading screen is to be seen, though a list stays open behind it. It looks for itself which heap lists have.)
        self.views.turn_heaps();
        if !self.ends.frame(Instant::now(), |when| self.lists.through(when)) {
            return;
        }
        self.pieces.frame();
        self.kept.frame();
        self.uploads.frame();
        self.space.frame();
        if crate::system::pieces::later() && self.ends.sure() {
            self.space.close_unused();
        }
        self.textures.frame();
        self.views.frame();
        self.rays.frame();
    }

    pub(crate) fn line(&self) -> String {
        let c = &self.counts;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let mut whys: Vec<(String, u64)> = self.whys.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(k, v)| (k.clone(), *v)).collect();
        whys.sort_by_key(|(_, c)| std::cmp::Reverse(*c));
        whys.truncate(16);
        format!(
            "recorded: {} draws ({} tested against bounds of the depth), {} dispatches ({} of both with arguments of the card's), {} clears ({} of a depth that is only tested: kept), {} copies in {} lists ({} with nothing in them); left out {} ({} of them because the engine has no pipeline for them yet, {} of these dispatches; {} draws waited for one) and {} by \
             their quad mask; {} tables of {} words, {} ready ones ({} copied); {} runs of views copied, {} in place, {} copied before in the frame; {} entries of ready tables written; {} constants copied for a list ({} KiB); pieces: at most {} a frame, {} too \
             many; {whys:?}",
            n(&c.draws),
            n(&c.bounded),
            n(&c.dispatches),
            n(&c.indirect),
            n(&c.clears),
            n(&c.kept),
            n(&c.copies),
            n(&c.lists),
            n(&c.wasted),
            n(&c.left_out),
            n(&c.not_made),
            n(&c.not_made_compute),
            n(&c.met),
            n(&c.masked),
            n(&c.tables),
            n(&c.table_words),
            n(&c.ready),
            n(&c.ready_copied),
            n(&c.runs),
            n(&c.runs_in_place),
            n(&c.runs_again),
            n(&c.ready_written),
            n(&c.beside),
            n(&c.beside_bytes) >> 10,
            n(&self.pieces.most),
            n(&self.pieces.over),
        ) + &format!(
            "; {} barriers with {} changes of layouts ({} at the beginning of a list, {} by a copy)",
            n(&c.barriers),
            n(&c.changes),
            n(&c.entered),
            n(&c.handed)
        ) + &format!("; {} constants of programs, {} of them where the list had them", n(&c.constants), n(&c.constants_kept))
            + &format!("; {} views of buffers made for one draw, {} of them copied into a run", n(&c.own_views), n(&c.own_copied))
            + &format!("; {} copies of views that came while a list was open", n(&c.came))
            + &format!("; {} runs of views known by their tables", n(&c.runs_kept))
            + &format!("; {} views of draws' own that were there", n(&c.own_again))
            + &format!("; {} root views named nothing", n(&c.rootless))
            + &format!("; {} tables stood and were not filled again", n(&c.stand))
            + &self.hits.line()
    }
}

/// How long a draw waits for a pipeline's object that another thread is making. (One takes well under a millisecond. The engine's list may be long.)
const LONGEST_FOR_ANOTHER: Duration = Duration::from_millis(5);

/// Waits until `there` or for so long; whether it is there.
fn soon(longest: Duration, there: impl Fn() -> bool) -> bool {
    let began = Instant::now();
    loop {
        if there() {
            return true;
        }
        if began.elapsed() >= longest {
            return false;
        }
        std::thread::yield_now();
    }
}

/// What a draw draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Work {
    Vertices { count: u32, instances: u32, first: u32 },
    Indices { count: u32, instances: u32, first: u32, base: i32 },
    Groups { count: u32 },
    /// Arguments the card reads at a title address: of [`Work::Vertices`], [`Work::Indices`] or [`Work::Groups`] (0, 1, 3).
    Indirect { kind: usize, address: u64 },
}

/// The pixel program that draws the lit windows of buildings far away.
const FAR_WINDOWS: u64 = 0xa09d_cf11_2c93_45a7;

/// Whether a draw waits for what dispatches wrote although the engine does not say so. One dispatch writes which windows far away are to be seen,
/// and how many, right before the draw whose arguments and shaders read both; the engine's own barriers do not cover that (windows stay white or
/// flash at night). Found by BUZZARDGTA, the wait by Obuk0: an earlier port 0.9.0 (origin: NOTICE.md), GPL-3.0-or-later.
fn waits_for_windows(pixel: Option<u64>, work: Work) -> bool {
    pixel == Some(FAR_WINDOWS) && matches!(work, Work::Indirect { .. })
}

/// The programs that make a picture on the card and pack it into blocks: the one that paints a tile of the ground, the one that puts a skin together, and
/// the packers (BC1 fast and slow, BC3, BC5, BC7).
const PAINTS_A_TILE: u64 = 0x7684_dd77_8f02_c82f;
const MAKES_BLOCKS: [u64; 6] =
    [0x829c_b781_768e_05c0, 0x542c_f11d_9113_c8ad, 0x4e29_6b18_85c3_7b29, 0x9598_8cc1_e16f_1d89, 0xa2fb_d6dd_5d79_1513, 0xba2e_a928_faff_d2b0];

/// Whether a draw or dispatch waits for all in front of it because it makes blocks. Tile after tile and map after map go through the same few textures:
/// painted, packed, copied to where they stay. The engine's own barriers do not hold these steps apart, and single blocks of one map stood in another
/// (coloured squares on the ground, blocks in tattoos). [`Recorder::texels`] waits for what was packed. (origin: NOTICE.md)
fn waits_for_blocks([compute, _, pixel]: [Option<u64>; 3], dispatch: bool) -> bool {
    if dispatch { compute.is_some_and(|hash| MAKES_BLOCKS.contains(&hash)) } else { pixel == Some(PAINTS_A_TILE) }
}

/// Where a table's entry leads.
#[derive(Clone, Copy, Debug)]
struct Cell {
    /// The engine's record (0: nobody bound anything and the layout does not say what stands for it).
    record: u64,
    /// The card's address of its bytes (0: no bytes).
    va: u64,
    /// Its slot in our heap, or [`NONE`]: a view made for one draw that none was made for yet. In a table's cells that are `lasting`: the record's place.
    slot: u32,
    /// The word with its short address, 0 where it has none (persistent records: ask their slot).
    short: u32,
    /// Which of the recorder's `decoded` the view in `slot` is ([`NONE`]: none).
    apart: u32,
    /// Whether `slot`, `short` and `va` are found out.
    known: bool,
    /// One of the engine's persistent records: whose slot it names is asked each time ([`Views::of`]).
    lasting: bool,
}

const EMPTY: Cell = Cell { record: 0, slot: NULL, short: 0, va: 0, apart: NONE, known: true, lasting: false };

/// Which table words a cached entry of a table holds: the plan and stage whose special entries it was built for, the
/// title's slot and whether raw views carry their shift. (Of a table without such entries plan, stage and slot are 0.) `came`: which copies of views that came
/// since the list's heap was made up it names (0: none).
#[derive(Clone, Copy, PartialEq, Eq)]
struct WordsKey {
    packed: bool,
    plan: usize,
    stage: u32,
    slot: u8,
    came: u64,
}

/// One of the engine's tables as it is bound now.
#[derive(Default)]
struct Table {
    /// What it was made from: the layout and the ready table's address.
    layout: usize,
    ready: u64,
    dirty: bool,
    /// The slot of the first record of a ready table; [`NONE`]: the cells say what is in it.
    run: u32,
    cells: Vec<Cell>,
    /// A number no other content has (0: there is no table).
    stamp: u64,
    /// Words written for it: for whose special entries, and where.
    words: Vec<(WordsKey, u64)>,
}

/// A view of a buffer made for one draw, for others of the frame that bring the same record ([`Recorder::own`]): what is in their cells then.
#[derive(Clone, Copy)]
struct Own {
    slot: u32,
    short: u32,
    va: u64,
    apart: u32,
}

impl Table {
    /// There is no table here. (Its memory stays for the next one: layouts with a table and without one take turns all the time.)
    fn none(&mut self) {
        self.cells.clear();
        self.words.clear();
        (self.layout, self.ready, self.dirty, self.run, self.stamp) = (0, 0, true, NONE, 0);
    }
}

/// Where on the card some bytes lie that had memory behind them, and what lies around them ([`Space::lasting`]): vertices, indices and the arguments of
/// draws are the same few buffers all the time.
struct Near {
    /// [`Space::gone`] when these were looked up.
    gone: u64,
    /// From where to where, and the card's address of the beginning.
    of: [(u64, u64, u64); NEAR],
    /// `LEONIDA_NATIVE_RENDER_PLACES_KEPT=0`: every address is looked up each time.
    on: bool,
}

const NEAR: usize = 32;

impl Near {
    fn new() -> Near {
        Near { gone: 0, of: [(0, 0, 0); NEAR], on: keeps_places() }
    }

    fn place(address: u64) -> usize {
        (address / super::space::GRANULE) as usize % NEAR
    }

    #[inline]
    fn get(&self, gone: u64, address: u64, len: u64) -> Option<u64> {
        let (from, to, va) = self.of[Near::place(address)];
        (gone == self.gone && from <= address && address.wrapping_add(len) <= to && address < to).then(|| va + (address - from))
    }

    /// `gone`: as it was before the bytes were looked up.
    fn put(&mut self, gone: u64, address: u64, found: (u64, u64, u64)) {
        if !self.on {
            return;
        }
        if gone != self.gone {
            (self.gone, self.of) = (gone, [(0, 0, 0); NEAR]);
        }
        self.of[Near::place(address)] = found;
    }
}

/// What one kind of root arguments is set to in the list.
struct Set {
    signature: usize,
    system: bool,
    values: [u64; 64],
    /// Parameters of `values` that were set for this signature.
    valid: u64,
    /// The table (its stamp) and the entry a value was found by, where that would find the same again ([`Recorder::lasts`]).
    from: [(u64, u32); 64],
    /// The root constants: at which parameter and how many ([`NONE`]: none yet), and the words. (A stage has one block of them, and there are two at most.)
    blocks: [(u32, u32); 2],
    words: [[u32; 64]; 2],
}

impl Default for Set {
    fn default() -> Self {
        Set { signature: 0, system: false, values: [0; 64], valid: 0, from: [(0, 0); 64], blocks: [(NONE, 0); 2], words: [[0; 64]; 2] }
    }
}

impl Set {
    /// Another root signature is set: nothing of its arguments is.
    fn anew(&mut self, signature: usize) {
        (self.signature, self.system, self.valid, self.blocks) = (signature, false, 0, [(NONE, 0); 2]);
    }

    /// The constants at a parameter are to be these. Whether they are already.
    fn has(&mut self, param: u32, words: &[u32]) -> bool {
        let Some(n) = self.blocks.iter().position(|b| b.0 == param).or_else(|| self.blocks.iter().position(|b| b.0 == NONE)) else { return false };
        let kept = &mut self.words[n][..words.len()];
        if self.blocks[n] == (param, words.len() as u32) && *kept == *words {
            return true;
        }
        self.blocks[n] = (param, words.len() as u32);
        kept.copy_from_slice(words);
        false
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Constants,
    Shader,
    Unordered,
    Views,
}

/// The fixed state the list has.
#[derive(Default, PartialEq, Clone, Copy)]
struct Fixed {
    viewport: Option<[u32; 6]>,
    scissor: Option<[i32; 4]>,
    blend: Option<[u32; 4]>,
    stencil: Option<u32>,
    bounds: Option<[u32; 2]>,
    topology: Option<i32>,
    index: Option<(u64, u32, bool)>,
}

/// What a run says ([`super::plan::Reads::sum`]), and the stamps of the tables it reads, in the order of its slots.
type RunKey = (u64, [u64; 4]);

/// How many programs a recorder remembers.
const PROGRAMS: usize = 128;

/// What a list took along for a slot: the slot's turn, the write of the title's that is in it, and the slot of the ring with its view.
struct Along {
    turn: u32,
    write: u64,
    to: u32,
}

/// See the module.
pub(crate) struct Recorder {
    r: Arc<Renderer>,
    ctx: usize,
    /// The engine's block of the context's queue.
    block: usize,
    compute_queue: bool,
    /// The engine's list `open` was begun for is closed, but its segment goes on: so does ours, which runs in front of the next one.
    loose: bool,
    open: Option<Open>,
    /// The engine's list that has ours run.
    token: usize,
    /// Our list's number and the calls written down of it ([`listing`]).
    number: u64,
    calls: u32,
    /// How many draws of it are of a program some of whose draws wait ([`InTurn::Some`]).
    in_turn: u32,
    inbox: Arc<Inbox>,
    /// Room for what [`Self::barriers`] reads: empty between its calls.
    said: Vec<Said>,
    /// Something was recorded that is worth running.
    pub(super) worked: bool,
    /// Structures for rays were built in the list; something was drawn or cleared in it.
    pub(super) builds: bool,
    pub(super) draws: bool,
    /// The engine's job it was begun in.
    job: Option<(usize, u32)>,
    /// Tables of calls that are still to be held, and whether that was recorded beside the engine's last program ([`super::hits`]).
    pub(super) due: Vec<super::hits::Due>,
    pub(super) held_beside: bool,
    pub(crate) tracker: Tracker,
    /// How much the draw that is recorded now has the card says ([`super::first_drawn`]).
    indirect: bool,
    tally: Tally,
    /// Graphics, compute.
    sets: [Set; 2],
    tables: [[Table; 4]; 2],
    stamps: u64,
    fixed: Fixed,
    vertices: Vec<D3D12_VERTEX_BUFFER_VIEW>,
    state: usize,
    targets: Targets,
    /// The targets bound in the list are the context's (views and depth's sampled byte).
    targets_of: Option<([usize; 9], u32)>,
    /// Those of the last draw the card says it came to ([`Self::step`]); none behind a dispatch.
    stepped: Option<([usize; 9], u32)>,
    bound: Vec<Bound>,
    /// The engine's pipeline record of the last draw, and the program of the API object in use.
    object: usize,
    program: Option<(usize, Arc<Program>)>,
    /// Programs of this segment by API object, but for the one in use: those that take turns need no lookup in what all threads share.
    program_cache: [Option<(usize, Arc<Program>)>; PROGRAMS],
    /// The runs of views copied in a frame, by the slots they were copied from: most draws with other tables show the same ones.
    copies: Rows,
    /// Those runs by what they are and the tables they read, in front of that ([`Self::known_run`]), and [`Views::turned`] when they were noted.
    runs: Map<RunKey, (u32, u32)>,
    turned: u64,
    /// The views of buffers made for draws of this frame, by what their records say ([`super::records::without_origin`]). Of buffers alone, and with memory
    /// behind them: what is shown of a texture depends on more than its record, and what shows nothing now may show something in the next moment.
    own: Map<[u64; 4], Own>,
    /// [`Views::went`] and [`Space::gone`] when the first of them was made: with others they may show memory that is somebody else's.
    own_of: (u64, u64),
    /// Slots of this frame with constants, by the card's address and the size: that is all such a view says.
    own_constants: Map<(u64, u32), u32>,
    /// The views made for draws of this frame that stand only where programs see them, and not where runs are copied from, and whether that was
    /// made up for ([`Self::slot_to_copy`]).
    decoded: Vec<(BufferView, bool)>,
    /// How often textures went from under the views so far ([`Views::let_go_of`]): copies from before that may show one.
    went: u64,
    /// The frame in which the piece and the block of the ring were taken.
    frame: u64,
    /// The heap of views of the open list, or of the last ([`super::views`]), and its number. All that is kept above lies in the ring of that one.
    pub(super) heap: Arc<Visible>,
    heap_is: u64,
    /// Copies of views that came for lasting slots since then: what the slot's turn was, and where the copy is ([`Self::newest`]).
    came: Map<u32, (u64, u32)>,
    /// All that the open list took along ([`Self::along_with`]), and where its view is for the slots it is on its way to ([`Self::takes_along`]).
    along: Vec<(Arc<Small>, Taken)>,
    along_in: Map<u32, Along>,
    /// The stage whose views are being looked up, or were last.
    stage_now: Stage,
    /// Constants copied for this list, by the title's address and size: their places in the tables' buffer.
    beside: Map<(u64, u32), (u64, u64)>,
    /// Queries that have begun in this list.
    asking: Vec<Asking>,
    /// Our piece of the tables' buffer and our block of the ring, and what is used of them.
    piece: (u64, u64),
    ring: (u64, u32),
    /// What builds of structures work in.
    bench: Option<structures::Bench>,
    /// A draw's own buffer view decoded by [`Self::look_up`], for [`Self::slot_of`] to write without decoding the record again.
    last_view: Option<(u64, BufferView)>,
    /// Words gathered for a table before they are copied into the tables' buffer.
    word_scratch: Vec<u32>,
    /// A table of the call that is being recorded is longer than [`MOST_WORDS`]: the call is left out.
    too_long: bool,
    /// There was no room in the ring for a view of it ([`Self::ring_slots`]): it is left out as well. And the block its views are written to then.
    no_room: bool,
    spare: u64,
    /// A mesh pipeline is in place that must not stay there ([`mesh_rest`]).
    mesh: bool,
    /// The depth bias of the next draw, where its pipeline leaves that to the list, and what the list was told.
    bias: Option<list_bias::Bias>,
    told: list_bias::Told,
    near: Near,
    /// How long the open list is, and how long one gets ([`list_cut`]).
    pub(super) units: u32,
    cut: u32,
    /// The same where our own loops over many structures or copies add to it ([`work_cut`]).
    work_cut: u32,
    /// Switches ([`counts_lists`], [`keeps_constants`]).
    counts_lists: bool,
    keeps_constants: bool,
    keeps_runs: bool,
    tables_ahead: bool,
    once: bool,
    apart: bool,
}

/// How long a list gets before what comes goes on in the next one, which runs right behind it: a draw or a dispatch counts [`DRAW`], a mesh draw
/// that puts its pipeline in place [`mesh_length`], a copy or a clear [`COPY`], a ray structure's build [`BUILD`], a barrier and whatever else the
/// engine asks for one. `0`: as long as the engine's own. That is so on every card but Intel's, and on
/// the first kind of those, which ran without and loses time by it. The driver of an Arc B580 went wrong behind the first 64 KiB of a list's memory;
/// each of our lists has memory of its own ([`super::submit`]), so one of this length stays within: a unit stands for 256 bytes, and Intel's driver
/// was asked how much of each kind of work goes into the first 64 KiB (`mesh_rest.rs`, a measurement on the graphics of a Core Ultra 100). Of a mesh
/// draw with the plain pipeline behind it 76, of dispatches 264 and more, of copies and clears 40 to 44, of builds 148, and of a clear with a mesh
/// draw behind it 17, for what follows a copy or a clear says everything anew. (With 8 for a mesh draw and one for a copy 28 of those pairs went into
/// a list, or 256 copies, and B580s went on being lost in lists of mesh draws.) (`LEONIDA_LIST_CUT` and `LEONIDA_LIST_CUT_MESH`, the
/// classic renderer's switches.)
fn list_cut() -> u32 {
    list_cut_for(asked_cut(), card::intel())
}

fn asked_cut() -> Option<u32> {
    static ASKED: OnceLock<Option<u32>> = OnceLock::new();
    *ASKED.get_or_init(|| std::env::var("LEONIDA_LIST_CUT").ok()?.trim().parse().ok())
}

/// How long a list gets in our own loops over many ray structures or copies ([`Recorder::grows`]). There the first kind of Intel's cards is not left
/// out: at the entry to the world all structures are built at once, thousands of commands in one list, and two A750s were lost at the end of it as the
/// B580s were. Their draws go on in lists as long as the engine's own.
fn work_cut() -> u32 {
    let (of_all, of_work) = (list_cut(), work_cut_for(asked_cut(), card::intel()));
    if of_work != 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| tracing::info!("PC renderer: a list ends for the next after {of_all} units (0: never), one of structures or copies after {of_work} (LEONIDA_LIST_CUT); {:?}", card::intel()));
    }
    of_work
}

fn work_cut_for(asked: Option<u32>, card: Option<Intel>) -> u32 {
    asked.unwrap_or(if card.is_some() { 256 } else { 0 })
}

fn list_cut_for(asked: Option<u32>, card: Option<Intel>) -> u32 {
    asked.unwrap_or(if card.is_some_and(Intel::careful) { 256 } else { 0 })
}

pub(super) const DRAW: u32 = 4;
/// A mesh draw with the pipeline that is there already. Counted as [`DRAW`] a B570 was lost in the classic renderer in lists of such alone, in two routes
/// of five where 40 went into one, and in none of fifteen where 20 did.
const MESH: u32 = 12;
/// A copy, a clear, and what the work behind it says anew.
pub(super) const COPY: u32 = 10;
/// A ray structure that is built, brought up to date or made smaller.
pub(super) const BUILD: u32 = 4;

fn mesh_length() -> u32 {
    static UNITS: OnceLock<u32> = OnceLock::new();
    *UNITS.get_or_init(|| std::env::var("LEONIDA_LIST_CUT_MESH").ok().and_then(|v| v.trim().parse().ok()).filter(|&n| n > DRAW).unwrap_or(16))
}

fn mesh_again() -> u32 {
    static UNITS: OnceLock<u32> = OnceLock::new();
    *UNITS.get_or_init(|| {
        let asked = std::env::var("LEONIDA_LIST_CUT_MESH_AGAIN").ok().and_then(|v| v.trim().parse().ok());
        asked.filter(|n| (DRAW..=mesh_length()).contains(n)).unwrap_or(MESH).min(mesh_length())
    })
}

/// `LEONIDA_NATIVE_RENDER_LIST_COUNTED=1`: whoever records into a list counts that it has it, as before ([`Borrowed`]).
fn counts_lists() -> bool {
    static COUNTED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| leonida_native_core::switch::on("LEONIDA_NATIVE_RENDER_LIST_COUNTED"));
    *COUNTED
}

/// `LEONIDA_NATIVE_RENDER_CONSTANTS_KEPT=0`: the address of a program's constants is looked up for every draw, as before ([`Recorder::lasts`]).
fn keeps_constants() -> bool {
    ab_on!("LEONIDA_NATIVE_RENDER_CONSTANTS_KEPT", unless_off("LEONIDA_NATIVE_RENDER_CONSTANTS_KEPT"))
}

/// [`Near::on`].
fn keeps_places() -> bool {
    ab_on!("LEONIDA_NATIVE_RENDER_PLACES_KEPT", unless_off("LEONIDA_NATIVE_RENDER_PLACES_KEPT"))
}

/// Whether a view of `len` bytes that a dispatch reads has to be a view, and not a short address.
///
/// Such an address says where bytes begin and not where they end. Behind the end of a view the console reads noughts, and there it is whatever lies
/// next in memory. The programs that shade what a ray hit read there all the time: the engine gives them one row of what it keeps for its instances,
/// where a draw has one for each, and they ask for that of the instance that was hit. What they found made props in windows and mirrors black for
/// single frames. `LEONIDA_NATIVE_RENDER_ROWS_END=0`: by the short address, with whatever lies behind.
fn ends(len: u64) -> bool {
    /// One such row.
    const ROW: u64 = 64;
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| unless_off("LEONIDA_NATIVE_RENDER_ROWS_END"));
    (1..=ROW).contains(&len) && *ON
}

/// `LEONIDA_NATIVE_RENDER_VIEWS_APART=0`: a view made for one draw is written where runs are copied from at once, and not when it is copied.
fn views_apart() -> bool {
    ab_on!("LEONIDA_NATIVE_RENDER_VIEWS_APART", unless_off("LEONIDA_NATIVE_RENDER_VIEWS_APART"))
}

/// `LEONIDA_NATIVE_RENDER_VIEWS_ONCE=0`: a view made for one draw is made for that one alone, though another of the frame had the same ([`Recorder::own`]).
fn views_once() -> bool {
    ab_on!("LEONIDA_NATIVE_RENDER_VIEWS_ONCE", unless_off("LEONIDA_NATIVE_RENDER_VIEWS_ONCE"))
}

/// `LEONIDA_NATIVE_RENDER_RUNS_KEPT=0`: the views of a run are gone through for every draw, whether its tables are the same or not ([`Recorder::known_run`]).
fn keeps_runs() -> bool {
    ab_on!("LEONIDA_NATIVE_RENDER_RUNS_KEPT", unless_off("LEONIDA_NATIVE_RENDER_RUNS_KEPT"))
}

/// `LEONIDA_NATIVE_RENDER_TABLES_AHEAD=0`: the objects a table names are not asked for before the first of them is looked at ([`Recorder::table`]).
static TABLES_AHEAD: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| unless_off("LEONIDA_NATIVE_RENDER_TABLES_AHEAD"));

/// The persistent place of a record of the engine's, if it has one. `first`: the address of the first of them.
#[inline]
fn place_of(first: u64, record: u64) -> Option<u32> {
    let place = record.wrapping_sub(first) / 32;
    (place < u64::from(TITLE)).then_some(place as u32)
}

/// On unless the switch says otherwise.
fn unless_off(switch: &str) -> bool {
    std::env::var_os(switch).is_none() || leonida_native_core::switch::on(switch)
}

/// Reads a `T` of the context.
macro_rules! ctx {
    ($s:expr, $at:expr) => {
        peek($s.ctx + $at)
    };
    ($s:expr, $at:expr, $t:ty) => {
        peek::<$t>($s.ctx + $at)
    };
}

/// See [`ctx`].
#[inline(always)]
fn peek<T: Copy>(place: usize) -> T {
    // SAFETY: a place in the context, whose thread we are on (every caller's promise).
    unsafe { get(place) }
}

#[path = "transfer.rs"]
mod transfer;
pub(super) use transfer::near;
use transfer::{Asking, Queries, Uploads};
#[path = "structures.rs"]
mod structures;
#[path = "mesh_rest.rs"]
mod mesh_rest;
#[path = "estimate.rs"]
pub(crate) mod estimate;
use estimate::{Estimate, Role};

impl Recorder {
    /// `compute_queue`: the context records for a compute queue.
    pub(crate) fn new(r: Arc<Renderer>, ctx: usize, compute_queue: bool, inbox: Arc<Inbox>) -> Result<Recorder, String> {
        Ok(Recorder {
            targets: Targets::new(&r.device)?,
            heap: r.views.present(),
            spare: r.views.spare(),
            r,
            ctx,
            block: ctx + if compute_queue { engine::COMPUTE_BLOCK } else { engine::GRAPHICS_BLOCK },
            compute_queue,
            loose: false,
            open: None,
            token: 0,
            number: 0,
            calls: 0,
            in_turn: 0,
            inbox,
            said: Vec::new(),
            worked: false,
            builds: false,
            draws: false,
            job: None,
            due: Vec::new(),
            held_beside: false,
            tracker: Tracker::default(),
            indirect: false,
            tally: Tally::default(),
            sets: Default::default(),
            tables: Default::default(),
            stamps: 0,
            fixed: Fixed::default(),
            vertices: Vec::new(),
            state: 0,
            targets_of: None,
            stepped: None,
            bound: Vec::new(),
            object: 0,
            program: None,
            program_cache: std::array::from_fn(|_| None),
            copies: Rows::default(),
            runs: Map::default(),
            turned: 0,
            own: Map::default(),
            own_of: (0, 0),
            own_constants: Map::default(),
            decoded: Vec::new(),
            went: 0,
            frame: 0,
            heap_is: u64::MAX,
            came: Map::default(),
            along: Vec::new(),
            along_in: Map::default(),
            stage_now: Stage::Compute,
            beside: Map::default(),
            asking: Vec::new(),
            piece: (0, PIECE),
            ring: (0, BLOCK),
            bench: None,
            last_view: None,
            word_scratch: Vec::new(),
            too_long: false,
            no_room: false,
            mesh: false,
            bias: None,
            told: Default::default(),
            near: Near::new(),
            units: 0,
            cut: list_cut(),
            work_cut: work_cut(),
            counts_lists: counts_lists(),
            keeps_constants: keeps_constants(),
            keeps_runs: keeps_runs(),
            tables_ahead: *TABLES_AHEAD,
            once: views_once(),
            apart: views_apart(),
        })
    }

    pub(crate) fn renderer(&self) -> Arc<Renderer> {
        self.r.clone()
    }

    /// The same for the time of a call, without another count of it: all threads that record would change that count, in one line of the
    /// processor's cache, dozens of times a draw.
    #[inline(always)]
    pub(super) fn shared<'a>(&self) -> &'a Renderer {
        // SAFETY: `self.r` is there until the recorder is gone and never becomes another; nobody keeps this longer than the call it is asked in.
        unsafe { &*Arc::as_ptr(&self.r) }
    }

    /// Puts the barriers in front of a piece of work into the list; the card notes behind them that the piece is begun ([`stood`]).
    #[inline]
    pub(super) fn emit(&mut self, list: &ID3D12GraphicsCommandList7) {
        self.emit_for(list, false);
    }

    /// The same; `launches`: a dispatch is next, and [`stood::launched`] is said behind it.
    #[inline]
    fn emit_for(&mut self, list: &ID3D12GraphicsCommandList7, launches: bool) {
        let waited = self.tracker.waits_for_all();
        self.tracker.emit(list);
        if self.tracker.was_alone() {
            self.r.hits.waited_alone();
        }
        if let Some(open) = &mut self.open {
            if launches { stood::is_next_to_launch(open, waited) } else { stood::is_next(open, waited) }
        }
    }

    /// The same into the list that is open.
    pub(super) fn emit_here(&mut self) {
        let list = self.list();
        self.emit(&list);
    }

    /// What was to be recorded next is not: the card does not note it.
    #[inline]
    pub(super) fn takes_back(&mut self) {
        if let Some(open) = &mut self.open {
            stood::takes_back(open);
        }
    }

    /// The work recorded from here on is of this kind ([`clock`], [`crash`]).
    #[inline]
    pub(super) fn mark(&mut self, kind: u64, name: impl Fn() -> String) {
        self.crumb(&name);
        if let Some(open) = &mut self.open {
            stood::goes_on_with_ours(open, kind);
        }
        if let Some(clock) = clock::running()
            && let Some(open) = &mut self.open
        {
            clock.mark(open, kind, name);
        }
    }

    /// Says of what comes next what it is, for when the card stops at it ([`crash`]).
    #[inline]
    pub(super) fn crumb(&mut self, name: impl Fn() -> String) {
        if crash::on()
            && let Some(open) = &mut self.open
        {
            crash::mark(open, name());
        }
    }

    /// The card writes down that it came to the work that comes next ([`crash::steps`]).
    fn mark_step(&mut self) {
        if let Some(open) = &mut self.open {
            // SAFETY: the list being recorded.
            unsafe { crash::step(open) };
        }
    }

    /// Gives in what was counted here.
    pub(super) fn tell(&mut self) {
        let c = std::mem::take(&mut self.tracker.counts);
        self.tally.barriers += c.emitted;
        self.tally.changes += c.textures;
        self.tally.entered += c.entered;
        self.tally.handed += c.handed;
        if self.tally.own_views != 0 {
            self.r.views.count_buffers(self.tally.own_views);
        }
        self.r.counts.take(&mut self.tally);
    }

    fn put<T>(&self, at: usize, value: T) {
        // SAFETY: a place in the context, whose thread we are on (every caller's promise).
        unsafe { ((self.ctx + at) as *mut T).write(value) }
    }

    /// Where the arguments of an indirect draw or dispatch lie: `offset` bytes into a buffer of the engine's.
    ///
    /// # Safety
    /// `buffer` is a buffer object of the engine's, alive for the call.
    pub(crate) unsafe fn arguments_in(&self, buffer: usize, offset: u32) -> u64 {
        // SAFETY: the caller's.
        unsafe { (self.r.engine.address_of)(buffer) + transfer::within(buffer) + u64::from(offset) }
    }

    /// The list, as long as one is open.
    #[inline]
    fn list(&self) -> Borrowed {
        Borrowed::of(&self.open.as_ref().expect("a list is open").list, self.counts_lists)
    }

    /// Opens a list of ours: the next thing the engine's list has its queue do ([`super::submit::Order`]). `false`: there is none to be had.
    ///
    /// # Safety
    /// This and every other `unsafe` function here: the recorder's context is one of the engine's, and this is the thread that records
    /// into it.
    pub(crate) unsafe fn begin(&mut self) -> bool {
        // SAFETY: the caller's.
        let open = unsafe { self.begin_draw() };
        self.rest();
        open
    }

    /// The same for a draw, which may go on with the mesh pipeline that is in place ([`mesh_rest`]).
    unsafe fn begin_draw(&mut self) -> bool {
        // SAFETY: the caller's.
        let open = unsafe { self.begin_bare() };
        if open && !self.due.is_empty() {
            // (What the engine has asked for meanwhile first: a wait among it is the one this goes behind.)
            // SAFETY: the caller's.
            unsafe { self.barriers() };
            self.settle_cuts(false);
        }
        open
    }

    /// The same where calls that are due to be held may wait for what comes next to be known.
    unsafe fn begin_bare(&mut self) -> bool {
        self.settle_beside();
        let r = self.shared();
        let list = self.block + block::LIST;
        let take = if self.compute_queue { r.engine.take_async } else { r.engine.take };
        // SAFETY: the caller's; the engine's own functions for a block of a context of its.
        unsafe {
            let token = get::<usize>(list);
            if self.open.is_some() {
                if self.loose && token != 0 {
                    (self.loose, self.token) = (false, token);
                }
                if token == self.token || self.loose {
                    self.units += 1;
                    if !self.is_long(self.cut) {
                        return true;
                    }
                } else {
                    // (The engine closed its list without telling us: a way out we do not know.)
                    r.why("a list of the engine's went before ours was ended");
                }
                self.end();
            }
            if get::<usize>(list) == 0 {
                take(self.block);
            }
            self.token = get::<usize>(list);
        }
        if self.token == 0 {
            r.why("no list of the engine's to run ours in front of");
            return false;
        }
        if self.compute_queue && crate::engine::threads::one_queue() {
            // (Targets and depth may rest in a layout such a queue does not take: [`super::textures::Tex::near`].)
            r.why(ANOTHER_QUEUE);
        }
        super::busy::here(super::busy::Role::Records);
        match r.lists.open(self.compute_queue) {
            Ok(mut open) => {
                self.number = listing::number();
                open.name = self.number;
                // (Behind its beginning: where nobody has a list begun, none has a heap.)
                open.heap = Some(r.views.bind(&open.list));
                stood::begins(&mut open);
                work::begins(&open);
                self.open = Some(open);
            }
            Err(why) => {
                r.why(&why);
                return false;
            }
        }
        self.worked = false;
        (self.builds, self.draws, self.job) = (false, false, crate::engine::order::recorded());
        self.units = 0;
        self.calls = 0;
        self.in_turn = 0;
        self.sets = Default::default();
        self.fixed = Fixed::default();
        self.vertices.clear();
        (self.state, self.mesh) = (0, false);
        self.targets_of = None;
        self.stepped = None;
        self.beside.clear();
        // What is left of a piece or a block goes with its frame: some frames on it is another recorder's. (Each of the engine's: a copy shows what a
        // view was then.)
        let frame = r.ends.all();
        let bound = self.open.as_ref().and_then(|open| open.heap.as_ref()).expect("a list that was just begun");
        // (Nor is anything of another heap's in this one. Its ring is where its blocks are.)
        let another = std::mem::replace(&mut self.heap_is, bound.serial) != bound.serial;
        if another {
            self.heap = bound.heap().clone();
        }
        if self.frame != frame || another {
            if std::mem::replace(&mut self.frame, frame) != frame {
                self.piece.1 = PIECE;
            }
            self.ring.1 = BLOCK;
            self.came.clear();
            self.copies.clear();
            self.runs.clear();
            self.own.clear();
            self.own_constants.clear();
            // (The cells that name some of these are of tables that are put together anew before anybody asks: see below.)
            self.decoded.clear();
        }
        if super::ab::runs() {
            // (A list has one word for each: what was set in it is known by the way it was set.)
            (self.keeps_constants, self.keeps_runs, self.once, self.apart) = (keeps_constants(), keeps_runs(), views_once(), views_apart());
            self.near.on = keeps_places();
            if !self.near.on {
                self.near.of = [(0, 0, 0); NEAR];
            }
        }
        self.forget_what_went();
        self.tables.iter_mut().flatten().for_each(|t| t.dirty = true);
        self.tracker.enter();
        true
    }

    /// Whether the open list ends before what comes next, if one gets as long as `cut`: not with a query open, which ends in the list it began in, and not while the
    /// engine has no list the next one could run in front of.
    fn is_long(&self, cut: u32) -> bool {
        let c = &self.tracker.counts;
        cut != 0 && self.units + c.emitted as u32 + COPY * c.handed as u32 + mesh_length() > cut && self.worked && !self.loose && self.asking.is_empty()
    }

    /// The open list got work of so many units, and more of the same is to come: that goes on in the next list where this one is long enough.
    /// `Ok(true)`: `list` is another one now, in which nothing is set. An error: there is none to be had, and nothing more may be recorded.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(super) unsafe fn grows(&mut self, list: &mut Borrowed, units: u32) -> Result<bool, String> {
        // SAFETY: the caller's.
        unsafe { self.grows_behind(list, units, |_| {}) }
    }

    /// The same, and the next list begins with what `first` puts there, in front of the tracker's barriers.
    ///
    /// # Safety
    /// See [`Self::begin`].
    unsafe fn grows_behind(&mut self, list: &mut Borrowed, units: u32, first: impl FnOnce(&ID3D12GraphicsCommandList7)) -> Result<bool, String> {
        self.units += units;
        self.worked = true;
        if !self.is_long(self.work_cut) {
            return Ok(false);
        }
        let same = self.open.as_ref().and_then(stood::last);
        // (By itself `begin` goes on with a list that is not too long for draws.)
        self.end();
        // SAFETY: the caller's.
        if !unsafe { self.begin() } {
            return Err("no list for the rest of long work".to_owned());
        }
        *list = self.list();
        if let (Some(open), Some(same)) = (&mut self.open, same) {
            stood::goes_on(open, same);
        }
        first(list);
        self.emit(list);
        Ok(true)
    }

    /// The engine does something with its own list that ours need not end for; `closes`: it begins another one in the same segment. (The lists of a
    /// segment run one after the other, with nothing of others between.)
    pub(super) fn goes_on(&mut self, closes: bool) {
        self.loose |= closes && self.open.is_some();
    }

    /// Our list ends here, if one is open: it runs in front of the engine's list it was begun for.
    pub(crate) fn end(&mut self) {
        self.loose = false;
        self.rest();
        self.settle_beside();
        if self.open.is_some() {
            self.settle_cuts(false);
        }
        let Some(mut open) = self.open.take() else { return };
        let r = self.shared();
        // (From now on no longer than the card needs the list: it may have been open for many frames.)
        for (_, taken) in self.along.drain(..) {
            r.views.keeps_along(taken);
        }
        self.along_in.clear();
        self.end_queries(&open.list);
        let read = self.tracker.leave();
        // (It wrote no texture.)
        let quiet = read.is_empty();
        r.views.settle();
        let waited = self.worked && self.tracker.waits_for_all();
        if self.worked {
            if let Some(clock) = clock::running() {
                clock.mark(&mut open, clock::HOME, || "back to the layouts between lists".into());
            }
            self.tracker.emit(&open.list);
            if self.tracker.was_alone() {
                r.hits.waited_alone();
            }
            if self.compute_queue {
                // (The frame's end is on the other queue, which this one need not have come to by then.)
                read.iter().for_each(|t| self.put_in_place(&open.list, t));
            } else {
                r.textures.wrote(read);
            }
            if listing::on() {
                // SAFETY: the list's end; everything went home.
                unsafe { listing::left(self.number, &open.list, &r.device, self.tracker.seen()) };
            }
            if clock::is_told(&open) || work::is_told(&open) {
                stood::goes_on(&mut open, stood::MEASURED);
                stood::is_next(&mut open, waited);
            }
            clock::closes(&mut open);
            work::ends(&open);
            stood::ends(&mut open);
            // SAFETY: a list of ours, recorded on this thread.
            if let Err(e) = unsafe { open.list.Close() } {
                r.why(&format!("a list that does not close: {e}"));
                r.lists.waste(open);
                return;
            }
            if let Some(heap) = &mut open.heap {
                heap.is_recorded();
            }
            self.tally.lists += 1;
            open.aside = self.builds && !self.draws && !self.compute_queue && quiet;
            // (It ends behind its job, before the thread takes another.)
            open.job = self.job.filter(|&job| crate::engine::order::recorded() == Some(job)).map(|(kind, _)| kind);
            crash::sent(&mut open);
            stood::sent(&mut open);
            r.lists.send(open, self.token);
        } else {
            self.tracker.forget();
            self.tally.wasted += 1;
            // SAFETY: as above.
            let _ = unsafe { open.list.Close() };
            r.lists.waste(open);
        }
        self.tell();
    }

    /// Records something of our own in a list by itself, with textures of ours in `COMMON` for it. `false`: there is no list to be had.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn aside(&mut self, textures: &[Arc<Tex>], f: impl FnOnce(&ID3D12GraphicsCommandList7)) -> bool {
        self.end();
        // SAFETY: the caller's.
        if !unsafe { self.begin() } {
            return false;
        }
        if let Some(open) = &mut self.open {
            self.r.lists.plain(open);
        }
        self.mark(clock::ASIDE, || "lists of our own".into());
        let list = self.list();
        let open = &mut self.open;
        self.tracker.aside(&list, textures, || match open {
            Some(open) => {
                stood::is_next(open, false);
                clock::parts(clock::running(), open, || f(&list));
            }
            None => f(&list),
        });
        self.worked = true;
        self.end();
        true
    }

    /// Records something of our own right behind a dispatch, in its list: the textures of its program are still as their views need them, and so are the views
    /// ([`Self::texture_said`]). `f` waits for what was written before it, and has what comes next wait for it. Without a list more, and without a way to
    /// another layout and back, as [`Self::aside`] has them. `kind`: one of [`clock`]'s.
    pub(super) fn behind(&mut self, kind: u64, name: &str, f: impl FnOnce(&ID3D12GraphicsCommandList7)) {
        self.mark(kind, || name.into());
        // (Its waits are its own: the note stands in front of them, and says of none that all before it is done.)
        if let Some(open) = &mut self.open {
            stood::is_next(open, false);
        }
        f(&self.list());
        self.forget_state(1);
    }

    /// The number of the list begun last ([`Open::name`]).
    pub(crate) fn last(&self) -> u64 {
        self.number
    }

    /// The engine's segment ended: what it said of textures is said anew.
    pub(crate) fn segment(&mut self) {
        self.end();
        self.tracker.segment();
        // (Between two segments a recorder keeps no texture alive.)
        self.bound.clear();
        self.program = None;
        self.program_cache = std::array::from_fn(|_| None);
        self.object = 0;
    }

    /// The bits raised for a draw or dispatch, after the passes that want to be called were; and those before that.
    ///
    /// The graphics context keeps two sets, one for its draws and one for its dispatches: what is raised counts for both, and each takes its
    /// own away. A compute queue's context has the raised bits alone.
    unsafe fn raised(&mut self, pipe: Pipe) -> (u64, u64) {
        const SETS: [(usize, u64); 2] = [(at::DRAW_BITS, engine::DRAW_MASK), (at::DISPATCH_BITS, engine::DISPATCH_MASK)];
        let pending: u64 = ctx!(self, at::PENDING);
        let own = usize::from(pipe == Pipe::Compute);
        let before = if pipe == Pipe::Async {
            pending
        } else {
            SETS.iter().for_each(|&(place, mask)| self.put(place, ctx!(self, place, u64) | pending & mask));
            self.put(at::PENDING, 0u64);
            ctx!(self, SETS[own].0)
        };
        let callback: usize = ctx!(self, at::CALLBACK);
        if before & engine::CALL_BACK != 0 && callback != 0 {
            let status: usize = ctx!(self, at::STATUS);
            // SAFETY: the context's status word, which the engine changes with locked instructions too; its callback, as it calls it.
            unsafe {
                let status = &*(status as *const std::sync::atomic::AtomicU32);
                status.fetch_add(0x400_0000, Relaxed);
                std::mem::transmute::<usize, extern "system" fn(usize, u64, usize)>(callback)(self.ctx, before, ctx!(self, at::CALLBACK_DATA));
                status.fetch_sub(0x400_0000, Relaxed);
            }
        }
        // With what the callback raised.
        let more: u64 = ctx!(self, at::PENDING);
        self.put(at::PENDING, 0u64);
        if pipe == Pipe::Async {
            return (before | more, before);
        }
        let ((mine, _), (others, mask)) = (SETS[own], SETS[1 - own]);
        let bits = ctx!(self, mine, u64) | more;
        self.put(mine, 0u64);
        self.put(others, ctx!(self, others, u64) | more & mask);
        (bits, before)
    }

    /// Notes which tables a pipe's bits say are others now.
    fn note_tables(&mut self, pipe: usize, bits: u64) {
        for (i, t) in self.tables[pipe].iter_mut().enumerate() {
            t.dirty |= bits & engine::table_bits(i) != 0;
        }
    }

    /// The engine's barriers that wait in the context: what they say of our textures.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn barriers(&mut self) {
        // (What was written down came before any barrier that waits now.)
        let mut said = std::mem::take(&mut self.said);
        self.inbox.take(&mut said);
        // SAFETY: the caller's.
        unsafe { waiting(self.block, &mut said) };
        for s in said.drain(..) {
            match s {
                Said::First { object, range, written } => self.first_use(object, range, written),
                Said::Texture { layouts, object, sub } => self.texture_barrier(layouts, object, sub),
                Said::Memory => self.tracker.memory(),
            }
        }
        self.said = said;
    }

    /// One texture barrier of the engine's: its layouts before and after, the texture, the part.
    pub(crate) fn texture_barrier(&mut self, layouts: [u32; 2], object: usize, sub: [u32; 6]) {
        const WRITTEN: u32 = 3;
        let [before, after] = layouts;
        // What a copy or shaders wrote, without a change of our layout to wait for it. And what a copy is to write: the texture stays at home for that, and
        // who read it so far has to be through with it.
        if matches!(before, WRITTEN | 8 | 10) || matches!(after, 8 | 10) {
            self.tracker.memory();
        }
        if let Some(tex) = self.r.texture(object, after == WRITTEN) {
            // (Targets become ones when they are bound.)
            let target = matches!(after, 2 | 4);
            self.look_again(&tex, after == WRITTEN);
            self.tracker.state(&tex, Range::of_barrier(sub, &tex), after == WRITTEN, self.open.is_some() && !target);
        }
    }

    /// Shaders write a depth texture next, and what they write may have come just now: runs of views copied before then may show nothing in its place.
    fn look_again(&mut self, tex: &Tex, written: bool) {
        if !written || !tex.twinned {
            return;
        }
        self.forget_what_went();
    }

    /// Runs of views copied before a texture went from under the views may show it.
    #[inline]
    fn forget_what_went(&mut self) {
        let went = self.r.views.went();
        if std::mem::replace(&mut self.went, went) != went {
            self.copies.clear();
            self.runs.clear();
        }
    }

    /// The engine wants a texture in a state for the first time in its segment (`written`: shaders write it).
    pub(crate) fn first_use(&mut self, object: usize, range: [u16; 3], written: bool) {
        if let Some(tex) = self.r.texture(object, written) {
            self.look_again(&tex, written);
            self.tracker.state(&tex, Range::of_engine(range, &tex), written, self.open.is_some());
        }
    }

    /// Records a draw with the state in the context.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn draw(&mut self, work: Work) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if !self.begin_draw() {
                return;
            }
            let (bits, before) = self.raised(Pipe::Graphics);
            if before & engine::SHARED != 0 {
                self.put(at::DISPATCH_BITS, ctx!(self, at::DISPATCH_BITS, u64) | engine::SHARED);
            }
            self.note_tables(0, bits);
            if bits & engine::TARGETS != 0 {
                self.targets_of = None;
            }
            self.put(at::WORKED, 1u8);
            self.barriers();
            let r = self.shared();
            let list = self.list();
            let Some(made) = self.graphics_program(bits) else {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (no pipeline)", None, None, None);
                return;
            };
            if let Err(why) = self.bind_targets(&list) {
                r.why(&why);
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (targets)", None, None, None);
                return;
            }
            let (made, quad) = made;
            let list = self.list();
            self.mark_draw();
            let role = self.role();
            let mut fixed = self.fixed_state(&list, made, work);
            if role == Some(Role::MirrorSky) {
                self.rest();
            }
            if role == Some(Role::MirrorSky) && fixed.is_some() && self.light_mirror(&list) {
                fixed = self.bind_targets(&list).ok().and_then(|()| self.fixed_state(&list, made, work));
            }
            let Some(work) = fixed else {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (state)", None, None, None);
                return;
            };
            self.indirect = matches!(work, Work::Indirect { .. });
            if !self.arguments(&list, Pipe::Graphics, made, quad) {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (arguments)", None, None, None);
                return;
            }
            let in_turn = self.program.as_ref().map_or(InTurn::No, |(_, program)| program.in_turn);
            if in_turn.waits(&mut self.in_turn) || waits_for_windows(self.hashes()[2], work) || waits_for_blocks(self.hashes(), false) {
                self.tracker.memory();
            }
            self.emit_for_draw(&list, made);
            if crash::steps() && (self.targets_of.is_none() || self.stepped != self.targets_of) {
                // (The first draw into these targets, or behind a dispatch. In front of every draw it would take the card many times as long.)
                self.stepped = self.targets_of;
                self.mark_step();
            }
            if made.listed && !self.tell_bias() {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(Pipe::Graphics, "LEFT OUT (depth bias)", None, None, None);
                return;
            }
            let counted = if listing::on() { listing::count(&list) } else { None };
            let mut drawn = true;
            let began = slow::begins();
            match work {
                Work::Vertices { count, instances, first } => list.DrawInstanced(count, instances, first, 0),
                Work::Indices { count, instances, first, base } => list.DrawIndexedInstanced(count, instances, first, base, 0),
                Work::Groups { count } => list.DispatchMesh(count, 1, 1),
                Work::Indirect { kind, address } => drawn = self.indirect(&list, kind, address),
            }
            slow::is_over(began, || format!("to draw with {} ({work:?})", made.past()));
            if let Some(n) = counted {
                listing::counted(&list, n);
            }
            if !drawn {
                return;
            }
            if listing::on() {
                let (what, from) = match work {
                    Work::Vertices { count, instances, first } => (format!("draw {count} x {instances} from {first}"), None),
                    Work::Indices { count, instances, first, base } => (format!("indexed {count} x {instances} from {first} base {base}"), None),
                    Work::Groups { count } => (format!("mesh {count}"), None),
                    Work::Indirect { kind, address } => (format!("{} at {address:#x}", ["draw", "indexed", "", "mesh"][kind]), Some((kind, address))),
                };
                self.write_down(Pipe::Graphics, &what, from, Some((made, quad)), counted);
            }
            if listing::watches() {
                self.tell_of_writes(Pipe::Graphics, made, &format!("{work:?}"));
            }
            self.worked = true;
            // (A mesh pipeline that is put in place behind the barriers has counted there.)
            self.units += match (matches!(work, Work::Groups { .. } | Work::Indirect { kind: 3, .. }), self.sets_later(made)) {
                (true, false) => mesh_length(),
                (true, true) => mesh_again(),
                (false, _) => DRAW,
            } - 1;
            self.tally.draws += 1;
            // (Bounds from nought to one keep nothing out.)
            if made.bounded && let Some(b) = self.fixed.bounds.filter(|b| *b != [0.0f32, 1.0].map(f32::to_bits)) {
                self.tally.bounded += 1;
                if crate::panels::on_mac() {
                    let [from, to] = b.map(f32::from_bits);
                    self.r.why_of(&format!("bounds of the depth that nothing tests: {}", made.programs()), || format!("{from} to {to}, {work:?}"));
                }
            }
            if rr::makes() {
                self.tell_of_rays(Pipe::Graphics);
            } else if super::fsr::regeneration::on() {
                self.tell_of_the_camera(Pipe::Graphics);
            }
            if role == Some(Role::MirrorColours) {
                self.note_mirror(&made.plan);
            }
        }
    }

    /// What an entry of a table of the last draw or dispatch says, by the table's place among the root's parameters.
    ///
    /// # Safety
    /// See [`Self::begin`]; nothing of the engine's ran since that draw.
    pub(super) unsafe fn says(&mut self, pipe: Pipe, slot: u8, entry: u32) -> Option<Says> {
        // SAFETY: the caller's.
        unsafe {
            let i = pipe.roots(self.ctx)?.table_at(slot)?;
            let record = self.cell(usize::from(pipe != Pipe::Graphics), i, entry).record;
            if record == 0 { None } else { self.r.views.read(record) }
        }
    }

    /// The bytes such an entry shows, whatever its kind: the title's address, and how many.
    ///
    /// # Safety
    /// As [`Self::says`].
    pub(super) unsafe fn bytes_said(&mut self, pipe: Pipe, slot: u8, entry: u32) -> Option<(u64, u64)> {
        // SAFETY: the caller's.
        unsafe {
            let i = pipe.roots(self.ctx)?.table_at(slot)?;
            let record = self.cell(usize::from(pipe != Pipe::Graphics), i, entry).record;
            if record == 0 { None } else { self.r.views.bytes_shown(record) }
        }
    }

    /// One of the root constants the engine has set for a pipe.
    ///
    /// # Safety
    /// As [`Self::says`].
    pub(super) unsafe fn constant(&self, pipe: Pipe, n: usize) -> u32 {
        let (_, constants, ..) = pipe.values();
        ctx!(self, constants + 4 * n)
    }

    /// Where the record of such an entry is.
    ///
    /// # Safety
    /// As [`Self::says`].
    pub(super) unsafe fn record_of(&mut self, pipe: Pipe, slot: u8, entry: u32) -> Option<u64> {
        // SAFETY: the caller's.
        unsafe {
            let i = pipe.roots(self.ctx)?.table_at(slot)?;
            Some(self.cell(usize::from(pipe != Pipe::Graphics), i, entry).record).filter(|&record| record != 0)
        }
    }

    /// The structure for rays such an entry names (the card's address).
    ///
    /// # Safety
    /// As [`Self::says`].
    pub(super) unsafe fn structure_said(&mut self, pipe: Pipe, slot: u8, entry: u32) -> Option<u64> {
        // SAFETY: the caller's.
        unsafe {
            let i = pipe.roots(self.ctx)?.table_at(slot)?;
            self.structure_named(usize::from(pipe != Pipe::Graphics), i, entry)
        }
    }

    /// The programs of the last draw or dispatch: compute, vertex, pixel.
    pub(super) fn hashes(&self) -> [Option<u64>; 3] {
        self.program.as_ref().map_or([None; 3], |(_, p)| p.hashes())
    }

    /// The depth texture that is bound.
    pub(super) fn bound_depth(&self) -> Option<Arc<Tex>> {
        self.bound.iter().map(|b| &b.tex).find(|t| t.depth()).cloned()
    }

    /// The engine's context.
    pub(super) fn ctx(&self) -> usize {
        self.ctx
    }

    /// Records a dispatch with the state in the context; `indirect`: the card reads the numbers of groups at a title address.
    ///
    /// # Safety
    /// See [`Self::begin`].
    pub(crate) unsafe fn dispatch(&mut self, groups: [u32; 3], indirect: Option<u64>) {
        // SAFETY: the caller's, all the way down.
        unsafe {
            if !self.begin_bare() {
                return;
            }
            self.rest();
            let pipe = if self.compute_queue { Pipe::Async } else { Pipe::Compute };
            let (bits, before) = self.raised(pipe);
            if pipe == Pipe::Compute && before & engine::SHARED != 0 {
                self.put(at::DRAW_BITS, ctx!(self, at::DRAW_BITS, u64) | engine::SHARED);
            }
            self.note_tables(1, bits);
            self.put(at::WORKED, 1u8);
            self.barriers();
            let r = self.shared();
            let program: usize = ctx!(self, at::PROGRAM);
            // (A program whose pipeline the engine has not made yet has another number there.)
            let object = if program == 0 || get::<u64>(program + 0x50) & 0x300_0000_0000_0000 == 0x200_0000_0000_0000 { 0 } else { get::<usize>(program + 0x120) };
            let made = self.program_of(object).and_then(|p| r.programs.ready(p, false));
            let Some(made) = made else {
                r.counts.left_out.fetch_add(1, Relaxed);
                r.counts.not_made_compute.fetch_add(u64::from(object == 0), Relaxed);
                self.write_down(pipe, "LEFT OUT (no pipeline)", None, None, None);
                return;
            };
            if self.smooth_before(pipe) && !self.begin() {
                return;
            }
            self.settle_cuts(self.runs_beside(indirect.is_some()));
            let list = self.list();
            if clock::running().is_some() || crash::on() {
                let names = self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default();
                self.mark(object as u64, || names.clone());
            }
            if !self.arguments(&list, pipe, made, 0) {
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(pipe, "LEFT OUT (arguments)", None, None, None);
                return;
            }
            let fills = if indirect.is_none() { self.fills(pipe, groups) } else { None };
            if let Some((volume, from)) = &fills
                && volume.again.holds(from)
            {
                volume.touch();
                r.counts.stand.fetch_add(1, Relaxed);
                self.write_down(pipe, "LEFT OUT (what it fills stands)", None, None, None);
                return;
            }
            if self.program.as_ref().is_some_and(|(_, program)| program.adds_up) || waits_for_blocks(self.hashes(), true) {
                self.tracker.memory();
            }
            if indirect.is_none() {
                self.writes_depth_anew(pipe, groups);
            }
            self.emit_for(&list, true);
            let role = self.role();
            if role == Some(Role::Misses) && self.misses_nothing(pipe) {
                self.reflect_nothing(&list, pipe);
                self.worked = true;
                r.counts.left_out.fetch_add(1, Relaxed);
                self.write_down(pipe, "LEFT OUT (no rays)", None, None, None);
                return;
            }
            if crash::steps() {
                self.stepped = None;
                if indirect.is_none() {
                    self.mark_step();
                }
            }
            let asked = groups;
            let groups = if indirect.is_none() && self.program.as_ref().is_some_and(|(_, program)| program.bounded) { runaway::bounded(asked) } else { asked };
            if groups != asked {
                r.why_of("the screen's particles asked for more groups than a card may be given", || format!("{asked:?}, run as {groups:?}"));
            }
            let groups = super::folded::given(groups, indirect.is_some(), || self.program.as_ref().is_some_and(|(_, program)| program.folds));
            let began = slow::begins();
            match indirect {
                None => {
                    list.Dispatch(groups[0], groups[1], groups[2]);
                    if let Some((volume, from)) = &fills {
                        volume.again.filled(from);
                    }
                }
                Some(address) => {
                    if r.hits.asks() {
                        r.hits.called(address, || self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default());
                    }
                    let alone = self.program.as_ref().is_some_and(|(_, program)| program.alone);
                    if alone {
                        super::rays::barrier(&list);
                    }
                    if !self.indirect(&list, 2, address) {
                        return;
                    }
                    if alone {
                        super::rays::barrier(&list);
                    }
                }
            }
            if let Some(open) = &mut self.open {
                stood::launched(open);
            }
            slow::is_over(began, || format!("to dispatch {} ({pipe:?}, {indirect:x?})", made.past()));
            if many::OURS.counts() {
                let program = self.program.as_ref().map(|(_, p)| p);
                many::OURS.takes(object, indirect.is_none().then_some(groups), || program.map(|p| p.names()).unwrap_or_default());
            }
            if listing::on() {
                let what = indirect.map_or_else(|| format!("dispatch {} {} {}", groups[0], groups[1], groups[2]), |a| format!("dispatch at {a:#x}"));
                self.write_down(pipe, &what, indirect.map(|a| (2, a)), Some((made, 0)), None);
            }
            if listing::watches() {
                self.tell_of_writes(pipe, made, &format!("{groups:?} {indirect:x?}"));
            }
            self.worked = true;
            self.units += DRAW - 1;
            self.tally.dispatches += 1;
            if self.program.as_ref().is_some_and(|(_, program)| program.makes_calls) {
                self.note_calls(pipe);
            }
            if path_tracing::on() {
                path_tracing::capture(self, pipe);
            }
            if rr::makes() {
                self.tell_of_rays(pipe);
            } else if super::fsr::regeneration::on() {
                self.tell_of_the_camera(pipe);
            }
            if let Some(role) = role {
                self.follow(&list, pipe, &made.plan, role);
            }
            if rr::makes() {
                self.even_out(pipe);
                self.own_rays(pipe);
            }
            self.smooth(pipe);
        }
    }

    /// If the dispatch which comes fills a volume from a few numbers alone ([`super::again`]): the volume, and all that goes into it. `None` as well where
    /// that cannot be read.
    ///
    /// # Safety
    /// As [`Self::dispatch`], behind [`Self::arguments`].
    unsafe fn fills(&mut self, pipe: Pipe, groups: [u32; 3]) -> Option<(Arc<Tex>, Vec<u8>)> {
        let of = self.program.as_ref()?.1.fills.filter(|_| super::again::stay())?;
        let program = self.hashes()[0]?;
        // SAFETY: the caller's.
        unsafe {
            let Some(Says::Unordered { resource, desc }) = self.says(pipe, 1, of.volume) else { return None };
            let volume = self.r.textures.get(resource.object).filter(|t| t.one_volume())?;
            let mut from = program.to_le_bytes().to_vec();
            groups.iter().chain(desc.iter().flatten()).for_each(|word| from.extend(word.to_le_bytes()));
            let (at, rows) = &of.constants;
            let (address, bytes) = self.bytes_said(pipe, 1, *at)?;
            let mut parts = vec![(address + rows.start, bytes.min(rows.end).checked_sub(rows.start)?)];
            if let Some(at) = of.bytes {
                parts.push(self.bytes_said(pipe, 1, at).filter(|(_, bytes)| *bytes <= super::again::BYTES)?);
            }
            for (address, bytes) in parts {
                let begin = from.len();
                from.extend(bytes.to_le_bytes());
                from.resize(begin + 8 + bytes as usize, 0);
                if !super::files::copied(address, &mut from[begin + 8..]) {
                    return None;
                }
            }
            Some((volume, from))
        }
    }

    /// What was in the depth textures that the dispatch which comes writes all over ([`layouts::whole`]) is not brought to where it writes.
    ///
    /// # Safety
    /// As [`Self::dispatch`], right in front of its barriers.
    #[inline]
    unsafe fn writes_depth_anew(&mut self, pipe: Pipe, groups: [u32; 3]) {
        let Some(whole) = self.hashes()[0].and_then(layouts::whole) else { return };
        // SAFETY: the caller's.
        if let Some(within) = (!layouts::hands_all()).then(|| unsafe { self.writes_within(pipe, groups, &whole) }).flatten() {
            let mut found: Vec<(Arc<Tex>, [bool; 2])> = Vec::with_capacity(whole.entries.len());
            for &entry in whole.entries {
                // SAFETY: the caller's.
                let Some(Says::Unordered { resource, desc }) = (unsafe { self.says(pipe, 1, entry) }) else { continue };
                let Some(tex) = self.r.textures.get(resource.object).filter(|t| t.twinned) else { continue };
                let Some((_, part)) = tex.view(desc.as_ref(), true) else { continue };
                if u64::from(within[0]) < tex.title.width || within[1] < tex.title.height || part.plane > 1 {
                    continue;
                }
                let at = found.iter().position(|f| f.0.id == tex.id).unwrap_or_else(|| {
                    found.push((tex, [false; 2]));
                    found.len() - 1
                });
                found[at].1[part.plane as usize] = true;
            }
            found.iter().for_each(|(tex, planes)| self.tracker.writes_all(tex, *planes));
        }
    }

    /// How large a picture such a program covers with so many groups, all of it. `None`: that is not known.
    ///
    /// # Safety
    /// As [`Self::writes_depth_anew`].
    unsafe fn writes_within(&mut self, pipe: Pipe, groups: [u32; 3], whole: &layouts::Whole) -> Option<[u32; 2]> {
        let covers = [0, 1].map(|n| groups[n].saturating_mul(whole.texels));
        let Some(entry) = whole.within else { return Some(covers) };
        // SAFETY: the caller's.
        let (address, bytes) = unsafe { self.bytes_said(pipe, 1, entry) }?;
        // (Where the card reads the title's own memory, and no copy of some moment.)
        let space = &self.r.space;
        let mut said = [[0u8; 4]; 2];
        let there = bytes >= 8 && (space.in_arena(address) || space.is_shown(address)) && super::files::copied(address, said.as_flattened_mut());
        there.then(|| [0, 1].map(|n| covers[n].min(u32::from_le_bytes(said[n]))))
    }

    /// The work of a draw begins: into these targets, and by these programs if that is asked for.
    fn mark_draw(&mut self) {
        if crash::on() {
            let names = self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default();
            self.crumb(|| format!("draw {names}"));
        }
        if let Some(clock) = clock::running()
            && let Some(open) = &mut self.open
        {
            mesh_rest::take_off(self.r.mesh_rest.as_ref(), &open.list, &mut self.mesh, &mut self.state);
            let mut kind = DefaultHasher::new();
            let by_program = clock::wanted() > 1;
            (self.targets_of, by_program.then_some(self.object)).hash(&mut kind);
            let (bound, program) = (&self.bound, &self.program);
            clock.mark(open, kind.finish() | 1 << 63, || {
                let to: Vec<String> = bound.iter().map(|b| b.says()).collect();
                let names = program.as_ref().filter(|_| by_program).map(|(_, p)| p.names()).unwrap_or_default();
                format!("draws {names} to [{}]", to.join(" "))
            });
        }
    }

    unsafe fn indirect(&mut self, list: &ID3D12GraphicsCommandList7, kind: usize, address: u64) -> bool {
        let r = self.shared();
        let address = r.space.title_address(address);
        self.reach("arguments of the card's", address, 20);
        let Some((buffer, at)) = r.space.place(address) else {
            r.why("arguments of the card's outside the space");
            return false;
        };
        // (It copies them: not behind a mesh pipeline that must not stay.)
        if crash::on()
            && !self.mesh
            && let Some(open) = &mut self.open
        {
            // SAFETY: the list being recorded and a live buffer.
            unsafe { crash::sized(open, kind, &buffer, at) };
        }
        // SAFETY: a live buffer, a signature of ours; the caller's list.
        unsafe { list.ExecuteIndirect(&r.signatures[kind], 1, buffer, at, None, 0) };
        self.tally.indirect += 1;
        true
    }

    /// Sees to it that memory stands behind bytes named by an address alone.
    fn reach(&self, who: &'static str, address: u64, len: u64) {
        if address != 0 && !self.r.space.backed(address, len) {
            if let Err(why) = self.r.space.show(address, len, Wants::Always(who)) {
                self.r.why_of(&format!("an address without memory: {}", why.split(" at ").next().unwrap_or(&why)), || why.clone());
            }
        }
    }

    /// The same, and the card's address of the bytes (0: they have none).
    #[inline]
    fn reached(&mut self, who: &'static str, address: u64, len: u64) -> u64 {
        match self.near.get(self.r.space.gone(), address, len) {
            Some(va) => va,
            None => self.reached_anew(who, address, len),
        }
    }

    #[cold]
    #[inline(never)]
    fn reached_anew(&mut self, who: &'static str, address: u64, len: u64) -> u64 {
        let r = self.shared();
        // (In this order: see [`Space::gone`].)
        let gone = r.space.gone();
        match r.space.lasting(address, len) {
            Some(found) => self.near.put(gone, address, found),
            None => self.reach(who, address, len),
        }
        r.space.va(address)
    }

    /// Writes a call down, if the frame is ([`listing`]): just behind the call.
    ///
    /// # Safety
    /// As [`Self::draw`].
    unsafe fn write_down(&mut self, pipe: Pipe, call: &str, from: Option<(usize, u64)>, made: Option<(&Made, u32)>, counted: Option<u32>) {
        if !listing::on() {
            return;
        }
        let r = self.shared();
        let list = self.list();
        let mut what = format!(
            "{} {:x} {} {call}",
            match pipe {
                Pipe::Graphics => "G",
                Pipe::Compute => "C",
                Pipe::Async => "A",
            },
            self.ctx,
            self.program.as_ref().map_or_else(|| "?".to_owned(), |(_, p)| p.names()),
        );
        if pipe == Pipe::Graphics {
            let to: Vec<String> = self.bound.iter().map(|b| b.says()).collect();
            what.push_str(&format!(" TO [{}]", to.join(" ")));
        }
        // SAFETY: the caller's.
        unsafe {
            if let (Some((made, quad)), Some(roots)) = (made, pipe.roots(self.ctx)) {
                if pipe == Pipe::Graphics && quad != 0xf {
                    what.push_str(&format!(" QUAD {quad:x}"));
                }
                let n = usize::from(pipe != Pipe::Graphics);
                let (_, _, shader, unordered) = pipe.values();
                let plan = made.plan.clone();
                let looked = self.program.as_ref().is_some_and(|(_, p)| listing::wanted(&p.names()));
                let mut bytes = String::new();
                if looked {
                    for stage in &plan.stages {
                        let views = [("t", &stage.srvs), ("u", &stage.uavs)];
                        let views = views.iter().flat_map(|(l, runs)| runs.iter().flat_map(|run| &run.views).map(move |(_, v)| (*l, v.slot, v.entry)));
                        let plain = stage.cbvs.iter().map(|v| ("b", v.slot, v.entry)).chain(stage.raw_srvs.iter().map(|v| ("r", v.slot, v.entry)));
                        for (letter, slot, entry) in plain.chain(views) {
                            let Some(i) = roots.table_at(slot) else { continue };
                            let record = self.cell(n, i, entry).record;
                            if let Some((address, len)) = r.views.bytes_shown(record) {
                                bytes.push_str(&format!("{letter}{slot}.{entry} at {address:#x}, {len:#x} bytes\n"));
                                bytes.push_str(&r.bytes_at(address, len));
                            }
                        }
                        for (letter, all, (first, count), values) in [("T", &stage.root_srvs, roots.shader, shader), ("U", &stage.root_uavs, roots.unordered, unordered)] {
                            for v in all {
                                let i = v.slot.wrapping_sub(first);
                                let address = if i < count { r.space.title_address(ctx!(self, values + 8 * usize::from(i))) } else { 0 };
                                bytes.push_str(&format!("{letter}{} at {address:#x}\n", v.slot));
                                bytes.push_str(&r.bytes_at(address, LOOKED));
                            }
                        }
                    }
                }
                for stage in &plan.stages {
                    for v in &stage.cbvs {
                        what.push_str(&format!(" b{}.{}={}", v.slot, v.entry, self.of_entry(n, &roots, v.slot, v.entry)));
                    }
                    for v in &stage.raw_srvs {
                        what.push_str(&format!(" r{}.{}={}", v.slot, v.entry, self.of_entry(n, &roots, v.slot, v.entry)));
                    }
                    for (letter, runs) in [("t", &stage.srvs), ("u", &stage.uavs)] {
                        for (_, v) in runs.iter().flat_map(|run| &run.views) {
                            what.push_str(&format!(" {letter}{}.{}={}", v.slot, v.entry, self.of_entry(n, &roots, v.slot, v.entry)));
                        }
                    }
                    for (letter, all, (first, count), values) in [("T", &stage.root_srvs, roots.shader, shader), ("U", &stage.root_uavs, roots.unordered, unordered)] {
                        for v in all {
                            let i = v.slot.wrapping_sub(first);
                            let address = if i < count { r.space.title_address(ctx!(self, values + 8 * usize::from(i))) } else { 0 };
                            what.push_str(&format!(" {letter}{}={address:#x}", v.slot));
                        }
                    }
                    for s in &stage.structures {
                        let at = roots.table_at(s.slot).and_then(|i| self.structure_named(n, i, s.entry)).unwrap_or(0);
                        what.push_str(&format!(" S{}.{}={at:#x}", s.slot, s.entry));
                    }
                }
                // (What a program takes by its number alone, which hand-written ones do: whether it reads or writes there only it knows.)
                for &(slot, entry) in &plan.slot_entries {
                    what.push_str(&format!(" n{slot}.{entry}={}", self.of_entry(n, &roots, slot, entry)));
                }
                if looked {
                    let from: Vec<String> = super::hooks::base().map(engine::callers).unwrap_or_default().iter().map(|at| format!("+{at:x}")).collect();
                    listing::look(&format!("{}.{} {what}\ncalled from {}", self.number, self.calls, from.join(" < ")), &bytes);
                    // Its buffers whole, as they are behind it.
                    let names: String = self.program.as_ref().map(|(_, p)| p.names()).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join("+");
                    for stage in &plan.stages {
                        for (letter, runs) in [("t", &stage.srvs), ("u", &stage.uavs)] {
                            for (_, v) in runs.iter().flat_map(|run| &run.views) {
                                let Some(i) = roots.table_at(v.slot) else { continue };
                                let record = self.cell(n, i, v.entry).record;
                                if let Some((address, len)) = r.views.bytes_shown(record)
                                    && let Some((buffer, at)) = r.space.place(address)
                                {
                                    listing::keep(&list, &r.device, format!("-{names}-{letter}{}.{}.buf", v.slot, v.entry), buffer, at, len);
                                }
                            }
                        }
                    }
                }
            }
            let place = from.and_then(|(kind, address)| r.space.place(r.space.title_address(address)).map(|(b, at)| (kind, b, at)));
            listing::say(self.number, self.calls, what, &list, place, counted);
        }
        self.calls += 1;
    }

    /// Writes down what is neither a draw nor a dispatch.
    fn note(&mut self, what: impl FnOnce() -> String) {
        if listing::on() {
            let list = self.list();
            // SAFETY: the list that is open.
            unsafe { listing::say(self.number, self.calls, format!("- {:x} {}", self.ctx, what()), &list, None, None) };
            self.calls += 1;
        }
    }

    /// Has it logged when the call just recorded writes a texture somebody watches ([`listing::watches`]), or names one by its number alone.
    ///
    /// # Safety
    /// As [`Self::draw`].
    unsafe fn tell_of_writes(&mut self, pipe: Pipe, made: &Made, call: &str) {
        let mut all: Vec<(u32, String)> = Vec::new();
        if pipe == Pipe::Graphics {
            all.extend(self.bound.iter().map(|b| (b.tex.id, "drawn into".to_owned())));
        }
        // SAFETY: the caller's.
        unsafe {
            let Some(roots) = pipe.roots(self.ctx) else { return };
            let n = usize::from(pipe != Pipe::Graphics);
            let plan = made.plan.clone();
            let views = plan.stages.iter().flat_map(|s| &s.uavs).flat_map(|run| &run.views).map(|(_, v)| (v.slot, v.entry, "u"));
            for (slot, entry, how) in views.chain(plan.slot_entries.iter().map(|&(slot, entry)| (slot, entry, "n"))) {
                let says = self.of_entry(n, &roots, slot, entry);
                let number = says.strip_prefix("tex").and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
                all.extend(number.map(|id| (id, format!("{how}{slot}.{entry}"))));
            }
        }
        let names = || self.program.as_ref().map_or_else(|| "?".to_owned(), |(_, p)| p.names());
        for (id, how) in all.iter().filter(|(id, _)| listing::watched(*id)) {
            tracing::info!("PC renderer: watched: tex{id} {how} in frame {} by {} {call} (list {})", self.r.space.frames(), names(), self.number);
        }
    }

    /// What an entry of a table shows, for people.
    unsafe fn of_entry(&mut self, n: usize, roots: &Roots, slot: u8, entry: u32) -> String {
        let Some(i) = roots.table_at(slot) else { return "no table".into() };
        // SAFETY: the caller's: the record is the engine's, bound now.
        unsafe {
            let c = self.cell(n, i, entry);
            let mut says = self.r.of_record(c.record);
            // (What our slot really shows, where that is not what the record says.)
            if let Some(shown) = self.r.views.shown(c.slot)
                && !says.starts_with(&shown)
            {
                says.push_str(&format!("~{shown}"));
            }
            says
        }
    }

    /// The program of an object of the engine's API. The recorder holds it until the next one is asked for or the segment ends; nobody keeps what
    /// this gives longer than that (another count of it would be another line the threads fight over, see [`Self::shared`]).
    fn program_of<'a>(&mut self, object: usize) -> Option<&'a Program> {
        // SAFETY: as said: `self.program` holds it meanwhile.
        let of = |p: &Arc<Program>| unsafe { &*Arc::as_ptr(p) };
        if object == 0 {
            self.r.counts.not_made.fetch_add(1, Relaxed);
            return None;
        }
        if let Some((o, p)) = &self.program
            && *o == object
        {
            return Some(of(p));
        }
        // (It changes places with the one before: another count of a program would be one more line the threads fight over.)
        let place = |object: usize| ((object as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) as usize % PROGRAMS;
        let p = match self.program_cache[place(object)].take_if(|p| p.0 == object) {
            Some(p) => p,
            None => match self.r.programs.of(object) {
                Some(p) => (object, p),
                None => {
                    self.r.why("a pipeline object nobody described");
                    return None;
                }
            },
        };
        if let Some(before) = self.program.replace(p) {
            let at = place(before.0);
            self.program_cache[at] = Some(before);
        }
        self.program.as_ref().map(|p| of(&p.1))
    }

    /// The pipeline of the next draw, and its quad mask. (For how long: see [`Self::program_of`].)
    unsafe fn graphics_program<'a>(&mut self, bits: u64) -> Option<(&'a Made, u32)> {
        // SAFETY: the caller's.
        unsafe {
            let r = self.shared();
            let object = r.engine.graphics_pipeline(self.ctx, bits, self.object);
            self.object = object;
            if object == 0 {
                self.program_of(0)?;
            }
            if ctx!(self, at::PIPELINE_WAIT, u8) == 1 {
                // The engine waits here for its own thread that makes the object.
                while get::<i8>(object + 0x1d) >= 0 && ctx!(self, at::PIPELINE_WAIT, u8) != 0 {
                    std::thread::yield_now();
                }
            }
            if get::<usize>(object + 0x38) == 0 {
                // Another thread is just making it, or the engine had it put on its list elsewhere.
                r.counts.met.fetch_add(1, Relaxed);
                soon(LONGEST_FOR_ANOTHER, || get::<i8>(object + 0x1d) < 0);
            }
            let p = self.program_of(get::<usize>(object + 0x38))?;
            let quad = engine::quad_pixels(ctx!(self, at::QUAD_MASK), p.samples, p.sample_mask);
            if quad == Some(0) {
                r.counts.masked.fetch_add(1, Relaxed);
                return None;
            }
            self.bias = p.bias;
            let made = r.programs.ready(p, quad.is_some())?;
            Some((made, quad.unwrap_or(0xf)))
        }
    }

    /// Binds the context's targets, in their layouts.
    pub(crate) unsafe fn bind_targets(&mut self, list: &ID3D12GraphicsCommandList7) -> Result<(), String> {
        self.draws = true;
        let r = self.shared();
        let count = ctx!(self, at::TARGET_COUNT, u32).min(8);
        let mut views = [0usize; 9];
        let mut colours = 0;
        for (i, v) in views.iter_mut().enumerate().take(count as usize) {
            *v = ctx!(self, at::TARGETS + 8 * i);
            if *v == 0 {
                break;
            }
            colours += 1;
        }
        views[8] = ctx!(self, at::DEPTH);
        if self.targets_of != Some((views, colours)) {
            self.targets_of = None;
            self.targets.room();
            self.bound.clear();
            let mut handles = [D3D12_CPU_DESCRIPTOR_HANDLE::default(); 8];
            let mut formats = [0; 8];
            for (i, h) in handles.iter_mut().enumerate().take(colours as usize) {
                // SAFETY: a target view the engine has bound.
                let (tex, t) = unsafe { self.targets.get(&r.textures, views[i], false) }?;
                *h = t.at;
                formats[i] = t.format();
                if colours == 1 {
                    super::laid::drawn_into(&tex.title);
                }
                self.bound.extend(t.with(&tex));
            }
            let depth = match views[8] {
                0 => None,
                v => {
                    // SAFETY: as above.
                    let (tex, t) = unsafe { self.targets.get(&r.textures, v, true) }?;
                    self.bound.extend(t.with(&tex));
                    Some(t.at)
                }
            };
            // SAFETY: descriptors of our own heaps, read during the call.
            unsafe {
                list.OMSetRenderTargets(colours, (colours != 0).then_some(handles.as_ptr()), false, depth.as_ref().map(std::ptr::from_ref));
            }
            self.targets_of = Some((views, colours));
            if rr::makes() || super::fsr::regeneration::on() {
                rr::targets(&formats[..colours as usize], &self.bound, r.space.frames());
            }
        }
        self.tracker.bind(&self.bound);
        Ok(())
    }

    /// The viewport, scissor, factors, vertex and index buffers and the topology of a draw; the draw as the card has to make it.
    unsafe fn fixed_state(&mut self, list: &ID3D12GraphicsCommandList7, made: &Made, work: Work) -> Option<Work> {
        let r = self.shared();
        // SAFETY: the caller's; plain settings on a list of ours, with values on our stack.
        unsafe {
            let viewport: [u32; 6] = ctx!(self, at::VIEWPORT);
            if self.fixed.viewport != Some(viewport) {
                self.fixed.viewport = Some(viewport);
                let [x, y, w, h, from, to] = viewport.map(f32::from_bits);
                list.RSSetViewports(&[D3D12_VIEWPORT { TopLeftX: x, TopLeftY: y, Width: w, Height: h, MinDepth: from, MaxDepth: to }]);
            }
            let [x, y, w, h, ..] = viewport.map(f32::from_bits);
            let scissor = engine::scissor(ctx!(self, at::SCISSOR), [x, y, w, h]);
            if self.fixed.scissor != Some(scissor) {
                self.fixed.scissor = Some(scissor);
                let [left, top, right, bottom] = scissor;
                list.RSSetScissorRects(&[RECT { left, top, right, bottom }]);
            }
            let blend: [u32; 4] = ctx!(self, at::BLEND_FACTOR);
            if self.fixed.blend != Some(blend) {
                self.fixed.blend = Some(blend);
                list.OMSetBlendFactor(Some(&blend.map(f32::from_bits)));
            }
            // (The byte the card takes: what else is in the word may change without it.)
            let stencil = ctx!(self, at::STENCIL, u32) & 0xff;
            if self.fixed.stencil != Some(stencil) {
                self.fixed.stencil = Some(stencil);
                list.OMSetStencilRef(stencil);
            }
            let bounds = r.engine.depth_bounds(self.ctx).map(f32::to_bits);
            if self.fixed.bounds != Some(bounds) {
                self.fixed.bounds = Some(bounds);
                list.OMSetDepthBounds(f32::from_bits(bounds[0]), f32::from_bits(bounds[1]));
            }
            if let Work::Groups { .. } | Work::Indirect { kind: 3, .. } = work {
                return Some(work);
            }
            // (A program that takes its corners out of buffers by itself has no use for what is bound besides.)
            if made.plan.inputs {
                self.vertex_buffers(list);
            }
            let topology: u8 = ctx!(self, at::TOPOLOGY);
            let (card, work) = match (topology, work) {
                (engine::RECTANGLES, w) => (4, rectangles(made.rectangles, w).or_else(|| why(&r, "rectangles drawn in a way we cannot"))?),
                (engine::FAN | engine::QUADS, Work::Vertices { count, instances, first }) => {
                    let (object, count) =
                        if topology == engine::FAN { (r.engine.fan_indices, (count * 3).saturating_sub(6)) } else { (r.engine.quad_indices, count * 6 / 4) };
                    self.index_buffer(list, get::<usize>(object));
                    (4, Work::Indices { count, instances, first: 0, base: first as i32 })
                }
                (engine::FAN | engine::QUADS, _) => why(&r, "fans or quads with indices of their own")?,
                (1..=5, w) => (i32::from(topology), w),
                _ => why(&r, &format!("topology {topology}"))?,
            };
            if self.fixed.topology != Some(card) {
                self.fixed.topology = Some(card);
                list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(card));
            }
            if matches!(work, Work::Indices { .. } | Work::Indirect { kind: 1, .. }) && !matches!(topology, engine::FAN | engine::QUADS) {
                self.index_buffer(list, ctx!(self, at::INDEX));
            }
            Some(work)
        }
    }

    unsafe fn index_buffer(&mut self, list: &ID3D12GraphicsCommandList7, object: usize) {
        // SAFETY: the caller's: an index buffer object of the engine's, or none.
        unsafe {
            let set = if object == 0 {
                (0, 0, false)
            } else {
                let (address, count, stride) = (get::<u64>(object + 0x38), get::<u32>(object + 8), u32::from(get::<u16>(object + 0xc)) & 0xfff);
                let address = self.r.space.title_address(address);
                (self.reached("indices", address, u64::from(count) * u64::from(stride)), count * stride, stride == 4)
            };
            if self.fixed.index != Some(set) {
                self.fixed.index = Some(set);
                let view = D3D12_INDEX_BUFFER_VIEW {
                    BufferLocation: set.0,
                    SizeInBytes: set.1,
                    Format: if set.2 { DXGI_FORMAT_R32_UINT } else { DXGI_FORMAT_R16_UINT },
                };
                list.IASetIndexBuffer((set.0 != 0).then_some(&raw const view));
            }
        }
    }

    unsafe fn vertex_buffers(&mut self, list: &ID3D12GraphicsCommandList7) {
        let count = ctx!(self, at::VERTEX_COUNT, u32).min(16) as usize;
        let mut views = [D3D12_VERTEX_BUFFER_VIEW::default(); 16];
        let mut n = 0;
        for i in 0..count {
            let object: usize = ctx!(self, at::VERTEX + 8 * i);
            // (Places with nothing in them are left out and the rest moves up, as the engine does it.)
            if object == 0 {
                continue;
            }
            let place: u64 = ctx!(self, at::VERTEX_PLACE + 8 * i);
            let (offset, step) = (place >> 32, place as u32);
            // SAFETY: the caller's: a vertex buffer object of the engine's.
            let (address, elements, stride) =
                unsafe { (get::<u64>(object + 0x38), get::<u32>(object + 8), u32::from(get::<u16>(object + 0xc)) & 0xfff) };
            let bytes = u64::from(stride) * u64::from(elements);
            let address = self.r.space.title_address(address) + offset;
            let va = self.reached("vertices", address, bytes.saturating_sub(offset).max(1));
            // (Its place among the others stays. With a size the card would read from address 0 on.)
            if va == 0 {
                self.r.why_of("a vertex buffer without memory", || format!("place {n} of {count}: {elements} of {stride} bytes at {address:#x}"));
            } else {
                views[n] = D3D12_VERTEX_BUFFER_VIEW { BufferLocation: va, SizeInBytes: bytes.saturating_sub(offset) as u32, StrideInBytes: step };
            }
            n += 1;
        }
        // (What lies in places behind them is not read, and with none the list keeps what it has.)
        if n != 0 && self.vertices != views[..n] {
            self.vertices.clear();
            self.vertices.extend_from_slice(&views[..n]);
            // SAFETY: views on our stack.
            unsafe { list.IASetVertexBuffers(0, Some(&views[..n])) };
        }
    }

    /// Sets the depth bias of the engine's pipeline behind one of ours that has none of its own ([`list_bias`]). `false`: that cannot be, and a shadow without
    /// it would lie on what casts it.
    fn tell_bias(&mut self) -> bool {
        let (Some(bias), Some(open)) = (self.bias, &mut self.open) else { return false };
        if self.told.has(bias) || self.told.tell(&open.list, bias) {
            return true;
        }
        // (One that is noted has no such call: from here on it is the list itself.)
        self.r.lists.plain(open);
        let told = self.told.tell(&open.list, bias);
        if !told {
            self.r.why("a list without a call for the depth bias");
        }
        told
    }

    /// Sets a pipeline, its root signature and everything its plan names. `false`: it cannot run.
    unsafe fn arguments(&mut self, list: &ID3D12GraphicsCommandList7, pipe: Pipe, made: &Made, quad: u32) -> bool {
        let (Some(state), Some(signature)) = (made.state(), made.signature.as_ref()) else { return false };
        let n = usize::from(pipe != Pipe::Graphics);
        // SAFETY: the caller's.
        let Some(roots) = (unsafe { pipe.roots(self.ctx) }) else {
            self.r.why("a draw or dispatch without the engine's layout");
            return false;
        };
        // SAFETY: the caller's.
        unsafe { self.tables_of(pipe, n, &roots) };
        // SAFETY: the caller's.
        if self.r.rays.waits() && unsafe { self.traces_unbuilt(n, &roots, &made.plan) } {
            return false;
        }
        if let Some(open) = &mut self.open {
            stood::goes_on(open, made.marked(open, self.indirect));
        }
        // SAFETY: objects that live as long as the pipelines do; a list of ours.
        unsafe {
            if self.state != state.as_raw() as usize && !self.sets_later(made) {
                (self.state, self.mesh) = (state.as_raw() as usize, false);
                made.set(&list);
                self.told.forget();
            }
            if self.sets[n].signature != signature.as_raw() as usize {
                self.sets[n].anew(signature.as_raw() as usize);
                if n == 0 { list.SetGraphicsRootSignature(signature) } else { list.SetComputeRootSignature(signature) }
            }
        }
        let plan = &made.plan;
        if let Some(param) = plan.system
            && !self.sets[n].system
        {
            self.sets[n].system = true;
            let value = self.heap.card(SYSTEM).ptr;
            self.set(list, n, param, Kind::Views, value);
        }
        for (stage_no, stage) in plan.stages.iter().enumerate() {
            // SAFETY: the caller's.
            unsafe { self.stage(list, pipe, n, &roots, plan, stage_no as u32, stage, quad) };
        }
        let had_room = !self.had_no_room();
        if !had_room {
            // (Some arguments are places that are nobody's: the next call has all of its own set.)
            self.sets[n].anew(signature.as_raw() as usize);
        }
        let fits = !std::mem::take(&mut self.too_long) && had_room;
        if !fits {
            self.takes_back();
        }
        fits
    }

    #[inline]
    fn set(&mut self, list: &ID3D12GraphicsCommandList7, n: usize, param: u32, kind: Kind, value: u64) {
        let bit = 1u64 << param;
        let set = &mut self.sets[n];
        if set.valid & bit != 0 && set.values[param as usize] == value {
            return;
        }
        set.valid |= bit;
        set.values[param as usize] = value;
        set.from[param as usize] = (0, 0);
        let handle = D3D12_GPU_DESCRIPTOR_HANDLE { ptr: value };
        // SAFETY: a parameter of the root signature in place, of this kind (the plan is made with it), and a value for it.
        unsafe {
            match (n, kind) {
                (0, Kind::Constants) => list.SetGraphicsRootConstantBufferView(param, value),
                (0, Kind::Shader) => list.SetGraphicsRootShaderResourceView(param, value),
                (0, Kind::Unordered) => list.SetGraphicsRootUnorderedAccessView(param, value),
                (0, Kind::Views) => list.SetGraphicsRootDescriptorTable(param, handle),
                (_, Kind::Constants) => list.SetComputeRootConstantBufferView(param, value),
                (_, Kind::Shader) => list.SetComputeRootShaderResourceView(param, value),
                (_, Kind::Unordered) => list.SetComputeRootUnorderedAccessView(param, value),
                (_, Kind::Views) => list.SetComputeRootDescriptorTable(param, handle),
            }
        }
    }

    /// Brings the tables of a pipe up to date, for one who asks what is in them ([`Self::says`]) before the work itself is given them. (Till then they are
    /// those of the work before.)
    ///
    /// # Safety
    /// As [`Self::says`].
    pub(super) unsafe fn tables_now(&mut self, pipe: Pipe) {
        // SAFETY: the caller's.
        unsafe {
            if let Some(roots) = pipe.roots(self.ctx) {
                self.tables_of(pipe, usize::from(pipe != Pipe::Graphics), &roots);
            }
        }
    }

    /// Brings all four tables of a pipe up to date.
    unsafe fn tables_of(&mut self, pipe: Pipe, n: usize, roots: &Roots) {
        for i in 0..4 {
            // SAFETY: the caller's.
            unsafe { self.table(pipe, n, i, roots) };
        }
    }

    /// Brings table `i` of a pipe up to date: a ready one of the engine's, or the entries of what is bound to the engine's slots now.
    unsafe fn table(&mut self, pipe: Pipe, n: usize, i: usize, roots: &Roots) {
        let Some(layout) = roots.layout(i) else {
            self.tables[n][i].none();
            return;
        };
        let ready: u64 = ctx!(self, pipe.values().0 + 8 * i);
        let r = self.shared();
        let t = &mut self.tables[n][i];
        if !t.dirty && t.stamp != 0 && t.layout == layout.address() && t.ready == ready {
            return;
        }
        (t.dirty, t.layout, t.ready) = (false, layout.address(), ready);
        t.words.clear();
        t.cells.clear();
        if ready != 0 {
            // SAFETY: variables of the engine's.
            let (first, delta) = unsafe { (get::<u64>(r.engine.views), get::<u64>(r.engine.views_delta)) };
            let slot = ready.wrapping_sub(delta).wrapping_sub(first) / 32;
            if slot < u64::from(TITLE) {
                (t.run, t.stamp) = (slot as u32, 1 << 40 | slot);
                self.tally.ready += 1;
                return;
            }
            r.why("a ready table outside the engine's heap");
        }
        self.stamps += 1;
        (t.run, t.stamp) = (NONE, 2 << 40 | self.stamps);
        // SAFETY: the caller's; a layout of the engine's.
        unsafe {
            let size = layout.size();
            t.cells.resize(size as usize, EMPTY);
            if ready != 0 {
                return;
            }
            // The objects lie about in the engine's memory, others for nearly every draw, and where one's record is stands in it: all of them are asked for
            // first, so that the waits for them overlap. (Bytes that still go to the card get another object below: then this asked in vain.)
            if self.tables_ahead {
                let (counts, mut lines) = layout.lines();
                for (count, (bound, record)) in counts.into_iter().zip(engine::BOUND) {
                    for line in lines.by_ref().take(count) {
                        super::slots::soon(get::<usize>(self.ctx + bound + 8 * line.slot).wrapping_add(record));
                    }
                }
            }
            let first = get::<u64>(r.engine.views);
            let (counts, mut lines) = layout.lines();
            for (kind, count) in counts.into_iter().enumerate() {
                for line in lines.by_ref().take(count) {
                    let record = r.engine.record(self.ctx, pipe, kind, line);
                    let Some(c) = t.cells.get_mut(line.entry as usize) else { continue };
                    // (What each of them leads to is asked for right away: the next thing that wants one waits for it.)
                    *c = match place_of(first, record) {
                        Some(place) => {
                            r.views.soon(place);
                            Cell { record, slot: place, lasting: true, ..EMPTY }
                        }
                        None => {
                            super::slots::soon(record as usize);
                            Cell { record, known: false, ..EMPTY }
                        }
                    };
                }
            }
        }
        self.tally.tables += 1;
    }

    /// The entry of a table, looked up.
    unsafe fn cell(&mut self, n: usize, i: usize, entry: u32) -> Cell {
        let t = &self.tables[n][i];
        if t.run != NONE {
            let place = t.run + entry;
            if place >= TITLE {
                return EMPTY;
            }
            // SAFETY: a variable of the engine's.
            let record = unsafe { get::<u64>(self.r.engine.views) } + 32 * u64::from(place);
            let slot = self.r.views.of(place);
            return Cell { record, slot, va: self.r.views.va(slot), ..EMPTY };
        }
        let Some(&c) = t.cells.get(entry as usize) else { return EMPTY };
        if c.lasting {
            return Cell { slot: self.r.views.of(c.slot), ..c };
        }
        if c.known {
            return c;
        }
        // SAFETY: the caller's: a record the engine wrote.
        let c = unsafe { self.look_up(c.record, n == 1) };
        self.tables[n][i].cells[entry as usize] = c;
        c
    }

    /// Views of draws' own made before a view went, or memory went or is other memory, are none any more. (Asked for before anything is looked up: what
    /// changes meanwhile is seen the next time.)
    #[inline]
    fn forget_own(&mut self) {
        let now = (self.r.views.went(), self.r.space.gone());
        if std::mem::replace(&mut self.own_of, now) != now {
            self.own.clear();
        }
    }

    /// What a record says that was made for a draw. (Persistent ones are told from those as their table is put together: [`Self::table`].)
    /// `dispatch`: a dispatch reads it ([`ends`]).
    unsafe fn look_up(&mut self, record: u64, dispatch: bool) -> Cell {
        if record == 0 {
            return EMPTY;
        }
        let r = self.shared();
        // Made for this draw. Constants stand whole in their record.
        // SAFETY: the caller's: 32 bytes the engine wrote.
        let words = unsafe { get::<Words>(record as usize) };
        let constants = super::records::constants_of(&words);
        if self.once && constants.is_none() {
            self.forget_own();
            if let Some(&Own { slot, short, va, apart }) = self.own.get(&super::records::without_origin(&words)) {
                self.tally.own_again += 1;
                return Cell { record, slot, short, va, apart, ..EMPTY };
            }
        }
        let bytes = match constants {
            Some((address, size)) => Some((address, u64::from(size))),
            None => match r.views.raw_view_of(&words) {
                RawView::Buffer(v) => {
                    let raw = (v.form == super::decode::Form::Raw && !v.unordered)
                        .then(|| (v.address + u64::from(v.shift), v.bytes() - u64::from(v.shift)));
                    self.last_view = Some((record, v));
                    raw
                }
                RawView::Other => {
                    // SAFETY: the caller's: a record the engine wrote.
                    unsafe { r.views.raw_bytes(record) }
                }
                RawView::None => None,
            },
        };
        match bytes {
            Some((address, len)) => {
                let address = r.space.title_address(address);
                let (short, va) = match r.space.known_bytes(address, len) {
                    Some((va, short)) => (if short != 0 { short_word(short) } else { 0 }, va),
                    None => {
                        self.reach("a view of bytes", address, len);
                        let short = if address % 16 == 0 { r.space.short(address, len).map_or(0, short_word) } else { 0 };
                        (short, r.space.va(address))
                    }
                };
                if short == 0 && constants.is_some() {
                    // SAFETY: bytes the card would read.
                    if let Some((va, short)) = unsafe { self.copy_constants(address, len as u32) } {
                        return Cell { record, slot: NONE, short: short_word(short), va, ..EMPTY };
                    }
                    r.why_of("constants of a draw the programs cannot name", || format!("{len} bytes at {address:#x}"));
                }
                let short = if dispatch && constants.is_none() && ends(len) { 0 } else { short };
                Cell { record, slot: NONE, short, va, ..EMPTY }
            }
            None => Cell { record, slot: NONE, ..EMPTY },
        }
    }

    /// The view in the slot is about to be read, by work that may be done only once: a texture that is on its way is waited for ([`Views::bring`]), unless the list can take
    /// it along. (Entries a program names itself, nearly all of them the engine's own. What it looks up by numbers of its material comes when it comes.)
    /// `waits`: `false` for work that waits for nothing. It is not to find an older picture than the work before it, which may have taken one along.
    #[inline]
    fn bring(&mut self, slot: u32, waits: bool) {
        if self.r.views.is_on_its_way(slot) {
            self.bring_it(slot, waits);
        }
    }

    #[inline(never)]
    fn bring_it(&mut self, slot: u32, waits: bool) {
        if !self.takes_along(slot, waits) && waits && self.r.views.is_coming(slot) {
            self.r.views.bring(slot, self.reader());
        }
    }

    /// The open list takes along a small picture the title wrote, in front of what is about to read it ([`files_card::small`](super::files_card::small)): nobody waits for it.
    /// `false`: it is no such picture, or there is no texture free for it.
    fn takes_along(&mut self, slot: u32, waits: bool) -> bool {
        let r = self.shared();
        let Some((turn, small, words)) = r.views.to_take_along(slot) else { return false };
        if self.along_in.get(&slot).is_some_and(|a| a.turn == turn && a.write >= small.writes()) {
            return true;
        }
        let Some(taken) = self.along_with(&small) else { return false };
        let to = self.ring_slots(1);
        if self.no_room {
            return true;
        }
        let write = taken.write();
        r.views.took_along(to, &taken, &words);
        self.along_in.insert(slot, Along { turn, write, to });
        if waits && r.views.is_coming(slot) {
            small.spares_a_wait(write);
        }
        true
    }

    /// The open list's own texture with the last write of a small picture, or a later one. It is filled in front of what is recorded next, if there is none yet.
    fn along_with(&mut self, small: &Arc<Small>) -> Option<Taken> {
        if let Some((_, taken)) = self.along.iter().rev().find(|(of, taken)| Arc::ptr_eq(of, small) && taken.write() >= small.writes()) {
            return Some(taken.clone());
        }
        let taken = small.take()?;
        // (The views of a mesh draw are looked up before its pipeline is put in place: that of the draw before may still stand there.)
        self.rest();
        taken.copy(&self.list());
        self.units += COPY;
        self.worked = true;
        self.along.push((small.clone(), taken.clone()));
        Some(taken)
    }

    /// The view the engine wrote for one draw at `record`, in `slot` of the ring ([`Views::transient`]). A small picture of the title's goes along in the list here too.
    ///
    /// # Safety
    /// The caller's record.
    unsafe fn view_of_one_draw(&mut self, slot: u32, record: u64) {
        let r = self.shared();
        // SAFETY: the caller's.
        let Some((small, words)) = (unsafe { r.views.transient_or_along(slot, record) }) else { return };
        match self.along_with(&small) {
            Some(taken) => {
                small.spares_a_wait(taken.write());
                r.views.took_along(slot, &taken, &words);
            }
            // SAFETY: as above.
            None => _ = unsafe { r.views.transient(slot, record) },
        }
    }

    /// Where the view of what the open list took along for `slot` is. `None`: it took nothing, or the slot shows it by now, or something later.
    fn took_along(&self, slot: u32) -> Option<u32> {
        let along = self.along_in.get(&slot)?;
        (self.r.views.is_on_its_way(slot) && self.r.views.is_in_turn(slot, along.turn)).then_some(along.to)
    }

    /// The program of the stage whose views are being looked up, for the log. (`None`: it has none that is known here.)
    fn reader(&self) -> Option<Reader> {
        let (stage, kind) = match self.stage_now {
            s @ Stage::Compute => (s, "compute"),
            s @ Stage::Mesh => (s, "mesh"),
            s @ Stage::Vertex => (s, "vertex"),
            s @ Stage::Pixel => (s, "pixel"),
            Stage::Quad => return None,
        };
        self.program.as_ref().and_then(|(_, program)| program.of_stage(stage)).map(|hash| (kind, hash))
    }

    /// Where the open list finds what `slot` shows: there, or in a copy of its own, if that came behind its back ([`super::views`]). Asked behind
    /// [`Self::bring`], for what was waited for is such a one.
    #[inline]
    pub(super) fn newest(&mut self, slot: u32) -> u32 {
        if !self.along_in.is_empty()
            && let Some(to) = self.took_along(slot)
        {
            return to;
        }
        if slot < TITLE && self.heap.is_behind(slot) { self.came_for(slot) } else { slot }
    }

    #[inline(never)]
    fn came_for(&mut self, slot: u32) -> u32 {
        let r = self.shared();
        let turn = r.views.turn_of(slot);
        if let Some(&(of, copy)) = self.came.get(&slot)
            && of == turn
        {
            return copy;
        }
        let copy = self.ring_slots(1);
        if self.no_room {
            return copy;
        }
        let Some(turn) = r.views.copy_of(copy, slot, &self.heap) else { return slot };
        self.came.insert(slot, (turn, copy));
        self.tally.came += 1;
        copy
    }

    /// The slot with the view of an entry, made now if it is a draw's own.
    #[inline]
    unsafe fn slot_of(&mut self, n: usize, i: usize, entry: u32) -> u32 {
        let t = &self.tables[n][i];
        // Ready tables are a run of persistent records, and most entries of the others are such records too: whose slot those name is asked, and no more
        // (a Cell of a ready table's would also read the record and its card address, neither needed here).
        let place = if t.run != NONE {
            t.run + entry
        } else {
            match t.cells.get(entry as usize) {
                Some(c) if c.lasting => c.slot,
                // A table put together for the draw keeps the slot it already gave the entry.
                Some(c) if c.known && c.slot != NONE => return c.slot,
                // SAFETY: the caller's.
                _ => return unsafe { self.slot_made(n, i, entry) },
            }
        };
        if place < TITLE { self.r.views.of(place) } else { NULL }
    }

    /// The same for an entry that has none yet.
    #[inline(never)]
    unsafe fn slot_made(&mut self, n: usize, i: usize, entry: u32) -> u32 {
        self.last_view = None;
        // SAFETY: the caller's.
        let c = unsafe { self.cell(n, i, entry) };
        // SAFETY: `c` is the cell of this entry, and `last_view` (if any) is the view `cell` just decoded for it.
        unsafe { self.slot_of_cell(n, i, entry, c) }
    }

    /// The same, of a view that is going to be copied into a run: a slot that was given for programs alone gets it where it is copied from, too.
    #[inline]
    unsafe fn slot_to_copy(&mut self, n: usize, i: usize, entry: u32) -> u32 {
        // SAFETY: the caller's.
        let slot = unsafe { self.slot_of(n, i, entry) };
        if slot > SYSTEM
            && let Some(c) = self.tables[n][i].cells.get_mut(entry as usize)
            && c.apart != NONE
        {
            let at = std::mem::replace(&mut c.apart, NONE);
            let (view, there) = &mut self.decoded[at as usize];
            // (Another table's entry may have had it copied.)
            if !std::mem::replace(there, true) {
                self.tally.own_copied += 1;
                self.r.views.buffer_plain(slot, view);
            }
        }
        slot
    }

    /// The slot of an entry whose cell is already looked up ([`Self::cell`]), with the view its lookup decoded.
    #[inline]
    unsafe fn slot_after_cell(&mut self, n: usize, i: usize, entry: u32, c: Cell) -> u32 {
        // SAFETY: the caller's cell and the view its lookup may have decoded.
        if c.slot != NONE { c.slot } else { unsafe { self.slot_of_cell(n, i, entry, c) } }
    }

    /// The slot with the view of an entry whose cell is already looked up. `last_view`, when set, is the buffer view that
    /// lookup just decoded for `c`, so it is used instead of decoding the record a second time.
    unsafe fn slot_of_cell(&mut self, n: usize, i: usize, entry: u32, c: Cell) -> u32 {
        if c.slot != NONE {
            return c.slot;
        }
        let (mut apart, mut key) = (NONE, None);
        // SAFETY: the engine's record of this draw.
        let slot = unsafe {
            match if c.record != 0 && c.va != 0 { Views::constants_at(c.record) } else { None } {
                Some((_, size)) => {
                    let va = if c.va % 256 == 0 { c.va } else { self.beside(n, i, entry).map_or(0, |(va, _)| va) };
                    self.slot_of_constants(va, size)
                }
                None => {
                    let slot = self.ring_slots(1);
                    if let Some((record, v)) = self.last_view.take()
                        && record == c.record
                    {
                        // (Nearly all of these are never copied from.)
                        if self.apart {
                            apart = self.decoded.len() as u32;
                            self.decoded.push((v, false));
                        }
                        let stands = self.r.views.buffer_ring(slot, &v, apart == NONE);
                        key = (stands && self.once && !self.no_room).then(|| super::records::without_origin(&get::<Words>(record as usize)));
                        self.tally.own_views += 1;
                    } else {
                        self.view_of_one_draw(slot, c.record);
                    }
                    slot
                }
            }
        };
        if let Some(key) = key
            && self.own_of == (self.r.views.went(), self.r.space.gone())
        {
            let va = if c.va == 0 { self.r.views.va(slot) } else { c.va };
            self.own.insert(key, Own { slot, short: c.short, va, apart });
        }
        if !self.no_room
            && let Some(cell) = self.tables[n][i].cells.get_mut(entry as usize)
        {
            (cell.slot, cell.apart) = (slot, apart);
            if cell.va == 0 {
                cell.va = self.r.views.va(slot);
            }
        }
        slot
    }

    /// A slot of the ring with constants of so many bytes at an address of the card's.
    fn slot_of_constants(&mut self, va: u64, size: u32) -> u32 {
        let key = (va, size.min(65536).next_multiple_of(256));
        if self.once
            && let Some(&slot) = self.own_constants.get(&key)
        {
            self.tally.own_again += 1;
            return slot;
        }
        let slot = self.ring_slots(1);
        self.r.views.copied(slot, va, size);
        if self.once && !self.no_room {
            self.own_constants.insert(key, slot);
        }
        slot
    }

    /// The card's address of an entry's bytes (0: it has none).
    #[inline]
    unsafe fn bytes_of(&mut self, n: usize, i: usize, entry: u32) -> u64 {
        let t = &self.tables[n][i];
        // As in [`Self::slot_of`]: only the slot's card address is needed, not a whole Cell.
        let place = if t.run != NONE {
            t.run + entry
        } else {
            match t.cells.get(entry as usize) {
                Some(c) if c.lasting => c.slot,
                // A table put together for the draw keeps the address it already looked up.
                Some(c) if c.known && c.va != 0 => return c.va,
                // SAFETY: the caller's.
                _ => return unsafe { self.bytes_found(n, i, entry) },
            }
        };
        if place < TITLE { self.r.views.va(self.r.views.of(place)) } else { 0 }
    }

    /// The same for an entry of a draw's own that has none yet.
    #[inline(never)]
    unsafe fn bytes_found(&mut self, n: usize, i: usize, entry: u32) -> u64 {
        // SAFETY: the caller's.
        unsafe {
            let c = self.cell(n, i, entry);
            if c.va != 0 {
                return c.va;
            }
            if c.slot != NONE {
                return self.r.views.va(c.slot);
            }
            let slot = self.slot_of(n, i, entry);
            self.r.views.va(slot)
        }
    }

    /// How many bytes of constants an entry shows, as far as its record says (a view of constants has 64 KiB at the most).
    unsafe fn constants_size(&mut self, n: usize, i: usize, entry: u32) -> u32 {
        const MOST: u32 = 65536;
        // SAFETY: the caller's: a record the engine wrote.
        unsafe {
            let record = self.cell(n, i, entry).record;
            if record == 0 {
                return MOST;
            }
            let says = Views::constants_at(record).map(|(_, size)| u64::from(size));
            says.or_else(|| self.r.views.raw_bytes(record).map(|(_, bytes)| bytes)).map_or(MOST, |bytes| bytes.min(MOST.into()) as u32)
        }
    }

    /// Whether an entry's address, once found, is the same until its table is put together anew: then the table's stamp. So it is in a table put together for
    /// a draw where the entry is a record of that draw's own: its address stands in the cell, and what is copied for it serves the whole list. Not where
    /// the entry is one of the engine's lasting records, alone or in a ready table: the engine may write those anew while they are bound, and says nothing of it.
    #[inline]
    fn lasts(&self, n: usize, i: usize, entry: u32) -> Option<u64> {
        let t = &self.tables[n][i];
        let own = t.run == NONE && t.stamp != 0 && t.cells.get(entry as usize).is_some_and(|c| c.known && c.va != 0);
        own.then_some(t.stamp)
    }

    /// The card's address of a copy of an entry's constants that begins on 256 bytes, made once a list, and their size. (Blocks of constants in
    /// the game's files begin on 16 bytes, which a card of a PC does not take as constants.) `None`: they are no constants, or have no memory.
    unsafe fn beside(&mut self, n: usize, i: usize, entry: u32) -> Option<(u64, u32)> {
        // SAFETY: the caller's: a record the engine wrote, and bytes the card would read.
        unsafe {
            let record = self.cell(n, i, entry).record;
            if record == 0 {
                return None;
            }
            let (address, size) = Views::constants_at(record)?;
            let (va, _) = self.copy_constants(self.r.space.title_address(address), size)?;
            Some((va, size.min(65536)))
        }
    }

    /// A copy of constants of the title's on a multiple of 256 bytes: its address on the card, and the short one. It serves until their memory
    /// is written again ([`Kept`]); where nobody sees that it is one of this list's, in the tables' buffer. `None`: they have no memory.
    unsafe fn copy_constants(&mut self, address: u64, size: u32) -> Option<(u64, u64)> {
        let size = size.min(65536);
        if let Some(&found) = self.beside.get(&(address, size)) {
            return Some(found);
        }
        // SAFETY: the caller's: bytes the card would read.
        if let Some(found) = unsafe { self.r.kept.get(address, size) } {
            self.beside.insert((address, size), found);
            return Some(found);
        }
        let (at, to) = self.room(u64::from(size), 256);
        // SAFETY: the caller's: bytes the card would read; the room is this long.
        if !unsafe { self.r.space.read(address, to.cast(), u64::from(size)) } {
            return None;
        }
        self.tally.beside += 1;
        self.tally.beside_bytes += u64::from(size);
        let t = &self.r.views.tables;
        let found = (t.va + at, t.short + at);
        self.beside.insert((address, size), found);
        Some(found)
    }

    /// `count` slots of the ring in a row. If there is no room they are in a block nobody reads, `no_room` is set until the call is left out ([`Self::had_no_room`]),
    /// and none of them may be kept for another one.
    fn ring_slots(&mut self, count: u32) -> u32 {
        debug_assert!(count <= BLOCK);
        if self.ring.1 + count > BLOCK || self.no_room {
            let block = if self.no_room { None } else { self.r.block(&self.heap) };
            let Some(block) = block else {
                self.no_room = true;
                return Views::ring_slot(self.spare, 0);
            };
            self.ring = (block, 0);
        }
        let slot = Views::ring_slot(self.ring.0, self.ring.1);
        self.ring.1 += count;
        slot
    }

    /// Whether the ring had no room for what was just looked up, which is to be left out then.
    #[inline]
    fn had_no_room(&mut self) -> bool {
        std::mem::take(&mut self.no_room)
    }

    /// Room in the tables' buffer: its place there and where to write. No more than a [`PIECE`]: behind it is another recorder's ([`Self::words`] looks).
    fn room(&mut self, bytes: u64, align: u64) -> (u64, *mut u32) {
        debug_assert!(bytes <= PIECE);
        let mut at = self.piece.1.next_multiple_of(align);
        if at + bytes > PIECE {
            self.piece.0 = WORDS + self.r.pieces.take() * PIECE;
            at = 0;
        }
        self.piece.1 = at + bytes;
        let place = self.piece.0 + at;
        (place, (self.r.views.tables.cpu + place as usize) as *mut u32)
    }

    /// The word of an entry of a table put together for the draw that is no persistent record: `c` is what its cell says.
    #[inline(never)]
    unsafe fn word_of(&mut self, n: usize, i: usize, entry: u32, c: Cell, packed: bool) -> u32 {
        self.last_view = None;
        // SAFETY: the caller's.
        unsafe {
            let c = if c.known { c } else { self.cell(n, i, entry) };
            if c.short != 0 {
                return c.short;
            }
            let slot = self.slot_after_cell(n, i, entry, c);
            self.r.views.word(slot, packed)
        }
    }

    /// Where the words of table `i` lie in the tables' buffer, for a program that wants them so.
    ///
    /// Most programs take a word with a short address as well as a slot's number. `plan` names the entries it takes as a number only, and
    /// `stage`'s halves those it wants shown another way: a table with such an entry gets words of its own.
    #[expect(clippy::too_many_arguments, reason = "all of it is the call's")]
    unsafe fn words(&mut self, n: usize, i: usize, title_slot: u8, packed: bool, plan: &Plan, stage_no: u32, stage: &StagePlan) -> u64 {
        let r = self.shared();
        let numbers = plan.entries_of(title_slot);
        let halves = stage.halves_of(title_slot);
        let run = self.tables[n][i].run;
        let mut special = !halves.is_empty() || run == NONE && !numbers.is_empty();
        let mut came = 0u64;
        if n == 1 || run != NONE {
            for &(_, e) in numbers {
                // SAFETY: the caller's.
                let slot = unsafe { self.slot_of(n, i, e) };
                self.bring(slot, n == 1);
                let newest = self.newest(slot);
                if newest != slot {
                    // (A ready table's own words name the slot; and so may words that were written for the list before this came.)
                    came = came.wrapping_mul(0x100_0000_01b3) + u64::from(newest);
                    special = true;
                }
                special |= run != NONE && r.views.is_short(slot);
            }
        }
        if n != 1 && run == NONE {
            // (Words from before the list took something along may name an older picture than work behind them has found.)
            came = self.along.len() as u64;
        }
        if run != NONE && !special {
            return Views::table(run, packed);
        }
        // (Words without special entries are the same for every program: they are made once a table.)
        let (of_plan, stage, slot) = if special { (std::ptr::from_ref(plan) as usize, stage_no, title_slot) } else { (0, 0, 0) };
        let key = WordsKey { packed, plan: of_plan, stage, slot, came };
        if let Some(&(_, at)) = self.tables[n][i].words.iter().find(|w| w.0 == key) {
            return at;
        }
        // SAFETY: the caller's.
        unsafe {
            let last = numbers.last().into_iter().chain(halves.last()).map(|e| e.1 + 1).max().unwrap_or(0);
            let count = if run != NONE {
                self.tally.ready_copied += 1;
                let said = u32::from(get::<u16>(self.tables[n][i].layout + 8));
                if said == 0 { UNSAID.max(last) } else { said.max(last) }
            } else {
                self.tables[n][i].cells.len() as u32
            };
            // (The layout has the number in 16 bits, four times what there is room for.)
            if count > MOST_WORDS {
                r.why_of("a table of views too long to be written down; what wants it is left out", || format!("{count} entries, {MOST_WORDS} at the most"));
                self.too_long = true;
                return 0;
            }
            // (Looked up first: a view made on the way takes room of the ring, not of the words.)
            let mut words = std::mem::take(&mut self.word_scratch);
            words.clear();
            if words.capacity() < count as usize {
                words.reserve(count as usize);
            }
            if halves.is_empty() && numbers.is_empty() {
                // (No ready table comes here: its own words serve.)
                for e in 0..count {
                    let word = match self.tables[n][i].cells[e as usize] {
                        c if c.lasting => r.views.place_word(c.slot, packed),
                        c if c.known && c.short != 0 => c.short,
                        c => self.word_of(n, i, e, c, packed),
                    };
                    words.push(word);
                }
            } else {
                // Both lists are sorted: one cursor each replaces a binary search for every entry.
                let (mut ni, mut hi) = (0usize, 0usize);
                for e in 0..count {
                    while ni < numbers.len() && numbers[ni].1 < e {
                        ni += 1;
                    }
                    while hi < halves.len() && halves[hi].1 < e {
                        hi += 1;
                    }
                    self.last_view = None;
                    let c = self.cell(n, i, e);
                    let half = hi < halves.len() && halves[hi].1 == e;
                    let number = ni < numbers.len() && numbers[ni].1 == e;
                    let word = if half {
                        let twin = self.ring_slots(1);
                        if c.record != 0 && r.views.twin(twin, c.record) {
                            r.views.slot_word(twin, packed)
                        } else {
                            let slot = self.slot_after_cell(n, i, e, c);
                            self.bring(slot, false);
                            r.views.slot_word(self.newest(slot), packed)
                        }
                    } else if number {
                        let va = if c.va != 0 { c.va } else if c.slot != NONE { r.views.va(c.slot) } else { 0 };
                        let copy = if va % 256 != 0 { self.beside(n, i, e) } else { None };
                        if let Some((va, size)) = copy {
                            self.slot_of_constants(va, size)
                        } else {
                            let slot = self.slot_after_cell(n, i, e, c);
                            self.bring(slot, false);
                            r.views.slot_word(self.newest(slot), packed)
                        }
                    } else if c.short != 0 {
                        c.short
                    } else {
                        let slot = self.slot_after_cell(n, i, e, c);
                        r.views.word(slot, packed)
                    };
                    words.push(word);
                }
            }
            let (at, to) = self.room(u64::from(count.max(1)) * 4, 16);
            std::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len());
            self.word_scratch = words;
            self.tally.table_words += u64::from(count);
            if !self.no_room {
                self.tables[n][i].words.push((key, at));
            }
            at
        }
    }

    /// Sets what one program of a pipeline wants.
    #[expect(clippy::too_many_arguments, reason = "all of it is the draw's")]
    unsafe fn stage(&mut self, list: &ID3D12GraphicsCommandList7, pipe: Pipe, n: usize, roots: &Roots, plan: &Plan, stage_no: u32, stage: &StagePlan, quad: u32) {
        self.stage_now = stage.stage;
        let r = self.shared();
        let nothing = r.nothing.va;
        let (_, constants, shader, unordered) = pipe.values();
        let asks = &stage.asks;
        // SAFETY: the caller's, all the way down.
        unsafe {
            let mut shifts = 0u32;
            for v in asks.of(Part::Raw) {
                let va = match roots.table_at(v.slot) {
                    Some(i) => self.bytes_of(n, i, v.entry),
                    None => 0,
                };
                shifts |= ((va % 16 / 4) as u32) << (2 * v.how);
                self.set(list, n, v.at.into(), Kind::Shader, if va == 0 { nothing } else { va & !15 });
            }
            if asks.more {
                self.more(list, n, roots, stage);
            }
            for v in asks.of(Part::Constants) {
                self.tally.constants += 1;
                let table = roots.table_at(v.slot);
                let param = u32::from(v.at);
                // (Another table, list or signature: another stamp, or nothing valid.)
                if self.keeps_constants
                    && let Some(stamp) = table.and_then(|i| self.lasts(n, i, v.entry))
                    && self.sets[n].valid & 1 << param != 0
                    && self.sets[n].from[param as usize] == (stamp, v.entry)
                {
                    self.tally.constants_kept += 1;
                    continue;
                }
                let (va, copied) = match table {
                    Some(i) => match self.bytes_of(n, i, v.entry) {
                        va if va % 256 == 0 => (va, None),
                        _ => self.beside(n, i, v.entry).map_or((0, None), |(va, size)| (va, Some(size))),
                    },
                    None => (0, None),
                };
                if va == 0 {
                    self.nowhere(n, table, v);
                }
                if v.how & Ask::BOUNDED != 0 {
                    let size = match table {
                        Some(i) if va != 0 => copied.unwrap_or_else(|| self.constants_size(n, i, v.entry)),
                        _ => 0,
                    };
                    let (va, size) = if size == 0 { (nothing, 256) } else { (va, size) };
                    let slot = self.slot_of_constants(va, size);
                    self.set(list, n, param, Kind::Views, self.heap.card(slot).ptr);
                    continue;
                }
                self.set(list, n, param, Kind::Constants, if va == 0 { nothing } else { va });
                if va != 0
                    && self.keeps_constants
                    && let Some(stamp) = table.and_then(|i| self.lasts(n, i, v.entry))
                {
                    self.sets[n].from[param as usize] = (stamp, v.entry);
                }
            }
            for (all, (first, count), values, kind) in
                [(asks.of(Part::Shader), roots.shader, shader, Kind::Shader), (asks.of(Part::Unordered), roots.unordered, unordered, Kind::Unordered)]
            {
                for v in all {
                    let i = v.slot.wrapping_sub(first);
                    let (mut va, mut address) = (0, 0);
                    if i < count {
                        address = r.space.title_address(ctx!(self, values + 8 * usize::from(i)));
                        let near = if stage.stage == Stage::Vertex && matches!(kind, Kind::Shader) { self.list_near(list, address) } else { None };
                        va = near.unwrap_or_else(|| {
                            let va = self.reached("a root address", address, 4);
                            if crate::system::pieces::later() {
                                // (Nobody says how much is read there.)
                                r.space.ahead(address);
                            }
                            va
                        });
                    }
                    // (Address nought has a place of its own where the title has memory in the first 2 GiB: the window's beginning, with nothing behind it.)
                    self.tally.rootless += u64::from(address == 0 || va == 0);
                    self.set(list, n, v.at.into(), kind, if va == 0 { nothing } else { va });
                }
            }
            // Views alone: each is its own run.
            for v in asks.of(Part::Single) {
                let slot = match roots.table_at(v.slot) {
                    Some(i) => {
                        let slot = self.slot_of(n, i, v.entry);
                        self.bring(slot, true);
                        let slot = self.newest(slot);
                        shifts |= v.shift().map_or(0, |at| r.views.shift(slot) << at);
                        slot
                    }
                    None => NULL,
                };
                self.set(list, n, v.at.into(), Kind::Views, self.heap.card(slot).ptr);
            }
            let (mut runs, mut reads) = (asks.of(Part::Runs), asks.reads.iter());
            while let Some((run, rest)) = runs.split_first() {
                let (views, rest) = rest.split_at(run.how.into());
                let (slot, of_run) = self.run(n, roots, run.entry, views, reads.next());
                shifts |= of_run;
                self.set(list, n, run.at.into(), Kind::Views, self.heap.card(slot).ptr);
                runs = rest;
            }
            for s in asks.of(Part::Samplers) {
                // (All of them name the engine's sampler heap itself, by number.)
                if s.slot != 0xff {
                    r.why("samplers out of a table");
                }
                self.set(list, n, s.at.into(), Kind::Views, r.views.sampler_card(s.entry).ptr);
            }
            if asks.words == 0 {
                return;
            }
            let mut room = [const { MaybeUninit::uninit() }; 64];
            let words = filled(&mut room, asks.words.into(), 0);
            let mut put = |at: u16, word: u32| {
                if let Some(to) = words.get_mut(usize::from(at)) {
                    *to = word;
                }
            };
            for v in asks.of(Part::FromConstants) {
                put(v.at, ctx!(self, constants + 4 * v.entry as usize));
            }
            for v in asks.of(Part::Tables) {
                match roots.table_at(v.slot) {
                    Some(i) => put(v.at, (self.words(n, i, v.slot, v.how != 0, plan, stage_no, stage) * 8) as u32),
                    None => r.why("a program wants a table the engine's layout does not have"),
                }
            }
            for v in asks.of(Part::Words) {
                put(v.at, match v.how {
                    Ask::QUAD_MASK => quad,
                    Ask::RAW_SHIFTS => shifts,
                    Ask::FRAMES => r.space.frames() as u32,
                    Ask::ADDRESS | Ask::ADDRESS_HIGH => {
                        let at = roots.table_at(v.slot).and_then(|i| self.structure_named(n, i, v.entry)).unwrap_or(0);
                        if v.how == Ask::ADDRESS_HIGH { (at >> 32) as u32 } else { at as u32 }
                    }
                    _ => {
                        r.why(&format!("a program wants a word of kind {:#x}", v.entry));
                        0
                    }
                });
            }
            let param = u32::from(asks.words_at);
            if self.sets[n].has(param, words) {
                return;
            }
            if asks.behind_view {
                let (at, to) = self.room(256, 256);
                std::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len());
                self.set(list, n, param, Kind::Constants, r.views.tables.va + at);
            } else if n == 0 {
                list.SetGraphicsRoot32BitConstants(param, words.len() as u32, words.as_ptr().cast(), 0);
            } else {
                list.SetComputeRoot32BitConstants(param, words.len() as u32, words.as_ptr().cast(), 0);
            }
        }
    }

    /// The structures for rays a stage wants, and what is not there for it.
    #[inline(never)]
    unsafe fn more(&mut self, list: &ID3D12GraphicsCommandList7, n: usize, roots: &Roots, stage: &StagePlan) {
        let r = self.shared();
        let (sun, mut given) = (super::suns_rays::which(self.hashes()[0]), Vec::new());
        for v in &stage.structures {
            let at = match roots.table_at(v.slot) {
                // SAFETY: the caller's.
                Some(i) => unsafe { self.structure_of(n, i, v.entry) },
                None => {
                    // (With ray tracing off all programs get this one.)
                    if r.rays.on() {
                        r.rays.nameless(|| format!("no table, {}", self.traces(v.entry)));
                    }
                    r.rays.nothing
                }
            };
            self.set(list, n, v.param, Kind::Shader, at);
            if sun.is_some() {
                given.push((v.slot, v.entry, at));
            }
            if let Some(param) = v.places {
                let places = r.rays.beside(at).map_or(r.nothing.va, |place| r.rays.pool() + place);
                self.set(list, n, param, Kind::Unordered, places);
            }
        }
        if let (Some(sun), Some(open)) = (sun, &self.open)
            && let Some(said) = super::suns_rays::suns().given(sun, r.ends.all(), (open.number, super::stood::list_number(open)), r.rays.nothing, &given)
        {
            tracing::info!("PC renderer: {said}");
        }
        if let Some(param) = stage.pool {
            self.set(list, n, param, Kind::Unordered, r.rays.pool());
        }
        if !stage.root_cbvs.is_empty() {
            r.why("a root constant view of the title's");
            stage.root_cbvs.iter().for_each(|v| self.set(list, n, v.param, Kind::Constants, r.nothing.va));
        }
    }

    /// Counts constants a program wants and nobody has, unless the engine says that there are none.
    #[cold]
    #[inline(never)]
    unsafe fn nowhere(&mut self, n: usize, table: Option<usize>, v: &Ask) {
        let r = self.shared();
        // SAFETY: the caller's: records of the engine's.
        unsafe {
            let c = table.map(|i| self.cell(n, i, v.entry)).filter(|c| c.record != 0);
            let says = c.and_then(|c| Views::constants_at(c.record));
            // (The engine has records that say there are none.)
            if !matches!(says, Some((0, _) | (_, 0))) && !c.is_some_and(|c| r.engine.no_constants(c.record as usize)) {
                r.why_of("a program's constants that are nowhere", || format!("entry {} of table {}: {:?} says {}", v.entry, v.slot, c.map(|c| (c.slot, c.short)), r.of_record(c.map_or(0, |c| c.record))));
            }
        }
    }

    /// What a run's outcome is kept by: what it says, and the tables at the slots it reads, in that order. Not all four tables of the call: with those the
    /// question was answered 15 times of 1000 in 326 runs of players, for nearly every draw has one of its own. `None`: it is not to be kept. That is so where
    /// one of them is a ready table, whose places name now this slot, now that.
    #[inline]
    fn key_of(&self, n: usize, roots: &Roots, reads: &Reads) -> Option<RunKey> {
        if reads.sum == 0 || !self.keeps_runs {
            return None;
        }
        let mut stamps = [0; 4];
        for (to, &slot) in stamps.iter_mut().zip(&reads.slots) {
            // (No table there, or no more slots: nought, which no table has.)
            let Some(i) = roots.table_at(slot) else { continue };
            let t = &self.tables[n][i];
            if t.run != NONE {
                return None;
            }
            *to = t.stamp;
        }
        Some((reads.sum, stamps))
    }

    /// What came of the same run with the same tables before: its first slot and its shifts, as [`Self::run_through`] would find them again. For the entries a
    /// table was put together from stay as they are as long as it has its stamp, the places among them name their own slots until [`Views::turned`] is
    /// another number, and the copy of those very slots serves until `copies` is emptied, whatever is written into them meanwhile.
    #[inline]
    fn known_run(&mut self, key: &RunKey) -> Option<(u32, u32)> {
        self.forget_what_went();
        let turned = self.r.views.turned();
        if std::mem::replace(&mut self.turned, turned) != turned {
            self.runs.clear();
        }
        let known = self.runs.get(key).copied();
        self.tally.runs_kept += u64::from(known.is_some());
        known
    }

    /// Whether an entry of a table that was put together leads to the same slot as long as the table is there ([`Self::known_run`]).
    #[inline]
    fn stays(&self, n: usize, i: usize, entry: u32) -> bool {
        self.tables[n][i].cells.get(entry as usize).is_none_or(|c| !c.lasting || self.r.views.stays(c.slot))
    }

    /// The first of `count` slots in a row with a run of views: the views' own where they lie so, else copies in the ring. And the bits of
    /// [`super::plan::Source::RawShifts`] that belong to the raw views among them: their descriptors begin on 16 bytes, the program adds the rest.
    #[inline]
    unsafe fn run(&mut self, n: usize, roots: &Roots, count: u32, views: &[Ask], reads: Option<&Reads>) -> (u32, u32) {
        let key = reads.and_then(|reads| self.key_of(n, roots, reads));
        if let Some(key) = &key
            && let Some(known) = self.known_run(key)
        {
            return known;
        }
        // SAFETY: the caller's.
        unsafe { self.run_through(n, roots, count, views, key) }
    }

    /// The same, looked up view by view. `key`: what the outcome is to be kept by.
    ///
    /// (Views in their own slots are not kept: a texture may be on its way to one of those, and is waited for each time.)
    #[inline(never)]
    unsafe fn run_through(&mut self, n: usize, roots: &Roots, count: u32, views: &[Ask], mut key: Option<RunKey>) -> (u32, u32) {
        let r = self.shared();
        // SAFETY: the caller's.
        unsafe {
            /// Nearly all runs are shorter: those take no memory of the heap's.
            const SHORT: usize = 64;
            let mut few = [const { MaybeUninit::uninit() }; SHORT];
            let mut many;
            let from: &mut [u32] = if count as usize <= SHORT {
                filled(&mut few, count as usize, NULL)
            } else {
                many = vec![NULL; count as usize];
                &mut many
            };
            let mut shifts = 0;
            for v in views {
                let Some(i) = roots.table_at(v.slot) else { continue };
                key = key.filter(|_| self.stays(n, i, v.entry));
                let slot = self.slot_to_copy(n, i, v.entry);
                self.bring(slot, true);
                // (Another number than that of its own slot: so neither that is taken for the run's place, nor a copy of it from before this came.)
                let mut slot = self.newest(slot);
                if v.how & Ask::HALF != 0 {
                    let (twin, record) = (self.ring_slots(1), self.cell(n, i, v.entry).record);
                    if record != 0 && r.views.twin(twin, record) {
                        slot = twin;
                    }
                }
                if let Some(f) = from.get_mut(usize::from(v.at)) {
                    *f = slot;
                }
                shifts |= v.shift().map_or(0, |at| r.views.shift(slot) << at);
            }
            if from.windows(2).all(|w| w[1] == w[0] + 1) {
                self.tally.runs_in_place += 1;
                return (from[0], shifts);
            }
            let first = match self.copies.get(from) {
                Some(first) => {
                    self.tally.runs_again += 1;
                    first
                }
                None => {
                    let first = self.ring_slots(count);
                    r.views.copy_run(first, from);
                    self.tally.runs += 1;
                    if !self.no_room {
                        self.copies.insert(from, first);
                    }
                    first
                }
            };
            if let Some(key) = key.filter(|_| !self.no_room) {
                self.runs.insert(key, (first, shifts));
            }
            (first, shifts)
        }
    }
}

/// The first `n` numbers of `room`, all of them `with`.
#[inline]
fn filled<const N: usize>(room: &mut [MaybeUninit<u32>; N], n: usize, with: u32) -> &mut [u32] {
    let some = &mut room[..n];
    some.iter_mut().for_each(|w| _ = w.write(with));
    // SAFETY: just written, all of them.
    unsafe { some.assume_init_mut() }
}

/// Counts why and gives nothing.
fn why<T>(r: &Renderer, why: &str) -> Option<T> {
    r.why(why);
    None
}

/// A list of rectangles as the pipeline draws them.
fn rectangles(how: Rectangles, work: Work) -> Option<Work> {
    match (how, work) {
        (Rectangles::GeometryStage, w) => Some(w),
        (Rectangles::Itself, Work::Vertices { count, instances, first }) => Some(Work::Vertices { count: 2 * count, instances, first: 2 * first }),
        _ => None,
    }
}

#[cfg(test)]
#[path = "recorder_tests.rs"]
mod tests;

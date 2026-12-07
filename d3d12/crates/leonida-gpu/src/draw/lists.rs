//! The lists of view slots a stage reads its view tables through with the event memory on: the model's lists of the
//! staged views (its `draw.rs`: `table_lists`, `stage_lists`, `stand`, `list_entry` and what they use), the binds'
//! second part of the port of the views made once per record (`crate::descriptor::stage`; `d3d12/docs/
//! event-memory-gaps.md`, "Views made once per record"). Kept apart from `draw.rs`, which is ours and long; the items
//! are the model's, in its order where it has one. With the event memory off nothing here runs: ours makes a draw's
//! tables itself (`State::tables`) and the lists are the same for every table
//! (`crate::descriptor::host::ListTables`).

use leonida_shader::ResourceType;

use crate::descriptor::View;
use crate::host::HostList;
use crate::tablefill::Described;

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

/// What a later use of a view made readable needs in the same list
/// ([`readable_staged`]'s answer): nothing until the list's refreshes are emptied, for
/// a read ([`Steady::Read`]) or any use ([`Steady::Any`]: a view of
/// nothing); nothing while the
/// list stands, for a read or (`writes`: the fed heap's) any use
/// ([`Steady::Held`]: a copy whose card buffer is the layer's, which the
/// list holds); nothing until a write lock on a buffer object opens, for a
/// read ([`Steady::Object`]); nothing until a texture of the list is
/// written, for a read ([`Steady::Texture`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Steady {
    Read,
    Any,
    Held { writes: bool },
    Object,
    Texture,
}

impl Steady {
    pub(super) fn lasts(self) -> Lasts {
        match self {
            Steady::Read | Steady::Any | Steady::Texture => Lasts::Counts,
            Steady::Held { .. } => Lasts::List,
            Steady::Object => Lasts::Opening,
        }
    }
}

/// How long the work of making an entry's memory readable stands in its
/// list: until the list's bits of the view's kind are
/// emptied (a mirrored copy, a texture); until a write
/// lock on a buffer object opens (a buffer object's copy, whose read under
/// an open lock the list must note, `crate::event_bufobj::opened`); while the
/// list stands (a copy whose card buffer is the layer's, held by the list;
/// a constant view's place; the null slot).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Lasts {
    Counts = 0,
    Opening = 1,
    List = 2,
}

/// How long the work of `readable`'s answer stands; with none, it is owed
/// at every read.
pub(super) fn lasts_of(steady: Option<Steady>) -> Lasts {
    steady.map_or(Lasts::Counts, Steady::lasts)
}

/// A view table's list of host view slots (`State::table_lists`): a word
/// per slot of the table, the slot its entry's record names
/// (`State::list_entry`) for an entry its layout names and the null slot
/// for one it does not (the title does not write such a slot: it holds the
/// page's earlier bytes). Built once at the first draw or dispatch
/// that reads the table, from its description (`crate::tablefill`): a
/// transient table is not written after its fill, so a later bind finds
/// the list where it lies and reads nothing of the table.
///
/// The list stands in the part of the title's list it was built in
/// (`State::replay`), in the host list it was built for (its words lie in
/// that list's scratch memory and name the slots it holds), while the state
/// is live as it was then (`State::live`: the staged slots it names stay
/// what they show), for the view heap it names slots
/// of, and for a persistent table while nothing wrote into the table
/// (`crate::tablefill::writes`); otherwise it is built again.
///
/// The list's words are the table's: every stage that reads the table reads
/// them (or its own copy of them with some entries replaced,
/// `State::stage_lists`). Making an entry's memory readable is the
/// reading stage's work, done for the entries that stage names or selects
/// and no others (a table holds views its stages do not all read, and a
/// view with no steady answer is made readable at every use); an entry
/// named by its bytes' place has the list's read of the fed heap noted at
/// the build, whoever reads it (`bytes_word`). So each entry keeps whether that work is
/// owed ([`OWED`]): not done yet, or done with no steady answer (`readable`:
/// unordered access through a copy whose writes do not stay, a view the
/// title placed, a depth texture, unordered access to a texture), and how
/// long the work done stands ([`Lasts`], at [`LASTS_SHIFT`]). A bind does
/// it for the owed entries its stage reads, through the entry's view with
/// nothing taken (`State::read_entry`), and reads nothing else; with no
/// entry owed (`owed`), it reads no entry at all. Which those are it finds
/// without a look at the table's other entries: the owed entries are bits
/// by slot (`owing`), and so are the entries a stage names
/// (`TablePlan::named_bits`).
///
/// What undoes that work is an event of the host list, told by the counts
/// the state keeps: the list's bits of buffer views or of texture views
/// emptied ([`Seen`]), after which the work of the entries that lasts
/// until then ([`Lasts::Counts`]) is owed again; a write lock on a buffer
/// object opened, after which the work of the entries of buffer objects'
/// copies is ([`Lasts::Opening`]); and a staged view's slot that may have
/// moved (`stage::moved`), after which the entries are taken again by the
/// function that built them. An entry whose copy's card buffer is the
/// layer's ([`Lasts::List`]) owes nothing more while the list stands: the
/// host list holds the copy, which is all it needs of it.
///
/// A transient table is filled anew for nearly every draw, and most of a
/// fill's records are those of the fill before at the same root slot (the
/// title's flush fills a table whole when one of its slots was bound). So
/// where the list of the fill before would stand but for the new fill, the
/// new list is built from it (`State::stand`): an entry whose record's
/// 32 bytes are the ones its word was found from keeps its word, its owed
/// work and how long that lasts, exactly as in a list that stands. The
/// others are found as a build finds them; so is a constant view whose
/// place holds bytes taken when it was made (a copy on the card, scratch
/// memory): only constants the card reads in place are carried, since a
/// fill is at another point of the list than the fill before. A single
/// slot of the list's own is taken again for the same record, as at a walk
/// again. A list no word of which changed keeps its place too.
#[derive(Default)]
pub(super) struct Built {
    /// It holds a list.
    pub(super) made: bool,
    /// Where it stands: the part of the title's list, the host list
    /// (`HostList::id`), the state's serial in the order of lists
    /// (`State::live`), the view heap (`heap_key`), the persistent
    /// table's writes (else 0).
    pub(super) part: u64,
    pub(super) list: u64,
    pub(super) live: u64,
    pub(super) heap: usize,
    pub(super) writes: u64,
    /// The counts its entries' words and work stand under.
    pub(super) counts: Counts,
    /// The table's size in slots.
    pub(super) count: u32,
    /// The entries its layout names, each its index in the table, its class
    /// (`crate::tablefill::CLASS_SHIFT`), how long its work done stands
    /// ([`Lasts`], at [`LASTS_SHIFT`]), whether its work is owed again at
    /// its next use ([`OWED`]) and what its word is ([`Own`], at
    /// [`OWN_SHIFT`]).
    pub(super) entries: Vec<u32>,
    /// How many of `entries` are [`OWED`], and which, a bit by the entry's
    /// slot of the table.
    pub(super) owed: u32,
    pub(super) owing: Vec<u64>,
    /// By slot of the table, its entry's place in `entries` plus one (0: the
    /// layout names none there).
    pub(super) at: Vec<u16>,
    /// The list: a word per slot, at least one.
    pub(super) words: Vec<u32>,
    /// The slots whose word names bytes of the fed heap by their place
    /// (`bytes_word`): a stage whose program takes one as a slot alone
    /// reads a view of them at it, in a list of its own
    /// (`State::stage_lists`).
    pub(super) bytes: Vec<u32>,
    /// Where its words lie: the scratch chunk (its buffer, as a number) and
    /// the byte offset there.
    pub(super) chunk: usize,
    pub(super) offset: u64,
    /// A transient table's, for a build from the list of the fill before
    /// at this root slot (`State::stand`): whether a list stood here when
    /// the fill now bound was bound (`State::set_table`), the layout the
    /// list was built from, and by entry the 32 bytes of the record its
    /// word was found from (none past the heap's end).
    pub(super) prior: bool,
    pub(super) layout: u64,
    pub(super) records: Vec<Option<[u64; 4]>>,
    /// The entries and the bytes' slots of the list before, while a build
    /// reads them (kept for their room).
    pub(super) before: Vec<u32>,
    pub(super) before_bytes: Vec<u32>,
    /// During the bind that built the list from the list before: the
    /// entries the build found anew, a bit by the entry's slot of the table
    /// (their work was done by the build; the carried ones' is owed work).
    pub(super) found: Vec<u64>,
}

/// The counts a list's entries were walked under ([`Built`]):
/// `stage::moved`, and [`Seen`]'s of the bits of buffer views, of texture
/// views and of buffer objects' views emptied.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Counts {
    pub(super) moved: u64,
    pub(super) buffers: u64,
    pub(super) textures: u64,
    pub(super) objects: u64,
}

/// The entries of a table a stage reads: those it names (`TablePlan::named`,
/// by entry, and as bits) and those a bind selects beside them (by a root
/// constant, or moved halves through), in order.
#[derive(Clone, Copy)]
pub(super) struct Reads<'a> {
    pub(super) named: &'a [Option<ResourceType>],
    pub(super) bits: &'a [u64],
    pub(super) picks: &'a [u32],
}

impl Reads<'_> {
    pub(super) fn names(&self, k: u32) -> bool {
        self.named.get(k as usize).is_some_and(Option::is_some)
    }

    pub(super) fn has(&self, k: u32) -> bool {
        self.names(k) || self.picks.binary_search(&k).is_ok()
    }
}

/// The view table a root parameter has, as the title last bound it there:
/// its address, what describes it, and its list if it is a transient table
/// (a persistent table's is the state's, `State::persistent`).
#[derive(Default)]
pub(super) struct SlotTable {
    pub(super) table: u64,
    pub(super) described: Described,
    pub(super) built: Box<Built>,
}

impl SlotTable {
    pub(super) fn forget(&mut self) {
        self.table = 0;
        self.described = Described::None;
        self.built.made = false;
    }
}

/// What an entry's word in a list is, for a walk again of the list
/// (`State::list_entry`): a staged view's slot or the null slot, found
/// again at every walk; or the list's own, which stands: a single slot
/// with a view of the entry's record made in it, a single slot with the
/// null view made for a view staging refused, the place of a constant
/// view's constants or of a view's bytes (`bytes_word`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub(super) enum Own {
    None = 0,
    View = 1,
    Refused = 2,
    Place = 3,
}

pub(super) const OWN_SHIFT: u32 = 30;
/// In an entry of [`Built::entries`]: making its memory readable is owed at
/// its next read by a stage ([`Built`]).
pub(super) const OWED: u32 = 1 << 29;
/// In an entry of [`Built::entries`]: where its [`Lasts`] is (two bits).
pub(super) const LASTS_SHIFT: u32 = 27;

impl Lasts {
    pub(super) fn of(entry: u32) -> Lasts {
        match entry >> LASTS_SHIFT & 3 {
            1 => Lasts::Opening,
            2 => Lasts::List,
            _ => Lasts::Counts,
        }
    }
}

impl Own {
    pub(super) fn of(entry: u32) -> Own {
        match entry >> OWN_SHIFT {
            1 => Own::View,
            2 => Own::Refused,
            3 => Own::Place,
            _ => Own::None,
        }
    }
}

/// An entry of a list (`State::list_entry`): its word, whether its
/// memory's work is owed again at its next use, how long the work done
/// stands, and what the word is.
pub(super) struct Entry {
    pub(super) word: u32,
    pub(super) owed: bool,
    pub(super) lasts: Lasts,
    pub(super) own: Own,
}

/// Where a table's list is, for `State::built_mut`: in the root slot,
/// or the state's for a persistent table.
#[derive(Clone, Copy)]
pub(super) enum At {
    Slot(u8),
    Persistent(u32),
}

/// Where a stage's bind reads a table's list (`State::table_lists`): the
/// root parameter, the list's words (the table's, or the stage's own: the
/// table's with unsigned twins in place, or longer than the table), and
/// where they lie.
pub(super) struct Placed {
    pub(super) slot: u8,
    pub(super) source: Source,
    pub(super) len: usize,
    pub(super) chunk: usize,
    pub(super) offset: u64,
}

#[derive(Clone, Copy)]
pub(super) enum Source {
    Table(At),
    /// From this word of `Scratch::words` on.
    Own(usize),
}

/// The staged slots (`crate::descriptor::stage::numbered`) a draw state's
/// tables named in its host list, a bit each: named (the state's lists
/// named the slot since it was made live, `State::live`), and made
/// readable with nothing left to do at a later use in the list
/// ([`Steady`]). A slot named is the same view, of the same copy, while the
/// state stays live, so the bits are emptied when it is made live again (a
/// new serial); the made-readable bits also at another host list (a
/// reset, a cut). Within the list: the bits of a copy whose card buffer is
/// the layer's (`owned_read`, `owned_write`) stand, as the list holds the
/// copy; those of a buffer object's copy (`object_read`) are emptied when
/// a write lock on an object has opened since (`crate::event_bufobj::opened`,
/// looked at before a bind's first entry); those of the other buffer
/// views when the list's refreshes are emptied (a title copy,
/// `HostList::refresh_key`); the textures' when a texture of the list goes
/// from another use to one that writes it (`HostList::texture_writes`).
#[derive(Default)]
pub(super) struct Seen {
    /// The state's serial in the order of lists the bits stand under.
    pub(super) live: u64,
    pub(super) list: u64,
    pub(super) refresh: u64,
    pub(super) textures: u64,
    /// `crate::event_bufobj::opened` as last looked at.
    pub(super) opened: u64,
    pub(super) named: Bits,
    /// Buffer views ready for a read, for unordered access; texture views
    /// ready for a read.
    pub(super) read: Bits,
    pub(super) write: Bits,
    pub(super) texture: Bits,
    /// Buffer views of a copy whose card buffer is the layer's, held by the
    /// list: ready for a read, for any use (the fed heap's, whose shader
    /// writes stay in it).
    pub(super) owned_read: Bits,
    pub(super) owned_write: Bits,
    /// Buffer views of a buffer object's copy ready for a read.
    pub(super) object_read: Bits,
    /// How often the buffer views' bits (`read`, `write`), the texture
    /// views' (`texture`) and the buffer objects' (`object_read`) were
    /// emptied, each with `named` too: while one stands, every bit of its
    /// kind set since stays set ([`Counts`]).
    pub(super) buffers_emptied: u64,
    pub(super) textures_emptied: u64,
    pub(super) objects_emptied: u64,
}

impl Seen {
    pub(super) fn clear(&mut self) {
        (self.live, self.list, self.refresh, self.textures) = (0, 0, 0, 0);
        self.named.clear();
        self.empty_list_bits();
    }

    /// Every made-readable bit, at another host list or serial.
    fn empty_list_bits(&mut self) {
        self.read.clear();
        self.write.clear();
        self.texture.clear();
        self.owned_read.clear();
        self.owned_write.clear();
        self.object_read.clear();
        self.buffers_emptied += 1;
        self.textures_emptied += 1;
        self.objects_emptied += 1;
    }

    /// Before a bind of `list`'s tables, the state live with serial `live`.
    pub(super) fn begin(&mut self, list: &HostList, live: u64) {
        if self.live != live {
            self.clear();
            self.live = live;
        }
        let id = list.id();
        if self.list != id {
            self.list = id;
            self.empty_list_bits();
            self.refresh = refresh_epoch(list);
            self.textures = list.texture_writes();
        }
    }

    /// Whether slot `n`'s view was made readable for a use of `kind` in
    /// `list`, with nothing left to do now, and how long that stands;
    /// `texture`: it views a texture.
    pub(super) fn ready(&mut self, list: &HostList, n: usize, kind: ResourceType, texture: bool) -> Option<Lasts> {
        if texture {
            (kind == ResourceType::Srv && {
                self.textures_now(list);
                self.texture.test(n)
            })
            .then_some(Lasts::Counts)
        } else if kind == ResourceType::Uav {
            if self.owned_write.test(n) {
                return Some(Lasts::List);
            }
            self.refreshes_now(list);
            self.write.test(n).then_some(Lasts::Counts)
        } else {
            if self.owned_read.test(n) {
                return Some(Lasts::List);
            }
            if self.object_read.test(n) {
                return Some(Lasts::Opening);
            }
            self.refreshes_now(list);
            self.read.test(n).then_some(Lasts::Counts)
        }
    }

    /// Slot `n`'s view was made readable in `list`, `steady` so.
    pub(super) fn made_ready(&mut self, list: &HostList, n: usize, steady: Steady) {
        match steady {
            Steady::Held { writes } => {
                self.owned_read.set(n);
                if writes {
                    self.owned_write.set(n);
                }
            }
            Steady::Object => self.object_read.set(n),
            Steady::Read | Steady::Any => {
                self.refreshes_now(list);
                self.read.set(n);
                if matches!(steady, Steady::Any) {
                    // (A view of nothing is a texture view to `quick` too.)
                    self.textures_now(list);
                    self.write.set(n);
                    self.texture.set(n);
                }
            }
            Steady::Texture => {
                self.textures_now(list);
                self.texture.set(n);
            }
        }
    }

    pub(super) fn refreshes_now(&mut self, list: &HostList) {
        let epoch = refresh_epoch(list);
        if epoch != self.refresh {
            self.refresh = epoch;
            self.read.clear();
            self.write.clear();
            self.buffers_emptied += 1;
        }
    }

    pub(super) fn textures_now(&mut self, list: &HostList) {
        let writes = list.texture_writes();
        if writes != self.textures {
            self.textures = writes;
            self.texture.clear();
            self.textures_emptied += 1;
        }
    }

    /// Before a bind's first entry (and only then: an ask of a buffer
    /// object's copy at that bind saw every lock this count includes).
    pub(super) fn objects_now(&mut self) {
        let opened = crate::event_bufobj::opened();
        if opened != self.opened {
            self.opened = opened;
            self.object_read.clear();
            self.objects_emptied += 1;
        }
    }
}

/// How often what `list`'s refreshes stand on was emptied (the model's `refresh_key().1`; ours' refresh key has the
/// list's serial and resets before it, which [`Seen::begin`]'s list id stands for).
fn refresh_epoch(list: &HostList) -> u64 {
    list.refresh_key().2
}

/// A staged entry of a list, for the report's counts (diagnostics builds):
/// its slot answered by the kept views' table, by the slot its record
/// carried, by the fallback (the binding thread's views of per-frame
/// memory, the views of placed memory kept by address), made now; the
/// list's first sight of the slot, a later one.
#[derive(Clone, Copy)]
pub(super) enum Sight {
    Table,
    Carried,
    Fallback,
    Made,
    First,
    Repeat,
}

/// The sights counted ([`count_view`]), since the last line.
#[cfg(feature = "diagnostics")]
static SIGHTS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

#[cfg_attr(not(feature = "diagnostics"), allow(unused_variables))]
pub(super) fn count_view(sight: Sight) {
    #[cfg(feature = "diagnostics")]
    SIGHTS[sight as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The diagnostics line of the lists' staged entries per frame ([`Sight`]): ours, where the model counts them among
/// its draw's counts (`drawstat`), which ours has not.
#[cfg(feature = "diagnostics")]
pub(crate) fn line(frames: f64) {
    let n: [f64; 6] = std::array::from_fn(|i| SIGHTS[i].swap(0, std::sync::atomic::Ordering::Relaxed) as f64 / frames);
    tracing::debug!(
        "  staged entries of the lists per frame: {:.0} answered by the kept views' table, {:.0} by the slot their \
         record carried, {:.0} by the fallback, {:.0} made; {:.0} a list's first sight of the slot, {:.0} a later one",
        n[0], n[1], n[2], n[3], n[4], n[5]
    );
}

/// Bits by number, grown as set; emptied by the words set since.
#[derive(Default)]
pub(super) struct Bits {
    words: Vec<u64>,
    set: Vec<u32>,
}

impl Bits {
    pub(super) fn test(&self, n: usize) -> bool {
        self.words.get(n / 64).is_some_and(|w| w & 1 << (n % 64) != 0)
    }

    pub(super) fn set(&mut self, n: usize) {
        let at = n / 64;
        if at >= self.words.len() {
            self.words.resize(at + 1, 0);
        }
        if self.words[at] == 0 {
            self.set.push(at as u32);
        }
        self.words[at] |= 1 << (n % 64);
    }

    pub(super) fn clear(&mut self) {
        for at in self.set.drain(..) {
            self.words[at as usize] = 0;
        }
    }
}

/// Single dynamic slots a list takes at a time (`State::single`).
pub(super) const SINGLES_AT_ONCE: u32 = 16;

/// The most entries a table's list has: a selected entry past it (an index
/// from a root constant) is not written.
pub(super) const LIST_MOST: u32 = 1 << 14;

/// How many of the entries of `table`, a handle that lies in `heap`
/// ([`crate::descriptor::Heap::index`]), lie in the heap: the first so
/// many. Entry k, at `table` + 32·k, is at or past the heap's start as
/// `table` is, so it lies in the heap exactly when it is below the heap's
/// end ([`crate::descriptor::Heap::end`]): when k < ceil((end − table) / 32).
/// Found once for a table, so that no entry's test divides; past these, an
/// entry has no record (`State::list_entry` names the null slot).
pub(super) fn entries_in(heap: &crate::descriptor::Heap, table: u64) -> u32 {
    u32::try_from(heap.end().saturating_sub(table).div_ceil(32)).unwrap_or(u32::MAX)
}

/// The kind a list's entry is made readable as: its class in the table's
/// layout ([`Built::entries`]).
pub(super) fn entry_kind(entry: u32) -> ResourceType {
    match entry >> crate::tablefill::CLASS_SHIFT & 3 {
        crate::tablefill::SRV => ResourceType::Srv,
        crate::tablefill::UAV => ResourceType::Uav,
        _ => ResourceType::Cbv,
    }
}

/// A list's entry (its index and class) with what a walk found: what its
/// word is ([`Own`]), whether its work is owed again ([`OWED`]) and how long
/// the work done stands ([`Lasts`]).
pub(super) fn walked(entry: u32, found: &Entry) -> u32 {
    entry & !(3 << OWN_SHIFT | OWED | 3 << LASTS_SHIFT)
        | (found.own as u32) << OWN_SHIFT
        | if found.owed { OWED } else { 0 }
        | (found.lasts as u32) << LASTS_SHIFT
}

impl Built {
    /// Sets `owed` and `owing` by the entries that are [`OWED`].
    pub(super) fn owe(&mut self) {
        self.owing.clear();
        self.owing.resize(self.words.len().div_ceil(64), 0);
        self.owed = 0;
        for &e in &self.entries {
            if e & OWED != 0 {
                let k = (e & crate::tablefill::INDEX) as usize;
                self.owing[k / 64] |= 1 << (k % 64);
                self.owed += 1;
            }
        }
    }

    /// Whether the entry at slot `k` of the table is owed.
    pub(super) fn owes(&self, k: u32) -> bool {
        self.owing.get(k as usize / 64).is_some_and(|w| w & 1 << (k % 64) != 0)
    }
}

/// The host resource of a view made at a single slot of a list's own
/// (`State::held`).
pub(super) struct HeldResource(#[allow(dead_code)] windows::Win32::Graphics::Direct3D12::ID3D12Resource);
// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for HeldResource {}

impl super::State {
    /// Room for `n` words of lists in `list`'s scratch memory: the chunk
    /// they lie in (its buffer, as a number), their byte offset there and
    /// their CPU address. The chunk's raw view, what a stage reads its
    /// lists through (`t<SLOT_TABLES>`), is made at a single slot of the
    /// list's own when a list first lies in the chunk. None without scratch
    /// memory or a free slot. The model's; ours' buffer is counted where the
    /// model's is lent (`HostList::scratch_view`).
    pub(super) fn place(
        &mut self,
        list: &HostList,
        heap_key: usize,
        host: &crate::descriptor::host::HostHeap,
        n: usize,
    ) -> Option<(usize, u64, *mut u32)> {
        use windows::core::Interface;
        let Some((buffer, offset, _, to)) = list.scratch_view(n as u64 * 4) else {
            once!("draw: dropped, no scratch memory for a stage's table lists");
            return None;
        };
        let chunk = buffer.as_raw() as usize;
        if !self.list_views.contains_key(&(heap_key, chunk)) {
            let view = self.single(heap_key, host)?;
            // SAFETY: a live buffer.
            let width = unsafe { buffer.GetDesc() }.Width;
            host.raw_at(view, &buffer, 0, width);
            self.list_views.insert((heap_key, chunk), view);
        }
        Some((chunk, offset, to.cast()))
    }

    /// `words` written into `list`'s scratch memory ([`State::place`]):
    /// their chunk and byte offset.
    pub(super) fn put(
        &mut self,
        list: &HostList,
        heap_key: usize,
        host: &crate::descriptor::host::HostHeap,
        words: &[u32],
    ) -> Option<(usize, u64)> {
        let (chunk, offset, to) = self.place(list, heap_key, host, words.len())?;
        // SAFETY: room for these words of the list's scratch memory, which
        // nothing else writes.
        unsafe { std::ptr::copy_nonoverlapping(words.as_ptr(), to, words.len()) };
        Some((chunk, offset))
    }

    /// The slot of the list's own, in the view heap `heap_key`, that reads
    /// zeros as a raw view: what a table's null constant view is read
    /// through. Made at the list's first such entry, held with its other
    /// dynamic slots; kept in `list_views` under no chunk.
    pub(super) fn null_constants(&mut self, heap_key: usize, host: &crate::descriptor::host::HostHeap) -> Option<u32> {
        if let Some(&index) = self.list_views.get(&(heap_key, 0)) {
            return Some(index);
        }
        let index = self.single(heap_key, host)?;
        host.null_raw_at(index);
        self.list_views.insert((heap_key, 0), index);
        Some(index)
    }

    /// A single dynamic slot of the view heap `heap_key`
    /// for this list, taken [`SINGLES_AT_ONCE`] at a time and held with the
    /// list's other dynamic slots until its submission has run.
    pub(super) fn single(&mut self, heap_key: usize, host: &crate::descriptor::host::HostHeap) -> Option<u32> {
        if self.singles.0 != heap_key {
            self.singles = (heap_key, Vec::new());
        }
        if let Some(index) = self.singles.1.pop() {
            return Some(index);
        }
        let (first, n) = match host.dynamic(SINGLES_AT_ONCE) {
            Some(first) => (first, SINGLES_AT_ONCE),
            None => (host.dynamic(1)?, 1),
        };
        self.dynamic.push((heap_key, host.id(), first, n));
        self.singles.1.extend((first + 1..first + n).rev());
        Some(first)
    }
}

/// Where a draw reads the constants of a table's constant view
/// (`table_constants`).
pub(super) enum Constants {
    /// In the heap view (`HostHeap::heap_view`), at this offset in units of
    /// 16 bytes: the card reads the fed heap's bytes where they are.
    InHeap(u32),
    /// At this GPU address of a buffer of the host's: a raw view is made of
    /// them at a slot of the list's own (`HostHeap::constant_at`). Ours: the
    /// address, where the model gives the offset in the buffer.
    At(windows::Win32::Graphics::Direct3D12::ID3D12Resource, u64),
}

/// Where a table's constant view of `size` bytes at `address` reads its
/// constants for a draw of `list`, at the single slot `slot` of the list's
/// own in the title heap `heap_key` (what a fill of the list's upload memory
/// is told it is for, `HostList::constants`): in the heap view of `host`,
/// the title's graphics heap fed in the card's memory (the model's); else as
/// ours made a fresh table's constant view (`State::tables`): inside a
/// piece on 256 bytes of its buffer, read where it is; else the bytes the
/// piece's system copy has where no program was declared to write it, or
/// title memory's, filled into the list's upload memory when it is
/// submitted. None where nothing reads them (a piece a program writes off
/// 256 bytes, or no upload memory).
///
/// Not ported (ours keeps its own way of reading those constants, the
/// fill): the model's reads on the card of memory flights write
/// (`host::flights_write`), of memory the GPU owns and of pieces off 256
/// bytes (`HostList::card_constants_at`), and its `Memo` of the copies found
/// (ours finds the fed heap's copy with no lookup, `heapfeed::copy_holding`,
/// as the memo does first, and a piece's by `shadow::find` as ours did).
pub(super) fn table_constants(
    list: &HostList,
    host: &crate::descriptor::host::HostHeap,
    address: u64,
    size: u32,
    slot: (usize, u32),
) -> Option<Constants> {
    // Fed in the card's memory (`crate::heapfeed`): read where it is, at its
    // offset in the heap view. Its bytes are complete before the list is
    // closed (announced before, and the list's submission goes behind their
    // copies). The ask for its refresh moves no bytes: the submission reads
    // it as the list's read of that memory.
    if crate::heapfeed::holds(address, u64::from(size))
        && let Some(shadow) = crate::heapfeed::copy_holding(address, u64::from(size))
        && let Some(units) = host.heap_view(address, size)
    {
        shadow.refresh(list, address, u64::from(size), crate::askwhy::Ask::sizeless(crate::askwhy::Who::TableCbv));
        return Some(Constants::InHeap(units));
    }
    let mut src = address as *const u8;
    // A view inside a piece (`crate::pieces`): on 256 bytes of its buffer it reads the card's bytes where they are;
    // else, where no program was declared to write the piece, its system copy is read into the list's upload memory
    // (the piece's bytes are final while it lives); where one was, nothing reads it.
    if crate::pieces::holds(address, u64::from(size)) {
        if let Some(shadow) = crate::shadow::find(address, u64::from(size)) {
            let gpu = shadow.gpu(address);
            if gpu % 256 == 0 {
                list.keep_once(&shadow.buffer);
                return Some(Constants::At(shadow.buffer.clone(), gpu));
            }
        }
        src = crate::pieces::readable_unwritten(address, u64::from(size), crate::pieces::Reader::Constants)? as *const u8;
    }
    let (buffer, gpu) = list.constants(src, size as usize, slot)?;
    Some(Constants::At(buffer, gpu))
}

/// The word of the table entry at `handle` if its record carries bytes of
/// the fed heap (`crate::descriptor::stage::carried_bytes`): their place in
/// the heap view (`leonida_shader::emit::BYTES_IN_HEAP`), and the list's
/// read of them noted, as for a table's constants ([`table_constants`]):
/// they are complete before the list is closed, and its submission goes
/// behind their copies. No view is made and nothing is held; the word
/// stands while the list does. None for any other record, and for bytes the
/// heap view does not show on 16 bytes (or with no heap view): that entry
/// is a view like any other. The model's.
pub(super) fn bytes_word(list: &HostList, host: &crate::descriptor::host::HostHeap, handle: u64) -> Option<u32> {
    let r = crate::descriptor::staged_record(handle)?;
    let (at, len) = crate::descriptor::stage::carried_bytes(&r)?;
    let units = host.heap_view(at, len)?;
    let copy = crate::heapfeed::copy_holding(at, u64::from(len))?;
    copy.refresh(list, at, u64::from(len), crate::askwhy::Ask::sizeless(crate::askwhy::Who::TableSrv));
    Some(leonida_shader::emit::BYTES_IN_HEAP | units)
}

/// For the table at `table`, the entries among the shader's half places
/// there (`halves`, their dwords, `HostShader::half_views`) whose view has
/// an unsigned twin (ours: `crate::descriptor::host::half_view`, the model's
/// `halves::looked`, which also counts each by its format): (entry, view,
/// twin).
pub(super) fn half_twins(
    heap: &crate::descriptor::Heap,
    live: &crate::descriptor::stage::Live,
    table: u64,
    halves: &[u32],
) -> Vec<(u32, View, View)> {
    let mut twins = Vec::new();
    for &dword in halves {
        let k = dword / 8;
        let handle = table + u64::from(k) * 32;
        // (An entry past the heap's end has no record: the list names the null slot.)
        let view = if heap.index(handle).is_none() {
            None
        } else if let Some(r) = crate::descriptor::staged_record(handle)
            && let Some(taken) = crate::descriptor::stage::find(&r, live)
        {
            Some(taken.view().clone())
        } else {
            crate::descriptor::view(handle)
        };
        if let Some(twin) = view.as_ref().and_then(crate::descriptor::host::half_view)
            && let Some(view) = view
            && !twins.iter().any(|w: &(u32, View, View)| w.0 == k)
        {
            twins.push((k, view, twin));
        }
    }
    twins
}

impl super::State {
    /// The memory of a list's entry made readable for a stage that reads
    /// it, at a bind after the one that took its slot: `word` is the list's
    /// word for the record at `handle`, an entry its layout names as `kind`,
    /// and stands ([`Built`]). Whether nothing is owed at its next read, and
    /// for how long: the list's bits say its staged slot is ready
    /// ([`Seen`]), or `readable` gave a steady answer. The view is the one
    /// the record names, found with nothing taken or made: a staged view at
    /// the slot the record gives with one load (`stage::quick`), else the
    /// record's own view. `title`: as for [`State::list_entry`]. The model's.
    pub(super) fn read_entry(
        &mut self,
        list: &HostList,
        title: Option<u32>,
        word: u32,
        handle: u64,
        kind: ResourceType,
    ) -> Option<Lasts> {
        use crate::descriptor::stage;
        if title.is_none() {
            return Some(Lasts::List);
        }
        if let Some(r) = crate::descriptor::staged_record(handle)
            && let Some(q) = stage::quick(&r)
            && q.index == word
            && let Some(n) = stage::numbered(word)
        {
            if self.seen.named.test(n)
                && let Some(lasts) = self.seen.ready(list, n, kind, q.texture)
            {
                count_view(Sight::Repeat);
                return Some(lasts);
            }
            if let Some(taken) = stage::find(&r, &self.live)
                && taken.index() == word
            {
                return match readable_staged(list, kind, taken.view(), Some(&taken)) {
                    Some(steady) if self.seen.named.test(n) => {
                        self.seen.made_ready(list, n, steady);
                        Some(steady.lasts())
                    }
                    _ => None,
                };
            }
        }
        match crate::descriptor::view(handle) {
            Some(View::Constant(..)) | None => Some(Lasts::List),
            Some(view) => readable_staged(list, kind, &view, None).map(Steady::lasts),
        }
    }

    /// The word a table's list holds for the record at `handle`, an entry
    /// its layout names as `kind`: the host view slot of its staged view; a
    /// single slot of the list's own for a view not staged here; the null
    /// slot for no view. For a constant view, where its constants lie: their
    /// offset in the heap view, or a single slot of the list's own made a
    /// raw view of them ([`table_constants`]). `read`: the binding stage
    /// reads the entry, and the view's memory is made readable for `kind`.
    /// The entry says whether that work is owed at its next read by a
    /// stage: unless the list's bits say its staged slot is ready
    /// ([`Seen`]), or `readable` gave a steady answer for a view at a slot
    /// of the list's own; and how long the work done stands ([`Lasts`]). A
    /// constant view's place owes nothing while the list stands: its bytes
    /// were asked for when it was made. None if a single slot is needed and
    /// none is free. `title`: the index of the record's descriptor in its
    /// heap, none past the heap's end (the caller's [`entries_in`]).
    ///
    /// `kept`: at a walk again of a list, the entry's word as built when it
    /// is the list's own ([`Own`]): taken again where the record still asks
    /// for that kind of word, with its view's memory made readable again and
    /// nothing made.
    ///
    /// A staged slot the list named already whose view the list made
    /// readable with nothing left to do ([`Seen`]) is named with no more
    /// work: its record's slot is found with one load
    /// (`crate::descriptor::stage::quick`). Otherwise the view is taken
    /// (found, or made now; nothing is held for it, `State::live`) and
    /// made readable. The model's (its diagnostics counts but `Sight` are
    /// not made: ours has no `drawstat`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn list_entry(
        &mut self,
        list: &HostList,
        title: Option<u32>,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        staged_here: bool,
        handle: u64,
        kind: ResourceType,
        read: bool,
        kept: Option<(Own, u32)>,
    ) -> Option<Entry> {
        use crate::descriptor::stage::{self, Found, Got};
        // The word kept for the entry, if it was of this kind.
        let kept_as = |own: Own| kept.and_then(|(was, word)| (was == own).then_some(word));
        if title.is_none() {
            return Some(Entry { word: host.title_null(), owed: false, lasts: Lasts::List, own: Own::None });
        }
        let record = crate::descriptor::staged_record(handle);
        // Named by the list already, with nothing left to make readable (or
        // nothing to make readable now: the stage does not read it).
        if staged_here
            && let Some(r) = &record
            && let Some(q) = stage::quick(r)
            && let Some(n) = stage::numbered(q.index)
            && self.seen.named.test(n)
        {
            let ready = self.seen.ready(list, n, kind, q.texture);
            if ready.is_some() || !read {
                count_view(if q.carried { Sight::Carried } else { Sight::Table });
                count_view(Sight::Repeat);
                let lasts = ready.unwrap_or(Lasts::Counts);
                return Some(Entry { word: q.index, owed: ready.is_none(), lasts, own: Own::None });
            }
        }
        // What follows a view's slot: its memory made readable if the stage
        // reads the entry.
        let after = |view: &View, staged: Option<&stage::Taken>| {
            if read { readable_staged(list, kind, view, staged) } else { None }
        };
        let view = match record {
            Some(r) if staged_here => match stage::take(&r, &self.live) {
                Got::Staged(taken) => {
                    // What its making noted (a structured view read raw).
                    #[cfg(feature = "diagnostics")]
                    let why = taken.why();
                    #[cfg(not(feature = "diagnostics"))]
                    let why = 0;
                    let index = taken.index();
                    let n = stage::numbered(index);
                    count_view(match (taken.made, taken.found) {
                        (true, _) => Sight::Made,
                        (false, Found::Table) => Sight::Table,
                        (false, Found::Carried) => Sight::Carried,
                        (false, Found::Fallback) => Sight::Fallback,
                    });
                    match n {
                        Some(n) if self.seen.named.test(n) => count_view(Sight::Repeat),
                        _ => {
                            count_view(Sight::First);
                            if let Some(n) = n {
                                self.seen.named.set(n);
                            }
                        }
                    }
                    let texture = crate::descriptor::host::is_texture_view(taken.view());
                    // (A view whose making noted something is made
                    // readable at every use: the note is counted so.)
                    if !n.is_some_and(|n| self.seen.ready(list, n, kind, texture).is_some())
                        && let Some(steady) = after(taken.view(), Some(&taken))
                        && let Some(n) = n
                        && why == 0
                    {
                        self.seen.made_ready(list, n, steady);
                    }
                    // Owed at its next read unless the list's bits say the
                    // slot is ready for the kind.
                    let ready = n.and_then(|n| self.seen.ready(list, n, kind, texture));
                    let lasts = ready.unwrap_or(Lasts::Counts);
                    return Some(Entry { word: index, owed: ready.is_none(), lasts, own: Own::None });
                }
                Got::Direct(view) | Got::Other(view) => Some(view),
                Got::Refused(view) => {
                    let index = match kept_as(Own::Refused) {
                        Some(index) => index,
                        None => {
                            let index = self.single(heap_key, host)?;
                            host.make_null_for(index, &view);
                            index
                        }
                    };
                    let steady = after(&view, None);
                    return Some(Entry { word: index, owed: steady.is_none(), lasts: lasts_of(steady), own: Own::Refused });
                }
                Got::Gone => None,
            },
            _ => crate::descriptor::view(handle),
        };
        let constants = |word: u32| Some(Entry { word, owed: false, lasts: Lasts::List, own: Own::Place });
        // A constant view's place, kept: its bytes were asked for when it was
        // made.
        if matches!(view, Some(View::Constant(..)))
            && let Some(word) = kept_as(Own::Place)
        {
            return constants(word);
        }
        match view {
            // The null constant view (no address, or no bytes): the
            // console's view of no bytes reads zeros, so does the raw view
            // the shader reads it through. (A raw view of its scratch would
            // hold no fewer than four bytes, which no fill writes.)
            Some(View::Constant(address, size)) if address == 0 || size == 0 => {
                let index = self.null_constants(heap_key, host)?;
                constants(index)
            }
            // A constant view: where its constants lie, for the shader's
            // raw loads (`leonida_shader::emit::SLOT_TABLES`).
            Some(View::Constant(address, size)) => {
                // (The slot first: the fill of the list's upload memory is told the slot it is for.)
                let index = self.single(heap_key, host)?;
                match table_constants(list, host, address, size, (heap_key, index)) {
                    Some(Constants::InHeap(units)) => {
                        // (The single slot goes back unused to the list's.)
                        self.singles.1.push(index);
                        constants(leonida_shader::emit::CONSTANTS_IN_HEAP | units)
                    }
                    Some(Constants::At(buffer, gpu)) => {
                        host.constant_at(index, &buffer, gpu, size);
                        constants(index)
                    }
                    // Nothing reads them (a piece a program writes, off 256 bytes; no upload memory): ours reads zeros
                    // through a raw view of nothing (the model names the null slot, a view of another kind).
                    None => {
                        host.null_raw_at(index);
                        constants(index)
                    }
                }
            }
            Some(view) => {
                let index = match kept_as(Own::View) {
                    Some(index) => index,
                    None => {
                        let index = self.single(heap_key, host)?;
                        if let Some(resource) = host.make_held(index, &view) {
                            self.held.push(HeldResource(resource));
                        }
                        index
                    }
                };
                let steady = after(&view, None);
                Some(Entry { word: index, owed: steady.is_none(), lasts: lasts_of(steady), own: Own::View })
            }
            None => {
                once!("table entry: one its layout names holds no view, it is given the null slot");
                Some(Entry { word: host.title_null(), owed: false, lasts: Lasts::List, own: Own::None })
            }
        }
    }

    /// A list's entry for the view whose record is at `handle`, made in a
    /// single slot of the stage's own list, for a stage whose program takes
    /// as a slot alone an entry named by its bytes' place ([`bytes_word`],
    /// `slot_views`); the view's
    /// memory made readable as `kind`, the layout's class of the entry. The
    /// null slot where the record names no view; None if no single slot is
    /// free. The model's.
    pub(super) fn view_entry(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        handle: u64,
        kind: ResourceType,
    ) -> Option<u32> {
        let Some(view) = crate::descriptor::view(handle) else {
            return Some(host.title_null());
        };
        let index = self.single(heap_key, host)?;
        if let Some(resource) = host.make_held(index, &view) {
            self.held.push(HeldResource(resource));
        }
        readable_staged(list, kind, &view, None);
        crate::tablefill::add(crate::tablefill::N::ByteViews, 1);
        Some(index)
    }

    /// A list's entry for `view`, at a place the shader moves halves
    /// through, shown as `twin`, its unsigned twin (`crate::descriptor::host::half_view`): a
    /// single slot of the stage's own list; the view's memory made readable
    /// as `kind`, the layout's class of the entry. None if no single slot is
    /// free. The model's.
    pub(super) fn twin_entry(
        &mut self,
        list: &HostList,
        host: &crate::descriptor::host::HostHeap,
        heap_key: usize,
        view: &View,
        twin: &View,
        kind: ResourceType,
    ) -> Option<u32> {
        let index = self.single(heap_key, host)?;
        if let Some(resource) = host.make_held(index, twin) {
            self.held.push(HeldResource(resource));
        }
        readable_staged(list, kind, view, None);
        Some(index)
    }
}

/// What a later use of a buffer view needs, made readable as `kind` through a copy that is only held by a list
/// (`only_held`: its card buffer is the layer's), may be a buffer object's (`uploaded`) and keeps what shaders write
/// (`writes_stay`): the model's answer of `readable` for a buffer view's copy. Shaders' writes through a copy whose
/// writes do not stay are declared at every use.
fn buffer_steady(kind: ResourceType, only_held: bool, uploaded: bool, writes_stay: bool) -> Option<Steady> {
    let declared = kind == ResourceType::Uav && !writes_stay;
    if only_held {
        match (uploaded, declared) {
            (_, true) => None,
            (true, false) => Some(Steady::Object),
            (false, false) => Some(Steady::Held { writes: writes_stay }),
        }
    } else {
        (!declared).then_some(Steady::Read)
    }
}

/// Whether a later read of a texture view in the same list needs nothing until a texture of the list is written
/// ([`Steady::Texture`]): the texture has a host copy (`copy`), the view is no view the title placed (`placed`), no
/// alias's copy (`alias`: a draw between may write its source) and no view of a depth texture (`depth`: a draw between
/// may write it). The model's.
pub(super) fn texture_steady(copy: bool, placed: bool, alias: bool, depth: bool) -> bool {
    copy && !placed && !alias && !depth
}

/// `staged`: the staged view the list took for `view`. What its making
/// resolved is used in place of resolving the view again: a buffer view's
/// copy (`crate::descriptor::stage`'s `Answer`), and the view a placed one
/// stands for (`crate::descriptor::host::TextureUse::placed`: the texture
/// made for its memory or a cast). What is left here is the list's and the
/// command's, as ours' `readable` does it. Returns what a later use of the
/// view in the same list needs ([`Steady`]); none: all of this again.
///
/// The model's `readable`, with ours' work (`super::readable`'s, the same
/// calls, which ours' callers keep): ours asks a texture's host side at
/// each use (its cast, alias and host copy), where the model takes the side
/// its staged view kept (`TextureUse::side`).
pub(super) fn readable_staged(
    list: &HostList,
    kind: ResourceType,
    view: &View,
    staged: Option<&crate::descriptor::stage::Taken>,
) -> Option<Steady> {
    // Diagnostics: a registry texture read with its copy not drained yet, and a texture object of the title's
    // events bound with pages missing at its last fill (the model's, at the start of its `readable`).
    #[cfg(feature = "diagnostics")]
    crate::texevents::picked(view);
    #[cfg(feature = "diagnostics")]
    if let View::Shader(resource, _) = view
        && crate::descriptor::host::is_texture_view(view)
    {
        crate::texevents::drawn_object(*resource as crate::object::This);
    }
    // A view of nothing: nothing to make readable, now or later.
    if crate::descriptor::stage::of_nothing(view) {
        return Some(Steady::Any);
    }
    // A texture view's resolution, kept by its staged view.
    let kept = staged.and_then(crate::descriptor::stage::Taken::texture);
    let fresh_placed;
    let placed = match kept {
        Some(kept) => kept.placed.as_ref(),
        None => {
            fresh_placed = crate::descriptor::host::placed_texture(view);
            fresh_placed.as_ref()
        }
    };
    let view = placed.unwrap_or(view);
    // Buffer views read title memory: their range is copied at submission;
    // what shaders write through unordered access goes back to it after.
    let fresh;
    let copy = match staged.and_then(crate::descriptor::stage::Taken::answer) {
        Some((resolved, _stamp, _range)) => {
            resolved.0.used_again();
            Some(resolved)
        }
        // A view of a texture has no buffer copy.
        None if kept.is_some() => None,
        None => {
            fresh = crate::descriptor::host::buffer_copy(view);
            fresh.as_ref().map(|(copy, address, len)| (copy, *address, *len))
        }
    };
    let mut steady = None;
    if let Some((shadow, address, len)) = copy {
        super::buffer_readable(list, kind, shadow, address, len);
        steady = buffer_steady(kind, shadow.only_held(), shadow.uploaded(), shadow.writes_stay());
    }
    if super::texture_readable(list, kind, view, placed.is_some(), true).1 {
        steady = Some(Steady::Texture);
    }
    steady
}

#[cfg(test)]
#[path = "lists_tests.rs"]
mod tests;

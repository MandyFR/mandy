//! Small pictures that the title keeps writing in memory of its own, and has read right behind that (`docs/PC_RENDER.md`, "Work that is done only once").
//!
//! Such a one goes to the card like every other texture of the files' kind: one thread lays its rows out, another has the copying queue copy them, and the work that reads it
//! stands until it is there. Nearly all that logs name as waited for in vain is one of 128x72, written about twice a frame. So a list that reads such a one takes it along: in
//! front of what reads it, it copies the rows into a texture that no other list has. Nobody waits, and in what order the card gets the lists does not matter.
//!
//! The rows of a write are laid out once for all lists, by whoever is first: the thread that does so for every texture, or one that records. Nobody waits for another who is at
//! it, and nobody holds a lock while bytes are copied. (So two who come at the very same moment both do it; that is counted where one of them records.)
//!
//! What a list names itself finds the picture as one before it did, or a newer one. (What a program looks up by numbers of its material comes when it comes, as before.) Only where no texture is free it waits, as all did before, and may find an older one when its time is over.
//!
//! The textures lie in heaps of their own. In the files' heaps whoever wants a place may have to wait for a new heap, and a texture there may be moved while a list fills it.

use std::sync::atomic::Ordering::{Acquire, Release};

use super::super::files;
use super::*;

/// A picture that takes more of the title's memory is waited for as before: to lay its rows out would hold up whoever records. (The one of 128x72, with its levels, takes 54 KiB
/// in plain rows and 128 in tiles of 64.)
pub(in super::super) const LARGEST: u64 = 128 << 10;
/// Textures made at a time for a picture, and the most it has. (A list keeps its own for some frames.)
const TEXTURES: usize = 32;
const MOST: usize = 4 * TEXTURES;
/// Places for rows made at a time, and the most: for as many writes as there may be lists on their way with.
const ROWS: usize = 12;
const MOST_ROWS: usize = 4 * ROWS;
/// So many pictures have textures of this kind at a time. None of them goes to one that the title has written less often than so: on a loading screen there are many of those, and
/// they would leave no place for those it keeps writing.
const PICTURES: u64 = 16;
pub(in super::super) const KEEPS: u64 = 16;

/// For the log's regular lines ([`Card::small_line`]).
#[derive(Default)]
pub(super) struct Counts {
    /// Pictures that have such textures, and how many were made.
    pictures: AtomicU64,
    textures: AtomicU64,
    /// Lists that took one along, and writes nobody had to wait for because of that.
    taken: AtomicU64,
    spared: AtomicU64,
    /// Writes a thread that records laid out, microseconds that took, in all and at the most; how many of them another thread had laid out meanwhile.
    laid: AtomicU64,
    laying: AtomicU64,
    laying_most: AtomicU64,
    twice: AtomicU64,
    /// Times there was no texture free, or no place for rows, for a picture that is to have some.
    none: AtomicU64,
}

/// One such picture.
pub(in super::super) struct Small {
    card: Arc<Card>,
    address: u64,
    layout: Arc<Layout>,
    /// Like those the lists get, but never made: it knows how they look.
    like: Arc<Tex>,
    /// Bytes its rows need.
    room: u64,
    /// How often the title has written it.
    writes: AtomicU64,
    /// What lies in its memory now may be anything.
    left: AtomicBool,
    /// Somebody found no texture free, or no place for rows: the thread that lays out for all makes some, unless the card has refused.
    wanted: [AtomicBool; 2],
    refused: AtomicBool,
    /// The last write nobody had to wait for.
    spared: AtomicU64,
    stock: Mutex<Stock>,
}

#[derive(Default)]
struct Stock {
    /// (A list that has one holds it: one only this holds is free. So it is with the places for rows.)
    textures: Vec<Arc<Own>>,
    rows: Vec<Arc<Chunk>>,
    laid: Option<Laid>,
}

impl Stock {
    fn place(&self) -> Option<Arc<Chunk>> {
        self.rows.iter().find(|r| Arc::strong_count(r) == 1).cloned()
    }
}

/// The rows of a write, or of a later one.
#[derive(Clone)]
struct Laid {
    write: u64,
    rows: Arc<Upload>,
}

/// A texture for one list at a time. (Its heap goes behind it.)
struct Own {
    resource: ID3D12Resource,
    _heap: ID3D12Heap,
}

/// What a list takes along. It has the texture to itself as long as somebody keeps this.
#[derive(Clone)]
pub(in super::super) struct Taken {
    own: Arc<Own>,
    laid: Laid,
}

impl Taken {
    pub(in super::super) fn resource(&self) -> &ID3D12Resource {
        &self.own.resource
    }

    /// The write that is in it.
    pub(in super::super) fn write(&self) -> u64 {
        self.laid.write
    }

    /// The list fills the texture, and what comes behind this in it reads that. (No list on its way has it, so nothing is waited for before. It stays in COMMON, as all textures of
    /// this kind do: that is good for both.)
    pub(in super::super) fn copy(&self, list: &ID3D12GraphicsCommandList7) {
        let filled = [D3D12_TEXTURE_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_COPY,
            SyncAfter: D3D12_BARRIER_SYNC_ALL_SHADING,
            AccessBefore: D3D12_BARRIER_ACCESS_COPY_DEST,
            AccessAfter: D3D12_BARRIER_ACCESS_SHADER_RESOURCE,
            LayoutBefore: D3D12_BARRIER_LAYOUT_COMMON,
            LayoutAfter: D3D12_BARRIER_LAYOUT_COMMON,
            pResource: of_part(&self.own.resource, 0).pResource,
            Subresources: D3D12_BARRIER_SUBRESOURCE_RANGE { IndexOrFirstMipLevel: u32::MAX, ..Default::default() },
            Flags: D3D12_TEXTURE_BARRIER_FLAG_NONE,
        }];
        let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_TEXTURE, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: filled.as_ptr() } };
        let rows = &self.laid.rows;
        // SAFETY: an open list; whoever records keeps this, and with it the texture and the rows, until the card is through with the list. The barrier lives for the call.
        unsafe {
            for (part, at) in &rows.parts {
                list.CopyTextureRegion(&of_part(&self.own.resource, *part), 0, 0, 0, &of_rows(&rows.chunk.resource, *at), None);
            }
            list.Barrier(&[group]);
        }
    }
}

impl Small {
    /// For a picture of this layout at `address`. `None`: it is too large to be taken along.
    pub(in super::super) fn of(card: &Arc<Card>, key: &Key, layout: &Arc<Layout>, address: u64) -> Option<Arc<Small>> {
        if layout.size > LARGEST {
            return None;
        }
        let pieces = (0..layout.desc.mips).flat_map(|level| (0..tiles::slices(layout)).map(move |_| level));
        let room = pieces.fold(0, |at: u64, level| at.next_multiple_of(PLACEMENT) + Rows::of(layout, level, PITCH).bytes());
        Some(Arc::new(Small {
            card: card.clone(),
            address,
            layout: layout.clone(),
            like: Tex::new(card, key, layout, 0),
            room,
            writes: AtomicU64::new(0),
            left: AtomicBool::new(true),
            wanted: Default::default(),
            refused: AtomicBool::new(false),
            spared: AtomicU64::new(0),
            stock: Mutex::default(),
        }))
    }

    /// The title wrote it. (Said before anybody hears that something is on its way.)
    pub(in super::super) fn written(&self) {
        self.writes.fetch_add(1, Release);
        self.left.store(false, Release);
    }

    /// Whoever had the memory gave it up.
    pub(in super::super) fn is_left(&self) {
        self.left.store(true, Release);
    }

    pub(in super::super) fn writes(&self) -> u64 {
        self.writes.load(Acquire)
    }

    /// A view's words as the textures have them ([`Tex::view`]).
    pub(in super::super) fn view(&self, words: Option<&[u32; 10]>) -> Option<[u32; 10]> {
        self.like.view(words)
    }

    /// For a list that is about to read the picture: a texture of its own, with the rows of the last write or a later one. `None`: there is none free, or nothing to be had. Then the
    /// picture is waited for like any other.
    pub(in super::super) fn take(&self) -> Option<Taken> {
        if self.left.load(Acquire) {
            return None;
        }
        // (Before a byte is read: so what is read has this write in it, or a later one.)
        let write = self.writes();
        let (own, laid, place) = {
            let stock = lock(&self.stock);
            let own = stock.textures.iter().find(|t| Arc::strong_count(t) == 1).cloned();
            let laid = stock.laid.clone().filter(|l| l.write >= write);
            let place = if laid.is_none() { stock.place() } else { None };
            (own, laid, place)
        };
        let c = &self.card.small;
        let short = [own.is_none(), laid.is_none() && place.is_none()];
        let Some(own) = own.filter(|_| !short[1]) else {
            if write >= KEEPS {
                c.none.fetch_add(1, Relaxed);
                self.wanted.iter().zip(short).filter(|(_, short)| *short).for_each(|(wanted, _)| wanted.store(true, Release));
            }
            return None;
        };
        let laid = match laid {
            Some(laid) => laid,
            None => self.lay(write, place?)?,
        };
        c.taken.fetch_add(1, Relaxed);
        Some(Taken { own, laid })
    }

    /// Lays the picture out on the thread that records. (The title has written it, and does not write over it before the card is through with this list: on the console that reads it where
    /// it lies.)
    fn lay(&self, write: u64, place: Arc<Chunk>) -> Option<Laid> {
        let began = Instant::now();
        let rows = files::with_bytes(self.address, self.layout.size as usize, |bytes| {
            let read = Read { bytes: bytes?, offset: 0, image: &self.layout, shift: 0 };
            let (pieces, partly) = read.pieces((0, self.layout.desc.mips));
            let (rows, done) = self.card.lay_at(&self.like, &read, &pieces, place, 0);
            (!partly && done.len() == pieces.len()).then(|| Arc::new(rows))
        })?;
        let laid = Laid { write, rows };
        let another = self.has(laid.clone());
        let (c, took) = (&self.card.small, began.elapsed().as_micros() as u64);
        c.laid.fetch_add(1, Relaxed);
        c.twice.fetch_add(another.into(), Relaxed);
        c.laying.fetch_add(took, Relaxed);
        c.laying_most.fetch_max(took, Relaxed);
        Some(laid)
    }

    /// These rows are for everybody from now on, unless there are some of a later write. Whether there were any of this one.
    fn has(&self, laid: Laid) -> bool {
        let mut stock = lock(&self.stock);
        let there = stock.laid.as_ref().map_or(0, |l| l.write);
        if there <= laid.write {
            stock.laid = Some(laid.clone());
        }
        there == laid.write
    }

    /// A wait for this write fell away. (However many lists would have waited, it is counted once: the first would have waited for all.)
    pub(in super::super) fn spares_a_wait(&self, write: u64) {
        if self.spared.fetch_max(write, Relaxed) < write {
            self.card.small.spared.fetch_add(1, Relaxed);
        }
    }

    // ---- The thread that lays out for all.

    /// Where the rows of this write go so that lists can take them along. `None`: anywhere, for they have some already, or nobody takes the picture along.
    pub(in super::super) fn place_for(&self, write: u64) -> Option<Arc<Chunk>> {
        let stock = lock(&self.stock);
        if stock.laid.as_ref().is_some_and(|l| l.write >= write) { None } else { stock.place() }
    }

    /// All the rows of this write are there.
    pub(in super::super) fn are_laid(&self, write: u64, rows: &Upload) {
        self.has(Laid { write, rows: Arc::new(rows.clone()) });
    }

    /// Makes textures and places for rows, if somebody found none free. (That takes the driver a while: so not whoever records does it.)
    pub(in super::super) fn stock_up(&self) {
        let wanted = self.wanted.each_ref().map(|w| w.swap(false, Acquire));
        if wanted == [false; 2] || self.refused.load(Relaxed) {
            return;
        }
        let (had, places) = {
            let stock = lock(&self.stock);
            (stock.textures.len(), stock.rows.len())
        };
        let c = &self.card.small;
        // (Who has his place keeps it as long as the title has the picture.)
        if had == 0 && c.pictures.load(Relaxed) >= PICTURES {
            return;
        }
        let textures = if wanted[0] && had < MOST { self.card.own_textures(&self.like, TEXTURES) } else { Ok(Vec::new()) };
        let made = textures.and_then(|textures| {
            let count = if wanted[1] && places < MOST_ROWS { ROWS } else { 0 };
            let rows: Result<Vec<_>, String> = (0..count).map(|_| self.card.chunk(self.room, Kind::Copies)).collect();
            Ok((textures, rows?))
        });
        match made {
            Ok((textures, rows)) => {
                c.pictures.fetch_add((had == 0).into(), Relaxed);
                c.textures.fetch_add(textures.len() as u64, Relaxed);
                let mut stock = lock(&self.stock);
                stock.textures.extend(textures);
                stock.rows.extend(rows);
            }
            Err(why) => {
                self.refused.store(true, Relaxed);
                self.card.failed(&format!("textures for a small picture of the title's: {why}"));
            }
        }
    }
}

impl Drop for Small {
    fn drop(&mut self) {
        let textures = lock(&self.stock).textures.len() as u64;
        self.card.small.pictures.fetch_sub((textures > 0).into(), Relaxed);
        self.card.small.textures.fetch_sub(textures, Relaxed);
    }
}

impl Card {
    /// `count` textures like this one in a heap of their own.
    fn own_textures(&self, like: &Tex, count: usize) -> Result<Vec<Arc<Own>>, String> {
        let casts = (!like.casts.is_empty()).then_some(&like.casts[..]);
        // SAFETY: a plain query.
        let needs = unsafe { self.device.GetResourceAllocationInfo2(0, 1, &like.desc, None) };
        if needs.SizeInBytes == u64::MAX {
            return Err(format!("{:?}: no texture of a card's", like.desc));
        }
        let step = needs.SizeInBytes.next_multiple_of(needs.Alignment.max(1));
        let size = step * count as u64;
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: size,
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES | D3D12_HEAP_FLAG_CREATE_NOT_ZEROED,
            ..Default::default()
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: a plain creation.
        unsafe { self.device.CreateHeap(&desc, &mut heap) }.map_err(err("a heap for small pictures"))?;
        let heap = heap.ok_or("no heap for small pictures")?;
        self.left.fetch_sub(size as i64, Relaxed);
        ours::counted(Kind::Files, &heap, size);
        (0..count as u64)
            .map(|n| {
                let mut made: Option<ID3D12Resource> = None;
                // SAFETY: a stretch of the heap that nobody else has; the description and the list live for the call.
                unsafe { self.device.CreatePlacedResource2(&heap, n * step, &like.desc, D3D12_BARRIER_LAYOUT_COMMON, None, casts, &mut made) }.map_err(err("a small picture"))?;
                Ok(Arc::new(Own { resource: made.ok_or("no small picture")?, _heap: heap.clone() }))
            })
            .collect()
    }

    /// For the log's regular lines: whether it holds that lists take small pictures along.
    pub(in super::super) fn small_line(&self) -> String {
        let c = &self.small;
        let n = |v: &AtomicU64| v.load(Relaxed);
        let laid = n(&c.laid);
        format!(
            "; small pictures the title keeps writing ({} with {} textures): {} lists took one along, and {} waits fell away; a thread that records was the first to lay one out {laid} times ({:.0} us each, {} at the most, {} of them while another thread was at the same); {} times there was no texture free",
            n(&c.pictures),
            n(&c.textures),
            n(&c.taken),
            n(&c.spared),
            n(&c.laying) as f64 / laid.max(1) as f64,
            n(&c.laying_most),
            n(&c.twice),
            n(&c.none),
        )
    }
}

#[cfg(test)]
impl Small {
    /// How many textures there are, and how many of them no list has.
    pub(in super::super) fn has_textures(&self) -> (usize, usize) {
        let stock = lock(&self.stock);
        (stock.textures.len(), stock.textures.iter().filter(|t| Arc::strong_count(t) == 1).count())
    }
    /// And places for rows.
    pub(in super::super) fn has_places(&self) -> usize {
        lock(&self.stock).rows.len()
    }
}

#[cfg(test)]
impl Card {
    /// What [`Card::small_line`] counts: lists that took one along, waits that fell away, writes laid out by who records, times there was none free.
    pub(in super::super) fn small_counts(&self) -> [u64; 4] {
        let c = &self.small;
        [&c.taken, &c.spared, &c.laid, &c.none].map(|n| n.load(Relaxed))
    }
}

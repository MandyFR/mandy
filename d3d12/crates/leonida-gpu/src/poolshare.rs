// Portions copied from larp (https://github.com/gamingwithhomie/larp), commit 459db13, GPL-3.0-or-later, by its contributors; modified 2026-12-06 for Mandy.

//! The title's alias pool on the host: the host copies of its render targets share memory where the title has
//! them share physical pages. **Experimental, and it can corrupt the picture**: it runs only with
//! `LEONIDA_ALIAS_POOL=1` and `LEONIDA_ALIAS_SHARE=1` both set (`LEONIDA_ALIAS_POOL=1` alone shares nothing,
//! whatever the card's budget); otherwise nothing here runs.
//!
//! On this layer's own tables: the pool's pages are those the
//! runtime's views of the pool's sections show ([`pages_in`], `crate::inplace`), a member is a title texture
//! made at an address in the pool (`resource::hand_out_resource`, ended in `Resource::drop`), and the host copy
//! of one is made with `CreatePlacedResource` in a heap of this module's layout (`resource::host_texture_as`).
//!
//! The title's render targets lie in one pool whose address pages show few physical pages: resources whose
//! passes do not overlap are given the same pages. A host copy of memory of its own for each resource holds what
//! the addresses come to, not what the pages do (another port measured 1,072 MiB for 530 resources
//! against 387 MiB shared,
//! on 360 MiB of pages). Two members overlap in a heap only if the title has them share a physical page: the
//! title takes a resource into use from the undefined state and puts every resource that shares a page with it
//! back there, which is what D3D12 asks of resources that share memory; two it does not have share get no such
//! discipline between them, however far apart their passes are, so they never overlap here.
//!
//! **The assumption, and what Mandy sees of it.** Sharing is right only if the title puts a resource back to the
//! undefined state when it is done with it and takes the next one that shares its pages into use from undefined
//! with a clear or a discard. The title says that in its enhanced barriers, which Mandy does not translate
//! (`list::barrier_groups` only waits for shader writes); it sees the legacy transitions (`list::barrier`). So the
//! point is not observed. What Mandy does instead is [`Activations`]: a shared copy is taken into use at the start of
//! a submission's prelude, and only if a copy that overlaps it in its heap was taken into use in a later
//! submission than its own last one does it get an aliasing barrier and, when it is a render target or a depth
//! texture, a discard (D3D12 leaves its contents and its DCC/HTILE metadata undefined until one, which showed as
//! multicoloured noise and green streaks). A copy nothing overlapped since is left alone: the aliasing barrier
//! of the earlier version, before each of its transitions and at each submission, made undefined a target the
//! title had just drawn or read again from one submission to the next. A picture that shows a target holding
//! another's pixels is this assumption failing. Hence the switch: experimental, off, never chosen by the card.
//!
//! **Not done here**: the host copies of buffers (another port placed them too; here a buffer's copy stays
//! its own, and
//! `buffers_not_shared` says it), and no member whose host copy is made castable, with levels held back, tiled or
//! with a twin: those are made as before.
//!
//! **Layout.** Made at the first host copy asked for after the members were made, once for what is there: each
//! member's size and alignment from the device, the pages under it, members packed largest first at the lowest
//! offset where everything they overlap shares a page with them, and a heap of what that comes to (one heap on
//! a device of resource heap tier 2, otherwise one for render targets and depth and one for the others). A
//! member made after the layout, or whose host description is not the one laid out, gets memory of its own as
//! before (counted). When the last member ends the layout is dropped, so the title's next set is laid out anew.
//!
//! **Lifetimes.** A placed copy holds its heap (private data: the host takes a reference of its own and releases
//! it when it destroys the resource), and the layout holds one too until it is dropped. A heap therefore goes
//! with the last resource placed in it, and a resource goes where every host copy goes: let go through
//! `crate::host::retire_resource` once every submission that may use it has finished. Nothing here frees memory
//! a copy or the card may still read. The aliasing barrier a shared copy needs at its first use in a submission
//! is recorded with the prelude (`HostList::prepare_prelude`).
//!
//! **Lock order**: [`STATE`] is taken under a texture's own lock (`resource::hosted`); under it only the views'
//! table of `crate::inplace` is read, without waiting for it, and the device is called. No caller holds
//! [`STATE`] while calling out of this module.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS, D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES,
    D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAGS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_FLAGS, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_HEAP_TIER_2, ID3D12Heap, ID3D12Resource,
};

/// `LEONIDA_ALIAS_POOL=1`: the alias pool enlarged (`leonida-loader`), its views left uncommitted (`leonida-hle`),
/// its host copies shared (here).
pub const ALIAS_POOL_ENV: &str = "LEONIDA_ALIAS_POOL";
/// EXPERIMENTAL, can corrupt the image: `LEONIDA_ALIAS_SHARE=1` (with `LEONIDA_ALIAS_POOL=1`) makes the host copies of the
/// alias pool's render targets share memory where the title shares pages. Off by default, and never chosen by the card.
const SHARE_ENV: &str = "LEONIDA_ALIAS_SHARE";
/// The budget under which sharing was worth it for another port (it switched it on by it; here only a tester does): as a Series S, with a host copy each, the layer
/// held 9.4 to 9.7 GB on the card (that port's measurement). The system's budget is under the card's size: a card of 10 GB has about 9.
#[allow(dead_code)]
const SHARE_UNDER: u64 = 10 << 30;
/// The title's page.
const PAGE: usize = 64 << 10;

/// Whether the switch is on (read once).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os(ALIAS_POOL_ENV).is_some_and(|v| v != "0"))
}

/// Whether the copies share memory: [`SHARE_ENV`] is `1` (nothing but that sets it: no automatic choice by the
/// card's budget any more, [`SHARE_UNDER`] is what a tester aims at) and the switch is on. Read once.
pub(crate) fn share() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    enabled() && *ON.get_or_init(|| std::env::var(SHARE_ENV).is_ok_and(|v| v.trim() == "1"))
}

/// The handles of the sections that are the pool's (`leonida-hle`, at its allocation).
static SECTIONS: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

/// The runtime made the alias pool's section `handle`.
pub fn alias_pool_section(handle: usize) {
    SECTIONS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(handle);
}

/// The section `handle` is gone (its number may be given out again).
pub(crate) fn section_gone(handle: usize) {
    if let Some(s) = SECTIONS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        s.remove(&handle);
    }
}

fn is_pool(handle: usize) -> bool {
    SECTIONS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.contains(&handle))
}

/// The key a host description is told apart by.
pub(crate) type Key = (i32, u64, u32, u16, u16, i32, u32, u32, i32);

pub(crate) fn key(d: &D3D12_RESOURCE_DESC) -> Key {
    (d.Dimension.0, d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0, d.SampleDesc.Count, d.SampleDesc.Quality, d.Flags.0)
}

/// A title texture at an address of the pool.
struct Member {
    object: usize,
    /// The end of its title memory.
    end: usize,
    desc: D3D12_RESOURCE_DESC,
}

/// A member's place in a layout.
struct Place {
    heap: usize,
    offset: u64,
    /// Its size in the heap.
    size: u64,
    key: Key,
    /// The physical pages under the member when the layout was made: the title may map its pool again, and the
    /// overlaps were chosen from these.
    pages: Vec<(usize, u64)>,
}

/// A layout, over heaps of type `H` (`ID3D12Heap`; a counted token in the tests).
struct Layout<H> {
    heaps: Vec<H>,
    places: HashMap<usize, Place>,
}

struct State<H> {
    /// By address.
    members: BTreeMap<usize, Member>,
    layout: Option<Layout<H>>,
}

impl<H> Default for State<H> {
    fn default() -> Self {
        State { members: BTreeMap::new(), layout: None }
    }
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for State<ID3D12Heap> {}

static STATE: Mutex<Option<State<ID3D12Heap>>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State<ID3D12Heap>>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// Since the start.
const LAID_OUT: usize = 0;
const PLACED: usize = 1;
/// Asked for at an address the layout does not have (made after it) / of another description than laid out.
const LATE: usize = 2;
const UNLIKE: usize = 3;
/// The pages could not be asked without waiting; a heap was refused; a placement was refused.
const BUSY: usize = 4;
const NO_HEAP: usize = 5;
const REFUSED: usize = 6;
/// Asked for at an address whose pages are not those it was laid out over (or could not be read): own memory.
const REMAPPED: usize = 7;
const COUNTS: usize = 8;
static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
/// Of the layout made last: members, bytes with memory of their own each, heap bytes.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// The title made `object`, whose host description is `desc`, at `[address, end)`.
pub(crate) fn member(object: usize, address: usize, end: usize, desc: D3D12_RESOURCE_DESC) {
    if !enabled() {
        return;
    }
    state().get_or_insert_with(State::default).members.insert(address, Member { object, end, desc });
}

/// `object` at `address` ended.
pub(crate) fn gone(object: usize, address: usize) {
    if !enabled() {
        return;
    }
    let mut g = state();
    let Some(s) = g.as_mut() else { return };
    if s.members.get(&address).is_some_and(|m| m.object == object) {
        s.members.remove(&address);
        if s.members.is_empty() {
            // The title's next set is laid out anew; heaps stay with what is placed in them.
            s.layout = None;
        }
    }
}

/// Where the host copy of the texture at `address`, of host description `desc`, is placed. `None`: it is made
/// with memory of its own.
pub(crate) fn texture(address: usize, desc: &D3D12_RESOURCE_DESC) -> Option<(ID3D12Heap, u64, u64)> {
    if !share() {
        return None;
    }
    let mut g = state();
    let s = g.as_mut()?;
    if s.layout.is_none() {
        match lay_out(&s.members) {
            Ok(layout) => s.layout = Some(layout),
            Err(Why::Busy) => {
                COUNT[BUSY].fetch_add(1, Relaxed);
                return None;
            }
            Err(Why::NoHeap) => {
                COUNT[NO_HEAP].fetch_add(1, Relaxed);
                return None;
            }
            Err(Why::Nothing) => return None,
        }
    }
    let layout = s.layout.as_ref()?;
    let Some(place) = layout.places.get(&address) else {
        COUNT[LATE].fetch_add(1, Relaxed);
        return None;
    };
    if place.key != key(desc) {
        COUNT[UNLIKE].fetch_add(1, Relaxed);
        return None;
    }
    // The pages the views show now, against those the overlaps were chosen from.
    let now = s.members.get(&address).and_then(|m| pages_in(address, m.end));
    if !pages_unchanged(&place.pages, now.as_deref()) {
        COUNT[REMAPPED].fetch_add(1, Relaxed);
        return None;
    }
    COUNT[PLACED].fetch_add(1, Relaxed);
    let found = Some((layout.heaps[place.heap].clone(), place.offset, place.size));
    drop(g);
    said();
    found
}

/// Whether the pages a member lies on are still `laid` (`now`: what the views show now; `None`: they could not be
/// asked without waiting, which is not known to be the same).
fn pages_unchanged(laid: &[(usize, u64)], now: Option<&[(usize, u64)]>) -> bool {
    now == Some(laid)
}

/// The addresses of the members whose title memory overlaps `[at, at + len)`.
fn overlapping(members: &BTreeMap<usize, Member>, at: usize, len: usize) -> Vec<usize> {
    let end = at.saturating_add(len);
    // One that starts at or below `at` and ends above it, then those that start inside.
    let first = members.range(..=at).next_back().filter(|(_, m)| m.end > at).map(|(&a, _)| a);
    first.into_iter().chain(members.range(at.saturating_add(1)..end).map(|(&a, _)| a)).collect()
}

/// The title mapped `[at, at + len)` again: the members there lose their place in the layout (the next copy of
/// one is made with memory of its own) and the host copies already placed for them are taken from their
/// textures, to be made again at the next use (those a list or a slot holds go on being read by it). Called
/// by `watch::title_memory_changed`, with none of this module's or the views' locks held.
pub(crate) fn remapped(at: usize, len: usize) {
    if !share() {
        return;
    }
    let objects = {
        let mut g = state();
        let Some(s) = g.as_mut() else { return };
        let Some(layout) = s.layout.as_mut() else { return };
        let mut objects = Vec::new();
        for address in overlapping(&s.members, at, len) {
            if layout.places.remove(&address).is_some() {
                COUNT[REMAPPED].fetch_add(1, Relaxed);
                objects.push(s.members[&address].object);
            }
        }
        objects
    };
    if !objects.is_empty() {
        crate::resource::let_go_shared(&objects);
    }
}

/// A placement the host refused: the caller made the copy on its own.
pub(crate) fn refused() {
    COUNT[REFUSED].fetch_add(1, Relaxed);
}

/// {8E0B2F64-6C1D-4E57-9A33-51D0C7A4E2B9}: the private data that makes a resource hold its heap.
const KEY: windows::core::GUID = windows::core::GUID::from_u128(0x8e0b2f64_6c1d_4e57_9a33_51d0c7a4e2b9);

/// `resource`, placed in `heap`, holds it until the host destroys it. `false` where it cannot be made to: the
/// caller lets the resource go and makes the copy on its own.
pub(crate) fn hold(resource: &ID3D12Resource, heap: &ID3D12Heap) -> bool {
    // SAFETY: a plain call on a live object; the host takes a reference of its own to the heap.
    match unsafe { resource.SetPrivateDataInterface(&KEY, heap) } {
        Ok(()) => true,
        Err(e) => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| tracing::warn!(error = %e, "alias pool: a placed host copy could not be made to hold its heap: made on its own"));
            false
        }
    }
}

/// Whether `resource` was placed in a shared heap ([`hold`]).
pub(crate) fn is_shared(resource: &ID3D12Resource) -> bool {
    let mut size = 0u32;
    // SAFETY: a size query on a live object; no data is asked for.
    unsafe { resource.GetPrivateData(&KEY, &mut size, None) }.is_ok() && size > 0
}

/// The aliasing barrier a shared copy needs when it is taken into use after one it overlaps ([`Activations`]).
pub(crate) fn aliasing_barrier(texture: &ID3D12Resource) -> windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER {
    aliasing_between(None, texture)
}

/// The interface pointer of `resource` (`None`: null) as a barrier holds it, borrowed: the barrier never releases
/// it. (Not `transmute_copy(&resource)` of the `Option<&T>`: that copies the address of the reference, which is no
/// interface pointer; the interface is the pointer inside `*resource`.)
fn borrowed<T>(resource: Option<&T>) -> std::mem::ManuallyDrop<Option<T>> {
    // SAFETY: an interface type is one pointer, `Option` of it null when none: the copy of `*resource` is the
    // pointer it holds, and `ManuallyDrop` never gives its reference back.
    resource.map_or(std::mem::ManuallyDrop::new(None), |r| unsafe { std::mem::transmute_copy(r) })
}

/// An aliasing barrier from `before` (`None`: any resource) to `texture`.
pub(crate) fn aliasing_between(
    before: Option<&ID3D12Resource>,
    texture: &ID3D12Resource,
) -> windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_BARRIER {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_ALIASING_BARRIER, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_FLAG_NONE,
        D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
    };
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_ALIASING,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Aliasing: std::mem::ManuallyDrop::new(D3D12_RESOURCE_ALIASING_BARRIER {
                pResourceBefore: borrowed(before),
                // SAFETY: as above.
                pResourceAfter: unsafe { std::mem::transmute_copy(texture) },
            }),
        },
    }
}

/// Where a placed host copy lies in its heap, and when it was last taken into use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    heap: usize,
    from: u64,
    to: u64,
    /// The submission it was last taken into use in (0: never).
    used: u64,
}

/// The placed host copies of the alias pool, by resource, and which of them were taken into use after which
/// (generic over the key so that the logic is tested without a device).
#[derive(Default)]
struct Activations<K: std::hash::Hash + Eq + Copy> {
    spans: HashMap<K, Span>,
    /// The submissions counted so far.
    seq: u64,
}

impl<K: std::hash::Hash + Eq + Copy> Activations<K> {
    /// `key` is gone.
    fn remove(&mut self, key: &K) {
        self.spans.remove(key);
    }

    fn place(&mut self, key: K, heap: usize, from: u64, size: u64) {
        self.spans.insert(key, Span { heap, from, to: from + size, used: 0 });
    }

    /// Which of `others` (indexes) overlap `key`'s memory: the copies a list used before `key`, and which it
    /// needs an aliasing barrier from (and a discard after, if it is a target). Never `key` itself.
    fn sharing_with(&self, key: &K, others: &[K]) -> Vec<usize> {
        let Some(me) = self.spans.get(key) else { return Vec::new() };
        others
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                *o != key && self.spans.get(o).is_some_and(|s| s.heap == me.heap && s.from < me.to && me.from < s.to)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// One submission takes `keys` into use. For each, whether it was never used, or memory it shares was used by
    /// an overlapping copy in a submission after its own last: its contents are then undefined and it needs an
    /// aliasing barrier and a discard. A copy that overlaps another of the same submission needs none (the
    /// prelude cannot tell their uses apart, and a discard first in it would destroy the other's data).
    fn take(&mut self, keys: &[K]) -> Vec<bool> {
        self.seq += 1;
        let now = self.seq;
        let needs: Vec<bool> = keys
            .iter()
            .map(|k| {
                let Some(me) = self.spans.get(k).copied() else { return false };
                let meets = |other: &K, s: &Span| other != k && s.heap == me.heap && s.from < me.to && me.from < s.to;
                // One that overlaps a copy of this same submission is left alone: its barrier and discard would
                // come first in the prelude, before the other's reads, and destroy what that one holds.
                if keys.iter().any(|o| self.spans.get(o).is_some_and(|s| meets(o, s))) {
                    return false;
                }
                // Never used: undefined, and D3D12 wants a render target or depth texture placed in a heap
                // cleared, discarded or copied over before any use. Else: a copy over it was used since.
                me.used == 0 || self.spans.iter().any(|(other, s)| meets(other, s) && s.used > me.used)
            })
            .collect();
        for k in keys {
            if let Some(s) = self.spans.get_mut(k) {
                s.used = now;
            }
        }
        needs
    }
}

static ACTIVATIONS: Mutex<Option<Activations<usize>>> = Mutex::new(None);

/// `resource` was placed in `heap` at `offset` for `size` bytes ([`hold`] succeeded).
pub(crate) fn placed(resource: &ID3D12Resource, heap: &ID3D12Heap, offset: u64, size: u64) {
    use windows::core::Interface;
    let heap = heap.as_raw() as usize;
    ACTIVATIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(Activations::default)
        .place(resource.as_raw() as usize, heap, offset, size);
}

/// The shared host copy `resource` is destroyed.
pub(crate) fn released(resource: &ID3D12Resource) {
    use windows::core::Interface;
    if let Some(a) = ACTIVATIONS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        a.remove(&(resource.as_raw() as usize));
    }
}

/// Which of `others` (indexes) share memory with `texture`: see [`Activations::sharing_with`].
pub(crate) fn sharing(texture: &ID3D12Resource, others: &[&ID3D12Resource]) -> Vec<usize> {
    use windows::core::Interface;
    let keys: Vec<usize> = others.iter().map(|t| t.as_raw() as usize).collect();
    ACTIVATIONS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or_else(Vec::new, |a| a.sharing_with(&(texture.as_raw() as usize), &keys))
}

/// A submission takes `textures` (shared host copies) into use: which of them need an aliasing barrier and, for a
/// render target or a depth texture, a discard before anything else touches them ([`Activations::take`]).
pub(crate) fn take_into_use(textures: &[&ID3D12Resource]) -> Vec<bool> {
    use windows::core::Interface;
    let keys: Vec<usize> = textures.iter().map(|t| t.as_raw() as usize).collect();
    ACTIVATIONS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Activations::default).take(&keys)
}

/// The state a discard of `texture` is recorded in, `None` for a texture that is neither a render target nor a
/// depth texture (a discard is only asked of those: the aliasing barrier is all the others need).
pub(crate) fn discard_state(flags: D3D12_RESOURCE_FLAGS) -> Option<u32> {
    const RENDER_TARGET: u32 = 0x4;
    const DEPTH_WRITE: u32 = 0x10;
    if flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL != D3D12_RESOURCE_FLAGS(0) {
        Some(DEPTH_WRITE)
    } else if flags & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET != D3D12_RESOURCE_FLAGS(0) {
        Some(RENDER_TARGET)
    } else {
        None
    }
}

enum Why {
    Busy,
    NoHeap,
    Nothing,
}

/// What the packing needs of a member.
pub(crate) struct Item {
    pub size: u64,
    pub alignment: u64,
    /// Which heap it goes in.
    pub heap: usize,
}

/// The offsets of `items` in `heaps` heaps and each heap's top: largest first, each at the lowest offset (0, or
/// the end of one placed) where everything placed that it would overlap shares a page with it
/// (`shares[i][j]`). Members that share no page never overlap.
pub(crate) fn pack(items: &[Item], shares: &[Vec<bool>], heaps: usize) -> (Vec<u64>, Vec<u64>) {
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(items[i].size), i));
    let mut placed: Vec<Vec<(u64, u64, usize)>> = vec![Vec::new(); heaps];
    let mut ends: Vec<Vec<u64>> = vec![vec![0]; heaps];
    let mut offsets = vec![0u64; items.len()];
    for &i in &order {
        let one = &items[i];
        let there = &mut placed[one.heap];
        let alignment = one.alignment.max(1);
        let at = ends[one.heap]
            .iter()
            .map(|&end| end.next_multiple_of(alignment))
            .find(|&at| there.iter().all(|&(from, to, j)| to <= at || from >= at + one.size || shares[i][j]))
            // (Past every end: always free.)
            .unwrap_or_else(|| there.iter().map(|p| p.1).max().unwrap_or(0).next_multiple_of(alignment));
        offsets[i] = at;
        there.push((at, at + one.size, i));
        let end = at + one.size;
        if let Err(spot) = ends[one.heap].binary_search(&end) {
            ends[one.heap].insert(spot, end);
        }
    }
    let tops = placed.iter().map(|there| there.iter().map(|p| p.1).max().unwrap_or(0)).collect();
    (offsets, tops)
}

/// `shares[i][j]`: members `i` and `j` have a physical page in common (`pages[i]`: the pages under member `i`).
pub(crate) fn shares_of<P: std::hash::Hash + Eq + Copy>(pages: &[Vec<P>]) -> Vec<Vec<bool>> {
    let mut by_page: HashMap<P, Vec<usize>> = HashMap::new();
    for (i, ps) in pages.iter().enumerate() {
        for &p in ps {
            by_page.entry(p).or_default().push(i);
        }
    }
    let mut shares = vec![vec![false; pages.len()]; pages.len()];
    for there in by_page.values() {
        for &i in there {
            for &j in there {
                shares[i][j] = i != j;
            }
        }
    }
    shares
}

/// The physical pages `(section, offset)` that the views of the pool show under `[at, end)`, in address order.
/// `None` if the table of views is being changed (asked without waiting).
pub(crate) fn pages_in(at: usize, end: usize) -> Option<Vec<(usize, u64)>> {
    crate::inplace::pages_under(at & !(PAGE - 1), end, is_pool)
}

fn kind(desc: &D3D12_RESOURCE_DESC) -> usize {
    usize::from((desc.Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)).0 == 0)
}

/// The layout of the members there are (module comment).
fn lay_out(members: &BTreeMap<usize, Member>) -> Result<Layout<ID3D12Heap>, Why> {
    let host = crate::host::host().ok_or(Why::NoHeap)?;
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a plain query into a structure of the size given.
    let one_heap = unsafe {
        host.device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            (&raw mut options).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    }
    .is_ok()
        && options.ResourceHeapTier.0 >= D3D12_RESOURCE_HEAP_TIER_2.0;
    let mut addresses = Vec::new();
    let mut items = Vec::new();
    let mut pages = Vec::new();
    for (&address, m) in members {
        // One the title gave no pages has no memory of the pool's; one made castable is made as before.
        let under = pages_in(address, m.end).ok_or(Why::Busy)?;
        if under.is_empty() || crate::texture::want_r9g9b9e5_cast(&m.desc) {
            continue;
        }
        // SAFETY: a plain query on a live device.
        let info = unsafe { host.device.GetResourceAllocationInfo(0, &[m.desc]) };
        if info.SizeInBytes == u64::MAX || info.Alignment == 0 {
            continue;
        }
        addresses.push(address);
        items.push(Item { size: info.SizeInBytes, alignment: info.Alignment.max(PAGE as u64), heap: if one_heap { 0 } else { kind(&m.desc) } });
        pages.push(under);
    }
    if items.is_empty() {
        return Err(Why::Nothing);
    }
    let heaps_n = if one_heap { 1 } else { 2 };
    let (offsets, tops) = pack(&items, &shares_of(&pages), heaps_n);
    let flags: [D3D12_HEAP_FLAGS; 2] = if one_heap {
        [D3D12_HEAP_FLAG_NONE; 2]
    } else {
        [D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES, D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES]
    };
    let mut heaps: Vec<ID3D12Heap> = Vec::new();
    let mut held = 0u64;
    for (n, &top) in tops.iter().enumerate() {
        let alignment = items.iter().filter(|i| i.heap == n).map(|i| i.alignment).max().unwrap_or(PAGE as u64);
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: top.max(PAGE as u64).next_multiple_of(alignment),
            Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
            Alignment: alignment,
            Flags: flags[n] | crate::host::not_resident(),
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain creation.
        let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
        let Some(heap) = made.as_ref().ok().and(heap) else {
            tracing::warn!(error = ?made.err(), bytes = desc.SizeInBytes, "alias pool: no heap for its host copies: each gets memory of its own");
            return Err(Why::NoHeap);
        };
        if let Err(e) = crate::host::resident(&host.device, &heap) {
            tracing::warn!(error = %e, bytes = desc.SizeInBytes, "alias pool: its heap is not resident: each host copy gets memory of its own");
            return Err(Why::NoHeap);
        }
        crate::host::name(&heap, || format!("the alias pool's host copies, heap {n}"));
        held += desc.SizeInBytes;
        heaps.push(heap);
    }
    let own: u64 = items.iter().map(|o| o.size).sum();
    COUNT[LAID_OUT].fetch_add(1, Relaxed);
    LAST[0].store(items.len() as u64, Relaxed);
    LAST[1].store(own, Relaxed);
    LAST[2].store(held, Relaxed);
    tracing::info!(
        members = items.len(),
        title_objects = members.len(),
        own_mb = own >> 20,
        shared_mb = held >> 20,
        heaps = heaps.len(),
        "alias pool: host copies laid out in shared heaps (own_mb: with memory of their own each; shared_mb: what they take now)"
    );
    let places = addresses
        .iter()
        .enumerate()
        .map(|(i, &a)| (a, Place { heap: items[i].heap, offset: offsets[i], size: items[i].size, key: key(&members[&a].desc), pages: pages[i].clone() }))
        .collect();
    Ok(Layout { heaps, places })
}

/// The journal line, at most every 10 s, from a placement.
fn said() {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static AT: AtomicU64 = AtomicU64::new(0);
    let ms = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
    let before = AT.load(Relaxed);
    if ms.saturating_sub(before) < 10_000 || AT.compare_exchange(before, ms, Relaxed, Relaxed).is_err() {
        return;
    }
    if let Some(line) = line() {
        tracing::info!("{line}");
    }
}

/// The journal line's figures: layouts made, textures placed in a heap, made on their own (late, unlike,
/// refused), layouts put off (busy) or given up (no heap); the last layout's members, bytes with memory of their
/// own each and heap bytes.
pub(crate) fn line() -> Option<String> {
    if !enabled() {
        return None;
    }
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].load(Relaxed));
    Some(format!(
        "alias pool host copies (shared: {}): layouts {}, placed {}, own memory: late {} unlike {} refused {} remapped {}, busy {} no heap {}; \
         last layout {} members, {} MiB each own, {} MiB shared; buffers_not_shared",
        u8::from(share()),
        c[LAID_OUT],
        c[PLACED],
        c[LATE],
        c[UNLIKE],
        c[REFUSED],
        c[REMAPPED],
        c[BUSY],
        c[NO_HEAP],
        LAST[0].load(Relaxed),
        LAST[1].load(Relaxed) >> 20,
        LAST[2].load(Relaxed) >> 20,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn item(size: u64) -> Item {
        Item { size, alignment: PAGE as u64, heap: 0 }
    }

    #[test]
    fn members_that_share_no_page_never_overlap() {
        let items = [item(0x20000), item(0x10000), item(0x10000)];
        let shares = shares_of::<u64>(&[vec![1, 2], vec![3], vec![4]]);
        let (offsets, tops) = pack(&items, &shares, 1);
        let spans: Vec<(u64, u64)> = offsets.iter().zip(&items).map(|(&o, i)| (o, o + i.size)).collect();
        for a in 0..3 {
            for b in a + 1..3 {
                assert!(spans[a].1 <= spans[b].0 || spans[b].1 <= spans[a].0, "{spans:?}");
            }
        }
        assert_eq!(tops[0], 0x40000);
    }

    #[test]
    fn members_that_share_a_page_overlap() {
        // 0 and 1 share a page, 2 shares with neither: the second smaller one goes over the first.
        let items = [item(0x40000), item(0x20000), item(0x20000)];
        let shares = shares_of::<u64>(&[vec![1, 2], vec![2, 9], vec![7]]);
        let (offsets, tops) = pack(&items, &shares, 1);
        assert_eq!(offsets[0], 0);
        assert_eq!(offsets[1], 0, "shares a page with the largest: placed over it");
        assert!(offsets[2] >= 0x40000, "shares nothing: after it, {offsets:?}");
        assert_eq!(tops[0], 0x60000);
    }

    #[test]
    fn heaps_of_different_kinds_do_not_meet() {
        let items = [item(0x10000), Item { heap: 1, ..item(0x10000) }];
        let (offsets, tops) = pack(&items, &shares_of::<u64>(&[vec![1], vec![1]]), 2);
        assert_eq!((offsets[0], offsets[1]), (0, 0));
        assert_eq!(tops, vec![0x10000, 0x10000]);
    }

    #[test]
    fn alignment_is_kept() {
        let items = [Item { size: 0x10001, alignment: 0x10000, heap: 0 }, Item { size: 0x1000, alignment: 0x10000, heap: 0 }];
        let (offsets, _) = pack(&items, &shares_of::<u64>(&[vec![1], vec![2]]), 1);
        assert!(offsets.iter().all(|o| o % 0x10000 == 0));
    }

    #[test]
    fn no_pages_in_common_with_oneself() {
        let s = shares_of::<u64>(&[vec![5, 5]]);
        assert!(!s[0][0]);
    }

    #[test]
    fn a_heap_goes_with_the_last_holder() {
        // The layout and each placed resource hold the heap: it is released only when the last lets go, so a copy
        // the card still reads is never left without its memory by a layout being dropped.
        let heap = Arc::new(());
        let mut layout = Layout { heaps: vec![heap.clone()], places: HashMap::new() };
        let a = heap.clone();
        let b = heap.clone();
        drop(heap);
        assert_eq!(Arc::strong_count(&layout.heaps[0]), 3);
        layout.heaps.clear();
        assert_eq!(Arc::strong_count(&a), 2);
        drop(a);
        assert_eq!(Arc::strong_count(&b), 1);
    }

    #[test]
    fn a_member_whose_pages_changed_is_given_memory_of_its_own() {
        let laid = [(1usize, 0u64), (1, 0x10000)];
        assert!(pages_unchanged(&laid, Some(&laid)));
        assert!(!pages_unchanged(&laid, Some(&[(1, 0), (2, 0x10000)])));
        assert!(!pages_unchanged(&laid, Some(&[(1, 0)])));
        assert!(!pages_unchanged(&laid, None), "not known to be the same");
    }

    #[test]
    fn a_remapping_names_the_members_it_overlaps() {
        let member = |end| Member { object: 0, end, desc: D3D12_RESOURCE_DESC::default() };
        let mut members = BTreeMap::new();
        members.insert(0x10_0000, member(0x12_0000));
        members.insert(0x14_0000, member(0x15_0000));
        members.insert(0x20_0000, member(0x21_0000));
        // Inside the first one's span, from its middle.
        assert_eq!(overlapping(&members, 0x11_0000, 0x1_0000), vec![0x10_0000]);
        // Over the end of the first and the start of the second.
        assert_eq!(overlapping(&members, 0x11_0000, 0x4_0000), vec![0x10_0000, 0x14_0000]);
        // Between them, or right at an end: none.
        assert!(overlapping(&members, 0x12_0000, 0x2_0000).is_empty());
        assert!(overlapping(&members, 0x30_0000, 0x1_0000).is_empty());
    }

    #[test]
    fn a_remapping_does_nothing_when_nothing_is_shared() {
        // (Not shared in a test run: no lock taken, nothing evicted.)
        remapped(0x10_0000, 0x1_0000);
        assert!(state().is_none());
    }

    #[test]
    fn nothing_runs_when_the_switch_is_off() {
        // Not set in a test run: no member is kept, no layout asked for.
        assert!(!enabled());
        member(1, 0x10_0000, 0x11_0000, D3D12_RESOURCE_DESC::default());
        gone(1, 0x10_0000);
        assert!(state().is_none());
        assert!(texture(0x10_0000, &D3D12_RESOURCE_DESC::default()).is_none());
        assert!(line().is_none());
    }

    #[test]
    fn the_pool_is_the_sections_it_was_told() {
        alias_pool_section(0x7001);
        assert!(is_pool(0x7001) && !is_pool(0x7002));
        section_gone(0x7001);
        assert!(!is_pool(0x7001));
    }

    #[test]
    fn a_copy_nothing_overlapped_is_left_alone() {
        let mut a = Activations::<u32>::default();
        a.place(1, 7, 0, 100);
        a.place(2, 7, 100, 100);
        assert_eq!(a.take(&[1]), vec![true], "never used: initialised first");
        assert_eq!(a.take(&[2]), vec![true]);
        assert_eq!(a.take(&[1, 2]), vec![false, false], "disjoint in the heap, or in another one");
    }

    #[test]
    fn a_copy_over_one_used_since_is_discarded_and_only_once() {
        let mut a = Activations::<u32>::default();
        a.place(1, 7, 0, 100);
        a.place(2, 7, 50, 100);
        a.place(3, 8, 0, 100);
        assert_eq!(a.take(&[1]), vec![true], "never used");
        assert_eq!(a.take(&[2]), vec![true], "1 used it, 2 never did");
        assert_eq!(a.take(&[2]), vec![false], "used again with nothing in between: contents kept");
        assert_eq!(a.take(&[1]), vec![true], "2 used it since");
        assert_eq!(a.take(&[1, 3]), vec![false, true], "3 never used, 1 alone since");
    }

    #[test]
    fn copies_of_one_submission_do_not_count_against_each_other() {
        let mut a = Activations::<u32>::default();
        a.place(1, 7, 0, 100);
        a.place(2, 7, 0, 100);
        assert_eq!(a.take(&[1, 2]), vec![false, false], "overlapping, first use together: neither touched");
        assert_eq!(a.take(&[1]), vec![false], "2 was used in the same submission as 1's last");
        assert_eq!(a.take(&[2]), vec![true]);
    }

    #[test]
    fn a_history_read_with_an_overlapping_copy_is_not_destroyed() {
        let mut a = Activations::<u32>::default();
        a.place(1, 7, 0, 100);
        a.place(2, 7, 50, 100);
        assert_eq!(a.take(&[1]), vec![true]);
        assert_eq!(a.take(&[1, 2]), vec![false, false], "no barrier or discard ahead of 1's reads");
    }

    #[test]
    fn a_destroyed_copy_no_longer_counts() {
        let mut a = Activations::<u32>::default();
        a.place(1, 7, 0, 100);
        a.place(2, 7, 0, 100);
        a.take(&[1]);
        a.take(&[2]);
        a.remove(&2);
        assert_eq!(a.take(&[1]), vec![false]);
        assert_eq!(a.spans.len(), 1);
    }

    #[test]
    fn only_render_targets_and_depth_textures_are_discarded() {
        assert_eq!(discard_state(D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET), Some(0x4));
        assert_eq!(discard_state(D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL), Some(0x10));
        assert_eq!(discard_state(D3D12_RESOURCE_FLAGS(0)), None);
    }

    /// What a list does at each use of a copy, as `HostList::transition` does: only its first use asks which
    /// copies it used before overlap this one.
    fn use_in_list(a: &Activations<u32>, used: &mut Vec<u32>, key: u32) -> Vec<u32> {
        if used.contains(&key) {
            return Vec::new();
        }
        let before: Vec<u32> = a.sharing_with(&key, used).into_iter().map(|i| used[i]).collect();
        used.push(key);
        before
    }

    #[test]
    fn overlapping_copies_of_one_list_get_a_barrier_from_the_earlier() {
        let mut a = Activations::<u32>::default();
        a.place(1, 7, 0, 0x20000);
        a.place(2, 7, 0x10000, 0x20000);
        let mut used = Vec::new();
        assert!(use_in_list(&a, &mut used, 1).is_empty(), "the first has nothing before it");
        assert_eq!(use_in_list(&a, &mut used, 2), vec![1], "barrier from 1 to 2 (and a discard of 2)");
    }

    #[test]
    fn a_copy_alone_or_used_again_gets_nothing() {
        let mut a = Activations::<u32>::default();
        a.place(1, 7, 0, 0x20000);
        a.place(2, 7, 0x10000, 0x20000);
        a.place(3, 7, 0x40000, 0x10000);
        let mut used = Vec::new();
        assert!(use_in_list(&a, &mut used, 1).is_empty());
        assert!(use_in_list(&a, &mut used, 1).is_empty(), "A then A: nothing");
        assert!(use_in_list(&a, &mut used, 3).is_empty(), "overlaps none of the list");
        let mut other_heap = Activations::<u32>::default();
        other_heap.place(1, 7, 0, 0x20000);
        other_heap.place(2, 8, 0, 0x20000);
        assert!(other_heap.sharing_with(&2, &[1]).is_empty(), "another heap shares nothing");
    }

    #[test]
    fn a_borrowed_barrier_resource_is_the_interface_pointer_not_the_address_of_the_reference() {
        // A stand-in for an interface: one non-null pointer, as `ID3D12Resource` is.
        #[repr(transparent)]
        struct Fake(std::ptr::NonNull<u8>);
        let mut object = 0u8;
        let fake = Fake(std::ptr::NonNull::from(&mut object));
        let raw = |f: &Fake| f.0.as_ptr() as usize;
        let held = borrowed(Some(&fake));
        // SAFETY: the same one-pointer layout.
        let held: usize = unsafe { std::mem::transmute_copy(&held) };
        assert_eq!(held, raw(&fake));
        assert_ne!(held, std::ptr::from_ref(&fake) as usize);
        let none = borrowed::<Fake>(None);
        // SAFETY: as above.
        assert_eq!(unsafe { std::mem::transmute_copy::<_, usize>(&none) }, 0);
    }
}

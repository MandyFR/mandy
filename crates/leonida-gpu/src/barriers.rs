//! The title's barrier groups and the layer's own waits on host lists.
//!
//! The title records its orderings as barrier groups only (`BarrierX`,
//! `crate::list` `barrier_groups`): PC `D3D12_BARRIER_GROUP`s of buffer and
//! texture barriers, the values PC sync, access and layout constants.
//! Each call goes to the host as one `Barrier` call: its buffer
//! entries as global barriers, one per entry with its four values
//! unchanged (those that order nothing on the host, SyncBefore or
//! SyncAfter NONE, are dropped), and its texture entries as texture
//! barriers on the host textures ([`Read::texture`]). A buffer barrier's
//! resource has no host counterpart: a title buffer's bytes are served by
//! whichever host buffer holds their address (its host copy,
//! `crate::shadow`; the graphics heap's one buffer, `crate::heapfeed`; a
//! piece's buffer, `crate::pieces`), so no one host
//! resource stands for it. The layer's own waits become global barriers
//! that name what follows them ([`Wait`]).
//!
//! # Textures
//!
//! A title texture's host texture is in the layout the title's records
//! state, subresource by subresource, at every point of the order in which
//! the lists are submitted. The title makes that true by itself: it creates
//! the texture with its initial layout (the host texture is made in it,
//! `crate::resource` `hosted`, at its first use or at the first barrier
//! that names it, so that none is recorded without it), records a barrier
//! wherever a use needs another layout, and states a list's first use of a
//! texture in a list of its own that it submits ahead.
//! The layer changes no title texture's
//! layout for a use that mirrors a title command (a draw's targets, a
//! table's views, a copy, a clear, a resolve): the title recorded the
//! layout each needs. A host texture named by enhanced barriers is named by
//! no legacy `ResourceBarrier` (the specification allows the two on one
//! texture only through the common state): a legacy transition of the
//! title's is recorded as the texture barrier it stands for
//! ([`title_transition`]), its other legacy barriers of a texture name no
//! resource (`crate::list` `host_barrier`). The layer's own textures (a
//! depth texture's twins, an object at a loaded handle,
//! `crate::resource::HostTexture::rest`) keep legacy states, and an entry
//! of the title's that names one is not passed.
//!
//! An entry is translated by itself, so the layout before one entry is the
//! layout after the entry before it without the layer keeping any
//! ([`side`]):
//! - SHADER_RESOURCE becomes GENERIC_READ, and an access SHADER_RESOURCE
//!   in a read layout also has COPY_SOURCE, its sync COPY: a texture the
//!   title's shaders read is one the layer's copies read too (frame
//!   generation's copies of the upscaler's inputs, a cast view's copy),
//!   with no barrier of the layer's. A list cannot bracket such a read: it
//!   does not know the layout a texture has at its start.
//! - Layout 31, the back buffer handed to the display (state 22), becomes
//!   the common layout with any access: the layer reads the frame from it
//!   there (`crate::host` `present`).
//! - UNORDERED_ACCESS on a depth texture becomes the common layout with
//!   any access. The host gives a depth texture no unordered access: the
//!   shaders write its colour twin (`crate::resource::Twin`), and the
//!   common layout holds the reads and writes of the copies between the
//!   two, which stand at these entries: behind one that enters the layout
//!   the depth texture is copied to the twin, ahead of one that leaves it
//!   the twin to the depth texture ([`Read::twins`]). The entry's sync
//!   and access are also passed as a global barrier, which orders the
//!   twin's writes and reads: the texture barrier does not name the twin.
//! - Everything else, the subresource range and the flags, is the title's.
//!
//! What the layer records of its own on a title texture outside these: at
//! a submission, ahead of or behind its lists (uploads, the copy back of
//! written textures, the capture, the present), bracketed from and to the
//! layout each subresource has there ([`bracket`]), which each list's
//! entries are applied to when the list is submitted
//! (`crate::host::HostList::layouts_submitted`).
//!
//! An indirect record is ordered before its fetch by the title's barriers
//! alone, passed through, wherever they stand on the one host queue, and by
//! its waits for memory values, which need no barrier: the write a queue
//! waits for ends its `ExecuteCommandLists` call
//! (`crate::host::Host::send_groups`), the waiter's list is sent after it,
//! and D3D12 finishes and flushes a call's work at its completion
//! (DirectX-Specs `D3D12EnhancedBarriers.md`). The layer orders only what it
//! writes itself, the clamp's scratch ([`Wait::ClampAfter`]).
//!
//! # Narrower waits
//!
//! With `LEONIDA_DEEP_BARRIERS` (from another port, docs/credits.md; off
//! unless asked for) the card waits less at the title's barriers:
//! - calls with no command between them are one `Barrier` call
//!   ([`Recorder::owe`]), where one orders all that the calls in turn do;
//! - a texture barrier from a read to the same read (stages, accesses and
//!   layout alike) is left out, and one out of a target's layout waits for
//!   the target's stage alone ([`refine`]);
//! - an entry of a depth texture with a twin waits for any access only where
//!   shaders may use the twin ([`twin_used`]);
//! - the waits around a buffer copy on the card, and the one behind a legacy
//!   barrier that names a buffer, leave out the stages that use no buffer
//!   ([`BUFFERS_BEFORE_COPY`], [`BUFFERS_AFTER_COPY`], [`BUFFERS`]).
//!
//! With diagnostics each call and each wait of the layer's own is a line of
//! the frame dump's ops file, and the diagnostics report counts them.

use windows::Win32::Graphics::Direct3D12::{
    D3D12_BARRIER_GROUP, D3D12_BARRIER_GROUP_0, D3D12_BARRIER_TYPE_GLOBAL, D3D12_BARRIER_TYPE_TEXTURE,
    D3D12_GLOBAL_BARRIER, D3D12_TEXTURE_BARRIER, ID3D12GraphicsCommandList, ID3D12GraphicsCommandList7, ID3D12Resource,
};
use windows::core::Interface;

use crate::host::HostList;

pub(crate) mod duetwins;
pub(crate) mod exposure;
mod recorder;
pub(crate) mod twins;
mod shared;
mod zeros;
pub(crate) use zeros::{pictures, typeless};
pub(crate) use recorder::{ComputePass, Recorder, Stamped, weight};
#[cfg(test)]
pub(crate) use recorder::deferred_tests::MockList;
use recorder::plain;

// D3D12_BARRIER_SYNC bits.
pub(crate) const SYNC_NONE: u32 = 0;
pub(crate) const SYNC_ALL: u32 = 0x1;
const SYNC_DRAW: u32 = 0x2;
const SYNC_INDEX_INPUT: u32 = 0x4;
const SYNC_VERTEX_SHADING: u32 = 0x8;
const SYNC_PIXEL_SHADING: u32 = 0x10;
const SYNC_DEPTH_STENCIL: u32 = 0x20;
const SYNC_RENDER_TARGET: u32 = 0x40;
const SYNC_COMPUTE_SHADING: u32 = 0x80;
const SYNC_RAYTRACING: u32 = 0x100;
pub(crate) const SYNC_COPY: u32 = 0x200;
pub(crate) const SYNC_EXECUTE_INDIRECT: u32 = 0x800;
pub(crate) const SYNC_ALL_SHADING: u32 = 0x1000;
const SYNC_NON_PIXEL_SHADING: u32 = 0x2000;
/// EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO: what writes how
/// large the compacted copy of a structure gets. The specification does not
/// say whether BUILD holds it where a build is asked for its size.
const SYNC_EMIT_RTAS_SIZES: u32 = 0x4000;
const SYNC_CLEAR_UNORDERED_ACCESS_VIEW: u32 = 0x8000;
const SYNC_BUILD_RTAS: u32 = 0x80_0000;
const SYNC_COPY_RTAS: u32 = 0x100_0000;
/// The stages of work on ray-tracing structures, which the specification's
/// table of what ALL stands for does not have ([`stages`]).
const SYNC_RTAS: u32 = SYNC_BUILD_RTAS | SYNC_COPY_RTAS | SYNC_EMIT_RTAS_SIZES;
const SYNC_SPLIT: u32 = 0x8000_0000;
/// The syncs D3D12 allows with CONSTANT_BUFFER access (DirectX-Specs
/// `D3D12EnhancedBarriers.md`, "Access Bits Barrier Sync Compatibility"):
/// ALL, DRAW, VERTEX_SHADING, PIXEL_SHADING, COMPUTE_SHADING, ALL_SHADING;
/// and NON_PIXEL_SHADING, which supersedes VERTEX_SHADING and
/// COMPUTE_SHADING ("Aggregate Synchronization Scopes"). Not RAYTRACING,
/// which the table does not list with CONSTANT_BUFFER. (Hardening: the
/// title's barriers name neither NON_PIXEL_SHADING nor DRAW at all, they
/// are not in [`SYNC_IMAGE`], and [`Read::take`] makes an entry that names
/// one [`FULL`], which orders every access, before [`Read::widen`].)
const SYNC_SHADING: u32 = 0x1 | 0x2 | 0x8 | 0x10 | 0x80 | 0x1000 | 0x2000;
// D3D12_BARRIER_ACCESS bits.
pub(crate) const ACCESS_COMMON: u32 = 0;
pub(crate) const ACCESS_UNORDERED_ACCESS: u32 = 0x10;
const ACCESS_VERTEX_BUFFER: u32 = 0x1;
const ACCESS_CONSTANT_BUFFER: u32 = 0x2;
const ACCESS_INDEX_BUFFER: u32 = 0x4;
const ACCESS_RENDER_TARGET: u32 = 0x8;
const ACCESS_DEPTH_STENCIL_WRITE: u32 = 0x20;
const ACCESS_DEPTH_STENCIL_READ: u32 = 0x40;
pub(crate) const ACCESS_SHADER_RESOURCE: u32 = 0x80;
pub(crate) const ACCESS_INDIRECT_ARGUMENT: u32 = 0x200;
pub(crate) const ACCESS_COPY_DEST: u32 = 0x400;
pub(crate) const ACCESS_COPY_SOURCE: u32 = 0x800;
const ACCESS_RESOLVE_SOURCE: u32 = 0x2000;
const ACCESS_RTAS_READ: u32 = 0x4000;
const ACCESS_RTAS_WRITE: u32 = 0x8000;
const ACCESS_SHADING_RATE_SOURCE: u32 = 0x1_0000;
const ACCESS_NO_ACCESS: u32 = 0x8000_0000;
// D3D12_BARRIER_LAYOUT values; 31 is the console's for a back buffer handed
// to the display.
pub(crate) const LAYOUT_UNDEFINED: u32 = u32::MAX;
pub(crate) const LAYOUT_COMMON: u32 = 0;
const LAYOUT_GENERIC_READ: u32 = 1;
const LAYOUT_RENDER_TARGET: u32 = 2;
pub(crate) const LAYOUT_UNORDERED_ACCESS: u32 = 3;
const LAYOUT_DEPTH_STENCIL_WRITE: u32 = 4;
const LAYOUT_DEPTH_STENCIL_READ: u32 = 5;
const LAYOUT_SHADER_RESOURCE: u32 = 6;
pub(crate) const LAYOUT_COPY_SOURCE: u32 = 7;
pub(crate) const LAYOUT_COPY_DEST: u32 = 8;
const LAYOUT_RESOLVE_SOURCE: u32 = 9;
const LAYOUT_RESOLVE_DEST: u32 = 10;
const LAYOUT_SHADING_RATE_SOURCE: u32 = 11;
const LAYOUT_DIRECT_GENERIC_READ: u32 = 19;
const LAYOUT_DISPLAYED: u32 = 31;

/// The sync bits the title's sync mapping gives (`gctx_state_code_to_barrier_sync`
/// 0x144E3A780; the title's global barrier ORs pending ones): ALL,
/// INDEX_INPUT, VERTEX_SHADING, PIXEL_SHADING, DEPTH_STENCIL, RENDER_TARGET,
/// COMPUTE_SHADING, COPY, RESOLVE, EXECUTE_INDIRECT, ALL_SHADING.
const SYNC_IMAGE: u32 = 0x1 | 0x4 | 0x8 | 0x10 | 0x20 | 0x40 | 0x80 | 0x200 | 0x400 | 0x800 | 0x1000;
/// The access bits its access mapping gives (`gctx_state_code_to_barrier_access`
/// 0x144E3A820); NO_ACCESS only alone.
const ACCESS_IMAGE: u32 =
    0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x40 | 0x80 | 0x200 | 0x400 | 0x800 | 0x1000 | 0x2000 | 0x10000;

/// The accesses each texture layout allows, for the layouts no other
/// contains (the specification's "Layout Access Compatibility", a direct
/// queue's): COMMON (SHADER_RESOURCE, COPY_DEST, COPY_SOURCE,
/// UNORDERED_ACCESS), GENERIC_READ (SHADER_RESOURCE, COPY_SOURCE,
/// DEPTH_STENCIL_READ, RESOLVE_SOURCE, SHADING_RATE_SOURCE), RENDER_TARGET,
/// DEPTH_STENCIL_WRITE (with DEPTH_STENCIL_READ), RESOLVE_DEST. The other
/// access bits are a buffer's, which has no layout.
const LAYOUTS: [u32; 5] = [0x80 | 0x400 | 0x800 | 0x10, 0x80 | 0x800 | 0x40 | 0x2000 | 0x10000, 0x8, 0x20 | 0x40, 0x1000];

/// The most groups a title call has (its batch holds 256), and records of
/// one kind (1,024).
const MOST_GROUPS: u32 = 256;
const MOST_RECORDS: u32 = 1024;

const GROUP_TEXTURE: u32 = 1;
const GROUP_BUFFER: u32 = 2;

/// `D3D12_BARRIER_GROUP` as the title builds it.
#[repr(C)]
struct Group {
    kind: u32,
    count: u32,
    records: *const u8,
}

/// `D3D12_BUFFER_BARRIER`.
#[repr(C)]
struct BufferRecord {
    sync: [u32; 2],
    access: [u32; 2],
    resource: usize,
    offset: u64,
    size: u64,
}

/// `D3D12_TEXTURE_BARRIER`, with its `D3D12_BARRIER_SUBRESOURCE_RANGE`
/// (first mip, mips, first slice, slices, first plane, planes).
#[repr(C)]
struct TextureRecord {
    sync: [u32; 2],
    access: [u32; 2],
    layout: [u32; 2],
    resource: usize,
    sub: [u32; 6],
    flags: u32,
    _pad: u32,
}
/// A texture barrier's first mip level when it names every subresource.
const ALL_SUBRESOURCES: u32 = u32::MAX;
const _: () = assert!(size_of::<Group>() == 16);
const _: () = assert!(size_of::<BufferRecord>() == 40);
const _: () = assert!(size_of::<TextureRecord>() == 64);
const _: () = assert!(size_of::<Global>() == size_of::<D3D12_GLOBAL_BARRIER>());
const _: () = assert!(size_of::<Texture>() == size_of::<D3D12_TEXTURE_BARRIER>());
const _: () = assert!(size_of::<Texture>() == size_of::<TextureRecord>());

/// A texture barrier on a host texture (`D3D12_TEXTURE_BARRIER`'s layout):
/// sync, access and layout before and after, the texture (borrowed: whoever
/// records the barrier holds it), the subresource range (an index with no
/// mip count, all of them for `u32::MAX`; or first mip, mips, first slice,
/// slices, first plane, planes) and the flags (1: discard).
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Texture {
    pub(crate) sync: [u32; 2],
    pub(crate) access: [u32; 2],
    pub(crate) layout: [u32; 2],
    pub(crate) resource: *mut core::ffi::c_void,
    pub(crate) sub: [u32; 6],
    flags: u32,
}

/// Every subresource of a texture, as a barrier's range.
pub(crate) const WHOLE: [u32; 6] = [ALL_SUBRESOURCES, 0, 0, 0, 0, 0];

/// The title layouts in which the title writes a texture (target,
/// unordered access, depth write, copy and resolve destination, the direct
/// queue's of these): a list whose entry takes a texture to one names it
/// as written for the order between the host queues
/// (`crate::host::HostList::stated`).
fn written_layout(layout: u32) -> bool {
    matches!(layout, 2 | 3 | 4 | 8 | 10 | 20 | 23)
}

/// One side of a title texture entry on the host: the layout, access and
/// sync of the title's `(layout, access, sync)` (the module's notes say why
/// each). `depth_unordered`: the texture is a depth texture the title also
/// asks unordered access for.
fn side(layout: u32, access: u32, sync: u32, depth_unordered: bool) -> (u32, u32, u32) {
    // (ALL names every stage: no other bit goes with it. NONE goes with no
    // access. SPLIT, half of a barrier in two, stands alone.)
    let with_copy = |sync: u32| if sync & SYNC_ALL != 0 || matches!(sync, SYNC_NONE | SYNC_SPLIT) { sync } else { sync | SYNC_COPY };
    let (layout, access, sync) = match layout {
        LAYOUT_DISPLAYED => (LAYOUT_COMMON, ACCESS_COMMON, SYNC_ALL),
        LAYOUT_UNORDERED_ACCESS if depth_unordered => {
            if access == ACCESS_NO_ACCESS {
                (LAYOUT_COMMON, access, sync)
            } else {
                (LAYOUT_COMMON, ACCESS_COMMON, with_copy(sync))
            }
        }
        LAYOUT_SHADER_RESOURCE | LAYOUT_GENERIC_READ | LAYOUT_DIRECT_GENERIC_READ => {
            let layout = if layout == LAYOUT_SHADER_RESOURCE { LAYOUT_GENERIC_READ } else { layout };
            if access != ACCESS_NO_ACCESS && access & ACCESS_SHADER_RESOURCE != 0 {
                (layout, access | ACCESS_COPY_SOURCE, with_copy(sync))
            } else {
                (layout, access, sync)
            }
        }
        _ => (layout, access, sync),
    };
    // The enhanced-barrier spec requires NONE to pair with NO_ACCESS and
    // ALL to stand alone. Widen malformed title scopes conservatively.
    let sync = if sync & SYNC_ALL != 0 {
        SYNC_ALL
    } else if sync == SYNC_NONE && access != ACCESS_NO_ACCESS {
        SYNC_ALL
    } else {
        sync
    };
    (layout, access, sync)
}

/// The layout a title texture's host texture is made in for the layout the
/// title creates it with ([`side`]'s; a texture the title creates in no
/// layout, a member of its alias pool, in the common one: the first
/// barrier that names it leaves UNDEFINED, which any layout may be left
/// as).
pub(crate) fn made_in(layout: u32, depth_unordered: bool) -> u32 {
    match side(layout, ACCESS_COMMON, SYNC_ALL, depth_unordered).0 {
        LAYOUT_UNDEFINED => LAYOUT_COMMON,
        layout => layout,
    }
}

/// A legacy resource state the title creates a texture in, as the layout
/// the enhanced barriers specification gives a texture created in it.
pub(crate) fn state_layout(state: u32) -> u32 {
    match crate::host::texture_state(state) {
        0 => LAYOUT_COMMON,
        0x4 => LAYOUT_RENDER_TARGET,
        0x8 => LAYOUT_UNORDERED_ACCESS,
        0x10 => LAYOUT_DEPTH_STENCIL_WRITE,
        0x20 => LAYOUT_DEPTH_STENCIL_READ,
        0x40 | 0x80 | 0xc0 => LAYOUT_SHADER_RESOURCE,
        0x400 => LAYOUT_COPY_DEST,
        0x800 => LAYOUT_COPY_SOURCE,
        0x1000 => LAYOUT_RESOLVE_DEST,
        0x2000 => LAYOUT_RESOLVE_SOURCE,
        0x100_0000 => LAYOUT_SHADING_RATE_SOURCE,
        // Several read states together: with the depth read, the direct
        // queue's (every host queue is one), which holds it.
        state if state & 0x20 != 0 => LAYOUT_DIRECT_GENERIC_READ,
        _ => LAYOUT_GENERIC_READ,
    }
}

/// Whether a texture in host layout `layout` may be used with `access`
/// (one of COPY_SOURCE, COPY_DEST, SHADER_RESOURCE) with no change of
/// layout, by the specification's table of the accesses each layout is
/// compatible with.
fn holds(layout: u32, access: u32) -> bool {
    match access {
        ACCESS_SHADER_RESOURCE => matches!(layout, 0 | 1 | 6 | 18 | 19 | 21),
        ACCESS_COPY_SOURCE => matches!(layout, 0 | 1 | 7 | 18 | 19 | 22),
        ACCESS_COPY_DEST => matches!(layout, 0 | 8 | 18 | 23),
        _ => false,
    }
}

/// Whether a shader reads a texture in host layout `layout` as it is.
pub(crate) fn shader_reads(layout: u32) -> bool {
    holds(layout, ACCESS_SHADER_RESOURCE)
}

/// The host side, in place of UNDEFINED, of an entry that lets go of a
/// texture a shader of the layer's reads later in the frame: its layout
/// `layout` where that holds the read, else (a target's) GENERIC_READ, and
/// in both the read made visible to it.
fn let_go_readable(layout: u32) -> (u32, u32, u32) {
    let layout = if shader_reads(layout) { layout } else { LAYOUT_GENERIC_READ };
    (layout, ACCESS_SHADER_RESOURCE, SYNC_ALL_SHADING)
}

/// The texture barriers that take host texture `texture` of a title
/// texture, at a submission (ahead of or behind its lists: the layouts it
/// has are those of the lists submitted, `HostTexture::layouts`), to a
/// layout in which a list of the layer's may use it with `access`
/// ([`ACCESS_COPY_SOURCE`], [`ACCESS_COPY_DEST`] or, for a shader of the
/// layer's that reads it, [`ACCESS_SHADER_RESOURCE`]), and those that take
/// it back: none for a subresource whose layout holds the access. One in
/// no layout (the title's last barrier left it UNDEFINED) is taken from
/// and back to UNDEFINED with no access, as the specification asks.
pub(crate) fn bracket(texture: &crate::resource::HostTexture, access: u32) -> (Vec<Texture>, Vec<Texture>) {
    let mut there = Vec::new();
    let mut back = Vec::new();
    for (sub, layout) in texture.layouts() {
        if holds(layout, access) {
            continue;
        }
        let [to, from] = around(&texture.texture, sub, layout, access);
        there.push(to);
        back.push(from);
    }
    #[cfg(feature = "diagnostics")]
    stats::add(stats::BRACKETS, there.len() as u64);
    (there, back)
}

/// What a copy of a subresource of a title texture (`crate::list::copy_into_block`) needs from
/// the barriers, by the layout the subresource has at that point of the list (`None` where the
/// texture has no such subresource).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyBracket {
    /// No subresource of the texture: no copy is recorded.
    Invalid,
    /// Its layout already holds the copy's read: no layout barrier.
    Unbracketed,
    /// Its layout must be taken to COPY_SOURCE (from this one) and back.
    Around(u32),
}

pub(crate) fn copy_bracket(layout: Option<u32>) -> CopyBracket {
    match layout {
        None => CopyBracket::Invalid,
        Some(layout) if holds(layout, ACCESS_COPY_SOURCE) => CopyBracket::Unbracketed,
        Some(layout) => CopyBracket::Around(layout),
    }
}

/// `LEONIDA_COPY_LAYOUTS`: a readback item's copy of a texture (the phone's photographs) takes
/// the level to a layout the copy may read it in, and back ([`copy_bracket`]). The title
/// records the copy as one of memory, with no such barrier, which the console does not need.
/// On by default on an AMD card, whose targets are compressed until a barrier says otherwise:
/// the copy read black there, another port found. NVIDIA's driver reads them in any layout.
pub(crate) fn copy_layouts() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        leonida_shader::emit::amd::form_on(
            leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_COPY_LAYOUTS").ok().as_deref()),
            leonida_shader::emit::host_amd(),
        )
    })
}

/// The two barriers that take the subresources `sub` of `texture` from
/// `layout` to the layout of `access` ([`ACCESS_COPY_SOURCE`],
/// [`ACCESS_COPY_DEST`] or [`ACCESS_SHADER_RESOURCE`]) and back.
pub(crate) fn around(texture: &ID3D12Resource, sub: [u32; 6], layout: u32, access: u32) -> [Texture; 2] {
    use windows::core::Interface;
    let (to, used) = match access {
        ACCESS_COPY_DEST => (LAYOUT_COPY_DEST, SYNC_COPY),
        ACCESS_SHADER_RESOURCE => (LAYOUT_SHADER_RESOURCE, SYNC_ALL_SHADING),
        _ => (LAYOUT_COPY_SOURCE, SYNC_COPY),
    };
    let resource = texture.as_raw();
    // (UNDEFINED holds no access, and is left and entered with no sync.)
    let (sync, held) = if layout == LAYOUT_UNDEFINED { (SYNC_NONE, ACCESS_NO_ACCESS) } else { (SYNC_ALL, ACCESS_COMMON) };
    [
        Texture { sync: [sync, used], access: [held, access], layout: [layout, to], resource, sub, flags: 0 },
        Texture { sync: [used, sync], access: [access, held], layout: [to, layout], resource, sub, flags: 0 },
    ]
}

/// Diagnostics (the pass recorder's and the capture's copies inside a
/// title list): the two barriers around a copy out of the first
/// subresource of title texture `texture` where a command of the title's
/// in the list just used it with legacy state `last`
/// (`crate::host::HostList::last_use`), by the layout that use needs: a
/// target's, an unordered access view's, a written depth plane's. None
/// where the layout holds the copy's read: any use that reads the texture
/// through a shader's view ([`side`]), and unordered access to a depth
/// texture, which is its twin's. (Not told apart: a depth view that
/// writes the stencil plane alone, which has the depth plane in a read
/// layout; a depth view that writes no plane and is not sampled, whose
/// layout, DEPTH_STENCIL_READ, does not hold the copy's read.)
#[cfg(feature = "diagnostics")]
pub(crate) fn read_first(texture: &ID3D12Resource, last: u32, depth: bool) -> Option<[Texture; 2]> {
    let layout = match last {
        0x4 => LAYOUT_RENDER_TARGET,
        0x8 if !depth => LAYOUT_UNORDERED_ACCESS,
        0x10 => LAYOUT_DEPTH_STENCIL_WRITE,
        _ => return None,
    };
    Some(around(texture, [0, 0, 0, 0, 0, 0], layout, ACCESS_COPY_SOURCE))
}

/// One `Barrier` call of the texture barriers `barriers` into `list`, a
/// list of the layer's own (nothing for none).
pub(crate) fn record_textures(list: &ID3D12GraphicsCommandList, barriers: &[Texture]) {
    if barriers.is_empty() {
        return;
    }
    match list.cast::<ID3D12GraphicsCommandList7>() {
        Ok(list7) => record(&list7, &[], barriers),
        Err(e) => crate::host::fail(format_args!("a host list is no ID3D12GraphicsCommandList7 ({e})")),
    }
}

/// Whether a texture holds nothing known behind the barrier `t`.
fn discards(t: &Texture) -> bool {
    /// `D3D12_TEXTURE_BARRIER_FLAG_DISCARD`.
    const DISCARD: u32 = 1;
    t.flags & DISCARD != 0 || t.layout.contains(&LAYOUT_UNDEFINED)
}

/// The barriers that take the whole of a depth texture from the common
/// layout to DEPTH_STENCIL_WRITE and back: around the pass that draws a
/// depth plane's twin into the plane (`crate::host::HostList::twin_out`),
/// where an entry takes the whole texture out of UNORDERED_ACCESS.
pub(crate) fn depth_written(texture: &crate::resource::HostTexture) -> [Texture; 2] {
    use windows::core::Interface;
    let resource = texture.texture.as_raw();
    let (common, write) = (LAYOUT_COMMON, LAYOUT_DEPTH_STENCIL_WRITE);
    [
        Texture {
            sync: [SYNC_ALL, SYNC_DEPTH_STENCIL],
            access: [ACCESS_COMMON, ACCESS_DEPTH_STENCIL_WRITE],
            layout: [common, write],
            resource,
            sub: WHOLE,
            flags: 0,
        },
        Texture {
            sync: [SYNC_DEPTH_STENCIL, SYNC_ALL],
            access: [ACCESS_DEPTH_STENCIL_WRITE, ACCESS_COMMON],
            layout: [write, common],
            resource,
            sub: WHOLE,
            flags: 0,
        },
    ]
}

/// Around a copy into `texture`, the texture of a view that stays in the common
/// layout (`crate::texture::alias`): the shaders' reads ahead of it, and those
/// behind it.
pub(crate) fn alias_written(texture: &windows::Win32::Graphics::Direct3D12::ID3D12Resource) -> [Texture; 2] {
    use windows::core::Interface;
    let (read, copy) = ((SYNC_ALL_SHADING, ACCESS_SHADER_RESOURCE), (SYNC_COPY, ACCESS_COPY_DEST));
    [(read, copy), (copy, read)].map(|(before, after)| Texture {
        sync: [before.0, after.0],
        access: [before.1, after.1],
        layout: [LAYOUT_COMMON; 2],
        resource: texture.as_raw(),
        sub: WHOLE,
        flags: 0,
    })
}

/// A global barrier: sync before and after, access before and after
/// (`D3D12_GLOBAL_BARRIER`'s layout).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Global {
    pub(crate) sync: [u32; 2],
    pub(crate) access: [u32; 2],
}

/// Each access with the stages D3D12 allows it with, beside ALL (DirectX-Specs
/// `D3D12EnhancedBarriers.md`, "Access Bits Barrier Sync Compatibility").
/// NON_PIXEL_SHADING stands for VERTEX_SHADING and COMPUTE_SHADING
/// ("Aggregate Synchronization Scopes").
#[cfg(test)]
const STAGES: [(u32, u32); 18] = {
    const DRAW: u32 = 0x2;
    const INDEX_INPUT: u32 = 0x4;
    const VERTEX: u32 = 0x8 | 0x2000 | SYNC_ALL_SHADING | DRAW;
    const PIXEL: u32 = 0x10 | SYNC_ALL_SHADING | DRAW;
    const COMPUTE: u32 = SYNC_COMPUTE_SHADING | 0x2000 | SYNC_ALL_SHADING;
    const EMIT: u32 = SYNC_EMIT_RTAS_SIZES;
    const RTAS: u32 = COMPUTE | SYNC_RAYTRACING | SYNC_BUILD_RTAS | SYNC_COPY_RTAS;
    [
        // VERTEX_BUFFER, CONSTANT_BUFFER, INDEX_BUFFER, RENDER_TARGET.
        (0x1, VERTEX),
        (ACCESS_CONSTANT_BUFFER, VERTEX | PIXEL | COMPUTE),
        (ACCESS_INDEX_BUFFER, INDEX_INPUT | DRAW),
        (0x8, 0x40 | DRAW),
        (
            ACCESS_UNORDERED_ACCESS,
            VERTEX | PIXEL | COMPUTE | SYNC_RAYTRACING | SYNC_CLEAR_UNORDERED_ACCESS_VIEW | EMIT,
        ),
        (ACCESS_DEPTH_STENCIL_WRITE, SYNC_DEPTH_STENCIL | DRAW),
        // DEPTH_STENCIL_READ.
        (0x40, SYNC_DEPTH_STENCIL | DRAW),
        (ACCESS_SHADER_RESOURCE, VERTEX | PIXEL | COMPUTE | SYNC_RAYTRACING | SYNC_BUILD_RTAS),
        // STREAM_OUTPUT.
        (0x100, VERTEX),
        (ACCESS_INDIRECT_ARGUMENT, SYNC_EXECUTE_INDIRECT),
        (ACCESS_COPY_DEST, SYNC_COPY),
        (ACCESS_COPY_SOURCE, SYNC_COPY),
        // RESOLVE_DEST, RESOLVE_SOURCE.
        (0x1000, 0x400),
        (0x2000, 0x400),
        (ACCESS_RTAS_READ, RTAS | EMIT),
        (ACCESS_RTAS_WRITE, RTAS),
        // SHADING_RATE_SOURCE.
        (0x1_0000, 0x10 | SYNC_ALL_SHADING),
        (ACCESS_NO_ACCESS, u32::MAX),
    ]
};

/// Whether D3D12 takes `sync` and `access` as one side of a barrier: ALL
/// and NONE alone, NONE with no access only, every access with a stage it is
/// allowed with ([`STAGES`]), and every stage with one of its accesses (a list
/// with a barrier that names INDEX_INPUT and EXECUTE_INDIRECT beside accesses
/// of other stages only does not close: measured, `device_copy_source_tests`).
#[cfg(test)]
fn pair_allowed(sync: u32, access: u32) -> bool {
    if sync == SYNC_NONE {
        return access == ACCESS_NO_ACCESS;
    }
    if sync & SYNC_ALL != 0 {
        return sync == SYNC_ALL;
    }
    let named = || STAGES.iter().filter(|&&(a, _)| access & a != 0);
    access == ACCESS_NO_ACCESS
        || access == ACCESS_COMMON
        || (access & ACCESS_NO_ACCESS == 0
            && named().all(|&(_, stages)| sync & stages != 0)
            && sync & !named().fold(0, |all, &(_, stages)| all | stages) == 0)
}

/// What a group of an unknown type or an entry with a value outside the
/// title's mappings becomes: everything before, everything after.
pub(crate) const FULL: Global = Global { sync: [SYNC_ALL, SYNC_ALL], access: [ACCESS_COMMON, ACCESS_COMMON] };

impl Global {
    /// Whether what follows it reads indirect arguments behind it: SyncAfter
    /// covers execute-indirect and AccessAfter names indirect arguments or
    /// any access (the test vkd3d-proton makes,
    /// `d3d12_barrier_invalidates_indirect_arguments`).
    pub(crate) fn orders_indirect(&self) -> bool {
        self.sync[1] & (SYNC_ALL | SYNC_EXECUTE_INDIRECT) != 0
            && (self.access[1] == ACCESS_COMMON || self.access[1] & ACCESS_INDIRECT_ARGUMENT != 0)
    }

    /// Whether D3D12 takes its access pair in a global barrier. A global
    /// barrier changes no texture's layout, so it "may not be used in
    /// transitions that otherwise would require a layout change"
    /// (Microsoft's D3D12EnhancedBarriers.md, "Global Barriers"; the debug
    /// layer's id 1331, and the list does not close): the accesses a
    /// texture can be given, before and after together, must be ones a
    /// single layout allows ([`LAYOUTS`]; that this is the runtime's test
    /// is read from its two refusals, DEPTH_STENCIL_WRITE to
    /// SHADER_RESOURCE and the rule for COMMON, not from the
    /// specification). Any access before (COMMON) goes with any after
    /// alone, and NO_ACCESS is no global barrier's.
    fn global_takes(&self) -> bool {
        let [before, after] = self.access;
        if before == ACCESS_NO_ACCESS || after == ACCESS_NO_ACCESS {
            return false;
        }
        if before == ACCESS_COMMON {
            return after == ACCESS_COMMON;
        }
        let all_textures = LAYOUTS.iter().fold(0, |all, l| all | l);
        if after == ACCESS_COMMON {
            return (before & all_textures) & !LAYOUTS[0] == 0;
        }
        let textures = (before | after) & all_textures;
        LAYOUTS.iter().any(|layout| textures & !layout == 0)
    }

    /// Whether its values are in the image of the title's mappings.
    fn known(&self) -> bool {
        let access = |a: u32| a == ACCESS_NO_ACCESS || a & !ACCESS_IMAGE == 0;
        self.sync.iter().all(|&s| s & !SYNC_IMAGE == 0) && self.access.iter().all(|&a| access(a))
    }

    /// Whether `self` enforces every synchronization and cache-visibility edge
    /// that `other` enforces when both appear in the same `Barrier` call (after
    /// [`Read::host_access`] has normalized access pairs).
    ///
    /// A COMMON barrier never absorbs an entry that names INDIRECT_ARGUMENT or
    /// INDEX_BUFFER: those are the accesses a stricter AMD or Intel driver could
    /// treat differently from a COMMON barrier, so such an entry is kept. Half
    /// of a split barrier is kept too: the other half comes in another call.
    fn subsumes(self, other: Global) -> bool {
        if other.is_split() {
            return false;
        }
        let strict = ACCESS_INDIRECT_ARGUMENT | ACCESS_INDEX_BUFFER;
        if other.access.iter().any(|&a| a & strict != 0) && self.access.contains(&ACCESS_COMMON) {
            return false;
        }
        let sync_covers = |a: u32, b: u32| (a & SYNC_ALL != 0) || (b & !a) == 0;
        let access_covers = |a: u32, b: u32| a == ACCESS_COMMON || (b != ACCESS_COMMON && (b & !a) == 0);
        sync_covers(self.sync[0], other.sync[0])
            && sync_covers(self.sync[1], other.sync[1])
            && access_covers(self.access[0], other.access[0])
            && access_covers(self.access[1], other.access[1])
    }

    /// Whether it is one half of a barrier in two (`D3D12_BARRIER_SYNC_SPLIT`).
    fn is_split(self) -> bool {
        self.sync.contains(&SYNC_SPLIT)
    }

    #[cfg(feature = "diagnostics")]
    pub(crate) fn text(&self) -> String {
        format!(
            "sync {}>{} access {}>{}",
            sync_name(self.sync[0]),
            sync_name(self.sync[1]),
            access_name(self.access[0]),
            access_name(self.access[1])
        )
    }
}

#[cfg(feature = "diagnostics")]
const SYNC_NAMES: [(u32, &str); 19] = [
    (0x1, "ALL"),
    (0x2, "DRAW"),
    (0x4, "INDEX_INPUT"),
    (0x8, "VERTEX_SHADING"),
    (0x10, "PIXEL_SHADING"),
    (0x20, "DEPTH_STENCIL"),
    (0x40, "RENDER_TARGET"),
    (0x80, "COMPUTE_SHADING"),
    (0x100, "RAYTRACING"),
    (0x200, "COPY"),
    (0x400, "RESOLVE"),
    (0x800, "EXECUTE_INDIRECT"),
    (0x1000, "ALL_SHADING"),
    (0x2000, "NON_PIXEL_SHADING"),
    (0x4000, "EMIT_RTAS_POSTBUILD_INFO"),
    (0x8000, "CLEAR_UAV"),
    (0x80_0000, "BUILD_RTAS"),
    (0x100_0000, "COPY_RTAS"),
    (0x8000_0000, "SPLIT"),
];

#[cfg(feature = "diagnostics")]
const ACCESS_NAMES: [(u32, &str); 18] = [
    (0x1, "VERTEX_BUFFER"),
    (0x2, "CONSTANT_BUFFER"),
    (0x4, "INDEX_BUFFER"),
    (0x8, "RENDER_TARGET"),
    (0x10, "UNORDERED_ACCESS"),
    (0x20, "DEPTH_STENCIL_WRITE"),
    (0x40, "DEPTH_STENCIL_READ"),
    (0x80, "SHADER_RESOURCE"),
    (0x100, "STREAM_OUTPUT"),
    (0x200, "INDIRECT_ARGUMENT"),
    (0x400, "COPY_DEST"),
    (0x800, "COPY_SOURCE"),
    (0x1000, "RESOLVE_DEST"),
    (0x2000, "RESOLVE_SOURCE"),
    (0x4000, "RTAS_READ"),
    (0x8000, "RTAS_WRITE"),
    (0x1_0000, "SHADING_RATE_SOURCE"),
    (0x8000_0000, "NO_ACCESS"),
];

/// The names of the bits of `value`, joined by `|`; bits without a name in
/// hex; `zero` for none.
#[cfg(feature = "diagnostics")]
fn bit_names(value: u32, names: &[(u32, &str)], zero: &str) -> String {
    if value == 0 {
        return zero.to_owned();
    }
    let mut text = String::new();
    let mut left = value;
    for &(bit, name) in names {
        if value & bit != 0 {
            if !text.is_empty() {
                text.push('|');
            }
            text.push_str(name);
            left &= !bit;
        }
    }
    if left != 0 {
        if !text.is_empty() {
            text.push('|');
        }
        text.push_str(&format!("{left:#x}"));
    }
    text
}

#[cfg(feature = "diagnostics")]
fn sync_name(sync: u32) -> String {
    bit_names(sync, &SYNC_NAMES, "NONE")
}

#[cfg(feature = "diagnostics")]
fn access_name(access: u32) -> String {
    bit_names(access, &ACCESS_NAMES, "COMMON")
}

#[cfg(feature = "diagnostics")]
fn layout_name(layout: u32) -> String {
    if layout == u32::MAX { "UNDEFINED".to_owned() } else { layout.to_string() }
}

/// What a title call states, read.
#[derive(Default)]
pub(crate) struct Read {
    /// Entries kept, as global barriers, in the title's order.
    pub(crate) kept: Vec<Global>,
    /// Entries dropped: SyncBefore NONE; SyncAfter NONE (SyncBefore not).
    pub(crate) dropped: [u32; 2],
    /// Whether a kept entry orders execute-indirect after it
    /// ([`Global::orders_indirect`]).
    pub(crate) orders_indirect: bool,
    /// Kept entries given the clamp's read ([`Read::widen`]).
    widened: u32,
    /// Kept entries given any access ([`Read::host_access`]).
    any_access: u32,
    /// The call's texture entries as barriers on the host textures, in the
    /// title's order ([`Read::texture`]), and the host textures they
    /// borrow.
    textures: Vec<Texture>,
    copies: Vec<std::sync::Arc<crate::resource::HostTexture>>,
    /// What each of `textures` says of its texture to the list
    /// (`crate::host::HostList::stated`): its place in `copies`, and
    /// whether the entry goes to a layout the title writes it in.
    says: Vec<(usize, bool)>,
    /// The entries that take a texture of the alias pool's heap into use and
    /// give it zeros ([`zeros`]).
    zeroed: zeros::Picks,
    /// The entries that take a depth texture with a colour twin into
    /// UNORDERED_ACCESS (true) or out of it: the texture's place in
    /// `copies`, its twin and the entry's subresource range. The twin is
    /// given what the depth texture holds behind the first kind, the depth
    /// texture what the twin holds ahead of the second (not where the
    /// other layout is UNDEFINED: nothing is held).
    twins: Vec<(bool, usize, std::sync::Arc<crate::resource::Twin>, [u32; 6])>,
    /// The entries that take a lamp's shadow map kept lit out of UNORDERED_ACCESS
    /// (`crate::lamp_maps`), as in `twins`, with the title's texture: cleared there, in place of the copy back.
    lit: Vec<(usize, crate::object::This, [u32; 6])>,
    /// With `LEONIDA_TWIN_READ_HOLD`: the places in `twins` of the entries
    /// that take a depth texture out of UNORDERED_ACCESS into a layout that
    /// holds reads alone ([`left_read_only`]).
    held: Vec<usize>,
    /// A group of the call was not read ([`FULL`] stands for it): what it
    /// says of which texture is not known.
    unread: bool,
    /// The entries that let go of a ray reconstruction guide still to be read
    /// (`crate::rr::gbuffer::let_go_too_soon`): the guide's slot, the title's
    /// resource, its place in `copies` and the host layout it is in.
    let_go: Vec<(usize, usize, usize, u32)>,
    /// The level of `LEONIDA_DEEP_BARRIERS`, 0 off.
    deep: u8,
    /// With `crate::poolheap::watch`: the title addresses of the buffers the call
    /// names, with the accesses before and after.
    buffers: Vec<(usize, [u32; 2])>,
    /// Texture entries whose texture has no host texture (the host refused
    /// it): not passed.
    refused: u32,
    /// Diagnostics: what the call's texture entries that name a whole
    /// texture state of its layout, one entry a texture in the title's
    /// order: the resource and the layout its last entry goes to; and the
    /// textures of the entries that name a range ([`stated`]).
    #[cfg(feature = "diagnostics")]
    told: Vec<(usize, u32)>,
    #[cfg(feature = "diagnostics")]
    ranged_named: Vec<usize>,
}

/// The groups of a title call `(count, groups)`, read into `read` (emptied
/// first). A group of an unknown type or with a record count outside
/// 1..=1024, a call of more than 256 groups, and an entry with a value
/// outside the title's mappings, become [`FULL`] (counted).
pub(crate) fn read(count: u32, groups: *const u8, read: &mut Read) {
    read.kept.clear();
    read.dropped = [0; 2];
    read.orders_indirect = false;
    read.widened = 0;
    read.any_access = 0;
    read.textures.clear();
    read.copies.clear();
    read.says.clear();
    read.zeroed.clear();
    read.twins.clear();
    read.lit.clear();
    read.held.clear();
    read.unread = false;
    read.buffers.clear();
    read.refused = 0;
    #[cfg(feature = "diagnostics")]
    {
        read.told.clear();
        read.ranged_named.clear();
    }
    if groups.is_null() || count > MOST_GROUPS {
        #[cfg(feature = "diagnostics")]
        stats::add(stats::UNKNOWN_GROUPS, 1);
        read.keep(FULL);
        read.unread = true;
    } else {
        // SAFETY: the title passes `count` groups.
        let groups = unsafe { std::slice::from_raw_parts(groups.cast::<Group>(), count as usize) };
        #[cfg(feature = "diagnostics")]
        let mut pairs = stats::PAIRS.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(feature = "diagnostics")]
        let pairs = pairs.get_or_insert_with(Default::default);
        #[cfg(feature = "diagnostics")]
        let mut objects = stats::OBJECTS.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(feature = "diagnostics")]
        let objects = objects.get_or_insert_with(Default::default);
        for group in groups {
            if group.records.is_null() || group.count == 0 || group.count > MOST_RECORDS {
                #[cfg(feature = "diagnostics")]
                stats::add(stats::UNKNOWN_GROUPS, 1);
                read.keep(FULL);
                read.unread = true;
                continue;
            }
            match group.kind {
                GROUP_BUFFER => {
                    // SAFETY: the group holds `count` buffer barriers.
                    let records = unsafe {
                        std::slice::from_raw_parts(group.records.cast::<BufferRecord>(), group.count as usize)
                    };
                    #[cfg(feature = "diagnostics")]
                    stats::add(stats::BUFFER_ENTRIES, u64::from(group.count));
                    for r in records {
                        let g = Global { sync: r.sync, access: r.access };
                        #[cfg(feature = "diagnostics")]
                        {
                            *pairs.entry(g).or_insert(0) += 1;
                            *objects.entry(r.resource).or_insert(0) += 1;
                        }
                        if crate::poolheap::watch::on() {
                            let at = crate::resource::address_of(r.resource as crate::object::This);
                            read.buffers.extend(at.map(|at| (at, r.access)));
                        }
                        if shared::waits()
                            && let Some(wait) = shared::wait(g)
                            && shared::holds(r.resource)
                        {
                            read.keep(wait);
                        } else {
                            read.take(g);
                        }
                    }
                }
                GROUP_TEXTURE => {
                    // SAFETY: the group holds `count` texture barriers.
                    let records = unsafe {
                        std::slice::from_raw_parts(group.records.cast::<TextureRecord>(), group.count as usize)
                    };
                    #[cfg(feature = "diagnostics")]
                    stats::add(stats::TEXTURE_ENTRIES, u64::from(group.count));
                    for r in records {
                        #[cfg(feature = "diagnostics")]
                        {
                            *pairs.entry(Global { sync: r.sync, access: r.access }).or_insert(0) += 1;
                            if r.sub[1] != 0 || r.sub[0] != ALL_SUBRESOURCES {
                                read.ranged_named.push(r.resource);
                            } else if let Some(t) = read.told.iter_mut().find(|t| t.0 == r.resource) {
                                t.1 = r.layout[1];
                            } else {
                                read.told.push((r.resource, r.layout[1]));
                            }
                        }
                        read.texture(r);
                    }
                }
                _ => {
                    #[cfg(feature = "diagnostics")]
                    stats::add(stats::UNKNOWN_GROUPS, 1);
                    read.keep(FULL);
                    read.unread = true;
                }
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    {
        stats::add(stats::PASSED, read.kept.len() as u64);
        stats::add(stats::DROPPED_BEFORE, u64::from(read.dropped[0]));
        stats::add(stats::DROPPED_AFTER, u64::from(read.dropped[1]));
        stats::add(stats::CALLS, 1);
        stats::add(stats::TEXTURES_PASSED, read.textures.len() as u64);
        stats::add(stats::TEXTURES_REFUSED, u64::from(read.refused));
        if read.kept.is_empty() && read.textures.is_empty() {
            stats::add(stats::EMPTY_CALLS, 1);
        }
        if read.orders_indirect {
            stats::add(stats::CALLS_ORDERING_INDIRECT, 1);
        }
    }
}

impl Read {
    /// The kept entries that order execute-indirect after them also order
    /// the clamp's read of the record, a compute shader's (`crate::indirect`)
    /// that stands between them and the fetch: SyncAfter EXECUTE_INDIRECT gets
    /// COMPUTE_SHADING, AccessAfter INDIRECT_ARGUMENT gets SHADER_RESOURCE.
    /// (vkd3d-proton's mapping of the two has both already; D3D12 does not
    /// promise it.)
    fn widen(&mut self) {
        self.widen_with(leonida_shader::emit::constants_as_cbv());
    }

    /// [`Self::widen`] under the bits `bits` of `LEONIDA_CONSTANTS_CBV`.
    fn widen_with(&mut self, bits: u32) {
        for g in &mut self.kept {
            let before = *g;
            if g.sync[1] & SYNC_EXECUTE_INDIRECT != 0 {
                g.sync[1] |= SYNC_COMPUTE_SHADING;
            }
            if g.access[1] & ACCESS_INDIRECT_ARGUMENT != 0 {
                g.access[1] |= ACCESS_SHADER_RESOURCE;
            }
            // What the title's shaders read as shader resources some read here as
            // constant buffers (the constants of its tables).
            if g.access[1] & ACCESS_SHADER_RESOURCE != 0
                && g.sync[1] & SYNC_SHADING != 0
                && bits & leonida_shader::emit::CBV_VIEWS != 0
            {
                g.access[1] |= ACCESS_CONSTANT_BUFFER;
            }
            self.widened += u32::from(*g != before);
        }
    }

    /// The kept entries whose access pair D3D12 refuses in a global barrier
    /// ([`Global::global_takes`]: the title states them of one buffer)
    /// keep their syncs, which order, and name any access before and
    /// after.
    fn host_access(&mut self) {
        for g in &mut self.kept {
            if !g.global_takes() {
                g.access = [ACCESS_COMMON, ACCESS_COMMON];
                self.any_access += 1;
            }
        }
        #[cfg(feature = "diagnostics")]
        stats::add(stats::ANY_ACCESS, u64::from(self.any_access));
    }

    /// Removes duplicate and strictly subsumed global barriers within a single
    /// `Barrier` call in place.
    ///
    /// Title `GROUP_BUFFER` batches commonly carry many per-buffer barriers with
    /// identical `(sync, access)` masks, all of which map to global barriers on
    /// the host. Coalescing them after [`Self::widen`] and [`Self::host_access`]
    /// sends only the minimal incomparable set to `ID3D12GraphicsCommandList7::Barrier`.
    fn coalesce_globals(&mut self) {
        if self.kept.len() <= 1 {
            return;
        }
        if self.kept.contains(&FULL) {
            // (With the halves of split barriers, whose other half is in
            // another call: alone there, it would be no barrier.)
            self.kept.retain(|g| g.is_split());
            self.kept.insert(0, FULL);
            return;
        }
        let mut write = 0usize;
        for read in 0..self.kept.len() {
            let g = self.kept[read];
            if self.kept[..write].iter().any(|prev| prev.subsumes(g)) {
                continue;
            }
            let mut keep = 0usize;
            for i in 0..write {
                if !g.subsumes(self.kept[i]) {
                    self.kept[keep] = self.kept[i];
                    keep += 1;
                }
            }
            self.kept[keep] = g;
            write = keep + 1;
        }
        self.kept.truncate(write);
    }

    /// [`Self::coalesce_globals`] when `on` (`LEONIDA_OPT_BARRIER_COALESCE`);
    /// off, every global barrier is kept as it was.
    fn coalesce_globals_if(&mut self, on: bool) {
        if on {
            self.coalesce_globals();
        }
    }

    /// One texture entry of a group, as a barrier on the texture's host
    /// texture (made now if it is not: the module's notes), with what it
    /// says to the list and to the texture's twin.
    fn texture(&mut self, r: &TextureRecord) {
        use windows::core::Interface;
        let resource = r.resource as crate::object::This;
        let Some((copy, late)) = (!resource.is_null()).then(|| crate::resource::host_side(resource)).flatten() else {
            self.refused += 1;
            return;
        };
        // A texture of the layer's own (an object at a loaded handle,
        // `crate::resource::HostTexture::rest`): its uses move it.
        if copy.rest().is_some() {
            return;
        }
        let depth_unordered = crate::resource::depth_and_unordered(resource);
        let [before, mut after] = [0, 1].map(|i| side(r.layout[i], r.access[i], r.sync[i], depth_unordered));
        // A ray reconstruction guide target let go before the guides are read
        // (`crate::rr::gbuffer::keeps_guide_layout`): left where a shader reads it.
        // Where its memory is another texture's from there, it is copied ahead
        // of the call ([`title_groups`]).
        let mut let_go = None;
        if r.layout[1] == LAYOUT_UNDEFINED
            && r.layout[0] != LAYOUT_UNDEFINED
            && let Some((slot, bound_at)) = crate::rr::gbuffer::guide_slot(r.resource)
        {
            use crate::rr::gbuffer;
            if gbuffer::keeps_guide_layout(r.layout, r.flags, copy.pooled(), crate::resource::alias_of(resource).is_some()) {
                after = let_go_readable(before.0);
                gbuffer::guide_layout_kept(slot);
            } else if gbuffer::let_go_too_soon(bound_at) {
                let_go = Some(slot);
            }
        }
        let at = match self.copies.iter().position(|c| std::sync::Arc::ptr_eq(c, copy)) {
            Some(at) => at,
            None => {
                self.copies.push(copy.clone());
                self.copies.len() - 1
            }
        };
        if let Some(slot) = let_go {
            self.let_go.push((slot, r.resource, at, before.0));
        }
        if let Some(late) = late {
            // The shaders' unordered access is the twin's, a texture the
            // entry does not name: its sync and access also as a global
            // barrier, which orders the twin's writes and reads as the
            // entry orders the depth texture's.
            if self.deep == 0 || twin_used(r) {
                self.take(Global { sync: r.sync, access: r.access });
            }
            // Shaders use the twin on one side of the entry: it is made if it is
            // not there (`crate::resource::latetwin`).
            let used = twin_written(r);
            let [from, to] = r.layout;
            if late.is_kept_lit() {
                if from == LAYOUT_UNORDERED_ACCESS && !matches!(to, LAYOUT_UNORDERED_ACCESS | LAYOUT_UNDEFINED) {
                    self.lit.push((at, resource, r.sub));
                }
            } else if let Some(twin) = if used { crate::resource::twin_at(resource, twin_entered(r)) } else { late.there() } {
                if used {
                    twin.taken_into_use();
                }
                if to == LAYOUT_UNORDERED_ACCESS && !matches!(from, LAYOUT_UNORDERED_ACCESS | LAYOUT_UNDEFINED) {
                    self.twins.push((true, at, twin.clone(), r.sub));
                } else if from == LAYOUT_UNORDERED_ACCESS && !matches!(to, LAYOUT_UNORDERED_ACCESS | LAYOUT_UNDEFINED) {
                    if left_read_only(r) && twins::read_hold() {
                        self.held.push(self.twins.len());
                    }
                    self.twins.push((false, at, twin.clone(), r.sub));
                }
            }
        }
        let zeros = self.zeroed.entry(self.textures.len(), r.layout, r.flags, copy);
        // (One given zeros has its wait there.)
        let waits = !zeros && copy.pooled() && shared::begins([before.0, after.0], before.2) && shared::waits();
        self.textures.push(Texture {
            sync: [if waits { SYNC_ALL } else { before.2 }, after.2],
            access: [before.1, after.1],
            layout: [before.0, after.0],
            resource: copy.texture.as_raw(),
            sub: r.sub,
            flags: r.flags,
        });
        self.says.push((at, zeros || written_layout(r.layout[1])));
    }

    fn keep(&mut self, g: Global) {
        self.orders_indirect |= g.orders_indirect();
        self.kept.push(g);
    }

    /// One entry of a group: kept, dropped, or made [`FULL`].
    fn take(&mut self, g: Global) {
        if !g.known() {
            #[cfg(feature = "diagnostics")]
            stats::add(stats::UNKNOWN_VALUES, 1);
            self.keep(FULL);
        } else if g.sync[0] == SYNC_NONE {
            self.dropped[0] += 1;
        } else if g.sync[1] == SYNC_NONE {
            self.dropped[1] += 1;
        } else {
            self.keep(g);
        }
    }
}

/// The ops line of a title call `(count, groups)` that [`read`] read into
/// `read`: each entry in the title's order, then what was kept, and what the
/// host was given (`recorded`).
#[cfg(feature = "diagnostics")]
pub(crate) fn describe(count: u32, groups: *const u8, read: &Read, recorded: &str) -> String {
    let mut text = String::from("title barriers:");
    if groups.is_null() || count > MOST_GROUPS {
        text.push_str(&format!(" {count} groups at {groups:?}: not read"));
    } else {
        // SAFETY: as in `read`.
        let groups = unsafe { std::slice::from_raw_parts(groups.cast::<Group>(), count as usize) };
        let mut first = true;
        for group in groups {
            let mut entry = |s: String| {
                text.push_str(if first { " " } else { "; " });
                text.push_str(&s);
                first = false;
            };
            match group.kind {
                _ if group.records.is_null() || group.count == 0 || group.count > MOST_RECORDS => {
                    entry(format!("group of type {} with {} records: not read", group.kind, group.count))
                }
                GROUP_BUFFER => {
                    // SAFETY: as in `read`.
                    let records = unsafe {
                        std::slice::from_raw_parts(group.records.cast::<BufferRecord>(), group.count as usize)
                    };
                    for r in records {
                        let range = if (r.offset, r.size) == (0, u64::MAX) {
                            String::new()
                        } else {
                            format!(" range {:#x}+{:#x}", r.offset, r.size)
                        };
                        entry(format!(
                            "buffer {:#x}{range} {}",
                            r.resource,
                            Global { sync: r.sync, access: r.access }.text()
                        ));
                    }
                }
                GROUP_TEXTURE => {
                    // SAFETY: as in `read`.
                    let records = unsafe {
                        std::slice::from_raw_parts(group.records.cast::<TextureRecord>(), group.count as usize)
                    };
                    for r in records {
                        let s = r.sub;
                        entry(format!(
                            "texture {:#x} sub {}+{} {}+{} plane {}+{} {} layout {}>{} flags {:#x}",
                            r.resource,
                            s[0],
                            s[1],
                            s[2],
                            s[3],
                            s[4],
                            s[5],
                            Global { sync: r.sync, access: r.access }.text(),
                            layout_name(r.layout[0]),
                            layout_name(r.layout[1]),
                            r.flags
                        ));
                    }
                }
                kind => entry(format!("group of unknown type {kind} with {} records", group.count)),
            }
        }
    }
    let widened = if read.widened > 0 {
        format!(" ({} given COMPUTE_SHADING / SHADER_RESOURCE for the clamp's read)", read.widened)
    } else {
        String::new()
    };
    let widened = if read.any_access > 0 {
        format!("{widened} ({} given any access: pairs no global barrier takes)", read.any_access)
    } else {
        widened
    };
    text.push_str(&format!(
        " -> {} global{widened}, {} dropped (SyncBefore NONE {}, SyncAfter NONE {}){}; {recorded}",
        read.kept.len(),
        read.dropped[0] + read.dropped[1],
        read.dropped[0],
        read.dropped[1],
        if read.orders_indirect { ", orders execute-indirect" } else { "" },
    ));
    text
}

/// The wait before a copy on the card with `LEONIDA_COPY_SOURCE_BARRIER`:
/// everything before, with the writes that may reach a copy's source or
/// destination named (a shader's unordered access, a copy's), to the copy
/// after, reading and writing.
///
/// Named accesses on both sides. COMMON after with COPY after is what 2.0.5
/// had, and NVIDIA's driver takes it as no access: the copy then reads what
/// shaders ahead of it have not yet written ([`Wait::global`]). COMMON
/// before with named accesses after is refused: D3D12 takes COMMON before in
/// a global barrier only with COMMON after (the list does not close: one of
/// the measured pairs of `device_copy_source_tests`, ALL / COMMON to COPY /
/// COPY_SOURCE, failed its `Close`). The pair is one the common layout
/// holds, so D3D12 takes it ([`Global::global_takes`]).
const COPY_SOURCE_WAIT: Global = Global {
    sync: [SYNC_ALL, SYNC_COPY],
    access: [ACCESS_UNORDERED_ACCESS | ACCESS_COPY_DEST, ACCESS_COPY_SOURCE | ACCESS_COPY_DEST],
};

/// [`Wait::CardCopyBefore`]: [`COPY_SOURCE_WAIT`] with what may write a
/// card copy's source named by its sync instead of ALL: every shader stage
/// (draws' and dispatches'), rays, clears of unordered access views and
/// copies. A list's constants are copied on the card at every draw that
/// reads constants shaders may write (`HostList::card_constants_at`), so
/// this wait is in the draw loop; it does not wait for render target, depth
/// or resolve work, which writes no buffer. Measured with a dispatch's and
/// with a draw's pixels' atomic writes (`device_copy_source_tests`).
const CARD_COPY_WAIT: Global = Global {
    sync: [SYNC_ALL_SHADING | SYNC_RAYTRACING | SYNC_CLEAR_UNORDERED_ACCESS_VIEW | SYNC_COPY, SYNC_COPY],
    access: [ACCESS_UNORDERED_ACCESS | ACCESS_COPY_DEST, ACCESS_COPY_SOURCE | ACCESS_COPY_DEST],
};

/// The stages that read or write a buffer: all but the depth, target and
/// resolve ones. (The layer draws with no predicate and no stream output.)
const BUFFER_STAGES: u32 = SYNC_INDEX_INPUT
    | SYNC_ALL_SHADING
    | SYNC_COPY
    | SYNC_EXECUTE_INDIRECT
    | SYNC_CLEAR_UNORDERED_ACCESS_VIEW
    | SYNC_RTAS;

/// [`Wait::CopyBefore`] with `LEONIDA_DEEP_BARRIERS`: [`COPY_SOURCE_WAIT`] with
/// the stages that use a buffer before in place of ALL (the fetches of indices
/// and of indirect arguments named by their reads: D3D12 refuses a stage with
/// no access of its own, the list does not close). The layer's copies on
/// the card that wait here have a buffer at one end at least, which is what
/// the wait is for; a texture at the other end is ordered by the title's
/// barrier that takes it to the copy's layout (the module's notes).
const BUFFERS_BEFORE_COPY: Global = Global {
    sync: [BUFFER_STAGES, SYNC_COPY],
    access: [
        ACCESS_UNORDERED_ACCESS
            | ACCESS_COPY_DEST
            | ACCESS_RTAS_WRITE
            | ACCESS_INDEX_BUFFER
            | ACCESS_INDIRECT_ARGUMENT,
        ACCESS_COPY_SOURCE | ACCESS_COPY_DEST,
    ],
};

/// [`Wait::CopyAfter`] with `LEONIDA_DEEP_BARRIERS`: the copy before, every
/// access a buffer has after.
const BUFFERS_AFTER_COPY: Global = Global {
    sync: [SYNC_COPY, BUFFER_STAGES],
    access: [
        ACCESS_COPY_SOURCE | ACCESS_COPY_DEST,
        ACCESS_VERTEX_BUFFER
            | ACCESS_CONSTANT_BUFFER
            | ACCESS_INDEX_BUFFER
            | ACCESS_UNORDERED_ACCESS
            | ACCESS_SHADER_RESOURCE
            | ACCESS_INDIRECT_ARGUMENT
            | ACCESS_COPY_SOURCE
            | ACCESS_COPY_DEST
            | ACCESS_RTAS_READ
            | ACCESS_RTAS_WRITE,
    ],
};

/// [`FULL`] with `LEONIDA_DEEP_BARRIERS`, behind a title's legacy barrier that
/// names a buffer ([`buffer_wait`]): every stage that uses a buffer on both
/// sides, its writes before and every access it has after. The same call's
/// textures have their own barriers ([`title_transition`]).
const BUFFERS: Global = Global {
    sync: [BUFFER_STAGES, BUFFER_STAGES],
    access: [BUFFERS_BEFORE_COPY.access[0], BUFFERS_AFTER_COPY.access[1]],
};

/// The stages `sync` stands for, the ones its aggregate stages hold among
/// them (DirectX-Specs, "Aggregate Synchronization Scopes"; RAYTRACING is in
/// ALL only, and [`SYNC_RTAS`] in none: the text beside that table says ALL is
/// all work, and which of the two a driver goes by is not known here).
const fn stages(sync: u32) -> u32 {
    if sync & SYNC_ALL != 0 {
        return !SYNC_RTAS | sync;
    }
    let mut all = sync;
    if sync & SYNC_DRAW != 0 {
        all |= SYNC_INDEX_INPUT | SYNC_VERTEX_SHADING | SYNC_PIXEL_SHADING | SYNC_DEPTH_STENCIL | SYNC_RENDER_TARGET;
    }
    if sync & SYNC_ALL_SHADING != 0 {
        all |= SYNC_VERTEX_SHADING | SYNC_PIXEL_SHADING | SYNC_COMPUTE_SHADING | SYNC_NON_PIXEL_SHADING;
    }
    if sync & SYNC_NON_PIXEL_SHADING != 0 {
        all |= SYNC_VERTEX_SHADING | SYNC_COMPUTE_SHADING;
    }
    all
}

/// Whether texture barrier `t` orders nothing the barriers around it do not:
/// it keeps its texture in one layout, between reads.
///
/// At level 1 the same stages read on both sides, and after nothing that was
/// not read before: what wrote the texture is ordered before those reads by
/// the barrier that ended the writes (whose other side, in the title's
/// statement, is this one's first), and a write after them waits for the same
/// stages, as this barrier's second side names them too.
///
/// At level 2 other stages may read after: the barrier that ended the writes
/// named the first ones only, so the specification orders the new readers
/// behind the writes through this barrier alone; cards that end a write by
/// waiting for its stage and clearing the caches all shaders share need no
/// more, which is not a promise of D3D12's.
fn reads_again(t: &Texture, level: u8) -> bool {
    const READS: u32 = ACCESS_SHADER_RESOURCE
        | ACCESS_DEPTH_STENCIL_READ
        | ACCESS_COPY_SOURCE
        | ACCESS_RESOLVE_SOURCE
        | ACCESS_SHADING_RATE_SOURCE;
    t.flags == 0
        && t.layout[0] == t.layout[1]
        && t.layout[0] != LAYOUT_UNDEFINED
        && t.access.iter().all(|&a| a != ACCESS_COMMON && a & !READS == 0)
        && t.sync.iter().all(|&s| s != SYNC_NONE && s & SYNC_SPLIT == 0)
        && (level >= 2 || (stages(t.sync[0]) == stages(t.sync[1]) && t.access[1] & !t.access[0] == 0))
}

/// The title's texture barriers `textures` with those that order nothing
/// left out ([`reads_again`]), and with the target's or the depth test's stage
/// alone before where they end its writes: what the texture was written with
/// in that layout, by draws and by clears (DirectX-Specs, RENDER_TARGET and
/// DEPTH_STENCIL: "Synchronize against ... Clear"); work ahead of those writes
/// was ordered before them by the barrier into the layout. How many were left
/// out and how many narrowed.
fn refine(textures: &mut Vec<Texture>, level: u8) -> [u32; 2] {
    let before = textures.len();
    textures.retain(|t| !reads_again(t, level));
    let mut narrowed = 0;
    for t in textures.iter_mut() {
        let stage = match (t.layout[0], t.access[0]) {
            (LAYOUT_RENDER_TARGET, ACCESS_RENDER_TARGET) => SYNC_RENDER_TARGET,
            (LAYOUT_DEPTH_STENCIL_WRITE, a)
                if a & ACCESS_DEPTH_STENCIL_WRITE != 0
                    && a & !(ACCESS_DEPTH_STENCIL_WRITE | ACCESS_DEPTH_STENCIL_READ) == 0 =>
            {
                SYNC_DEPTH_STENCIL
            }
            _ => continue,
        };
        // (Into the undefined layout: the next texture in that memory waits for what this names.)
        if t.sync[0] != stage && stages(t.sync[0]) & stage != 0 && plain(t) {
            t.sync[0] = stage;
            narrowed += 1;
        }
    }
    [(before - textures.len()) as u32, narrowed]
}

/// Whether `layout` is UNORDERED_ACCESS or a queue's own of it.
pub(crate) fn unordered_layout(layout: u32) -> bool {
    matches!(layout, LAYOUT_UNORDERED_ACCESS | 20 | 26)
}

/// Whether an entry `r` of a depth texture has shaders write it, before or after:
/// in unordered access by its layout or its access.
fn twin_written(r: &TextureRecord) -> bool {
    (0..2).any(|i| unordered_layout(r.layout[i]) || unordered_access(r.access[i]))
}

fn unordered_access(access: u32) -> bool {
    access != ACCESS_NO_ACCESS && access & ACCESS_UNORDERED_ACCESS != 0
}

/// Whether an entry `r` of a depth texture takes it into unordered access, where a twin the
/// card had no room for is asked for again: into the layout (the copy into the twin stands
/// there, whatever the access before), or by its access alone in one any use may have (no
/// copy stands there, and none is owed from the layout before).
fn twin_entered(r: &TextureRecord) -> bool {
    let [from, to] = r.layout.map(unordered_layout);
    !from && (to || unordered_access(r.access[1]) && !unordered_access(r.access[0]))
}

/// Whether an entry `r` leaves its texture where no command may write it:
/// in a layout the specification gives read accesses alone (GENERIC_READ,
/// DEPTH_STENCIL_READ, SHADER_RESOURCE, COPY_SOURCE, RESOLVE_SOURCE,
/// SHADING_RATE_SOURCE and the direct and compute queues' own of the
/// first, third and fourth), with no access but reads. Not the common
/// layouts: a copy may write a texture in one, and shaders may in a
/// queue's own.
fn left_read_only(r: &TextureRecord) -> bool {
    const READS: u32 = ACCESS_DEPTH_STENCIL_READ
        | ACCESS_SHADER_RESOURCE
        | ACCESS_COPY_SOURCE
        | ACCESS_RESOLVE_SOURCE
        | ACCESS_SHADING_RATE_SOURCE;
    matches!(r.layout[1], 1 | 5 | 6 | 7 | 9 | 11 | 19 | 21 | 22 | 25 | 27 | 28)
        && (r.access[1] == ACCESS_NO_ACCESS || r.access[1] & !READS == 0)
}

/// The pair a copy between depth texture `depth` and `twin` over the
/// subresources `sub` makes equal, as the list knows it
/// (`crate::host::HostList::twin_in`); none where it knows none.
fn twin_pair(depth: &crate::resource::HostTexture, twin: &crate::resource::Twin, sub: [u32; 6]) -> Option<twins::TwinSync> {
    let (depth_raw, colour_raw) = (depth.texture.as_raw() as usize, twin.colour.texture.as_raw() as usize);
    twins::TwinSync::for_copy(depth_raw, colour_raw, sub, depth.shape(), twin.plane.is_some())
}

/// With `LEONIDA_TWIN_READ_HOLD`, behind the title call `read` on `list`:
/// the pairs its entries leave equal with the depth texture in a layout
/// that holds reads alone are held (`twins`). Only where the call names
/// the depth texture once: no other entry of it says otherwise of a part.
/// And not a depth texture in the alias pool's heap: a draw into a texture
/// that has the same memory writes it without naming it.
fn hold_twins(list: &HostList, read: &Read) {
    for &place in &read.held {
        let (_, at, twin, sub) = &read.twins[place];
        let depth = &read.copies[*at];
        if depth.pooled() || read.says.iter().filter(|says| says.0 == *at).count() != 1 {
            continue;
        }
        if let Some(within) = twin_pair(depth, twin, *sub) {
            list.list.twins_hold(within);
        }
    }
}

/// Whether an entry `r` of a depth texture with a colour twin needs the
/// global barrier that orders the twin's uses (the module's notes): shaders
/// use the twin as unordered access, in that layout, and the copies between
/// the two stand at the entries into and out of it. An entry between the
/// depth texture's other layouts names all it orders itself.
fn twin_used(r: &TextureRecord) -> bool {
    const SHADERS: u32 = SYNC_ALL | SYNC_DRAW | SYNC_PIXEL_SHADING | SYNC_COMPUTE_SHADING | SYNC_ALL_SHADING;
    let any = |i: usize| {
        matches!(r.layout[i], 18 | 24)
            || r.layout[i] == LAYOUT_COMMON && r.access[i] == ACCESS_COMMON && r.sync[i] & SHADERS != 0
    };
    twin_written(r) || any(0) || any(1)
}

/// A wait of the layer's own: what follows it, and why.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    /// After the clamp's dispatch, before the executions read its scratch
    /// (`crate::indirect`).
    ClampAfter,
    /// Before a copy on the card (`crate::list` `copy_owned`, the texture
    /// and buffer copies of memory the GPU owns).
    CopyBefore,
    /// Before a copy on the card whose source shaders may have written,
    /// behind the legacy UAV barrier there ([`card_copy_before`]: a list's
    /// constants on the card, a prelude's fills, the copies back of
    /// readback objects), with `LEONIDA_COPY_SOURCE_BARRIER`.
    CardCopyBefore,
    /// Between the two copies through a list buffer of `copy_owned`.
    CopyBetween,
    /// After a copy on the card.
    CopyAfter,
    /// Before an indirect draw of the lit windows of distant buildings
    /// ([`is_far_windows`]).
    FarWindows,
    /// Before the byte dump's copies (`LEONIDA_DUMP_DRAW_BYTES`).
    #[cfg(feature = "diagnostics")]
    Dump,
}

impl Wait {
    /// The global barrier it is: from the accesses that may have written
    /// what follows reads, to the access that follows.
    /// - After the clamp: its compute writes before; the fetch after.
    /// - Before a copy: earlier accesses, including copies and uploads
    ///   recorded outside this helper; the copy after, named by its sync.
    /// - Between the two copies through a list buffer: the first copy's
    ///   read of a range the second writes.
    /// - After a copy: its reads and writes before; anything after.
    /// - Before the distant windows: their culling's writes before; the
    ///   fetch of the arguments and the shaders' reads after.
    /// - Before the dump's copies: anything before; the copies after.
    ///
    /// A global barrier whose access before is any (COMMON) has any after:
    /// D3D12 refuses another (the list does not close; vkd3d-proton takes
    /// it), so such a wait names what follows by its sync.
    ///
    /// Not so before a copy, with `LEONIDA_COPY_SOURCE_BARRIER` (on by
    /// default): there [`COPY_SOURCE_WAIT`]. ALL / COMMON to COPY / COMMON
    /// orders nothing on NVIDIA: on an RTX 4070 Laptop every one of 16,384
    /// copies behind it read a counter before the atomic writes of the
    /// dispatch ahead (`device_copy_source_tests`; COMMON after with ALL
    /// after, [`FULL`], orders them). The wait after a copy keeps COMMON
    /// after, with ALL after: an indirect dispatch fetching the copied
    /// arguments behind it found them in all 4,096 cases on the same card
    /// (4,095 of 4,096 did not, with no barrier).
    fn global(self) -> Global {
        if crate::perf_flags::deep_barriers() > 0 {
            match self {
                Wait::CopyBefore => return BUFFERS_BEFORE_COPY,
                Wait::CopyAfter => return BUFFERS_AFTER_COPY,
                _ => {}
            }
        }
        self.global_with(crate::perf_flags::copy_source_barrier())
    }

    /// [`Wait::global`], with `LEONIDA_COPY_SOURCE_BARRIER` on or off
    /// (`copy_source`). Off, [`Wait::CardCopyBefore`] is not recorded
    /// ([`card_copy_before`]); its value is the same.
    fn global_with(self, copy_source: bool) -> Global {
        match self {
            Wait::ClampAfter => Global {
                sync: [SYNC_COMPUTE_SHADING, SYNC_EXECUTE_INDIRECT],
                access: [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT],
            },
            Wait::CopyBefore if copy_source => COPY_SOURCE_WAIT,
            Wait::CopyBefore => Global { sync: [SYNC_ALL, SYNC_COPY], access: [ACCESS_COMMON, ACCESS_COMMON] },
            Wait::CardCopyBefore => CARD_COPY_WAIT,
            Wait::CopyBetween => Global { sync: [SYNC_COPY, SYNC_COPY], access: [ACCESS_COPY_SOURCE, ACCESS_COPY_DEST] },
            Wait::CopyAfter => Global { sync: [SYNC_COPY, SYNC_ALL], access: [ACCESS_COPY_SOURCE | ACCESS_COPY_DEST, ACCESS_COMMON] },
            Wait::FarWindows => Global {
                sync: [SYNC_COMPUTE_SHADING, SYNC_EXECUTE_INDIRECT | SYNC_ALL_SHADING],
                access: [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT | ACCESS_SHADER_RESOURCE],
            },
            #[cfg(feature = "diagnostics")]
            Wait::Dump if copy_source => COPY_SOURCE_WAIT,
            #[cfg(feature = "diagnostics")]
            Wait::Dump => Global { sync: [SYNC_ALL, SYNC_COPY], access: [ACCESS_COMMON, ACCESS_COMMON] },
        }
    }

    #[cfg(feature = "diagnostics")]
    fn name(self) -> &'static str {
        match self {
            Wait::ClampAfter => "after a clamp",
            Wait::CopyBefore => "before a copy on the card",
            Wait::CardCopyBefore => "before a copy on the card of what shaders wrote",
            Wait::CopyBetween => "between the copies through a list buffer",
            Wait::CopyAfter => "after a copy on the card",
            Wait::FarWindows => "before a draw of distant windows",
            Wait::Dump => "before the dump's copies of the draw above",
        }
    }

    #[cfg(feature = "diagnostics")]
    fn site(self) -> usize {
        match self {
            Wait::ClampAfter => stats::SITE_CLAMP_AFTER,
            Wait::CopyBefore => stats::SITE_COPY_BEFORE,
            Wait::CardCopyBefore => stats::SITE_CARD_COPY_BEFORE,
            Wait::CopyBetween => stats::SITE_COPY_BETWEEN,
            Wait::CopyAfter => stats::SITE_COPY_AFTER,
            Wait::FarWindows => stats::SITE_FAR_WINDOWS,
            Wait::Dump => stats::SITE_DUMP,
        }
    }
}

/// Whether a program is the pixel shader of the distant buildings' lit
/// windows (asked once a pipeline: `HostPipeline::far_windows`).
///
/// Their culling, a dispatch, writes what the draw after it reads twice: as
/// its indirect arguments and from its shaders. The title's own barrier does
/// not name both, which a console's caches forgive; on a PC the draw could
/// start with last frame's instances or none, and the windows stood white or
/// flashed at night. [`Wait::FarWindows`] goes ahead of each such draw
/// (`crate::draw` `State::execute_indirect`), of no other. Adapted from a
/// GPL-3.0-or-later port (docs/credits.md).
pub(crate) fn is_far_windows(stage: &str, hash: &str) -> bool {
    stage == "pixel" && hash.eq_ignore_ascii_case("a09dcf112c9345a7")
}

/// `LEONIDA_FAR_WINDOWS_WAIT` (on; `0`: the title's barriers alone).
pub(crate) fn far_windows_wait() -> bool {
    far_windows().0
}

/// Whether the distant windows wait, and at every draw (`each`, as in 2.2.0; else [`far_windows_wait_due`]). Read once,
/// at the first such draw.
fn far_windows() -> (bool, bool) {
    static HOW: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    *HOW.get_or_init(|| {
        const NAME: &str = "LEONIDA_FAR_WINDOWS_WAIT";
        let each = std::env::var(NAME).is_ok_and(|v| v.trim().eq_ignore_ascii_case("each"));
        let on = each || leonida_core::switch::on_by_default(NAME);
        tracing::info!(on, each, "distant windows: a wait for their culling before their indirect draws (LEONIDA_FAR_WINDOWS_WAIT)");
        (on, each)
    })
}

/// Whether a draw of distant windows into the host list `list` waits for their culling ([`Wait::FarWindows`]), where
/// `waited` is the list whose draws are behind such a wait, with no dispatch since (0: none), and is kept so. The title
/// draws the windows in some tens of draws one after another, and each wait lets the card run dry of the draws before
/// it. `LEONIDA_FAR_WINDOWS_WAIT=each`: at every draw, as in 2.2.0. The draws and the waits are said at 1,024 draws and
/// each time they double. Adapted from a GPL-3.0-or-later port (docs/credits.md).
pub(crate) fn far_windows_wait_due(waited: &mut u64, list: u64) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static SEEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let due = far_windows().1 || *waited != list;
    *waited = list;
    let draws = SEEN[0].fetch_add(1, Relaxed) + 1;
    let waits = SEEN[1].fetch_add(u64::from(due), Relaxed) + u64::from(due);
    if draws >= 1 << 10 && draws.is_power_of_two() {
        tracing::info!(draws, waits, "distant windows: their draws so far, and the waits for their culling ahead of them");
    }
    due
}

/// [`Wait::CopyBefore`] on `list`, ahead of one buffer copy that
/// [`wait_behind_copy`] follows on every path. With
/// `LEONIDA_COPY_BATCH_BARRIERS`, behind another such copy with no command
/// between, the wait between the two alone ([`Recorder::next_copy`]).
pub(crate) fn wait_ahead_of_copy(list: &HostList) {
    if crate::perf_flags::copy_batch_barriers() && list.list.next_copy() {
        list.noted_barrier();
        #[cfg(feature = "diagnostics")]
        {
            list.note_op(|| format!("wait (ours, between two copies): global {}", recorder::COPY_NEXT.text()));
            recorded(list, stats::SITE_COPY_BETWEEN);
            crate::passes::by(stats::SITE_COPY_BETWEEN);
        }
        return;
    }
    wait(list, Wait::CopyBefore);
}

/// [`Wait::CopyAfter`] on `list`, behind the copy [`wait_ahead_of_copy`] was
/// ahead of; with `LEONIDA_COPY_BATCH_BARRIERS` put off to the next command.
pub(crate) fn wait_behind_copy(list: &HostList) {
    if crate::perf_flags::copy_batch_barriers() {
        list.noted_barrier();
        list.list.owe_copy(Wait::CopyAfter.global());
    } else {
        wait(list, Wait::CopyAfter);
    }
}

/// Records the wait `wait` of the layer's own into `list`: its global
/// barrier ([`Wait::global`]).
pub(crate) fn wait(list: &HostList, wait: Wait) {
    list.noted_barrier();
    #[cfg(feature = "diagnostics")]
    {
        let line = || format!("wait (ours, {}): global {}", wait.name(), wait.global().text());
        if wait == Wait::Dump {
            // (Not the dump's draw's number for what follows.)
            crate::capture::keep_last_op(|| list.note_op(line));
        } else {
            list.note_op(line);
        }
        recorded(list, wait.site());
    }
    #[cfg(feature = "diagnostics")]
    crate::passes::by(wait.site());
    list.list.barrier(&[wait.global()], &[]);
}

/// A barrier for everything ([`FULL`]), of the layer's own: what comes behind it starts once all that was recorded and sent
/// before it is done.
pub(crate) fn everything(list: &HostList) {
    list.noted_barrier();
    #[cfg(feature = "diagnostics")]
    list.note_op(|| format!("wait (ours, for everything): global {}", FULL.text()));
    list.list.barrier(&[FULL], &[]);
}

/// Before a copy on the card from a buffer the list's shaders, or those of
/// lists ahead of it in the submission, may have written, behind the
/// legacy UAV barrier recorded there: [`Wait::CardCopyBefore`], with
/// `LEONIDA_COPY_SOURCE_BARRIER` (on by default; with `0`, nothing, as in
/// 2.0.5).
///
/// A legacy UAV barrier waits for earlier unordered accesses before later
/// ones, shader stage to shader stage; a copy is no shader stage, so the
/// copy behind it may start, and read, before the dispatch ahead has
/// written. Of 16,384 copies of a counter behind the atomic writes of a
/// dispatch and a legacy UAV barrier, 16,375 read it early on an RTX 3090
/// (driver 621.40) and all 16,384 on an RTX 4070 Laptop (16,384 too with a
/// draw's pixels writing); none behind this wait (`device_copy_source_tests`;
/// WARP shows some early only with no barrier at all).
///
/// Once per draw or dispatch at most: a list owes the wait from its start
/// and from each bind of a title draw or dispatch
/// (`HostList::owe_card_copy_wait`, called by `crate::draw` `State::bind`,
/// where the draw's constants are copied), and pays it at its first card
/// copy after that. The copies of one bind thus wait once, and copies with
/// no draw or dispatch between them once.
pub(crate) fn card_copy_before(list: &HostList) {
    if crate::perf_flags::copy_source_barrier() && list.take_card_copy_wait() {
        wait(list, Wait::CardCopyBefore);
    }
}

/// [`card_copy_before`] on `list`, a list of the layer's own (a prelude, the
/// copies behind a submission's lists): once a list, so always. Counted
/// with the waits on host lists (diagnostics). A list without
/// `ID3D12GraphicsCommandList7` (none on a device the layer runs on, which
/// has enhanced barriers) gets nothing, said once.
pub(crate) fn card_copy_before_on(list: &ID3D12GraphicsCommandList) {
    if !crate::perf_flags::copy_source_barrier() {
        return;
    }
    match list.cast::<ID3D12GraphicsCommandList7>() {
        Ok(list7) => {
            #[cfg(feature = "diagnostics")]
            {
                stats::add(stats::SITE_CARD_COPY_BEFORE, 1);
                crate::passes::by(stats::SITE_CARD_COPY_BEFORE);
            }
            record(&list7, &[Wait::CardCopyBefore.global()], &[]);
        }
        Err(e) => {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                tracing::warn!(%e, "barriers: a list of ours without ID3D12GraphicsCommandList7: no wait before its copies of what shaders wrote (said once)")
            });
        }
    }
}

/// One `Barrier` call of the global barriers `globals` and the texture
/// barriers `textures` (not both empty), a group of each kind there is.
pub(crate) fn record(list7: &ID3D12GraphicsCommandList7, globals: &[Global], textures: &[Texture]) {
    let mut groups = [D3D12_BARRIER_GROUP::default(), D3D12_BARRIER_GROUP::default()];
    let mut count = 0;
    if !globals.is_empty() {
        groups[count] = D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_GLOBAL,
            NumBarriers: globals.len() as u32,
            Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: globals.as_ptr().cast() },
        };
        count += 1;
    }
    if !textures.is_empty() {
        groups[count] = D3D12_BARRIER_GROUP {
            Type: D3D12_BARRIER_TYPE_TEXTURE,
            NumBarriers: textures.len() as u32,
            Anonymous: D3D12_BARRIER_GROUP_0 { pTextureBarriers: textures.as_ptr().cast() },
        };
        count += 1;
    }
    // SAFETY: an open list; `Global` has `D3D12_GLOBAL_BARRIER`'s layout
    // and `Texture` `D3D12_TEXTURE_BARRIER`'s, the barriers outlive the
    // call, and the textures they borrow are held by the caller.
    unsafe { list7.Barrier(&groups[..count]) };
}

/// A title call `(count, groups)` on `list`: read, and recorded as one
/// `Barrier` call of its buffer entries as global barriers (those
/// ordering execute-indirect widened for the clamp's read,
/// [`Read::widen`]) and its texture entries as texture barriers (nothing
/// when no entry is left), with the copies of depth textures' twins ahead
/// of and behind it ([`Read::twins`]). The list is told what the entries
/// say of each texture (`HostList::stated`). Whether an entry orders
/// execute-indirect after it.
pub(crate) fn title_groups(list: &HostList, count: u32, groups: *const u8) -> bool {
    thread_local! {
        static READ: std::cell::RefCell<Read> = Default::default();
    }
    READ.with_borrow_mut(|read| {
        read.deep = crate::perf_flags::deep_barriers();
        self::read(count, groups, read);
        read.widen();
        read.host_access();
        read.coalesce_globals_if(crate::perf_flags::opt_barrier_coalesce());
        #[cfg(feature = "diagnostics")]
        list.note_op(|| {
            let recorded = if read.kept.is_empty() && read.textures.is_empty() {
                "nothing recorded".to_owned()
            } else {
                format!(
                    "one Barrier call of {} global and {} texture barriers ({} twins given their depth textures, {} depth textures their twins)",
                    read.kept.len(),
                    read.textures.len(),
                    read.twins.iter().filter(|t| t.0).count(),
                    read.twins.iter().filter(|t| !t.0).count(),
                )
            };
            describe(count, groups, read, &recorded)
        });
        #[cfg(feature = "diagnostics")]
        stated(list, read);
        // The copies into twins the list owes that cannot wait behind this call go ahead of all it records.
        let unreached = duetwins::ahead_of(list, read);
        for (slot, resource, at, layout) in read.let_go.drain(..) {
            crate::rr::gbuffer::copy_let_go(list, slot, resource, &read.copies[at], layout);
        }
        if crate::poolheap::watch::on() {
            watched(list.id(), read);
        }
        for (texture, &(at, says)) in read.textures.iter().zip(&read.says) {
            list.stated(&read.copies[at], texture.sub, texture.layout[1], says);
        }
        // (Ahead of the copies too: what this call discards is no longer equal.)
        list.list.discarded(&read.textures);
        // (And a depth texture it names is held for reads no longer; nor is any
        // where not all it says was read.)
        list.list.named(&read.textures);
        if read.unread {
            list.list.twins_let_go();
        }
        let counted = twins::read_hold();
        for (place, (_, at, twin, sub)) in read.twins.iter().enumerate().filter(|(_, t)| !t.0) {
            if counted {
                twins::asked(twin_pair(&read.copies[*at], twin, *sub), &list.list.twins());
            }
            if unreached.contains(&place) {
                duetwins::out_unreached(list, &read.copies[*at], twin);
                continue;
            }
            list.twin_out(&read.copies[*at], twin, *sub);
        }
        for (at, resource, sub) in &read.lit {
            crate::lamp_maps::light(list, *resource, &read.copies[*at], *sub);
        }
        // (Left out entries would move the others' places, and one left out
        // may be what ends a picked texture's chain.)
        let zeros = !read.zeroed.is_empty();
        if read.deep > 0 && !zeros {
            recorder::title_call(refine(&mut read.textures, read.deep));
        }
        if !(read.kept.is_empty() && read.textures.is_empty()) {
            if !read.kept.is_empty() {
                list.noted_barrier();
            }
            #[cfg(feature = "diagnostics")]
            crate::passes::by(stats::SITE_TITLE);
            if zeros {
                zeros::record_zeroed(&list.list, &mut read.kept, &mut read.textures, &read.zeroed);
            } else if read.deep > 0 && read.twins.is_empty() && read.lit.is_empty() {
                list.list.owe(&read.kept, &read.textures);
            } else {
                list.list.barrier(&read.kept, &read.textures);
            }
            #[cfg(feature = "diagnostics")]
            recorded(list, stats::SITE_TITLE);
        }
        for (_, at, twin, sub) in read.twins.iter().filter(|t| t.0) {
            if counted {
                twins::asked(twin_pair(&read.copies[*at], twin, *sub), &list.list.twins());
            }
            if duetwins::wait(list, &read.copies[*at], twin, *sub) {
                continue;
            }
            list.twin_in(&read.copies[*at], twin, *sub);
        }
        if !read.held.is_empty() {
            hold_twins(list, read);
        }
        // (The list holds the textures from here: `HostList::stated`.)
        read.textures.clear();
        read.copies.clear();
        read.twins.clear();
        read.lit.clear();
        read.held.clear();
        read.orders_indirect
    })
}

/// The title's wait between a dispatch that writes what an indirect call is to do and that call, put off in `list` as its
/// barrier calls are ([`Recorder::owe`]): for another module's test.
#[cfg(test)]
pub(crate) fn owe_an_indirect_call_its_wait(list: &HostList) -> Global {
    let wait = Global {
        sync: [SYNC_COMPUTE_SHADING, SYNC_EXECUTE_INDIRECT | SYNC_ALL_SHADING],
        access: [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT | ACCESS_SHADER_RESOURCE],
    };
    assert!(wait.orders_indirect());
    list.list.owe(&[wait], &[]);
    wait
}

/// Tells `crate::poolheap::watch` what a call recorded in list `list` says of the
/// alias pool's members: ahead of the rest, what it is done with and what it takes
/// anew.
fn watched(list: u64, read: &Read) {
    use crate::poolheap::watch;
    let textures = || read.textures.iter().zip(&read.says).map(|(t, &(at, _))| (t, &read.copies[at])).filter(|(_, copy)| copy.pooled());
    for (_, copy) in textures().filter(|(t, _)| t.layout.contains(&LAYOUT_UNDEFINED)) {
        watch::texture(list, &copy.texture, LAYOUT_UNDEFINED);
    }
    for &(at, access) in &read.buffers {
        watch::buffer(list, at, access);
    }
    for (t, copy) in textures() {
        watch::texture(list, &copy.texture, t.layout[1]);
    }
}

/// A legacy transition of the title's (`ResourceBarrier`) of title texture
/// `resource` from state `before` to `after`, of one subresource or all
/// (`u32::MAX`): the texture barrier between the layouts the specification
/// gives the two states, with every access either holds, recorded as a
/// title entry is ([`title_groups`]). A title texture is driven by
/// enhanced barriers alone.
pub(crate) fn title_transition(list: &HostList, resource: usize, subresource: u32, before: u32, after: u32) {
    title_transitions(list, &[(resource, subresource, before, after)]);
}

/// [`title_transition`] for each of `each` (title texture, subresource,
/// state before, state after), the transitions of one barrier call of the
/// title's, in one texture group: one host barrier call where one per
/// transition made the card drain at each (`LEONIDA_BARRIER_GROUPS`,
/// `crate::perf_flags::barrier_groups`). From another port (docs/credits.md).
pub(crate) fn title_transitions(list: &HostList, each: &[(usize, u32, u32, u32)]) {
    if each.is_empty() {
        return;
    }
    let records: Vec<TextureRecord> = each
        .iter()
        .map(|&(resource, subresource, before, after)| transition_record(resource, subresource, before, after))
        .collect();
    let count = u32::try_from(records.len()).unwrap_or(u32::MAX);
    let group = Group { kind: GROUP_TEXTURE, count, records: records.as_ptr().cast() };
    title_groups(list, 1, std::ptr::from_ref(&group).cast());
}

/// For the tests of a depth texture's twin (`crate::resource::latetwin`): the copies
/// between texture and twin a call asks for that takes `resource` from state `before`
/// to `after`; `true`: into the twin.
#[cfg(test)]
pub(crate) fn test_twin_copies(resource: usize, before: u32, after: u32) -> Vec<bool> {
    let record = transition_record(resource, u32::MAX, before, after);
    let group = Group { kind: GROUP_TEXTURE, count: 1, records: std::ptr::from_ref(&record).cast() };
    let mut read = Read::default();
    self::read(1, std::ptr::from_ref(&group).cast(), &mut read);
    read.twins.iter().map(|t| t.0).collect()
}

/// The texture barrier a legacy transition of the title's stands for
/// ([`title_transition`]).
fn transition_record(resource: usize, subresource: u32, before: u32, after: u32) -> TextureRecord {
    TextureRecord {
        sync: [SYNC_ALL, SYNC_ALL],
        access: [ACCESS_COMMON, ACCESS_COMMON],
        layout: [state_layout(before), state_layout(after)],
        resource,
        sub: [subresource, 0, 0, 0, 0, 0],
        flags: 0,
        _pad: 0,
    }
}

/// The global barrier that goes beside the legacy UAV barrier standing for a
/// title's legacy barrier that names a buffer (`crate::list` `barrier`),
/// under the bits `bits` of `LEONIDA_CONSTANTS_CBV`: with bit 1, where
/// shaders read constants through constant buffer views, [`FULL`]. A UAV
/// barrier orders shader writes before later unordered access, not before a
/// read through the constant cache; nor does it name any other access the
/// title's barrier may have moved the buffer to.
fn buffer_barrier_global(bits: u32) -> Option<Global> {
    (bits & leonida_shader::emit::CBV_VIEWS != 0).then_some(FULL)
}

/// What a title's legacy barrier call records for the buffers it names
/// (`crate::list` `barrier`), under the bits `bits` of
/// `LEONIDA_CONSTANTS_CBV`: where it names one (`named_buffer`), a legacy
/// UAV barrier (buffers have host copies, not resources a barrier can
/// name: it waits for every shader write before it) and
/// [`buffer_barrier_global`]'s global barrier ([`buffer_wait`]); nothing
/// where it names none.
pub(crate) fn buffer_waits(named_buffer: bool, bits: u32) -> (bool, Option<Global>) {
    (named_buffer, buffer_barrier_global(bits).filter(|_| named_buffer))
}

/// [`buffer_waits`]' global barrier `global` on `list`, behind the legacy
/// barriers of the title's call.
pub(crate) fn buffer_wait(list: &HostList, global: Global) {
    let global = if global == FULL && crate::perf_flags::deep_barriers() > 0 { BUFFERS } else { global };
    #[cfg(feature = "diagnostics")]
    {
        list.note_op(|| format!("wait (ours, after a title barrier on buffers): global {}", global.text()));
        other_barrier(list);
    }
    list.list.barrier(&[global], &[]);
}

/// The title's wait for earlier work (pipeline sync 0x420) on `list`: a
/// global barrier ALL / COMMON to ALL / COMMON.
pub(crate) fn sync_wait(list: &HostList) {
    list.noted_barrier();
    #[cfg(feature = "diagnostics")]
    crate::passes::by(stats::SITE_SYNC);
    list.list.barrier(&[FULL], &[]);
    #[cfg(feature = "diagnostics")]
    recorded(list, stats::SITE_SYNC);
}

/// A full barrier of ours on `list`, `why` for diagnostics: ALL / COMMON to
/// ALL / COMMON, as [`sync_wait`]'s.
pub(crate) fn full(list: &HostList, why: &'static str) {
    list.noted_barrier();
    #[cfg(feature = "diagnostics")]
    {
        list.note_op(|| format!("wait (ours, {why}): global {}", FULL.text()));
        other_barrier(list);
    }
    #[cfg(not(feature = "diagnostics"))]
    let _ = why;
    list.list.barrier(&[FULL], &[]);
}

/// The title's wait for earlier work as [`sync_wait`] records it, into
/// `list`, a list of ours; the error of its cast to
/// `ID3D12GraphicsCommandList7` if that fails (the host device's lists
/// have the interface, `crate::host` `enhanced_barriers`).
pub(crate) fn sync_on(list: &ID3D12GraphicsCommandList) -> windows::core::Result<()> {
    record(&list.cast()?, &[FULL], &[]);
    Ok(())
}

/// [`Wait::CopyAfter`] on `list`, a list of ours: what copies ahead of it
/// wrote is there for whatever comes after (`crate::host`'s uploads ahead of
/// a submission's lists). Its error as [`sync_on`]'s.
pub(crate) fn copy_after_on(list: &ID3D12GraphicsCommandList) -> windows::core::Result<()> {
    record(&list.cast()?, &[Wait::CopyAfter.global()], &[]);
    Ok(())
}

/// What `crate::barriers` keeps of a host list's draws and barrier calls
/// (`crate::host::HostList::barrier_marks`), for the list numbered `id`
/// ([`HostList::id`]): taken anew when the number is not the list's now.
#[cfg(feature = "diagnostics")]
#[derive(Default)]
pub(crate) struct Marks {
    id: u64,
    /// A key of the target set of the list's last draw, and the barrier
    /// calls recorded since ([`drawn`]).
    targets: u64,
    since_draw: u32,
    /// Barrier calls of any kind recorded into the list ([`recorded`],
    /// [`other_barrier`]).
    calls: u64,
    /// The title's barrier calls ordering execute-indirect after them, and
    /// its syncs 0x420 ([`title_ordered_indirect`]).
    ordering: u64,
    /// The layout the title's barriers in this list last stated of each
    /// texture they named ([`stated`]): of the whole texture, or none where
    /// its last entry named a range of subresources.
    stated: std::collections::HashMap<usize, Option<u32>>,
    /// The uses in this list of textures no barrier of the list had named,
    /// each its texture, the host state the use needs and the use's place
    /// in the code: counted when the list is submitted ([`submitted`]).
    pending: Vec<(usize, u32, (&'static str, u32))>,
}

#[cfg(feature = "diagnostics")]
fn marks(list: &HostList) -> std::sync::MutexGuard<'_, Marks> {
    let mut marks = list.barrier_marks();
    let id = list.id();
    if marks.id != id {
        *marks = Marks { id, ..Default::default() };
    }
    marks
}

/// Diagnostics: the layouts a title call states of its textures are kept
/// for the list ([`Marks::stated`]), for [`used`] and
/// [`submitted`]. (A texture a call names both whole and by a range counts
/// as named by the range: the call's order between the two is not kept.)
#[cfg(feature = "diagnostics")]
fn stated(list: &HostList, read: &Read) {
    if read.told.is_empty() && read.ranged_named.is_empty() {
        return;
    }
    let mut marks = marks(list);
    for &(resource, after) in &read.told {
        marks.stated.insert(resource, Some(after));
    }
    for &resource in &read.ranged_named {
        marks.stated.insert(resource, None);
    }
}

/// The host states a texture in layout `layout` (a `D3D12_BARRIER_LAYOUT`)
/// may be used in, by the enhanced barriers specification's table of the
/// accesses each layout is compatible with: shader reads 0x40 | 0x80, depth
/// read 0x20 and write 0x10, render target 0x4, unordered access 0x8, copy
/// destination 0x400 and source 0x800, resolve destination 0x1000 and
/// source 0x2000; as the host has the title's layout ([`side`]). A layout
/// not in the table holds none.
#[cfg(feature = "diagnostics")]
fn layout_holds(layout: u32) -> u32 {
    const SHADER: u32 = 0x40 | 0x80;
    match layout {
        // COMMON; GENERIC_READ.
        0 => SHADER | 0x400 | 0x800,
        1 => SHADER | 0x800,
        // RENDER_TARGET, UNORDERED_ACCESS, DEPTH_STENCIL_WRITE and _READ,
        // SHADER_RESOURCE, COPY_SOURCE, COPY_DEST, RESOLVE_SOURCE and _DEST.
        2 => 0x4,
        3 => 0x8,
        4 => 0x10 | 0x20,
        5 => 0x20,
        // (GENERIC_READ on the host, [`side`].)
        6 => SHADER | 0x800,
        7 => 0x800,
        8 => 0x400,
        9 => 0x2000,
        10 => 0x1000,
        // The back buffer handed to the display: the common layout on the
        // host ([`side`]).
        31 => SHADER | 0x400 | 0x800,
        // The direct queue's COMMON, GENERIC_READ, UNORDERED_ACCESS,
        // SHADER_RESOURCE, COPY_SOURCE, COPY_DEST.
        18 => SHADER | 0x400 | 0x800 | 0x8,
        19 => SHADER | 0x800 | 0x20 | 0x2000,
        20 => 0x8,
        21 => SHADER,
        22 => 0x800,
        23 => 0x400,
        _ => 0,
    }
}

/// Diagnostics: a command of the title's in `list` uses title texture
/// `resource` in a way that needs host state `wanted` (the legacy state of
/// the use: a target, a depth target read or written, a shader's read or
/// unordered access, a copy's or resolve's side), at `at` in the code.
/// Counted by what the title's own barriers said of the texture
/// ([`stats::Moved`]): the layer records no layout change for the use, so
/// the layout the title states must hold it. With a barrier of the texture
/// in the list already, by that; else when the list is submitted
/// ([`submitted`]), by the barriers of the lists submitted before it: the
/// title states a list's first use of a texture in a list of its own,
/// recorded when the lists are submitted and submitted ahead of them
/// (`gctx_barrier_record_transition`'s first uses).
#[cfg(feature = "diagnostics")]
pub(crate) fn used(list: &HostList, resource: usize, wanted: u32, at: &'static std::panic::Location<'static>) {
    use stats::Moved;
    let site = (at.file(), at.line());
    let said = {
        let mut marks = marks(list);
        let Some(&said) = marks.stated.get(&resource) else {
            marks.pending.push((resource, wanted, site));
            return;
        };
        said
    };
    count_move(said, wanted, site, [Moved::Stated, Moved::Other, Moved::Ranged]);
}

/// Diagnostics: `list` is submitted, in the title's order. Its uses of
/// textures no barrier of its own had named ([`used`]) are counted
/// by what the lists submitted before it said, and what its own barriers
/// say is kept for the lists after it ([`stats::NAMED`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn submitted(list: &HostList) {
    use stats::Moved;
    let (pending, stated) = {
        let mut marks = marks(list);
        let stated: Vec<(usize, Option<u32>)> = marks.stated.iter().map(|(&r, &s)| (r, s)).collect();
        (std::mem::take(&mut marks.pending), stated)
    };
    if pending.is_empty() && stated.is_empty() {
        return;
    }
    let said: Vec<Option<Option<u32>>> = {
        let mut named = stats::NAMED.lock().unwrap_or_else(|e| e.into_inner());
        let named = named.get_or_insert_with(Default::default);
        let said = pending.iter().map(|p| named.get(&p.0).copied()).collect();
        named.extend(stated);
        said
    };
    for (&(_, wanted, site), said) in pending.iter().zip(said) {
        match said {
            Some(said) => count_move(said, wanted, site, [Moved::EarlierStated, Moved::EarlierOther, Moved::EarlierRanged]),
            None => count_move(None, wanted, site, [Moved::Never; 3]),
        }
    }
}

/// One use counted ([`stats::MOVED`]): `said`, the layout
/// the title's last barrier left the whole texture in (none: it named a
/// range), holds host state `wanted`, does not, or is none, as `classes`.
#[cfg(feature = "diagnostics")]
fn count_move(said: Option<u32>, wanted: u32, site: (&'static str, u32), classes: [stats::Moved; 3]) {
    // (The common state, no bit: held by the common layouts alone.)
    let holds = |layout: u32| {
        if wanted == 0 { matches!(layout, 0 | 18) } else { layout_holds(layout) & wanted == wanted }
    };
    let class = match said {
        Some(layout) if holds(layout) => classes[0],
        Some(layout) => {
            let mut other = stats::MOVED_OTHER.lock().unwrap_or_else(|e| e.into_inner());
            *other.get_or_insert_with(Default::default).entry((layout, wanted)).or_insert(0) += 1;
            classes[1]
        }
        None => classes[2],
    };
    let mut moved = stats::MOVED.lock().unwrap_or_else(|e| e.into_inner());
    moved.get_or_insert_with(Default::default).entry(site).or_insert([0; 7])[class as usize] += 1;
}

/// A host barrier call of site `site` was recorded into `list`.
#[cfg(feature = "diagnostics")]
pub(crate) fn recorded(list: &HostList, site: usize) {
    stats::add(site, 1);
    let mut marks = marks(list);
    marks.since_draw += 1;
    marks.calls += 1;
}

/// A barrier call of no site above was recorded into `list` (the title's
/// legacy barriers): for [`epochs`] only.
#[cfg(feature = "diagnostics")]
pub(crate) fn other_barrier(list: &HostList) {
    marks(list).calls += 1;
}

/// A title barrier call with an entry ordering execute-indirect after it,
/// or a sync 0x420, was recorded into `list`: for [`epochs`].
#[cfg(feature = "diagnostics")]
pub(crate) fn title_ordered_indirect(list: &HostList) {
    marks(list).ordering += 1;
}

/// The barrier calls of any kind recorded into `list` so far, and the
/// title's calls ordering execute-indirect ([`Marks`]): what
/// `crate::draw::State`'s count of unordered views compares.
#[cfg(feature = "diagnostics")]
pub(crate) fn epochs(list: &HostList) -> (u64, u64) {
    let marks = marks(list);
    (marks.calls, marks.ordering)
}

/// A draw into the target set `targets` (a key of its handles) is
/// recorded into `list`: the barrier calls recorded since the list's last
/// draw into the same set are counted (each may end a render pass that
/// the draws could have shared).
#[cfg(feature = "diagnostics")]
pub(crate) fn drawn(list: &HostList, targets: u64) {
    let mut marks = marks(list);
    if marks.targets == targets {
        stats::add(stats::BETWEEN_DRAWS, u64::from(marks.since_draw));
    }
    marks.targets = targets;
    marks.since_draw = 0;
}

/// What orders the record of an indirect execution of the title's own
/// record on the host (counted).
#[cfg(feature = "diagnostics")]
pub(crate) enum Execution {
    /// Unclamped, the record in an unordered access range bound earlier in
    /// its host list; whether a title barrier ordering execute-indirect
    /// stands after the last such bind.
    Bound(bool),
    /// Unclamped, the record bound as a UAV nowhere earlier in its host
    /// list (written in another list, or not by a shader).
    Elsewhere,
    /// Clamped (the clamp reads the record in a shader).
    Clamped,
}

/// An indirect execution of the title's record, `first` of its host list.
#[cfg(feature = "diagnostics")]
pub(crate) fn execution(e: Execution, first: bool) {
    stats::add(
        match e {
            Execution::Bound(true) => stats::INDIRECT_BOUND_ORDERED,
            Execution::Bound(false) => stats::INDIRECT_BOUND_OPEN,
            Execution::Elsewhere => stats::INDIRECT_ELSEWHERE,
            Execution::Clamped => stats::INDIRECT_CLAMPED,
        },
        1,
    );
    if first {
        stats::add(stats::INDIRECT_FIRST, 1);
    }
}

/// A command binding an unordered access view that a command which may
/// store bound earlier in its host list, with no barrier call between
/// (`indirect`: an indirect execution), counted.
#[cfg(feature = "diagnostics")]
pub(crate) fn unordered(indirect: bool) {
    stats::add(if indirect { stats::UNORDERED_INDIRECT } else { stats::UNORDERED_OTHER }, 1);
}

/// A pipeline sync of the title's: vt+0x418 (`cache`, a cache write-back
/// or invalidate) or vt+0x420 (a wait for earlier work), counted and noted.
#[cfg(feature = "diagnostics")]
pub(crate) fn sync_seen(list: &HostList, cache: bool, flags: u32, control: u32, recorded: &str) {
    stats::add(if cache { stats::SYNC_418 } else { stats::SYNC_420 }, 1);
    list.note_op(|| {
        format!(
            "pipeline sync {} flags {flags:#x} control {control:#x}: {recorded}",
            if cache { "0x418 (caches)" } else { "0x420 (wait for earlier work)" }
        )
    });
}

#[cfg(test)]
mod coalesce_tests {
    use super::{
        ACCESS_COMMON, ACCESS_CONSTANT_BUFFER, ACCESS_COPY_DEST, ACCESS_COPY_SOURCE, ACCESS_INDEX_BUFFER,
        ACCESS_INDIRECT_ARGUMENT, ACCESS_SHADER_RESOURCE, ACCESS_UNORDERED_ACCESS, FULL, Global, Read, SYNC_ALL,
        SYNC_ALL_SHADING, SYNC_COMPUTE_SHADING, SYNC_COPY, SYNC_EXECUTE_INDIRECT,
    };

    #[test]
    fn duplicate_global_barriers_collapse_to_one() {
        let g = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
        };
        let mut read = Read { kept: vec![g; 32], ..Default::default() };
        read.coalesce_globals();
        assert_eq!(read.kept, vec![g]);
    }

    #[test]
    fn switch_off_keeps_every_global_barrier_and_on_dedups() {
        let g = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
        };
        let narrow = Global {
            sync: [SYNC_COPY, SYNC_COPY],
            access: [ACCESS_COPY_DEST, ACCESS_COPY_SOURCE],
        };
        let before = vec![g, g, narrow, FULL, g];

        let mut off = Read { kept: before.clone(), ..Default::default() };
        off.coalesce_globals_if(false);
        assert_eq!(off.kept, before);

        let mut on = Read { kept: before, ..Default::default() };
        on.coalesce_globals_if(true);
        assert_eq!(on.kept, vec![FULL]);
    }

    #[test]
    fn full_barrier_subsumes_all_others() {
        let narrow = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COPY],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_COPY_SOURCE],
        };
        let mut read = Read { kept: vec![narrow, FULL, narrow], ..Default::default() };
        read.coalesce_globals();
        assert_eq!(read.kept, vec![FULL]);
    }

    #[test]
    fn broader_barrier_subsumes_narrower_in_either_order() {
        let narrow = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
        };
        let broad = Global {
            sync: [SYNC_COMPUTE_SHADING | SYNC_COPY, SYNC_ALL],
            access: [ACCESS_COMMON, ACCESS_COMMON],
        };

        let mut forward = Read { kept: vec![broad, narrow], ..Default::default() };
        forward.coalesce_globals();
        assert_eq!(forward.kept, vec![broad]);

        let mut reverse = Read { kept: vec![narrow, broad], ..Default::default() };
        reverse.coalesce_globals();
        assert_eq!(reverse.kept, vec![broad]);
    }

    #[test]
    fn incomparable_barriers_are_both_preserved() {
        let a = Global {
            sync: [SYNC_COPY, SYNC_COMPUTE_SHADING],
            access: [ACCESS_COPY_DEST, ACCESS_SHADER_RESOURCE],
        };
        let b = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COPY],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_COPY_SOURCE],
        };
        let mut read = Read { kept: vec![a, b, a, b], ..Default::default() };
        read.coalesce_globals();
        assert_eq!(read.kept, vec![a, b]);
    }

    #[test]
    fn common_barrier_keeps_entries_naming_indirect_argument_or_index_buffer() {
        let common = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_ALL],
            access: [ACCESS_COMMON, ACCESS_COMMON],
        };
        for named in [ACCESS_INDIRECT_ARGUMENT, ACCESS_INDEX_BUFFER] {
            let strict = Global {
                sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING],
                access: [ACCESS_UNORDERED_ACCESS, named],
            };
            for kept in [vec![common, strict], vec![strict, common]] {
                let mut read = Read { kept: kept.clone(), ..Default::default() };
                read.coalesce_globals();
                assert_eq!(read.kept, kept);
            }
        }
        // Entries naming neither still fold into the COMMON barrier.
        let plain = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
        };
        let mut read = Read { kept: vec![common, plain], ..Default::default() };
        read.coalesce_globals();
        assert_eq!(read.kept, vec![common]);
    }

    #[test]
    fn specific_access_never_subsumes_access_common_and_widen_coalesces() {
        let specific = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING | SYNC_EXECUTE_INDIRECT],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT],
        };
        let common = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING | SYNC_EXECUTE_INDIRECT],
            access: [ACCESS_COMMON, ACCESS_COMMON],
        };
        assert!(!specific.subsumes(common));
        assert!(!common.subsumes(specific));

        // After widen(), an execute-indirect barrier and an already-widened one match and merge.
        let raw_indirect = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_EXECUTE_INDIRECT],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT],
        };
        let pre_widened = Global {
            sync: [SYNC_COMPUTE_SHADING, SYNC_EXECUTE_INDIRECT | SYNC_COMPUTE_SHADING],
            access: [ACCESS_UNORDERED_ACCESS, ACCESS_INDIRECT_ARGUMENT | ACCESS_SHADER_RESOURCE],
        };
        // Whatever `LEONIDA_CONSTANTS_CBV` says: without constant buffer views (bit 1) the
        // shading reads gain no constant-buffer access, with them both gain it, and they still
        // merge.
        for constant_views in [false, true] {
            let mut read = Read { kept: vec![raw_indirect, pre_widened], ..Default::default() };
            read.widen_with(if constant_views { leonida_shader::emit::CBV_VIEWS } else { 0 });
            read.host_access();
            read.coalesce_globals();
            let mut want = pre_widened;
            if constant_views {
                want.access[1] |= ACCESS_CONSTANT_BUFFER;
            }
            assert_eq!(read.kept, vec![want], "constant views {constant_views}");
        }
    }

    /// With `LEONIDA_CONSTANTS_CBV` bit 1 shaders read some shader resources as constant
    /// buffers: AccessAfter SHADER_RESOURCE also names CONSTANT_BUFFER behind every sync D3D12
    /// allows CONSTANT_BUFFER with, NON_PIXEL_SHADING alone included; not behind one it does not
    /// (RAYTRACING, COPY), and not without the bit.
    #[test]
    fn shader_resource_reads_behind_every_shading_sync_are_constant_buffer_reads_with_bit_1() {
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_SYNC_ALL_SHADING, D3D12_BARRIER_SYNC_COMPUTE_SHADING,
            D3D12_BARRIER_SYNC_DRAW, D3D12_BARRIER_SYNC_NON_PIXEL_SHADING, D3D12_BARRIER_SYNC_PIXEL_SHADING,
            D3D12_BARRIER_SYNC_RAYTRACING, D3D12_BARRIER_SYNC_VERTEX_SHADING,
        };
        use leonida_shader::emit::{CBV_HEAP_UNGUARDED, CBV_UNGUARDED, CBV_VIEWS};
        let after = |sync: u32, bits: u32| {
            let g = Global { sync: [SYNC_COMPUTE_SHADING, sync], access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE] };
            let mut read = Read { kept: vec![g], ..Default::default() };
            read.widen_with(bits);
            read.kept[0].access[1]
        };
        let shading = [
            D3D12_BARRIER_SYNC_ALL,
            D3D12_BARRIER_SYNC_DRAW,
            D3D12_BARRIER_SYNC_VERTEX_SHADING,
            D3D12_BARRIER_SYNC_PIXEL_SHADING,
            D3D12_BARRIER_SYNC_COMPUTE_SHADING,
            D3D12_BARRIER_SYNC_ALL_SHADING,
            D3D12_BARRIER_SYNC_NON_PIXEL_SHADING,
        ];
        for sync in shading.map(|s| s.0 as u32) {
            assert_eq!(after(sync, CBV_VIEWS), ACCESS_SHADER_RESOURCE | super::ACCESS_CONSTANT_BUFFER, "sync {sync:#x}");
            assert_eq!(after(sync, CBV_UNGUARDED | CBV_HEAP_UNGUARDED), ACCESS_SHADER_RESOURCE, "sync {sync:#x}, no bit 1");
        }
        assert_eq!(after(SYNC_COPY, CBV_VIEWS), ACCESS_SHADER_RESOURCE, "COPY");
        assert_eq!(after(D3D12_BARRIER_SYNC_RAYTRACING.0 as u32, CBV_VIEWS), ACCESS_SHADER_RESOURCE, "RAYTRACING");
    }

    /// A title's legacy barrier call that names a buffer is recorded with a legacy UAV barrier,
    /// which orders shader writes before later unordered access only. With bit 1, where shaders
    /// read constants through constant buffer views, a global barrier from every access to every
    /// access ([`FULL`]) goes behind it, so that the constant cache sees the writes; without the
    /// bit, nothing more; and a call that names no buffer gets neither (`crate::list` `barrier`
    /// records what [`super::buffer_waits`] says).
    #[test]
    fn a_legacy_buffer_barrier_orders_constant_buffer_reads_with_bit_1() {
        use leonida_shader::emit::{CBV_HEAP_UNGUARDED, CBV_UNGUARDED, CBV_VIEWS};
        // (`unbound` is the earlier default, 6, the way back; the default has bit 1 too, and bit 8,
        // which no wait reads.)
        let unbound = CBV_UNGUARDED | CBV_HEAP_UNGUARDED;
        assert_eq!(super::buffer_waits(true, CBV_VIEWS), (true, Some(FULL)));
        assert_eq!(super::buffer_waits(true, leonida_shader::emit::CONSTANTS_CBV_DEFAULT), (true, Some(FULL)));
        assert_eq!(super::buffer_waits(true, CBV_VIEWS | unbound), (true, Some(FULL)));
        assert_eq!(super::buffer_waits(true, 0), (true, None));
        assert_eq!(super::buffer_waits(true, unbound), (true, None));
        assert_eq!(super::buffer_waits(false, CBV_VIEWS | unbound), (false, None));
    }

    /// With bit 1, CONSTANT_BUFFER goes only beside SHADER_RESOURCE: an AccessAfter of any
    /// access (COMMON) or of unordered access alone is left as it is, so that no entry, [`FULL`]
    /// included, is narrowed to constant buffer reads.
    #[test]
    fn only_shader_resource_reads_get_constant_buffer_reads_with_bit_1() {
        use leonida_shader::emit::CBV_VIEWS;
        let any = Global { sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING], access: [ACCESS_UNORDERED_ACCESS, ACCESS_COMMON] };
        let uav = Global { sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING], access: [ACCESS_UNORDERED_ACCESS, ACCESS_UNORDERED_ACCESS] };
        let mut read = Read { kept: vec![any, uav, FULL], ..Default::default() };
        read.widen_with(CBV_VIEWS);
        assert_eq!(read.kept, vec![any, uav, FULL]);
    }

    /// A title buffer entry whose SyncAfter names NON_PIXEL_SHADING or RAYTRACING is outside the
    /// title's mappings ([`super::SYNC_IMAGE`]): [`super::read`] makes it [`FULL`], so the widening
    /// never sees those syncs from the title.
    #[test]
    fn title_entries_naming_non_pixel_or_raytracing_become_full() {
        for sync in [0x2000u32, 0x100, 0x2000 | 0x80] {
            let record = super::BufferRecord {
                sync: [SYNC_COMPUTE_SHADING, sync],
                access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE],
                resource: 0,
                offset: 0,
                size: u64::MAX,
            };
            let group = super::Group { kind: super::GROUP_BUFFER, count: 1, records: std::ptr::from_ref(&record).cast() };
            let mut read = Read::default();
            super::read(1, std::ptr::from_ref(&group).cast(), &mut read);
            read.widen_with(leonida_shader::emit::CBV_VIEWS);
            assert_eq!(read.kept, vec![FULL], "sync {sync:#x}");
        }
    }
}

#[cfg(feature = "diagnostics")]
pub(crate) mod stats {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use super::Global;

    pub(crate) const CALLS: usize = 0;
    pub(crate) const BUFFER_ENTRIES: usize = 1;
    pub(crate) const TEXTURE_ENTRIES: usize = 2;
    pub(crate) const PASSED: usize = 3;
    pub(crate) const DROPPED_BEFORE: usize = 4;
    pub(crate) const DROPPED_AFTER: usize = 5;
    pub(crate) const EMPTY_CALLS: usize = 6;
    pub(crate) const UNKNOWN_GROUPS: usize = 7;
    pub(crate) const UNKNOWN_VALUES: usize = 8;
    pub(crate) const CALLS_ORDERING_INDIRECT: usize = 9;
    pub(crate) const INDIRECT_FIRST: usize = 10;
    pub(crate) const INDIRECT_BOUND_ORDERED: usize = 11;
    pub(crate) const INDIRECT_BOUND_OPEN: usize = 12;
    pub(crate) const INDIRECT_ELSEWHERE: usize = 13;
    pub(crate) const INDIRECT_CLAMPED: usize = 14;
    pub(crate) const SITE_TITLE: usize = 15;
    pub(crate) const SITE_COPY_BEFORE: usize = 16;
    pub(crate) const SITE_COPY_BETWEEN: usize = 17;
    pub(crate) const SITE_COPY_AFTER: usize = 18;
    pub(crate) const SITE_DUMP: usize = 19;
    pub(crate) const SITE_SYNC: usize = 20;
    pub(crate) const BETWEEN_DRAWS: usize = 21;
    pub(crate) const SYNC_418: usize = 22;
    pub(crate) const SYNC_420: usize = 23;
    pub(crate) const SITE_CLAMP_AFTER: usize = 24;
    pub(crate) const UNORDERED_INDIRECT: usize = 25;
    pub(crate) const UNORDERED_OTHER: usize = 26;
    pub(crate) const ANY_ACCESS: usize = 27;
    pub(crate) const TEXTURES_PASSED: usize = 28;
    pub(crate) const TEXTURES_REFUSED: usize = 29;
    pub(crate) const BRACKETS: usize = 30;
    pub(crate) const TWINS_IN: usize = 31;
    pub(crate) const TWINS_OUT: usize = 32;
    pub(crate) const TWINS_NOT: usize = 33;
    pub(crate) const SITE_CARD_COPY_BEFORE: usize = 34;
    pub(crate) const SITE_FAR_WINDOWS: usize = 35;
    const COUNTERS: usize = 36;

    static COUNT: [AtomicU64; COUNTERS] = [const { AtomicU64::new(0) }; COUNTERS];
    /// Entries by their four values (all read, kept or not).
    pub(crate) static PAIRS: Mutex<Option<HashMap<Global, u64>>> = Mutex::new(None);
    /// Buffer entries by the object they name.
    pub(crate) static OBJECTS: Mutex<Option<HashMap<usize, u64>>> = Mutex::new(None);

    pub(crate) fn add(c: usize, n: u64) {
        COUNT[c].fetch_add(n, Relaxed);
    }

    /// What the title's barriers said of a texture a command of the
    /// title's uses (`super::used`). The last one in the same list: left the
    /// whole texture in a layout that holds the use; in one that does not;
    /// named a range of its subresources. With none in the list yet, the
    /// last one of the lists submitted before it (`super::submitted`), the
    /// same three. Or no barrier of the title's in a list submitted before
    /// named the texture.
    #[derive(Clone, Copy)]
    pub(crate) enum Moved {
        Stated = 0,
        Other = 1,
        Ranged = 2,
        EarlierStated = 3,
        EarlierOther = 4,
        EarlierRanged = 5,
        Never = 6,
    }
    /// The uses by their place in the code and [`Moved`].
    pub(crate) static MOVED: Mutex<Option<HashMap<(&'static str, u32), [u64; 7]>>> = Mutex::new(None);
    /// Those of [`Moved::Other`] and [`Moved::EarlierOther`] by the
    /// title's layout and the host state the use needs.
    pub(crate) static MOVED_OTHER: Mutex<Option<HashMap<(u32, u32), u64>>> = Mutex::new(None);
    /// The textures a title barrier named in a list submitted so far, each
    /// with the layout the last one left the whole of it in (none: it named
    /// a range), in the order of submission. By the resource object's
    /// address: one made again at an address has what was said of the one
    /// before.
    pub(crate) static NAMED: Mutex<Option<HashMap<usize, Option<u32>>>> = Mutex::new(None);

    /// The barrier lines of the diagnostics report, per frame.
    pub(crate) fn report(frames: f64) {
        let c: Vec<f64> = COUNT.iter().map(|a| a.swap(0, Relaxed) as f64 / frames).collect();
        let pairs = PAIRS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        let objects = OBJECTS.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
        let mut objects: Vec<(usize, u64)> = objects.into_iter().collect();
        objects.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        let most = objects.first().map_or_else(
            || "none".to_owned(),
            |&(object, n)| {
                let size = crate::resource::buffer_bytes(object as crate::object::This)
                    .map_or_else(|| "not a title buffer now".to_owned(), |(_, size)| format!("{size:#x} bytes"));
                format!("{:.1} name the most-named object {object:#x} ({size})", n as f64 / frames)
            },
        );
        let others: u64 = objects.iter().skip(1).map(|&(_, n)| n).sum();
        tracing::debug!(
            "  title barriers per frame: {:.1} calls ({:.1} with nothing passed to the host, {:.1} with an entry \
             ordering execute-indirect after it); entries {:.1} buffer, {:.1} texture; of the buffer entries {:.1} \
             kept as global barriers ({:.1} of them given any access, their pair being none a global barrier takes), \
             dropped {:.1} with SyncBefore NONE and {:.1} with SyncAfter NONE; of the texture entries {:.1} passed as \
             texture barriers on their host textures and {:.1} not (the host refused the texture; must be 0); {:.1} \
             groups of an unknown type or count and {:.1} entries with a value outside the title's mappings, each \
             made a full barrier; of the buffer entries {most}, {:.1} name {} other objects",
            c[CALLS],
            c[EMPTY_CALLS],
            c[CALLS_ORDERING_INDIRECT],
            c[BUFFER_ENTRIES],
            c[TEXTURE_ENTRIES],
            c[PASSED],
            c[ANY_ACCESS],
            c[DROPPED_BEFORE],
            c[DROPPED_AFTER],
            c[TEXTURES_PASSED],
            c[TEXTURES_REFUSED],
            c[UNKNOWN_GROUPS],
            c[UNKNOWN_VALUES],
            others as f64 / frames,
            objects.len().saturating_sub(1),
        );
        tracing::debug!(
            "  the layer's own on title textures per frame: {:.1} subresource ranges taken to a copy layout and back at \
             a submission (uploads, the copy back, the capture, the present); at the title's barriers of depth \
             textures with a colour twin, {:.1} twins given what the depth texture holds (entering UNORDERED_ACCESS) \
             and {:.1} depth textures what the twin holds (leaving it), {:.1} not given (a range of a depth texture \
             with a stencil plane; must be 0)",
            c[BRACKETS],
            c[TWINS_IN],
            c[TWINS_OUT],
            c[TWINS_NOT],
        );
        {
            let moved = MOVED.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
            let other = MOVED_OTHER.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
            let mut sites: Vec<((&'static str, u32), [u64; 7])> = moved.into_iter().collect();
            sites.sort_by_key(|(_, n)| std::cmp::Reverse(n.iter().sum::<u64>()));
            let mut all = [0u64; 7];
            for (_, n) in &sites {
                for (a, n) in all.iter_mut().zip(n) {
                    *a += n;
                }
            }
            let per = |n: u64| n as f64 / frames;
            let row = |n: &[u64; 7]| {
                let n: Vec<String> = n.iter().map(|&n| format!("{:.1}", per(n))).collect();
                n.join(" / ")
            };
            let by_site: Vec<String> = sites
                .iter()
                .take(16)
                .map(|((file, line), n)| format!("{}:{line} {}", file.rsplit(['/', '\\']).next().unwrap_or(file), row(n)))
                .collect();
            let mut other: Vec<((u32, u32), u64)> = other.into_iter().collect();
            other.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
            let other: Vec<String> = other
                .iter()
                .take(8)
                .map(|((layout, wanted), n)| {
                    format!("layout {} for state {wanted:#x} {:.1}", super::layout_name(*layout), per(*n))
                })
                .collect();
            tracing::debug!(
                "  uses of title textures by the title's commands per frame (once a list and texture and kind of use), by \
                 what the title's barriers said of the texture (its last one in the same list left the whole texture \
                 in a layout that holds the use / in one that does not / named a range of it / none in the list yet, \
                 and the last one of the lists submitted before it left it in a layout that holds the use / in one \
                 that does not / named a range of it / no title barrier submitted before named it: a texture the \
                 title does not track, in the common layout): {} in all; by the use's place in the code: {}; those \
                 in a layout that does not hold the use (must be none): {}",
                row(&all),
                by_site.join("; "),
                if other.is_empty() { "none".to_owned() } else { other.join(", ") },
            );
        }
        let mut pairs: Vec<(Global, u64)> = pairs.into_iter().collect();
        pairs.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        let all = pairs.len();
        let top: Vec<String> =
            pairs.iter().take(10).map(|(g, n)| format!("{} {:.1}", g.text(), *n as f64 / frames)).collect();
        tracing::debug!(
            "  title barrier entries per frame by their values, the ten most frequent of {all}: {}",
            top.join(", ")
        );
        tracing::debug!(
            "  indirect executions of the title's own record per frame, by what orders the record: {:.1} unclamped \
             with the record in a UAV range bound earlier in its host list, {:.1} of them with a title barrier \
             ordering execute-indirect after the last such bind and {:.1} with none; {:.1} unclamped with the record \
             bound as a UAV nowhere earlier in its host list (written in another list or not by a shader: the dump's \
             scan places them); {:.1} clamped; {:.1} the first of their host list",
            c[INDIRECT_BOUND_ORDERED] + c[INDIRECT_BOUND_OPEN],
            c[INDIRECT_BOUND_ORDERED],
            c[INDIRECT_BOUND_OPEN],
            c[INDIRECT_ELSEWHERE],
            c[INDIRECT_CLAMPED],
            c[INDIRECT_FIRST],
        );
        tracing::debug!(
            "  commands per frame binding an unordered access view that a command which may store bound earlier in \
             the same host list, with no barrier call between: {:.1} indirect executions, {:.1} draws and dispatches \
             (views: textures by resource, buffers by title range, root views by address and set size, a table \
             entry's first view; views a program picks from the heap by index are not seen)",
            c[UNORDERED_INDIRECT],
            c[UNORDERED_OTHER],
        );
        tracing::debug!(
            "  host barrier calls per frame by site: {:.1} for the title's groups, {:.1} before, {:.1} between and \
             {:.1} after copies on the card, {:.1} before copies on the card of what shaders wrote \
             (LEONIDA_COPY_SOURCE_BARRIER), {:.1} before the dump's copies, {:.1} for pipeline syncs, {:.1} after a \
             clamp, {:.1} before draws of distant windows; {:.1} of these between \
             two draws of one target set in a host list (an upper bound on the render passes they end); pipeline \
             syncs seen: {:.1} 0x420, {:.1} 0x418",
            c[SITE_TITLE],
            c[SITE_COPY_BEFORE],
            c[SITE_COPY_BETWEEN],
            c[SITE_COPY_AFTER],
            c[SITE_CARD_COPY_BEFORE],
            c[SITE_DUMP],
            c[SITE_SYNC],
            c[SITE_CLAMP_AFTER],
            c[SITE_FAR_WINDOWS],
            c[BETWEEN_DRAWS],
            c[SYNC_420],
            c[SYNC_418],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_ahead_of_distant_windows_covers_the_arguments_and_the_shaders() {
        use windows::Win32::Graphics::Direct3D12::*;
        let g = Wait::FarWindows.global_with(true);
        assert!(g.orders_indirect());
        let after = D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0 | D3D12_BARRIER_SYNC_ALL_SHADING.0;
        assert_eq!(g.sync, [D3D12_BARRIER_SYNC_COMPUTE_SHADING.0 as u32, after as u32]);
        let reads = D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0 | D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0;
        assert_eq!(g.access, [D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0 as u32, reads as u32]);
    }

    /// The draws of distant windows that follow one another in a host list share one wait; a dispatch between them
    /// (which empties the note), another host list and a list opened again each ask for one of their own.
    #[test]
    fn distant_windows_wait_once_a_list_until_a_dispatch() {
        let mut waited = 0;
        assert!(far_windows_wait_due(&mut waited, 7));
        assert!(!far_windows_wait_due(&mut waited, 7));
        assert!(!far_windows_wait_due(&mut waited, 7));
        waited = 0;
        assert!(far_windows_wait_due(&mut waited, 7), "a dispatch came between");
        assert!(far_windows_wait_due(&mut waited, 8), "another list");
        assert!(far_windows_wait_due(&mut waited, 7), "and back");
        assert!(!far_windows_wait_due(&mut waited, 7));
    }

    #[test]
    fn only_the_distant_windows_pixel_shader_asks_for_the_wait() {
        assert!(is_far_windows("pixel", "a09dcf112c9345a7") && is_far_windows("pixel", "A09DCF112C9345A7"));
        for (stage, hash) in [("vertex", "a09dcf112c9345a7"), ("compute", "a09dcf112c9345a7"), ("pixel", "a09dcf112c9345a6"), ("pixel", "")] {
            assert!(!is_far_windows(stage, hash), "{stage} {hash}");
        }
    }

    #[test]
    fn half_of_a_split_barrier_is_never_dropped() {
        let whole = Global { sync: [SYNC_COMPUTE_SHADING, SYNC_COPY], access: [ACCESS_UNORDERED_ACCESS, ACCESS_COPY_SOURCE] };
        let begun = Global { sync: [SYNC_COMPUTE_SHADING, SYNC_SPLIT], access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE] };
        let ended = Global { sync: [SYNC_SPLIT, SYNC_ALL_SHADING], access: [ACCESS_UNORDERED_ACCESS, ACCESS_SHADER_RESOURCE] };
        assert!(FULL.subsumes(whole) && !FULL.subsumes(begun) && !FULL.subsumes(ended));
        for (group, left) in [
            (vec![whole, FULL, begun, whole], vec![FULL, begun]),
            (vec![ended, FULL], vec![FULL, ended]),
            (vec![whole, FULL, whole], vec![FULL]),
            (vec![whole, whole, ended], vec![whole, ended]),
        ] {
            let mut read = Read::default();
            group.into_iter().for_each(|g| read.kept.push(g));
            read.coalesce_globals();
            assert_eq!(read.kept[..], left[..]);
        }
    }

    #[test]
    fn copy_bracket_separates_held_and_unheld_layouts_from_invalid() {
        assert_eq!(copy_bracket(None), CopyBracket::Invalid);
        for layout in [LAYOUT_COPY_SOURCE, LAYOUT_COMMON, LAYOUT_GENERIC_READ] {
            assert_eq!(copy_bracket(Some(layout)), CopyBracket::Unbracketed, "{layout}");
        }
        for layout in [LAYOUT_RENDER_TARGET, LAYOUT_UNORDERED_ACCESS, LAYOUT_COPY_DEST, LAYOUT_SHADER_RESOURCE, LAYOUT_UNDEFINED] {
            assert_eq!(copy_bracket(Some(layout)), CopyBracket::Around(layout), "{layout}");
        }
    }

    #[test]
    fn sync_none_is_kept_only_with_no_access() {
        let cases = [
            (LAYOUT_SHADER_RESOURCE, ACCESS_SHADER_RESOURCE, false),
            (LAYOUT_UNORDERED_ACCESS, ACCESS_UNORDERED_ACCESS, true),
            (LAYOUT_COPY_DEST, ACCESS_COPY_DEST, false),
            (LAYOUT_RENDER_TARGET, ACCESS_COMMON, false),
        ];
        for (layout, access, depth_unordered) in cases {
            let (_, actual_access, sync) = side(layout, access, SYNC_NONE, depth_unordered);
            assert_ne!(actual_access, ACCESS_NO_ACCESS);
            assert_eq!(sync, SYNC_ALL);
        }

        assert_eq!(
            side(LAYOUT_SHADER_RESOURCE, ACCESS_NO_ACCESS, SYNC_NONE, false),
            (LAYOUT_GENERIC_READ, ACCESS_NO_ACCESS, SYNC_NONE),
        );
        assert_eq!(
            side(LAYOUT_UNDEFINED, ACCESS_NO_ACCESS, SYNC_NONE, false),
            (LAYOUT_UNDEFINED, ACCESS_NO_ACCESS, SYNC_NONE),
        );
    }

    #[test]
    fn sync_all_is_never_combined_with_other_scopes() {
        let (_, _, sync) = side(
            LAYOUT_SHADER_RESOURCE,
            ACCESS_SHADER_RESOURCE,
            SYNC_ALL | SYNC_COPY,
            false,
        );
        assert_eq!(sync, SYNC_ALL);
    }

    /// SPLIT stands alone: each half keeps it as it is, in the layout and with
    /// the access of the whole barrier, so the two halves still name the same ones.
    #[test]
    fn sync_split_is_never_combined_with_other_scopes() {
        for (layout, access, depth_unordered) in [
            (LAYOUT_SHADER_RESOURCE, ACCESS_SHADER_RESOURCE, false),
            (LAYOUT_GENERIC_READ, ACCESS_SHADER_RESOURCE, false),
            (LAYOUT_DIRECT_GENERIC_READ, ACCESS_SHADER_RESOURCE, true),
            (LAYOUT_UNORDERED_ACCESS, ACCESS_UNORDERED_ACCESS, true),
        ] {
            let half = side(layout, access, SYNC_SPLIT, depth_unordered);
            let whole = side(layout, access, SYNC_COMPUTE_SHADING, depth_unordered);
            assert_eq!(half, (whole.0, whole.1, SYNC_SPLIT), "layout {layout}");
            assert_eq!(whole.2, SYNC_COMPUTE_SHADING | SYNC_COPY, "layout {layout}");
        }
    }

    fn texture(sync: [u32; 2], access: [u32; 2], layout: [u32; 2]) -> Texture {
        Texture { sync, access, layout, resource: std::ptr::null_mut(), sub: WHOLE, flags: 0 }
    }

    /// A read in one layout behind the same read orders nothing; one of other
    /// stages does (it holds the new stage behind the writes, and the next
    /// writes behind the old one), and goes at level 2 only.
    #[test]
    fn only_a_barrier_between_the_same_reads_is_left_out_at_level_1() {
        const PIXEL: u32 = SYNC_PIXEL_SHADING;
        const READ: u32 = ACCESS_SHADER_RESOURCE | ACCESS_COPY_SOURCE;
        let read = |sync, access| texture(sync, access, [LAYOUT_GENERIC_READ; 2]);
        let same = read([PIXEL | SYNC_COPY; 2], [READ; 2]);
        let fewer_accesses = read([PIXEL | SYNC_COPY; 2], [READ, ACCESS_SHADER_RESOURCE]);
        for level in [1, 2] {
            assert!(reads_again(&same, level));
            assert!(reads_again(&fewer_accesses, level));
        }
        for others in [
            read([PIXEL, SYNC_COMPUTE_SHADING], [READ; 2]),
            read([PIXEL | SYNC_COMPUTE_SHADING, PIXEL], [READ; 2]),
            read([PIXEL; 2], [ACCESS_SHADER_RESOURCE, READ]),
        ] {
            assert!(!reads_again(&others, 1));
            assert!(reads_again(&others, 2));
        }
        // Writes, another layout, a discard, any access, or no access: never.
        for kept in [
            texture([SYNC_COMPUTE_SHADING; 2], [ACCESS_UNORDERED_ACCESS; 2], [LAYOUT_UNORDERED_ACCESS; 2]),
            texture([PIXEL; 2], [READ; 2], [LAYOUT_GENERIC_READ, LAYOUT_COPY_SOURCE]),
            Texture { flags: 1, ..same },
            texture([SYNC_ALL; 2], [ACCESS_COMMON; 2], [LAYOUT_GENERIC_READ; 2]),
            read([PIXEL; 2], [ACCESS_NO_ACCESS, READ]),
            texture([PIXEL; 2], [READ; 2], [LAYOUT_UNDEFINED; 2]),
            read([SYNC_SPLIT, PIXEL], [READ; 2]),
        ] {
            assert!(!reads_again(&kept, 2), "{:x?} {:x?} {:x?}", kept.sync, kept.access, kept.layout);
        }
    }

    #[test]
    fn a_target_s_writes_are_waited_for_at_their_stage_alone() {
        let out = |sync, access, from| texture([sync, SYNC_PIXEL_SHADING], [access, ACCESS_SHADER_RESOURCE], [from, LAYOUT_GENERIC_READ]);
        let depth = ACCESS_DEPTH_STENCIL_WRITE | ACCESS_DEPTH_STENCIL_READ;
        let mut barriers = vec![
            out(SYNC_ALL, ACCESS_RENDER_TARGET, LAYOUT_RENDER_TARGET),
            out(SYNC_DRAW, depth, LAYOUT_DEPTH_STENCIL_WRITE),
            out(SYNC_RENDER_TARGET, ACCESS_RENDER_TARGET, LAYOUT_RENDER_TARGET),
            // Any access, another layout's, into the undefined layout: as stated.
            out(SYNC_ALL, ACCESS_COMMON, LAYOUT_RENDER_TARGET),
            out(SYNC_ALL, ACCESS_UNORDERED_ACCESS, LAYOUT_UNORDERED_ACCESS),
            texture([SYNC_ALL, SYNC_NONE], [ACCESS_RENDER_TARGET, ACCESS_NO_ACCESS], [LAYOUT_RENDER_TARGET, LAYOUT_UNDEFINED]),
        ];
        assert_eq!(refine(&mut barriers, 1), [0, 2]);
        let before: Vec<u32> = barriers.iter().map(|t| t.sync[0]).collect();
        assert_eq!(before, [SYNC_RENDER_TARGET, SYNC_DEPTH_STENCIL, SYNC_RENDER_TARGET, SYNC_ALL, SYNC_ALL, SYNC_ALL]);
    }

    #[test]
    fn a_guide_let_go_is_left_where_a_shader_reads_it() {
        let read = |layout| (layout, ACCESS_SHADER_RESOURCE, SYNC_ALL_SHADING);
        // In a layout a shader reads: it stays there.
        for layout in [LAYOUT_COMMON, LAYOUT_GENERIC_READ, LAYOUT_SHADER_RESOURCE, LAYOUT_DIRECT_GENERIC_READ] {
            assert_eq!(let_go_readable(layout), read(layout));
        }
        // Out of a target's or a copy's: taken to one.
        for layout in [LAYOUT_RENDER_TARGET, LAYOUT_UNORDERED_ACCESS, LAYOUT_COPY_DEST, LAYOUT_RESOLVE_SOURCE] {
            assert_eq!(let_go_readable(layout), read(LAYOUT_GENERIC_READ));
        }
    }

    #[test]
    fn a_twin_is_waited_for_only_where_shaders_may_use_it() {
        let entry = |layout, access, sync| TextureRecord { sync, access, layout, resource: 0, sub: WHOLE, flags: 0, _pad: 0 };
        let (write, read) = (LAYOUT_DEPTH_STENCIL_WRITE, LAYOUT_SHADER_RESOURCE);
        let drawn = entry(
            [write, read],
            [ACCESS_DEPTH_STENCIL_WRITE, ACCESS_SHADER_RESOURCE],
            [SYNC_DEPTH_STENCIL, SYNC_PIXEL_SHADING],
        );
        assert!(!twin_used(&drawn), "depth drawn, then sampled");
        for layout in [LAYOUT_UNORDERED_ACCESS, 18, 20] {
            assert!(twin_used(&entry([write, layout], drawn.access, drawn.sync)), "into {layout}");
            assert!(twin_used(&entry([layout, read], drawn.access, drawn.sync)), "out of {layout}");
            // The twin is made where shaders do write it: not for a layout any use may have.
            let written = [[write, layout], [layout, read]].map(|l| twin_written(&entry(l, drawn.access, drawn.sync)));
            assert_eq!(written, [layout != 18; 2], "{layout}");
        }
        let access = [ACCESS_DEPTH_STENCIL_WRITE, ACCESS_UNORDERED_ACCESS];
        assert!(!twin_written(&drawn) && twin_written(&entry([write, LAYOUT_COMMON], access, drawn.sync)));
        // One refused for want of room is asked for again on the way in, by the layout or the access.
        let entered = |layout, access| twin_entered(&entry(layout, access, drawn.sync));
        let (shaders, common) = (ACCESS_UNORDERED_ACCESS, LAYOUT_COMMON);
        for (layout, access, expected) in [
            ([write, LAYOUT_UNORDERED_ACCESS], drawn.access, true),
            ([write, LAYOUT_UNORDERED_ACCESS], [shaders; 2], true),
            ([write, common], access, true),
            ([common, common], [ACCESS_NO_ACCESS, shaders], true),
            ([common, common], [shaders; 2], false),
            ([common, read], [shaders, ACCESS_SHADER_RESOURCE], false),
            ([common, common], [shaders, ACCESS_NO_ACCESS], false),
            // Already in the layout: what the twin should hold went by.
            ([LAYOUT_UNORDERED_ACCESS, common], [ACCESS_COMMON, shaders], false),
            ([LAYOUT_UNORDERED_ACCESS, read], drawn.access, false),
            ([write, read], drawn.access, false),
        ] {
            assert_eq!(entered(layout, access), expected, "{layout:?} {access:x?}");
        }
        assert!(twin_used(&entry([LAYOUT_COMMON, read], [ACCESS_COMMON, ACCESS_SHADER_RESOURCE], [SYNC_ALL, SYNC_PIXEL_SHADING])));
        assert!(!twin_used(&entry(
            [LAYOUT_COMMON, write],
            [ACCESS_NO_ACCESS, ACCESS_DEPTH_STENCIL_WRITE],
            [SYNC_NONE, SYNC_DEPTH_STENCIL]
        )));
    }

    /// `LEONIDA_TWIN_READ_HOLD`: a depth texture is held equal to its twin only
    /// in the layouts that hold no write, by the specification's table of the
    /// accesses each layout is compatible with.
    #[test]
    fn a_texture_is_left_for_reads_in_the_layouts_that_hold_no_write() {
        let left = |layout, access| {
            let (layout, access) = ([LAYOUT_UNORDERED_ACCESS, layout], [ACCESS_COMMON, access]);
            left_read_only(&TextureRecord { sync: [SYNC_ALL; 2], access, layout, resource: 0, sub: WHOLE, flags: 0, _pad: 0 })
        };
        // Read by shaders, by the depth test, by a copy or a resolve, and the queues' own of those.
        for layout in [1, 5, 6, 7, 9, 11, 19, 21, 22, 25, 27, 28] {
            assert!(left(layout, ACCESS_COMMON) && left(layout, ACCESS_NO_ACCESS), "{layout}");
            assert!(left(layout, ACCESS_SHADER_RESOURCE | ACCESS_COPY_SOURCE | ACCESS_DEPTH_STENCIL_READ), "{layout}");
            // (What a layout does not hold is refused all the same where the title names it.)
            for writes in [ACCESS_UNORDERED_ACCESS, ACCESS_DEPTH_STENCIL_WRITE, ACCESS_COPY_DEST, ACCESS_RENDER_TARGET, 0x1000] {
                assert!(!left(layout, ACCESS_SHADER_RESOURCE | writes), "{layout} {writes:#x}");
            }
            assert!(!written_layout(layout) && !unordered_layout(layout), "{layout}");
        }
        // Any use (a copy may write it; shaders may, in a queue's own), every written layout, none, the display's.
        for layout in [0, 18, 24, 2, 3, 4, 8, 10, 20, 23, 26, 29, 30, LAYOUT_DISPLAYED, LAYOUT_UNDEFINED] {
            assert!(!left(layout, ACCESS_COMMON) && !left(layout, ACCESS_SHADER_RESOURCE), "{layout}");
        }
        // A state of the title's legacy barriers: left for reads by read states alone.
        for state in [0x40, 0x80, 0xc0, 0x20, 0xe0, 0x800, 0x8c0] {
            assert!(left(state_layout(state), ACCESS_COMMON), "{state:#x}");
        }
        for state in [0, 0x4, 0x8, 0x10, 0x400, 0x1000] {
            assert!(!left(state_layout(state), ACCESS_COMMON), "{state:#x}");
        }
    }

    /// The narrowed waits around a buffer copy are ones D3D12 takes, hold
    /// what the wide ones do for buffers, and name any access on no side.
    #[test]
    fn the_narrowed_waits_around_a_copy_are_barriers_d3d12_takes() {
        for (g, wide) in [
            (BUFFERS_BEFORE_COPY, COPY_SOURCE_WAIT),
            (BUFFERS_AFTER_COPY, Wait::CopyAfter.global_with(true)),
            (BUFFERS, FULL),
        ] {
            assert!(g.global_takes());
            for side in 0..2 {
                assert!(pair_allowed(g.sync[side], g.access[side]), "{g:?} side {side}");
                assert_ne!(g.access[side], ACCESS_COMMON);
                assert!(wide.access[side] & !g.access[side] == 0, "{g:?} side {side}");
                // (The builds' stages they name themselves: ALL has none of them by the table.)
                assert!(stages(g.sync[side]) & !(stages(wide.sync[side]) | SYNC_RTAS) == 0);
            }
        }
    }

    #[test]
    fn global_takes_rejects_non_common_layout_transitions_to_common() {
        const ACCESS_RENDER_TARGET: u32 = 0x8;
        const ACCESS_DEPTH_STENCIL_READ: u32 = 0x40;
        const ACCESS_RESOLVE_DEST: u32 = 0x1000;
        let g = |access| Global { sync: [SYNC_ALL, SYNC_ALL], access };

        assert!(!g([ACCESS_DEPTH_STENCIL_WRITE, ACCESS_COMMON]).global_takes());
        assert!(!g([ACCESS_DEPTH_STENCIL_READ, ACCESS_COMMON]).global_takes());
        assert!(!g([ACCESS_RENDER_TARGET, ACCESS_COMMON]).global_takes());
        assert!(!g([ACCESS_RESOLVE_DEST, ACCESS_COMMON]).global_takes());
        assert!(!g([ACCESS_COMMON, ACCESS_COPY_SOURCE]).global_takes());

        assert!(g([ACCESS_COMMON, ACCESS_COMMON]).global_takes());
        assert!(g([ACCESS_UNORDERED_ACCESS, ACCESS_COMMON]).global_takes());
        assert!(g([ACCESS_COPY_SOURCE | ACCESS_COPY_DEST, ACCESS_COMMON]).global_takes());
        assert!(g([0x2, ACCESS_COMMON]).global_takes());
    }

    #[test]
    fn host_access_rewrites_depth_stencil_write_to_common_global_barrier() {
        let mut r = Read::default();
        r.take(Global {
            sync: [SYNC_DEPTH_STENCIL, SYNC_ALL],
            access: [ACCESS_DEPTH_STENCIL_WRITE, ACCESS_COMMON],
        });
        r.host_access();
        assert_eq!(r.kept.len(), 1);
        assert_eq!(r.kept[0].sync, [SYNC_DEPTH_STENCIL, SYNC_ALL]);
        assert_eq!(r.kept[0].access, [ACCESS_COMMON, ACCESS_COMMON]);
        assert_eq!(r.any_access, 1);
    }
}

/// The global barriers the layer records for shader reads through constant buffer views, on the
/// device (ignored: a device test, and one that turns the debug layer on where Windows has it).
#[cfg(test)]
mod device_barrier_tests {
    use super::{
        ACCESS_CONSTANT_BUFFER, ACCESS_SHADER_RESOURCE, ACCESS_UNORDERED_ACCESS, FULL, Global, SYNC_ALL, SYNC_ALL_SHADING,
        SYNC_COMPUTE_SHADING,
    };
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::core::Interface;

    /// A buffer of 256 bytes in the card's memory, in the common state.
    fn small_buffer(device: &ID3D12Device) -> ID3D12Resource {
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        let props = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 256,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: valid descriptions and out pointer.
        unsafe { device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made) }
            .expect("a buffer");
        made.expect("a buffer")
    }

    /// One list with `globals` (behind a legacy UAV barrier with `uav_first`), between a copy of 4
    /// bytes before them and one after (each between buffers of its own, so that each buffer is
    /// used in one state), closed and run: what the debug layer said of it (severity, id and
    /// text; nothing without the layer), whether it closed, and whether it ran with the device
    /// left.
    fn barriers_said(device: &ID3D12Device, globals: &[Global], uav_first: bool) -> (Vec<(i32, i32, String)>, bool, bool) {
        let [a, b, c, e] = [(); 4].map(|()| small_buffer(device));
        // SAFETY: plain D3D12 calls on objects made here; the barriers and the buffers outlive the
        // call and its run (waited for below).
        unsafe {
            let messages = device.cast::<ID3D12InfoQueue>().ok();
            if let Some(m) = &messages {
                m.ClearStoredMessages();
            }
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("a queue");
            let alloc: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).expect("a list");
            list.CopyBufferRegion(&b, 0, &a, 0, 4);
            if uav_first {
                list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
            }
            super::record(&list.cast().expect("a list with enhanced barriers"), globals, &[]);
            list.CopyBufferRegion(&e, 0, &c, 0, 4);
            let closed = list.Close().is_ok();
            let ran = closed && {
                queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
                queue.Signal(&fence, 1).expect("a signal");
                let since = std::time::Instant::now();
                while fence.GetCompletedValue() < 1 && since.elapsed().as_secs() < 30 {
                    std::thread::yield_now();
                }
                fence.GetCompletedValue() >= 1 && device.GetDeviceRemovedReason().is_ok()
            };
            let said = messages
                .map(|m| {
                    (0..m.GetNumStoredMessages())
                        .map(|i| {
                            let mut len = 0;
                            let _ = m.GetMessage(i, None, &mut len);
                            let mut bytes = vec![0u64; len.div_ceil(8)];
                            let message = bytes.as_mut_ptr().cast::<D3D12_MESSAGE>();
                            match m.GetMessage(i, Some(message), &mut len) {
                                Ok(()) => (
                                    (*message).Severity.0,
                                    (*message).ID.0,
                                    std::ffi::CStr::from_ptr((*message).pDescription.cast()).to_string_lossy().into_owned(),
                                ),
                                Err(e) => (0, 0, format!("unreadable message: {e}")),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            (said, closed, ran)
        }
    }

    /// Global barriers whose SyncAfter is NON_PIXEL_SHADING alone, with AccessAfter
    /// SHADER_RESOURCE and CONSTANT_BUFFER (what `Read::widen_with` makes of the title's
    /// SHADER_RESOURCE behind it with bit 1; ALL_SHADING as a reference), and a legacy UAV barrier
    /// followed by [`FULL`] in one list (a title's legacy barrier on a buffer with bit 1,
    /// `buffer_wait`), each between copies, close and run with the device left, on the default
    /// adapter and on WARP. Where Windows has the debug layer (Graphics Tools) the test turns it on,
    /// in a process of its own (it removes the devices a process made before it, as
    /// `descriptor::host`'s test of null views says), and the layer says nothing of them, at any
    /// severity (measured with the layer on an RTX 4060 and WARP: no message, not even a hint).
    /// A pair a global barrier may not have (DEPTH_STENCIL_WRITE before, SHADER_RESOURCE after)
    /// does not close, and the layer, where it runs, calls it an error (its id 1331 there).
    /// Without the layer only the runtime's own checks run.
    #[test]
    #[ignore = "requires D3D12 (device test); the debug layer where Windows has it"]
    fn shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device() {
        const CHILD: &str = "LEONIDA_TEST_BARRIER_DEVICE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let out = std::process::Command::new(std::env::current_exe().expect("this test binary"))
                .args([
                    "--exact",
                    "barriers::device_barrier_tests::shading_syncs_with_constant_buffer_reads_close_and_run_on_the_device",
                    "--ignored",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .expect("the test binary started again");
            let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            eprintln!("{said}");
            // One test run: a name that matches none passes with 0.
            assert!(out.status.success() && said.contains("1 passed;"), "{said}");
            return;
        }
        let non_pixel = D3D12_BARRIER_SYNC_NON_PIXEL_SHADING.0 as u32;
        let read = ACCESS_SHADER_RESOURCE | ACCESS_CONSTANT_BUFFER;
        let cases: [(&str, Vec<Global>, bool); 9] = [
            ("ALL_SHADING", vec![Global { sync: [SYNC_COMPUTE_SHADING, SYNC_ALL_SHADING], access: [ACCESS_UNORDERED_ACCESS, read] }], false),
            ("NON_PIXEL_SHADING", vec![Global { sync: [SYNC_COMPUTE_SHADING, non_pixel], access: [ACCESS_UNORDERED_ACCESS, read] }], false),
            ("legacy UAV barrier, then FULL", vec![FULL], true),
            // The waits around copies of `LEONIDA_COPY_SOURCE_BARRIER`.
            ("legacy UAV barrier, then CopyBefore", vec![super::Wait::CopyBefore.global_with(true)], true),
            ("legacy UAV barrier, then CardCopyBefore", vec![super::Wait::CardCopyBefore.global_with(true)], true),
            // Those of `LEONIDA_DEEP_BARRIERS` and `LEONIDA_RT_PARALLEL_BLAS`.
            ("buffers before a copy", vec![super::BUFFERS_BEFORE_COPY], false),
            ("buffers after a copy", vec![super::BUFFERS_AFTER_COPY], false),
            ("legacy UAV barrier, then buffers", vec![super::BUFFERS], true),
            ("around ray-tracing builds", super::recorder::RT_WAITS.to_vec(), false),
        ];
        let refused = Global { sync: [SYNC_ALL, SYNC_ALL], access: [0x20, ACCESS_SHADER_RESOURCE] };
        let mut ran = 0;
        // SAFETY: plain D3D12 and DXGI calls with valid out pointers.
        unsafe {
            // Turned on once in the process, and not once a device exists
            // (that would remove it): `crate::cardwrite::tests`.
            let layer = crate::cardwrite::tests::debug_layer_before_device(true);
            eprintln!(
                "debug layer: {}",
                if layer { "on" } else { "not on (no Graphics Tools, or a device was made before without it): the runtime's own checks only" }
            );
            let dxgi: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
            let adapters: [(&str, Option<IDXGIAdapter>); 2] =
                [("hardware", dxgi.EnumAdapters(0).ok()), ("WARP", dxgi.EnumWarpAdapter().ok())];
            for (backend, adapter) in adapters {
                let Some(adapter) = adapter else {
                    eprintln!("{backend}: no adapter");
                    continue;
                };
                let mut device: Option<ID3D12Device> = None;
                if let Err(e) = D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) {
                    eprintln!("{backend}: no device ({e})");
                    continue;
                }
                let device = device.expect("a device");
                let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
                let enhanced = device
                    .CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS12, (&raw mut options).cast(), size_of_val(&options) as u32)
                    .is_ok()
                    && options.EnhancedBarriersSupported.as_bool();
                assert!(enhanced, "{backend}: no enhanced barriers");
                for (name, globals, uav_first) in &cases {
                    let (said, closed, ran) = barriers_said(&device, globals, *uav_first);
                    eprintln!("{backend}, {name}: closed {closed}, ran {ran}, said {said:?}");
                    assert!(closed && ran && said.is_empty(), "{backend}, {name}: closed {closed}, ran {ran}, said {said:?}");
                }
                let (said, closed, _) = barriers_said(&device, &[refused], false);
                eprintln!("{backend}, a refused pair (control): closed {closed}, said {said:?}");
                assert!(!closed, "{backend}: a pair no global barrier may have closed");
                // (Severity 0, 1: corruption, error.)
                assert!(!layer || said.iter().any(|m| m.0 <= 1), "{backend}: the layer let a refused pair pass: {said:?}");
                ran += 1;
            }
        }
        assert!(ran > 0, "no device");
    }
}

/// Copies on the card and the shader writes and reads around them, on the device (ignored:
/// device tests). Before a copy: a dispatch's (or a draw's) atomic writes to a counter, then a
/// copy that reads it (the counters of the title's particles copied into indirect arguments):
/// how many copies read the counter before the writes, behind each of the waits the layer
/// records there. After a copy: a copy into an argument buffer, then a dispatch that reads it,
/// or an indirect dispatch that takes its arguments from it: how many reads find the bytes from
/// before the copy.
#[cfg(test)]
mod device_copy_source_tests {
    use super::{
        ACCESS_COPY_SOURCE, ACCESS_UNORDERED_ACCESS, FULL, Global, SYNC_ALL, SYNC_COMPUTE_SHADING, SYNC_COPY, Wait,
    };
    use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::*;
    use windows::core::Interface;

    /// Groups of 64 threads a dispatch adds 1 to its counter with, and pixels of the draw's
    /// 64 x 64 viewport: what each copy must read.
    pub(super) const GROUPS: u32 = 64;
    pub(super) const EXPECTED: u32 = 64 * GROUPS;
    /// Write-then-copy pairs a list, and lists a case: a counter of its own for each pair.
    const PAIRS: u32 = 1024;
    const LISTS: u32 = 16;
    /// Copy-then-read pairs a list, lists a case, the groups the copied arguments ask for, and
    /// the bytes of the copy ahead of each argument copy (it keeps the copies busy, so a read
    /// that does not wait for them finds the arguments not yet there).
    const READ_PAIRS: u32 = 1024;
    const READ_LISTS: u32 = 4;
    const ARGS_X: u32 = 16;
    const FILLER: u64 = 1 << 20;

    const COMPUTE_WRITER: &str = "RWByteAddressBuffer counters : register(u0);\n\
        cbuffer Pair : register(b0) { uint slot; };\n\
        [numthreads(64, 1, 1)] void main() { uint before; counters.InterlockedAdd(slot * 4, 1, before); }\n";
    const RASTER_VERTICES: &str = "float4 main(uint id : SV_VertexID) : SV_Position {\n\
        float2 uv = float2((id << 1) & 2, id & 2);\n\
        return float4(uv * float2(2, -2) + float2(-1, 1), 0, 1); }\n";
    const RASTER_PIXELS: &str = "RWByteAddressBuffer counters : register(u0);\n\
        cbuffer Pair : register(b0) { uint slot; };\n\
        void main(float4 at : SV_Position) { uint before; counters.InterlockedAdd(slot * 4, 1, before); }\n";
    const ARGS_READER: &str = "ByteAddressBuffer args : register(t0);\n\
        RWByteAddressBuffer results : register(u0);\n\
        cbuffer Pair : register(b0) { uint slot; };\n\
        [numthreads(1, 1, 1)] void main() { results.Store(slot * 4, args.Load(slot * 12)); }\n";
    const GROUP_COUNTER: &str = "RWByteAddressBuffer results : register(u0);\n\
        cbuffer Pair : register(b0) { uint slot; };\n\
        [numthreads(1, 1, 1)] void main() { uint before; results.InterlockedAdd(slot * 4, 1, before); }\n";

    /// What stands between a write and the copy of its counter, or between a copy and the read
    /// of its bytes.
    #[derive(Clone, Copy, Debug)]
    enum Between {
        /// Nothing (the witness: the race the waits close).
        Nothing,
        /// A legacy UAV barrier of no resource: a title's barrier on a buffer (`crate::list`
        /// `barrier`), and the wait before the copies of `HostList::card_constants_at`, a
        /// prelude and the copies back of readback objects in 2.0.5.
        LegacyUav,
        /// A legacy UAV barrier, then a global barrier.
        LegacyUavThen(&'static str, Global),
        /// A global barrier.
        Only(&'static str, Global),
    }

    impl Between {
        fn name(self) -> String {
            match self {
                Between::Nothing => "nothing".into(),
                Between::LegacyUav => "legacy UAV barrier".into(),
                Between::LegacyUavThen(name, _) => format!("legacy UAV barrier, then {name}"),
                Between::Only(name, _) => name.into(),
            }
        }

        /// Records it into `list`.
        fn record(self, list: &ID3D12GraphicsCommandList, list7: &ID3D12GraphicsCommandList7) {
            let uav = || {
                // SAFETY: an open list.
                unsafe { list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]) }
            };
            match self {
                Between::Nothing => {}
                Between::LegacyUav => uav(),
                Between::LegacyUavThen(_, g) => {
                    uav();
                    super::record(list7, &[g], &[]);
                }
                Between::Only(_, g) => super::record(list7, &[g], &[]),
            }
        }
    }

    pub(super) fn buffer(device: &ID3D12Device, kind: D3D12_HEAP_TYPE, size: u64, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let props = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: if kind == D3D12_HEAP_TYPE_DEFAULT { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: valid descriptions and out pointer.
        unsafe { device.CreateCommittedResource(&props, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.expect("a buffer");
        made.expect("a buffer")
    }

    pub(super) fn shader(source: &str, target: windows::core::PCSTR) -> Vec<u8> {
        crate::host::compile(source, windows::core::s!("main"), target).expect("a shader of the test compiles")
    }

    fn bytecode(code: &[u8]) -> D3D12_SHADER_BYTECODE {
        D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() }
    }

    pub(super) fn compute_pipeline(device: &ID3D12Device, root: &ID3D12RootSignature, code: &[u8]) -> ID3D12PipelineState {
        // SAFETY: the description borrows live objects and bytes through the call.
        unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(root),
                CS: bytecode(code),
                ..Default::default()
            })
        }
        .expect("a compute pipeline")
    }

    /// A pipeline that draws a triangle over the viewport with no target, its pixels adding to
    /// a counter (raster writes, as a title's pixel shader writes an unordered access view).
    fn raster_pipeline(device: &ID3D12Device, root: &ID3D12RootSignature) -> ID3D12PipelineState {
        raster_pipeline_of(device, root, RASTER_PIXELS)
    }

    /// [`raster_pipeline`] with the pixels of `pixels`.
    pub(super) fn raster_pipeline_of(device: &ID3D12Device, root: &ID3D12RootSignature, pixels: &str) -> ID3D12PipelineState {
        let (vs, ps) = (shader(RASTER_VERTICES, windows::core::s!("vs_5_1")), shader(pixels, windows::core::s!("ps_5_1")));
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: a borrowed pointer, the root signature outlives the call.
            pRootSignature: unsafe { std::mem::transmute_copy(root) },
            VS: bytecode(&vs),
            PS: bytecode(&ps),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 0,
            DSVFormat: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        // SAFETY: the description borrows live objects and bytes through the call.
        unsafe { device.CreateGraphicsPipelineState(&desc) }.expect("a graphics pipeline")
    }

    /// What writes the counters: a dispatch of [`GROUPS`] groups, or a draw over 64 x 64 pixels.
    struct Writer {
        pso: ID3D12PipelineState,
        raster: bool,
    }

    /// Runs one list after another on a new queue, then waits for them.
    pub(super) fn run(device: &ID3D12Device, lists: u32, mut record: impl FnMut(u32, &ID3D12GraphicsCommandList, &ID3D12GraphicsCommandList7)) {
        // SAFETY: plain D3D12 calls on objects made here; the lists are kept until their run
        // was waited for.
        unsafe {
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .expect("a queue");
            let mut kept = Vec::new();
            for l in 0..lists {
                let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
                let list: ID3D12GraphicsCommandList =
                    device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).expect("a list");
                let list7: ID3D12GraphicsCommandList7 = list.cast().expect("a list with enhanced barriers");
                record(l, &list, &list7);
                list.Close().expect("the list closes");
                queue.ExecuteCommandLists(&[Some(list.cast().expect("a command list"))]);
                kept.push((alloc, list));
            }
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence");
            queue.Signal(&fence, 1).expect("a signal");
            let since = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 && since.elapsed().as_secs() < 60 {
                std::thread::yield_now();
            }
            assert!(fence.GetCompletedValue() >= 1 && device.GetDeviceRemovedReason().is_ok(), "the lists did not run");
        }
    }

    /// The dwords of `buffer` (`n`) other than `expected`, read back behind [`FULL`].
    pub(super) fn wrong_dwords(device: &ID3D12Device, buffer: &ID3D12Resource, n: u64, expected: u32) -> u32 {
        let back = self::buffer(device, D3D12_HEAP_TYPE_READBACK, n * 4, D3D12_RESOURCE_STATE_COPY_DEST);
        run(device, 1, |_, list, list7| {
            super::record(list7, &[FULL], &[]);
            // SAFETY: an open list, live buffers.
            unsafe { list.CopyBufferRegion(&back, 0, buffer, 0, n * 4) };
        });
        // SAFETY: the read back's run was waited for; `n` dwords are mapped.
        unsafe {
            let mut data = std::ptr::null_mut();
            back.Map(0, None, Some(&mut data)).expect("the read back maps");
            let read = std::slice::from_raw_parts(data.cast::<u32>(), n as usize);
            let wrong = read.iter().filter(|&&v| v != expected).count() as u32;
            back.Unmap(0, None);
            wrong
        }
    }

    /// `LISTS` lists of `PAIRS` pairs (a write adding to counter `n`, `between`, a copy of
    /// counter `n` to slot `n` of another buffer): how many copies hold another value than the
    /// writer's count.
    fn wrong_copies(device: &ID3D12Device, root: &ID3D12RootSignature, writer: &Writer, between: Between) -> u32 {
        let n = u64::from(PAIRS * LISTS);
        let counters = buffer(device, D3D12_HEAP_TYPE_DEFAULT, n * 4, D3D12_RESOURCE_STATE_COMMON);
        let copies = buffer(device, D3D12_HEAP_TYPE_DEFAULT, n * 4, D3D12_RESOURCE_STATE_COMMON);
        run(device, LISTS, |l, list, list7| {
            // SAFETY: an open list; live objects, held through the run.
            unsafe {
                if writer.raster {
                    list.SetGraphicsRootSignature(root);
                    list.SetPipelineState(&writer.pso);
                    list.SetGraphicsRootUnorderedAccessView(1, counters.GetGPUVirtualAddress());
                    list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    list.RSSetViewports(&[D3D12_VIEWPORT { Width: 64.0, Height: 64.0, MaxDepth: 1.0, ..Default::default() }]);
                    list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { left: 0, top: 0, right: 64, bottom: 64 }]);
                } else {
                    list.SetComputeRootSignature(root);
                    list.SetPipelineState(&writer.pso);
                    list.SetComputeRootUnorderedAccessView(1, counters.GetGPUVirtualAddress());
                }
                for p in 0..PAIRS {
                    let slot = l * PAIRS + p;
                    if writer.raster {
                        list.SetGraphicsRoot32BitConstant(0, slot, 0);
                        list.DrawInstanced(3, 1, 0, 0);
                    } else {
                        list.SetComputeRoot32BitConstant(0, slot, 0);
                        list.Dispatch(GROUPS, 1, 1);
                    }
                    between.record(list, list7);
                    let at = u64::from(slot) * 4;
                    list.CopyBufferRegion(&copies, at, &counters, at, 4);
                }
            }
        });
        wrong_dwords(device, &copies, n, EXPECTED)
    }

    /// `READ_LISTS` lists of `READ_PAIRS` pairs (a copy of [`FILLER`] bytes, a copy of the
    /// dispatch arguments of pair `n` into an argument buffer that held zeroes, `between`, then
    /// a read of them): with `indirect`, an indirect dispatch of those arguments whose groups
    /// each add 1 to result `n`; else a dispatch that stores their first dword in result `n`.
    /// How many results are not [`ARGS_X`].
    fn wrong_reads(device: &ID3D12Device, root: &ID3D12RootSignature, pso: &ID3D12PipelineState, indirect: bool, between: Between) -> u32 {
        let n = u64::from(READ_PAIRS * READ_LISTS);
        let source = buffer(device, D3D12_HEAP_TYPE_UPLOAD, n * 12, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: an upload buffer of `n` arguments, mapped for this write alone.
        unsafe {
            let mut data = std::ptr::null_mut();
            source.Map(0, None, Some(&mut data)).expect("the arguments map");
            let args = std::slice::from_raw_parts_mut(data.cast::<[u32; 3]>(), n as usize);
            args.fill([ARGS_X, 1, 1]);
            source.Unmap(0, None);
        }
        let args = buffer(device, D3D12_HEAP_TYPE_DEFAULT, n * 12, D3D12_RESOURCE_STATE_COMMON);
        let results = buffer(device, D3D12_HEAP_TYPE_DEFAULT, n * 4, D3D12_RESOURCE_STATE_COMMON);
        let [from, to] = [(); 2].map(|()| buffer(device, D3D12_HEAP_TYPE_DEFAULT, FILLER, D3D12_RESOURCE_STATE_COMMON));
        let signature: Option<ID3D12CommandSignature> = indirect.then(|| {
            let arg = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
            let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &arg, NodeMask: 0 };
            let mut made: Option<ID3D12CommandSignature> = None;
            // SAFETY: a valid description; no root signature for a dispatch-only signature.
            unsafe { device.CreateCommandSignature(&desc, None, &mut made) }.expect("a command signature");
            made.expect("a command signature")
        });
        run(device, READ_LISTS, |l, list, list7| {
            // SAFETY: an open list; live objects, held through the run.
            unsafe {
                list.SetComputeRootSignature(root);
                list.SetPipelineState(pso);
                list.SetComputeRootUnorderedAccessView(1, results.GetGPUVirtualAddress());
                list.SetComputeRootShaderResourceView(2, args.GetGPUVirtualAddress());
                for p in 0..READ_PAIRS {
                    let slot = l * READ_PAIRS + p;
                    let at = u64::from(slot) * 12;
                    list.CopyBufferRegion(&to, 0, &from, 0, FILLER);
                    list.CopyBufferRegion(&args, at, &source, at, 12);
                    between.record(list, list7);
                    list.SetComputeRoot32BitConstant(0, slot, 0);
                    match &signature {
                        Some(signature) => list.ExecuteIndirect(signature, 1, &args, at, None, 0),
                        None => list.Dispatch(1, 1, 1),
                    }
                }
            }
        });
        wrong_dwords(device, &results, n, ARGS_X)
    }

    /// The default adapter and WARP, each with its device and a root signature of a constant,
    /// an unordered access view and a shader resource view (root views).
    pub(super) fn devices() -> Vec<(String, bool, ID3D12Device, ID3D12RootSignature)> {
        let mut out = Vec::new();
        // SAFETY: plain D3D12 and DXGI calls with valid out pointers.
        unsafe {
            let dxgi: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI");
            let adapters: [(&str, Option<IDXGIAdapter>); 2] = [("hardware", dxgi.EnumAdapters(0).ok()), ("WARP", dxgi.EnumWarpAdapter().ok())];
            for (backend, adapter) in adapters {
                let Some(adapter) = adapter else {
                    eprintln!("{backend}: no adapter");
                    continue;
                };
                let mut device: Option<ID3D12Device> = None;
                if let Err(e) = D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) {
                    eprintln!("{backend}: no device ({e})");
                    continue;
                }
                let device = device.expect("a device");
                let desc = adapter.GetDesc().unwrap_or_default();
                let name = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_owned();
                let root = crate::host::root_signature_from_params(
                    &device,
                    &[
                        crate::host::root_param_constants(0, 1),
                        crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
                        crate::host::root_param_descriptor(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
                    ],
                )
                .expect("a root signature");
                out.push((format!("{backend} ({name})"), backend == "hardware" && desc.VendorId == 0x10DE, device, root));
            }
        }
        assert!(!out.is_empty(), "no device");
        out
    }

    /// The witness: on an NVIDIA card the copies with no wait, or behind the waits of 2.0.5,
    /// must run ahead (else the test shows no hole there, and the waits' 0 proves nothing);
    /// elsewhere what they give is said, not judged.
    fn witness(name: &str, nvidia: bool, case: &str, wrong: u32, of: u32) {
        if wrong == 0 {
            eprintln!("  WITNESS {name}, {case}: no read early on this device: the test shows no hole here");
            assert!(!nvidia, "{name}, {case}: the witness found no read early on an NVIDIA card (the hole is expected there)");
        } else {
            eprintln!("  witness {name}, {case}: {wrong} of {of} read early (the hole)");
        }
    }

    /// Before a copy: on the default adapter (and WARP, for reference), the copies behind each
    /// wait that read the counter before the writes of a dispatch, or of a draw's pixels. The
    /// waits `LEONIDA_COPY_SOURCE_BARRIER` makes ([`Wait::CopyBefore`], [`Wait::CardCopyBefore`])
    /// leave none. With no wait, behind a legacy UAV barrier and behind 2.0.5's
    /// [`Wait::CopyBefore`] the copies run ahead on an NVIDIA card (the witness, [`witness`]):
    /// all 16,384 on an RTX 4070 Laptop; 16,375 behind a legacy UAV barrier on an RTX 3090
    /// (driver 621.40). Also counted: [`FULL`], ALL / UNORDERED_ACCESS to COPY / COMMON (all
    /// 16,384 ahead on the RTX 4070 Laptop: COMMON after with COPY after orders nothing there)
    /// and COMPUTE_SHADING / UNORDERED_ACCESS to COPY / COPY_SOURCE. WARP: 20 ahead with
    /// nothing, none behind any barrier.
    #[test]
    #[ignore = "requires D3D12 (device test)"]
    fn a_copy_behind_the_wait_before_it_reads_what_shaders_wrote() {
        let fixed = [
            Between::LegacyUavThen("2.0.6's CopyBefore", Wait::CopyBefore.global_with(true)),
            Between::LegacyUavThen("CardCopyBefore", Wait::CardCopyBefore.global_with(true)),
            Between::Only("CardCopyBefore", Wait::CardCopyBefore.global_with(true)),
            Between::Only("LEONIDA_DEEP_BARRIERS's CopyBefore", super::BUFFERS_BEFORE_COPY),
            Between::LegacyUavThen("LEONIDA_DEEP_BARRIERS's wait for a buffer", super::BUFFERS),
        ];
        let witnesses = [
            Between::Nothing,
            Between::LegacyUav,
            Between::LegacyUavThen("2.0.5's CopyBefore", Wait::CopyBefore.global_with(false)),
        ];
        let references = [
            Between::Only("FULL", FULL),
            Between::Only("ALL / UAV to COPY / COMMON", Global { sync: [SYNC_ALL, SYNC_COPY], access: [ACCESS_UNORDERED_ACCESS, 0] }),
            Between::Only(
                "COMPUTE_SHADING / UAV to COPY / COPY_SOURCE",
                Global { sync: [SYNC_COMPUTE_SHADING, SYNC_COPY], access: [ACCESS_UNORDERED_ACCESS, ACCESS_COPY_SOURCE] },
            ),
        ];
        let _one = crate::cardwrite::tests::one_device_test();
        let of = PAIRS * LISTS;
        for (name, nvidia, device, root) in devices() {
            let writers = [
                ("dispatch", Writer { pso: compute_pipeline(&device, &root, &shader(COMPUTE_WRITER, windows::core::s!("cs_5_1"))), raster: false }),
                ("draw", Writer { pso: raster_pipeline(&device, &root), raster: true }),
            ];
            for (what, writer) in &writers {
                let name = format!("{name}, written by a {what}");
                for between in witnesses {
                    let wrong = wrong_copies(&device, &root, writer, between);
                    eprintln!("{name}, {}: {wrong} of {of} copies read the counter early", between.name());
                    // The raster writes are counted with the witness's words, not judged.
                    witness(&name, nvidia && !writer.raster, &between.name(), wrong, of);
                }
                for between in references {
                    let wrong = wrong_copies(&device, &root, writer, between);
                    eprintln!("{name}, {} (a reference, counted): {wrong} of {of} copies read the counter early", between.name());
                }
                for between in fixed {
                    let wrong = wrong_copies(&device, &root, writer, between);
                    eprintln!("{name}, {}: {wrong} of {of} copies read the counter early", between.name());
                    assert_eq!(wrong, 0, "{name}, {}: copies read the counter before the writes", between.name());
                }
            }
        }
    }

    /// After a copy: on the default adapter (and WARP), the reads behind each wait that find the
    /// copied arguments not yet there: a dispatch reading them through a shader resource view,
    /// an indirect dispatch fetching them. [`Wait::CopyAfter`] (COPY / COPY_SOURCE | COPY_DEST to
    /// ALL / COMMON, as in 2.0.5: the switch leaves it) leaves none; [`FULL`] is counted. The
    /// witness, nothing between: on an RTX 4070 Laptop 4,095 of 4,096 indirect dispatches
    /// fetched the arguments early (judged on an NVIDIA card) and no dispatch read them early
    /// (counted, not judged); WARP: all 4,096 early, each way.
    #[test]
    #[ignore = "requires D3D12 (device test)"]
    fn a_read_behind_the_wait_after_a_copy_finds_the_copied_bytes() {
        let _one = crate::cardwrite::tests::one_device_test();
        let of = READ_PAIRS * READ_LISTS;
        for (name, nvidia, device, root) in devices() {
            let readers = [
                ("a dispatch reading them", false, compute_pipeline(&device, &root, &shader(ARGS_READER, windows::core::s!("cs_5_1")))),
                ("an indirect dispatch of them", true, compute_pipeline(&device, &root, &shader(GROUP_COUNTER, windows::core::s!("cs_5_1")))),
            ];
            for (what, indirect, pso) in &readers {
                let name = format!("{name}, {what}");
                let wrong = wrong_reads(&device, &root, pso, *indirect, Between::Nothing);
                eprintln!("{name}, nothing: {wrong} of {of} reads early");
                // A dispatch's read showed no hole on the card measured: counted, not judged.
                witness(&name, nvidia && *indirect, "nothing", wrong, of);
                let wrong = wrong_reads(&device, &root, pso, *indirect, Between::Only("FULL", FULL));
                eprintln!("{name}, FULL (a reference, counted): {wrong} of {of} reads early");
                for between in [
                    Between::Only("CopyAfter", Wait::CopyAfter.global_with(true)),
                    Between::Only("LEONIDA_DEEP_BARRIERS's CopyAfter", super::BUFFERS_AFTER_COPY),
                    Between::Only("LEONIDA_DEEP_BARRIERS's wait for a buffer", super::BUFFERS),
                ] {
                    let wrong = wrong_reads(&device, &root, pso, *indirect, between);
                    eprintln!("{name}, {}: {wrong} of {of} reads early", between.name());
                    assert_eq!(wrong, 0, "{name}, {}: reads found the copied bytes not yet there", between.name());
                }
            }
        }
    }

    /// The waits around a copy are pairs D3D12 takes in a global barrier
    /// ([`Global::global_takes`]), with the switch on and off.
    #[test]
    fn the_waits_around_a_copy_are_global_barriers_d3d12_takes() {
        for on in [true, false] {
            for wait in [Wait::CopyBefore, Wait::CardCopyBefore, Wait::CopyAfter] {
                assert!(wait.global_with(on).global_takes(), "{on}");
            }
        }
        assert_ne!(Wait::CopyBefore.global_with(true), Wait::CopyBefore.global_with(false));
    }
}

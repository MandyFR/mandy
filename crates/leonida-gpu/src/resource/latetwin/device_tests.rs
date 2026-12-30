//! On the card: what the copies between a depth texture and its twin leave in
//! both, with those left out that change nothing (`crate::barriers::twins`) and
//! with ranges of a texture with a stencil plane.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use super::super::*;
use crate::barriers::WHOLE;
use crate::host::{HostList, host, transition};

pub(crate) const DEPTH_WRITE: u32 = 0x10;
pub(crate) const UNORDERED: u32 = 0x8;
pub(crate) const READ: u32 = 0xC0;

/// The queue the test's lists run on, one after another.
pub(crate) struct Card {
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    sent: std::cell::Cell<u64>,
}

impl Card {
    pub(crate) fn new() -> Card {
        let device = &host().expect("a D3D12 device").device;
        // SAFETY: plain object creation.
        unsafe {
            Card {
                queue: device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).expect("a queue"),
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("a fence"),
                sent: Default::default(),
            }
        }
    }

    pub(crate) fn run(&self, list: ID3D12CommandList) {
        self.sent.set(self.sent.get() + 1);
        // SAFETY: a closed list whose objects live until it has run, which is waited for here.
        unsafe {
            self.queue.ExecuteCommandLists(&[Some(list)]);
            self.queue.Signal(&self.fence, self.sent.get()).expect("a signal");
            self.fence.SetEventOnCompletion(self.sent.get(), Default::default()).expect("the list to run");
            host().unwrap().device.GetDeviceRemovedReason().expect("the device to stand");
        }
    }

    /// The first texel's 4 bytes of each subresource from `first` on of `texture`, which is in the
    /// common layout, or in legacy state `rest`.
    pub(crate) fn texels(&self, texture: &ID3D12Resource, first: u32, count: usize, rest: Option<D3D12_RESOURCE_STATES>) -> Vec<[u8; 4]> {
        let device = &host().unwrap().device;
        let mut rows = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); count];
        let mut size = 0;
        let mut back: Option<ID3D12Resource> = None;
        // SAFETY: descriptions and out pointers of this function; the list has run before the buffer is read.
        unsafe {
            device.GetCopyableFootprints(&texture.GetDesc(), first, count as u32, 0, Some(rows.as_mut_ptr()), None, None, Some(&mut size));
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: size,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            device
                .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
                .expect("a buffer");
            let back = back.expect("a buffer");
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).expect("an allocator");
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).expect("a list");
            let moved = |from, to| {
                if rest.is_some() {
                    list.ResourceBarrier(&[transition(texture, from, to)]);
                }
            };
            let rest_state = rest.unwrap_or_default();
            moved(rest_state, D3D12_RESOURCE_STATE_COPY_SOURCE);
            for (i, row) in rows.iter().enumerate() {
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&back),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *row },
                };
                let from = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(texture),
                    Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: first + i as u32 },
                };
                list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            }
            moved(D3D12_RESOURCE_STATE_COPY_SOURCE, rest_state);
            list.Close().expect("closed");
            self.run(list.cast().unwrap());
            let mut bytes = std::ptr::null_mut();
            back.Map(0, None, Some(&mut bytes)).expect("mapped");
            rows.iter().map(|row| bytes.cast::<u8>().add(row.Offset as usize).cast::<[u8; 4]>().read_unaligned()).collect()
        }
    }
}

/// Clears mip `mip` of slice `slice` of a depth texture that is in the depth-write layout.
pub(crate) fn clear(list: &HostList, copy: &HostTexture, format: i32, (mip, slice): (u32, u32), depth: f32, stencil: Option<u8>) {
    let view = D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT(format),
        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2DARRAY,
        Anonymous: D3D12_DEPTH_STENCIL_VIEW_DESC_0 {
            Texture2DArray: D3D12_TEX2D_ARRAY_DSV { MipSlice: mip, FirstArraySlice: slice, ArraySize: 1 },
        },
        ..Default::default()
    };
    let view = host().unwrap().dsv(&copy.texture, Some(&view));
    let flags = if stencil.is_some() { D3D12_CLEAR_FLAG_DEPTH | D3D12_CLEAR_FLAG_STENCIL } else { D3D12_CLEAR_FLAG_DEPTH };
    // SAFETY: an open list and a view of a live texture.
    unsafe { list.list.ClearDepthStencilView(view, flags, depth, stencil.unwrap_or(0), None) };
}

/// [`title`] for another module's test: where its texture is, and what holds it.
pub(crate) fn held_title(format: u32) -> (usize, Box<dyn std::any::Any>) {
    held_title_of(format, 1)
}

/// [`held_title`] of so many slices.
pub(crate) fn held_title_of(format: u32, slices: u16) -> (usize, Box<dyn std::any::Any>) {
    held_title_with(format, slices, [256, 256], 6)
}

/// [`held_title_of`] of another size, with these bind flags.
pub(crate) fn held_title_with(format: u32, slices: u16, size: [u32; 2], flags: u32) -> (usize, Box<dyn std::any::Any>) {
    let made = title_with(format, 1, slices, size, flags);
    (std::ptr::from_ref(&*made.0) as usize, Box::new(made))
}

/// A layer of the title's of two whole numbers a point, made in `layout`, for another module's test: where it is, and what holds it.
pub(crate) fn held_glass([width, height]: [u32; 2], layout: u32) -> (usize, Box<dyn std::any::Any>) {
    let memory = vec![0u8; 4096];
    let desc = ResourceDesc {
        dimension: 3,
        alignment: 0,
        width: u64::from(width),
        height,
        depth_or_array_size: 1,
        mip_levels: 1,
        format: 17,
        sample_count: 1,
        sample_quality: 0,
        layout: 0,
        flags: 1,
    };
    let on_card = HeapProperties { kind: 1, cpu_pages: 0, pool: 0, creation_nodes: 0, visible_nodes: 0 };
    let made = new_resource(desc, on_card, 0, Backing::Address(memory.as_ptr().cast_mut()), layout, std::ptr::null(), &[]);
    let this = std::ptr::from_ref::<Resource>(&made) as usize;
    textures().insert(this);
    (this, Box::new((made, memory)))
}

fn title(format: u32, mips: u16, slices: u16) -> (Box<Resource>, Vec<u8>) {
    title_with(format, mips, slices, [256, 256], 6)
}

fn title_with(format: u32, mips: u16, slices: u16, size: [u32; 2], flags: u32) -> (Box<Resource>, Vec<u8>) {
    let memory = vec![0u8; 4096];
    let desc = ResourceDesc {
        dimension: 3,
        alignment: 0,
        width: u64::from(size[0]),
        height: size[1],
        depth_or_array_size: slices,
        mip_levels: mips,
        format,
        sample_count: 1,
        sample_quality: 0,
        layout: 0,
        flags,
    };
    let on_card = HeapProperties { kind: 1, cpu_pages: 0, pool: 0, creation_nodes: 0, visible_nodes: 0 };
    // Made in DEPTH_STENCIL_WRITE.
    let title = new_resource(desc, on_card, 0, Backing::Address(memory.as_ptr().cast_mut()), 4, std::ptr::null(), &[]);
    textures().insert(std::ptr::from_ref::<Resource>(&title) as usize);
    (title, memory)
}

/// The copies recorded since the last asking: into depth textures, into twins.
pub(crate) fn copies() -> [u64; 2] {
    [2, 3].map(|i| TWINS[i].swap(0, std::sync::atomic::Ordering::Relaxed))
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_copy_left_out_changes_nothing_and_the_rest_of_one_is_made() {
    let (card, (title, _memory)) = (Card::new(), title(40, 3, 1));
    let this: This = std::ptr::from_ref::<Resource>(&title).cast();
    let copy = host_copy(this).expect("a host copy");
    let list = host().unwrap().new_list().expect("a list");
    let moves = |before, after| crate::barriers::title_transition(&list, this as usize, u32::MAX, before, after);
    let draws = |depth: f32| {
        let [write, back] = crate::barriers::depth_written(&copy);
        list.list.textures(&[write]);
        (0..3).for_each(|mip| clear(&list, &copy, 40, (mip, 0), depth, None));
        list.list.textures(&[back]);
    };
    copies();
    (0..3).for_each(|mip| clear(&list, &copy, 40, (mip, 0), 0.25, None));
    moves(DEPTH_WRITE, UNORDERED);
    assert_eq!(copies(), [0, 1]);
    let twin = twin_there(this).expect("its twin").clone();
    // Nothing wrote either: out, in and out again.
    moves(UNORDERED, READ);
    moves(READ, UNORDERED);
    moves(UNORDERED, READ);
    moves(READ, UNORDERED);
    assert_eq!(copies(), [0, 0]);
    // The texture is drawn into (in the layout unordered access has here): a mip, then all of them.
    draws(0.75);
    list.twin_in(&copy, &twin, [1, 0, 0, 0, 0, 0]);
    list.twin_in(&copy, &twin, WHOLE);
    list.twin_in(&copy, &twin, [0, 2, 0, 1, 0, 1]);
    assert_eq!(copies(), [0, 2]);
    // The first mip, then the first two: the second alone is copied. The third keeps what it had.
    draws(0.125);
    list.twin_in(&copy, &twin, [0, 1, 0, 1, 0, 1]);
    list.twin_in(&copy, &twin, [0, 2, 0, 1, 0, 1]);
    assert_eq!(copies(), [0, 2]);
    list.close();
    card.run(list.list.to_send().expect("a list to send"));
    let floats = |texels: Vec<[u8; 4]>| texels.into_iter().map(f32::from_le_bytes).collect::<Vec<_>>();
    assert_eq!(floats(card.texels(&copy.texture, 0, 3, None)), [0.125; 3]);
    let at_rest = Some(D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    assert_eq!(floats(card.texels(&twin.colour.texture, 0, 3, at_rest)), [0.125, 0.125, 0.75]);
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_range_of_a_texture_with_a_stencil_plane_is_given_and_nothing_beside_it() {
    let (card, (title, _memory)) = (Card::new(), title(20, 2, 2));
    let this: This = std::ptr::from_ref::<Resource>(&title).cast();
    let copy = host_copy(this).expect("a host copy");
    let list = host().unwrap().new_list().expect("a list");
    let each = [(0, 0), (1, 0), (0, 1), (1, 1)];
    for (i, at) in each.into_iter().enumerate() {
        clear(&list, &copy, 20, at, 0.25, Some(10 + i as u8));
    }
    crate::barriers::title_transition(&list, this as usize, u32::MAX, DEPTH_WRITE, UNORDERED);
    let twin = twin_there(this).expect("its twin").clone();
    assert!(twin.through.is_some() && twin.plane.is_some());
    let [write, back] = crate::barriers::depth_written(&copy);
    list.list.textures(&[write]);
    each.into_iter().for_each(|at| clear(&list, &copy, 20, at, 0.5, Some(99)));
    list.list.textures(&[back]);
    // Out of the twins, whose stencil is what the texture's was and whose depth plane nothing wrote: the
    // depth plane of one subresource, the stencil plane of another, both of a third. Into them, the first's
    // stencil.
    list.twin_out(&copy, &twin, [0, 1, 1, 1, 0, 1]);
    list.twin_out(&copy, &twin, [1, 1, 0, 1, 1, 1]);
    list.twin_out(&copy, &twin, [1, 1, 1, 1, 0, 2]);
    list.twin_in(&copy, &twin, [0, 1, 0, 1, 1, 1]);
    list.close();
    card.run(list.list.to_send().expect("a list to send"));
    let bytes = |texels: Vec<[u8; 4]>| texels.into_iter().map(|t| t[0]).collect::<Vec<_>>();
    let depth: Vec<f32> = card.texels(&copy.texture, 0, 4, None).into_iter().map(f32::from_le_bytes).collect();
    assert_eq!(depth, [0.5, 0.5, 0.0, 0.0]);
    assert_eq!(bytes(card.texels(&copy.texture, 4, 4, None)), [99, 11, 99, 13]);
    let at_rest = Some(D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    assert_eq!(bytes(card.texels(&twin.colour.texture, 0, 4, at_rest)), [99, 11, 12, 13]);
}

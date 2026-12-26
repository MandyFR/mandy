//! On the card: what a depth texture and its twin hold where the copy into the twin
//! waits, against what they hold where it is recorded at the barrier. Each test in a
//! process of its own, with `LEONIDA_TWIN_COPY_LATE=1`.

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::core::s;

use super::*;
use crate::host::host;
use crate::object::This;
use crate::resource::latetwin::device_tests::{Card, DEPTH_WRITE, READ, UNORDERED, clear, copies, held_title};
use crate::resource::{HostTexture, host_copy, twin_there};

/// Stores 0.5 into the texels of a 256x256 texture from column `from` on, a group 32x32 of them.
const STORE: &str = "RWTexture2D<float> to : register(u0); cbuffer C : register(b0) { uint from; };
[RootSignature(\"RootConstants(num32BitConstants=1, b0), DescriptorTable(UAV(u0))\")] [numthreads(32, 32, 1)]
void main(uint3 id : SV_DispatchThreadID) { if (id.x >= from && id.x < 256 && id.y < 256) to[id.xy] = 0.5; }";

struct Store {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    heap: ID3D12DescriptorHeap,
}

impl Store {
    /// The pass on `texture`, seen as `format`.
    fn new(texture: &ID3D12Resource, format: i32) -> Store {
        let device = &host().unwrap().device;
        let mut code = None;
        // SAFETY: a source and out pointers of this function; plain creation calls.
        unsafe {
            D3DCompile(STORE.as_ptr().cast(), STORE.len(), None, None, None, s!("main"), s!("cs_5_1"), 0, 0, &mut code, None).expect("compiled");
            let code = code.unwrap();
            let bytes = std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize());
            let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes).expect("a root signature");
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: bytes.as_ptr().cast(), BytecodeLength: bytes.len() },
                ..Default::default()
            };
            let pso = device.CreateComputePipelineState(&desc).expect("a pipeline");
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .expect("a heap");
            let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT(format),
                ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            device.CreateUnorderedAccessView(texture, None, Some(&view), heap.GetCPUDescriptorHandleForHeapStart());
            Store { root, pso, heap }
        }
    }

    /// Its state alone, then `reach` asked as `crate::draw` asks it, then the dispatch.
    fn dispatch(&self, list: &HostList, hash: &str, twin: &Arc<Twin>, desc: Option<[u32; 10]>, (groups, from): (u32, u32)) {
        // SAFETY: an open list; the pass's own objects, alive until it has run.
        unsafe {
            list.list.SetDescriptorHeaps(&[Some(self.heap.clone())]);
            list.list.SetComputeRootSignature(&self.root);
            list.list.SetPipelineState(&self.pso);
            list.list.SetComputeRoot32BitConstants(0, 1, std::ptr::from_ref(&from).cast(), 0);
            list.list.SetComputeRootDescriptorTable(1, self.heap.GetGPUDescriptorHandleForHeapStart());
            let groups = [groups, groups, 1];
            let aside = list.list.owes_twins()
                && ahead_of_dispatch(list, hash, groups, |_, _| Some((Some(twin), desc)))
                && list.list.twins_aside();
            list.list.Dispatch(groups[0], groups[1], groups[2]);
            list.list.twins_back(aside);
        }
    }
}

fn on() {
    // SAFETY: a process of its own, ahead of all that reads it.
    unsafe { std::env::set_var("LEONIDA_TWIN_COPY_LATE", "1") };
    assert!(late(), "asked for ahead of the switch's first reading");
}

struct Pair {
    this: usize,
    copy: Arc<HostTexture>,
    list: HostList,
    card: Card,
    _title: Box<dyn std::any::Any>,
}

impl Pair {
    /// A depth texture of `format`, cleared to 0.25 (and 10), and the list it is in.
    fn new(format: u32, stencil: Option<u8>) -> Pair {
        on();
        let (card, (this, held)) = (Card::new(), held_title(format));
        let copy = host_copy(this as This).expect("a host copy").clone();
        let list = host().unwrap().new_list().expect("a list");
        clear(&list, &copy, format as i32, (0, 0), 0.25, stencil);
        copies();
        Pair { this, copy, list, card, _title: held }
    }

    fn moves(&self, before: u32, after: u32) {
        crate::barriers::title_transition(&self.list, self.this, u32::MAX, before, after);
    }

    /// The list run: the first texel of the depth texture's planes, and of its colour twin.
    fn run(&self, planes: usize) -> (f32, u8, f32) {
        self.list.close();
        self.card.run(self.list.list.to_send().expect("a list to send"));
        let twin = twin_there(self.this as This).expect("its twin");
        let texture = self.card.texels(&self.copy.texture, 0, planes, None);
        let colour = self.card.texels(&twin.colour.texture, 0, 1, Some(D3D12_RESOURCE_STATE_UNORDERED_ACCESS));
        (f32::from_le_bytes(texture[0]), texture.get(1).map_or(0, |t| t[0]), f32::from_le_bytes(colour[0]))
    }
}

const DOUBLED: &str = "ec982aaadc623a49";
const TILES: &str = "bad01f53f53248e5";

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_dispatch_that_stores_every_texel_needs_no_copy_into_the_twin() {
    let p = Pair::new(40, None);
    p.moves(DEPTH_WRITE, UNORDERED);
    assert_eq!(copies(), [0, 0], "put off");
    let twin = twin_there(p.this as This).expect("its twin").clone();
    let store = Store::new(&twin.colour.texture, 41);
    store.dispatch(&p.list, DOUBLED, &twin, None, (8, 0));
    assert!(!p.list.list.owes_twins());
    p.moves(UNORDERED, READ);
    assert_eq!(copies(), [1, 0], "out of the twin alone");
    let (depth, _, colour) = p.run(1);
    assert_eq!((depth, colour), (0.5, 0.5));
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_dispatch_that_leaves_texels_has_the_copy_ahead_of_it() {
    let p = Pair::new(40, None);
    p.moves(DEPTH_WRITE, UNORDERED);
    let twin = twin_there(p.this as This).expect("its twin").clone();
    let store = Store::new(&twin.colour.texture, 41);
    // The known program with too few groups to cover it, the first texel not among those stored.
    store.dispatch(&p.list, DOUBLED, &twin, None, (7, 32));
    assert_eq!(copies(), [0, 1]);
    p.moves(UNORDERED, READ);
    let (depth, _, colour) = p.run(1);
    assert_eq!((depth, colour), (0.25, 0.25), "what the texture held");
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_program_not_known_has_the_copy_ahead_of_it() {
    let p = Pair::new(40, None);
    p.moves(DEPTH_WRITE, UNORDERED);
    let twin = twin_there(p.this as This).expect("its twin").clone();
    let store = Store::new(&twin.colour.texture, 41);
    store.dispatch(&p.list, "0123456789abcdef", &twin, None, (8, 32));
    assert_eq!(copies(), [0, 1]);
    p.moves(UNORDERED, READ);
    let (depth, _, colour) = p.run(1);
    assert_eq!((depth, colour), (0.25, 0.25));
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_twin_nothing_reached_is_neither_given_nor_given_back() {
    let p = Pair::new(40, None);
    p.moves(DEPTH_WRITE, UNORDERED);
    // A barrier that does not name it, and a copy between buffers of the layer's own within `keeping`.
    crate::barriers::title_transitions(&p.list, &[]);
    p.moves(UNORDERED, READ);
    assert_eq!(copies(), [0, 0]);
    let (depth, _, _) = p.run(1);
    assert_eq!(depth, 0.25);
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn the_stencil_planes_twin_is_left_out_where_the_depth_plane_alone_is_written() {
    let p = Pair::new(20, Some(10));
    p.moves(DEPTH_WRITE, UNORDERED);
    assert_eq!(copies(), [0, 0]);
    let twin = twin_there(p.this as This).expect("its twin").clone();
    let plane = twin.plane.as_ref().expect("the depth plane's twin");
    let store = Store::new(&plane.texture, 41);
    store.dispatch(&p.list, TILES, &twin, None, (8, 0));
    assert!(p.list.list.owes_twins(), "the dispatch reached the depth plane's twin alone");
    p.moves(UNORDERED, READ);
    assert_eq!(copies(), [0, 0], "neither way");
    let (depth, stencil, _) = p.run(2);
    assert_eq!((depth, stencil), (0.5, 10), "the pass has drawn the depth plane; the stencil plane is untouched");
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn the_stencil_planes_twin_is_given_ahead_of_a_dispatch_that_has_a_view_of_it() {
    let p = Pair::new(20, Some(10));
    p.moves(DEPTH_WRITE, UNORDERED);
    let twin = twin_there(p.this as This).expect("its twin").clone();
    let plane = twin.plane.as_ref().expect("the depth plane's twin");
    let store = Store::new(&plane.texture, 41);
    // X32_TYPELESS_G8X24_UINT, a 2D view, plane 1.
    store.dispatch(&p.list, TILES, &twin, Some([22, 4, 0, 1, 0, 0, 0, 0, 0, 0]), (8, 0));
    assert_eq!(copies(), [0, 1]);
    p.moves(UNORDERED, READ);
    assert_eq!(copies(), [1, 0]);
    let twin = twin_there(p.this as This).expect("its twin").clone();
    let (depth, stencil, _) = p.run(2);
    let colour = p.card.texels(&twin.colour.texture, 0, 1, Some(D3D12_RESOURCE_STATE_UNORDERED_ACCESS));
    assert_eq!((depth, stencil, colour[0][0]), (0.5, 10, 10));
}

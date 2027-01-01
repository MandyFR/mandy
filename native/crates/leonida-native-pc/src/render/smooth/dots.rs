//! On cards of the RX 9000 series one of the first points of each tile of 8 by 4 that the engine traces of its fog comes out far too blue (the third was
//! seen, in rain above all). Why is not known. The engine then spreads every point over those around it, and keeps the picture that comes of it for the next
//! frame. So they are taken out before (`shaders/fog_dots.hlsl`): behind the last program that traces this light, out of the traced picture itself, of all
//! of the fog and of what lies before glass. What goes over the finished fog ([`super::fog`]) stays behind it, for what is wrong in another way.
//!
//! What else those programs write at such a point is not mended, and whether the fault reaches it is not known: the light in the volume that glass and
//! particles read, which is kept from frame to frame too, the motion of the point, and two sums the lamps' programs go by. So it was before this.
//!
//! What it takes with a dot: something real as blue as that by its green, if all of it lies within the first four by two points of a tile. No lamp is in the
//! picture yet, only the sun's, the sky's and the light around, and boxes of fog. (Origin: NOTICE.md.)
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::clock;
use super::super::engine::Pipe;
use super::super::recorder::Recorder;
use super::super::textures::Tex;
use super::{fog, held, size};
use crate::d3d::err;

/// The last of the engine's 32 programs that trace the light of the sun and the sky in its fog, one for each kind of tile. (That of the lamps is
/// traced behind it, and added.)
const TRACES: u64 = 0xc7fe_ccae_4e01_e454;
/// The 31 others, by their kind of tile from 1 on. The engine runs them in front of it, the highest first.
#[rustfmt::skip]
const OTHERS: [u64; 31] = [
    0xbc6c_a78d_5425_c179, 0x8bbc_bda6_008e_aa37, 0x915e_d81e_a580_a276, 0x7c14_19b5_888b_6d38, 0x2862_e80a_e0bf_bd1f, 0xdf3a_ef23_e6df_0b24,
    0x90f6_6a7c_e8cd_6085, 0x0184_869d_6e47_e5fa, 0xbba9_0b2f_0ff2_eada, 0xce30_cb33_0ef3_4306, 0x919b_afe0_17d5_9512, 0xb493_9788_e50c_1ed7,
    0x9c66_37ef_8c1f_1d96, 0xb307_7d23_eaff_71b8, 0x037b_a4fa_5aec_bf89, 0x84ea_fa50_504b_c9ef, 0x8a7b_6807_6089_f7a8, 0x776d_835d_a5ff_a646,
    0x87df_9971_1607_dd60, 0x85f8_e9ab_a7fd_e2a6, 0xdb18_772f_ff8e_2c62, 0x481d_8caa_494c_661c, 0xa764_02b7_1586_13cf, 0xdd1a_1a81_67ae_636e,
    0x26cf_79a8_14c4_a7c8, 0xe500_8781_a83e_9e6d, 0x5d31_643f_fcd8_4085, 0xc331_4946_6b53_52ed, 0x756f_a3f4_e4b4_e935, 0xede5_9e0c_382b_d4d9,
    0x0a4e_ca09_cad1_51c0,
];
/// The engine's other way: it traces all of its fog at once, without kinds of tiles. (Not seen in a game here.)
const AT_ONCE: u64 = 0xb271_1644_ca55_66cc;
/// The table of views that [`TRACES`] has them in.
const TABLE: u8 = 1;

/// Where that program has a traced picture in its table: how far away things are, their light, and how much is seen through it.
struct Picture {
    far: u32,
    light: u32,
    clear: u32,
    /// The format of the first. (Of two numbers the second is the distance.)
    kept_in: u32,
}

const TWO: u32 = 16;
/// All of the fog, and what of it lies before something one sees through. (There the distance is no number where nothing is seen through.)
const PICTURES: [Picture; 2] = [Picture { far: 5, light: 16, clear: 10, kept_in: TWO }, Picture { far: 8, light: 14, clear: 9, kept_in: 41 }];

/// The formats of the light and the clearness.
const WRITTEN: [DXGI_FORMAT; 2] = [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R10G10B10A2_UNORM];

const PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fog_dots.dxil"));

struct Program {
    signature: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Program {}

/// The program, or why there is none (it is not tried again).
static KEPT: Mutex<Option<Result<Program, String>>> = Mutex::new(None);
/// Dots were taken out, and the frame's fog has not been put together since.
static DONE: AtomicBool = AtomicBool::new(false);

impl Program {
    fn new(device: &ID3D12Device) -> Result<Program, String> {
        for format in WRITTEN {
            let mut can = D3D12_FEATURE_DATA_FORMAT_SUPPORT { Format: format, ..Default::default() };
            // SAFETY: a plain question.
            unsafe { device.CheckFeatureSupport(D3D12_FEATURE_FORMAT_SUPPORT, (&raw mut can).cast(), size_of_val(&can) as u32) }.map_err(err("what the card can do"))?;
            if can.Support2.0 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD.0 == 0 {
                return Err(format!("this card does not read format {} where it writes", format.0));
            }
        }
        // SAFETY: plain creations; a program of ours, whose root signature stands in it.
        unsafe {
            let signature: ID3D12RootSignature = device.CreateRootSignature(0, PROGRAM).map_err(err("the root signature for dots in fog"))?;
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: PROGRAM.as_ptr().cast(), BytecodeLength: PROGRAM.len() },
                ..Default::default()
            };
            let pipeline = device.CreateComputePipelineState(&desc);
            std::mem::ManuallyDrop::drop(&mut desc.pRootSignature);
            Ok(Program { signature, pipeline: pipeline.inspect(super::super::ours::pipeline).map_err(err("the program for dots in fog"))? })
        }
    }
}

#[cfg(test)]
thread_local! {
    /// In place of the card and the switch.
    pub(in crate::render) static TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether they are taken out on this card ([`fog::wanted`]).
pub(super) fn on() -> bool {
    #[cfg(test)]
    if let Some(on) = TEST.get() {
        return on;
    }
    fog::chosen()[1]
}

/// Whether both pictures are traced behind a program with this sum, but for the lamps' light.
pub(super) fn after(hash: u64) -> bool {
    hash == TRACES
}

/// What this program says of the engine's order that is not as it is known here, and which of the two it is: dots may stay then. (`done`: [`DONE`]. Two
/// recorders at once could mislead it, on which nothing but a line of the log hangs.)
fn odd(hash: u64, done: &AtomicBool) -> Option<(u8, &'static str)> {
    if fog::puts_together(hash) {
        done.store(false, Relaxed);
    }
    match hash {
        AT_ONCE => Some((1, "the engine traces all of its fog at once; they are looked for in the finished fog alone")),
        _ if done.load(Relaxed) && OTHERS.contains(&hash) => Some((2, "more is traced behind the program that was the last; what that makes stays")),
        _ => None,
    }
}

/// Is told every program while dots are taken out: what is odd is said once ([`odd`]).
pub(super) fn watch(hash: u64) {
    static SAID: AtomicU8 = AtomicU8::new(0);
    if let Some((which, what)) = odd(hash, &DONE)
        && SAID.fetch_or(which, Relaxed) & which == 0
    {
        tracing::warn!("lone dots in the fog as it is traced: {what}");
    }
}

/// How large a traced picture is, if its textures are as large as each other and of the kinds the program takes.
fn fits(far: &Tex, light: &Tex, clear: &Tex, picture: &Picture) -> Result<[u32; 2], String> {
    let of = size(light);
    if size(far) != of || size(clear) != of {
        return Err(format!("its light is {of:?}, what is seen through it {:?}, its depth {:?}", size(clear), size(far)));
    }
    let as_is = |t: &Tex, format: u32, written: bool| t.view_format(format, written, 0) == Some(format);
    if !(as_is(light, WRITTEN[0].0 as u32, true) && as_is(clear, WRITTEN[1].0 as u32, true) && as_is(far, picture.kept_in, false)) {
        return Err("its textures are of other formats".into());
    }
    Ok(of)
}

/// What programs have written is there for the next.
fn waits(list: &ID3D12GraphicsCommandList7) {
    let (sync, access) = (D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS);
    let all = D3D12_GLOBAL_BARRIER { SyncBefore: sync, SyncAfter: sync, AccessBefore: access, AccessAfter: access };
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &all } };
    // SAFETY: a list of the caller's; the barrier lives for the call.
    unsafe { list.Barrier(&[group]) };
}

/// Records it for one traced picture. `views`: of how far away things are (to read), the light and the clearness (to write), in a heap the list has set and
/// with their textures as such views need them.
fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, views: [D3D12_GPU_DESCRIPTOR_HANDLE; 3], picture: &Picture, size: [u32; 2]) -> Result<(), String> {
    let mut kept = held(&KEPT);
    let program = kept.get_or_insert_with(|| Program::new(device)).as_ref().map_err(String::clone)?;
    let second = u32::from(picture.kept_in == TWO);
    // SAFETY: an open list; a program that lives as long as the process, and the caller's views.
    unsafe {
        list.SetComputeRootSignature(&program.signature);
        list.SetPipelineState(&program.pipeline);
        list.SetComputeRoot32BitConstants(0, 1, (&raw const second).cast(), 0);
        views.into_iter().zip(1..).for_each(|(view, at)| list.SetComputeRootDescriptorTable(at, view));
        list.Dispatch(size[0].div_ceil(8), size[1].div_ceil(4), 1);
    }
    Ok(())
}

impl Recorder {
    /// Dots are taken out of what the engine has just traced of its fog: out of both pictures, or the one that is as it has to be. In the list that is open:
    /// everything is where the engine's program had it.
    ///
    /// # Safety
    /// As [`Recorder::smooth`].
    pub(in crate::render) unsafe fn undot_fog(&mut self, pipe: Pipe) -> Result<(), String> {
        let r = self.shared();
        let mut why = Ok(());
        let mut found = Vec::with_capacity(PICTURES.len());
        for picture in &PICTURES {
            // SAFETY: the caller's.
            let [far, light, clear] = [picture.far, picture.light, picture.clear].map(|entry| unsafe { self.texture_said(pipe, TABLE, entry) });
            let (Some(far), Some(light), Some(clear)) = (far, light, clear) else {
                why = Err("a texture of it is not found".to_owned());
                continue;
            };
            match fits(&far.0, &light.0, &clear.0, picture) {
                Ok(size) => found.push(([far.1, light.1, clear.1].map(|slot| self.heap.card(slot)), picture, size)),
                Err(not) => why = Err(not),
            }
        }
        if !found.is_empty() {
            let mut done = Ok(());
            self.behind(clock::DOTS, "dots taken out of traced fog", |list| {
                waits(list);
                done = found.into_iter().try_for_each(|(views, picture, size)| record(&r.device, list, views, picture, size));
                waits(list);
            });
            done?;
            DONE.store(true, Relaxed);
            return why.map_err(|why| format!("one of its two pictures, the other is filtered: {why}"));
        }
        why
    }
}

#[cfg(test)]
#[path = "dots_tests.rs"]
mod tests;

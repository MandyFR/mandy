//! Double glass that mirrors one picture.
//!
//! The title draws two panes that lie one behind the other in turns, as a chessboard or the one in one point of four, and sends
//! rays for some of the points only, for others every few frames. Where the two are not quite parallel (half a degree in the
//! doors of some flats) the rays are at times the one pane's and at times the other's, and all that is mirrored is there twice,
//! side by side, or jumps to the side and back. So ahead of the program that chooses its rays ([`chooses`]) both get the
//! direction of one of them.
//!
//! Mostly there is no such glass on the screen, and that costs next to nothing: a first pass looks at one point of each eight by
//! eight, and writes down that it found some. The rest runs only while it did a moment ago. (The processor reads that some frames
//! late, which nobody sees.)
//!
//! The two passes are the native engine's file (`glass_panes.hlsl`), and so are the numbers here (its `smooth/panes.rs`): what is
//! found for one holds for both. They are made on a thread of their own from the first ask on; the title's picture stands until
//! then. `LEONIDA_GLASS_PANES=0`: as the title draws it.
//!
//! Where it comes from: `native/NOTICE.md`.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::descriptor::View;
use crate::host::{HostList, transition};
use crate::object::This;
use crate::resource::HostTexture;
use crate::rr::decode::{self, Pass, READ};

const SHADER: &str = include_str!("../../../native/crates/leonida-native-pc/shaders/glass_panes.hlsl");
/// The program that chooses which points of glass get a ray.
const CHOOSES: &str = "d2b169b82f67ec5b";
/// Glass as it was drawn, in the table every program can read (root table 0, so many dwords in): the way it faces with how rough
/// it is above that, and its depth.
pub(crate) const LAYER: (usize, u64) = (0, 117 * 8);
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32G32_UINT;

/// Points a look goes on by, and looks for which what one found counts: there are some on their way to the card, and a door may
/// be hidden for a moment.
const EVERY: u32 = 8;
const COUNTS: u32 = 30;
/// Looks without any after which the texture for it goes: it is as large as the picture.
const RESTS: u32 = 1800;

/// Bytes between the rows of a copy.
const ROW: u32 = 256;
/// Views of a run: what each of the two passes reads and writes.
const VIEWS: u32 = 4;
const UNORDERED: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;

/// Whether the title chooses the rays of glass with the program of this hash, and is not to be left alone.
pub(crate) fn chooses(hash: &str) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    hash == CHOOSES && *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_GLASS_PANES"))
}

/// The passes, and where a look writes what it found: the number of the last one that found some.
struct Made {
    looks: Pass,
    evens: Pass,
    /// One texel, which rests in unordered access.
    found: ID3D12Resource,
    /// Where the processor reads it, mapped for the run.
    back: ID3D12Resource,
    at: *const u32,
}
// SAFETY: D3D12 objects are free-threaded; the mapped word is only read.
unsafe impl Send for Made {}
// SAFETY: as above.
unsafe impl Sync for Made {}

impl Made {
    fn new(device: &ID3D12Device) -> Result<Made, String> {
        let pass = |look: bool| {
            let code = crate::host::compile(&source(look), s!("main"), s!("cs_5_1")).map_err(|e| format!("its program: {e}"))?;
            decode::build(device, &code).map_err(|e| format!("its pass: {e}"))
        };
        let (looks, evens) = (pass(true)?, pass(false)?);
        let back = crate::firefly::buffer(device, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        let back = back.map_err(|e| format!("its buffer: {e}"))?;
        let mut at = std::ptr::null_mut();
        // SAFETY: a buffer for reading back may stay mapped as long as it is there; it is all nought as it is made.
        unsafe { back.Map(0, None, Some(&mut at)) }.map_err(|e| format!("its buffer: {e}"))?;
        if at.is_null() {
            return Err("its buffer is nowhere".into());
        }
        let found = texture(device, [1, 1], DXGI_FORMAT_R32_UINT, UNORDERED).ok_or("no texel for it")?;
        Ok(Made { looks, evens, found, back, at: at.cast::<u32>().cast_const() })
    }

    fn last(&self) -> u32 {
        // SAFETY: a word of the mapped buffer, which the card writes as one.
        unsafe { self.at.read_volatile() }
    }
}

/// The text of one of the two passes, with what is bound for it.
fn source(look: bool) -> String {
    const BOUND: &str = "[RootSignature(\"RootConstants(num32BitConstants=3, b0), DescriptorTable(SRV(t0), UAV(u0))\")]\n";
    let text = SHADER.replace("[numthreads", &format!("{BOUND}[numthreads"));
    if look { format!("#define LOOK\n{text}") } else { text }
}

/// The passes once made.
fn made() -> Option<&'static Made> {
    static MADE: OnceLock<Option<Made>> = OnceLock::new();
    static STARTED: AtomicBool = AtomicBool::new(false);
    if let Some(made) = MADE.get() {
        return made.as_ref();
    }
    if !STARTED.swap(true, Relaxed) {
        let spawned = std::thread::Builder::new().name("leonida-glass".into()).spawn(|| {
            let made = crate::host::host().ok_or_else(|| "no host device".to_owned()).and_then(|host| Made::new(&host.device));
            match &made {
                Ok(_) => tracing::info!("double glass: looked for from now on (LEONIDA_GLASS_PANES)"),
                Err(e) => tracing::warn!("double glass: left as the title made it: {e}"),
            }
            let _ = MADE.set(made.ok());
        });
        if spawned.is_err() {
            let _ = MADE.set(None);
        }
    }
    None
}

/// A texture of ours, as large as the title's glass: a list that names it holds a share until it has run.
struct Between {
    size: [u32; 2],
    texture: ID3D12Resource,
}
// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Between {}
// SAFETY: as above.
unsafe impl Sync for Between {}

#[derive(Default)]
struct Kept {
    /// What the title's layer is made anew in; rests in [`READ`].
    between: Option<Arc<Between>>,
    /// How many looks there were, how often two panes got one direction, and how often the layer could not be looked at.
    looked: u32,
    evened: u64,
    left: u64,
    /// When the log last said so, and the three as they were then.
    said: Option<(Instant, [u64; 3])>,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept { between: None, looked: 0, evened: 0, left: 0, said: None });

impl Kept {
    /// Once a minute, how much each of the three grew in it; nothing for a minute without such glass in which every picture was
    /// looked at.
    fn minute(&mut self, now: Instant) -> Option<[u64; 3]> {
        let all = [u64::from(self.looked), self.evened, self.left];
        let (from, before) = *self.said.get_or_insert((now, all));
        if now.saturating_duration_since(from) < Duration::from_secs(60) {
            return None;
        }
        self.said = Some((now, all));
        let grew: [u64; 3] = std::array::from_fn(|i| all[i].saturating_sub(before[i]));
        (grew[1] + grew[2] > 0).then_some(grew)
    }
}
static HEAPS: Mutex<decode::Heaps> = Mutex::new(decode::Heaps::new());
static NEXT_HEAP: AtomicUsize = AtomicUsize::new(0);

/// Whether look number `last` found some, not longer than `within` looks ago. (0: none ever did. The numbers may go round.)
fn since(last: u32, now: u32, within: u32) -> bool {
    last != 0 && now.wrapping_sub(last) <= within
}

fn texture(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT, state: D3D12_RESOURCE_STATES) -> Option<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: a plain creation into our own out value.
    unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.ok()?;
    let made = made?;
    crate::hostmem::committed(crate::hostmem::Pool::Sharpen, &heap, &made);
    Some(made)
}

/// The size of the title's layer, if this is glass as we know it.
fn fits(layer: &D3D12_RESOURCE_DESC) -> Result<[u32; 2], &'static str> {
    let plain = layer.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && layer.DepthOrArraySize == 1
        && layer.SampleDesc.Count == 1
        && layer.MipLevels == 1;
    if !plain || !matches!(layer.Format, DXGI_FORMAT_R32G32_UINT | DXGI_FORMAT_R32G32_TYPELESS) {
        return Err("its layer is another one");
    }
    Ok([u32::try_from(layer.Width).map_err(|_| "its layer is another one")?, layer.Height])
}

/// The title's layer that `view` shows, and the layout it is in where its program is about to read it. By `list`'s own barriers,
/// else the only one it is ever read in ([`HostTexture::read_in`]): the title makes it readable in another list than the one
/// that reads it, and whether that one is sent by now is chance. Where neither tells, a barrier out of a guess would tell the
/// card what is not so.
fn look_up(list: &HostList, view: Option<View>) -> Result<(Arc<HostTexture>, u32), &'static str> {
    let Some(View::Shader(resource, words)) = view else { return Err("its layer is not bound") };
    if resource == 0 || words.as_ref().is_some_and(|d| d[1] != D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32) {
        return Err("its layer is not seen as known");
    }
    let resource = crate::resource::alias_of(resource as This).unwrap_or(resource as This);
    let copy = crate::resource::host_copy(resource).ok_or("its layer has no host copy")?;
    let layout = list
        .layout_of_its_own(&copy)
        .or_else(|| copy.read_in())
        .filter(|&layout| crate::barriers::shader_reads(layout))
        .ok_or("its layer is in no layout known that a shader reads")?;
    Ok((copy, layout))
}

/// Ahead of a dispatch of the program that [`chooses`], on `list`: a look, and the rest if there was such glass a moment ago.
/// `view`: what the title has at [`LAYER`]. Whether anything was recorded: the list's heaps, root signature and pipeline are ours
/// then.
pub(crate) fn before(list: &HostList, view: Option<View>) -> bool {
    let Some(made) = made() else { return false };
    let Some(host) = crate::host::host() else { return false };
    crate::cardzones::own(list, "layer: one picture in double glass");
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let done = look_up(list, view).and_then(|layer| record(&host.device, list, made, &mut kept, &layer));
    kept.left += u64::from(done.is_err());
    if let Some([looked, evened, left]) = kept.minute(Instant::now()) {
        let why = done.err().map(|why| format!(": {why}")).unwrap_or_default();
        tracing::info!("double glass: in the last minute {evened} pictures with some got one direction, of {looked} looked at; {left} were left as they were{why}");
    }
    done.is_ok()
}

/// One pass of ours: `at` its first view of `heap`.
fn run(device: &ID3D12Device, list: &ID3D12GraphicsCommandList, pass: &Pass, (heap, at): (&ID3D12DescriptorHeap, u32), words: [u32; 3], groups: [u32; 2]) {
    // SAFETY: an open list and objects of ours that live as long as the process does; as many constants as the root signature has.
    unsafe {
        let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
        let table = heap.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(at * step);
        list.SetDescriptorHeaps(&[Some(heap.clone())]);
        list.SetComputeRootSignature(&pass.root);
        list.SetPipelineState(&pass.pso);
        list.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
        list.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: table });
        list.Dispatch(groups[0], groups[1], 1);
    }
}

/// Whether two panes got one direction.
fn record(device: &ID3D12Device, list: &HostList, made: &Made, kept: &mut Kept, layer: &(Arc<HostTexture>, u32)) -> Result<bool, &'static str> {
    use crate::barriers::{ACCESS_COPY_DEST, WHOLE, around, record_textures};
    let (theirs, layout) = layer;
    // SAFETY: a live texture's description.
    let size = fits(&unsafe { theirs.texture.GetDesc() })?;
    let last = made.last();
    let now = kept.looked.wrapping_add(1).max(1);
    let there = since(last, now, COUNTS);
    if kept.between.as_ref().is_some_and(|b| b.size != size) || !since(last, now, RESTS) {
        // (It goes once the lists that name it have run.)
        kept.between = None;
    }
    if there && kept.between.is_none() {
        let texture = texture(device, size, FORMAT, READ).ok_or("no texture of ours for it")?;
        kept.between = Some(Arc::new(Between { size, texture }));
    }
    let ours = kept.between.as_ref().filter(|_| there);
    let heap = decode::take_heap(device, &HEAPS, &NEXT_HEAP, VIEWS)?;
    // SAFETY: four places of a heap of ours that no list on its way uses, and live textures.
    unsafe {
        let (start, step) = (heap.GetCPUDescriptorHandleForHeapStart().ptr, device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
        let place = |at: u32| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: start + (at * step) as usize };
        let write = |at: u32, texture: &ID3D12Resource, format| {
            device.CreateUnorderedAccessView(texture, None::<&ID3D12Resource>, Some(&decode::uav(format)), place(at));
            crate::shows::wrote(place(at), Some(texture), "as what a pass for double glass writes");
        };
        for at in [0, 2] {
            device.CreateShaderResourceView(&theirs.texture, Some(&decode::srv(FORMAT)), place(at));
            crate::shows::wrote(place(at), Some(&theirs.texture), "as the glass that was drawn");
        }
        write(1, &made.found, DXGI_FORMAT_R32_UINT);
        if let Some(ours) = ours {
            write(3, &ours.texture, FORMAT);
        }
    }
    list.hold(Box::new(theirs.clone()));
    let words = [size[0], size[1], now];
    // (What the title owes on the list goes ahead of ours.)
    let l: &ID3D12GraphicsCommandList = &list.list;
    let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R32_UINT, Width: 1, Height: 1, Depth: 1, RowPitch: ROW };
    let word = D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: only lent for the copy.
        pResource: unsafe { std::mem::transmute_copy(&made.back) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint } },
    };
    run(device, l, &made.looks, (&heap, 0), words, size.map(|s| s.div_ceil(8 * EVERY)));
    // SAFETY: an open list; our texel, which rests in unordered access, and its buffer, both there for the run.
    unsafe {
        l.ResourceBarrier(&[transition(&made.found, UNORDERED, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyTextureRegion(&word, 0, 0, 0, &crate::rr::water::whole(&made.found), None);
        l.ResourceBarrier(&[transition(&made.found, D3D12_RESOURCE_STATE_COPY_SOURCE, UNORDERED)]);
    }
    let Some(ours) = ours else {
        kept.looked = now;
        return Ok(false);
    };
    list.hold(Box::new(ours.clone()));
    // SAFETY: an open list and our texture, which it holds.
    unsafe { l.ResourceBarrier(&[transition(&ours.texture, READ, UNORDERED)]) };
    run(device, l, &made.evens, (&heap, 2), words, size.map(|s| s.div_ceil(8)));
    // (Written by this list, and left as it was: what the other queue does with it waits.)
    list.stated(theirs, WHOLE, *layout, true);
    let [into, back] = around(&theirs.texture, WHOLE, *layout, ACCESS_COPY_DEST);
    record_textures(l, std::slice::from_ref(&into));
    // SAFETY: as above; two textures of one size and one kind of format, each in the state the copy takes.
    unsafe {
        l.ResourceBarrier(&[transition(&ours.texture, UNORDERED, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyTextureRegion(&crate::rr::water::whole(&theirs.texture), 0, 0, 0, &crate::rr::water::whole(&ours.texture), None);
        l.ResourceBarrier(&[transition(&ours.texture, D3D12_RESOURCE_STATE_COPY_SOURCE, READ)]);
    }
    record_textures(l, std::slice::from_ref(&back));
    kept.looked = now;
    if kept.evened == 0 {
        tracing::info!("double glass: there is some on the screen, and it mirrors one picture from now on");
    }
    kept.evened += 1;
    Ok(true)
}

#[cfg(test)]
mod tests;

//! Double glass that mirrors one picture (`shaders/glass_panes.hlsl`).
//!
//! The engine draws two panes that lie one behind the other in turns, as a chessboard or the one in one point of four, and sends rays for some of the
//! points only, for others every few frames. Where the two are not quite parallel (half a degree in the doors of some flats) the rays are at times the
//! one pane's and at times the other's, and all that is mirrored jumps to the side and back. So before the engine chooses its rays both get the direction
//! of one of them.
//!
//! Mostly there is no such glass on the screen, and that costs next to nothing: a first step looks at one point of each eight by eight, and writes down that it
//! found some. The rest runs only while it did a moment ago. (The processor reads that some frames late, which nobody sees.)
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::clock;
use super::super::engine::Pipe;
use super::super::passes::{Is, Pass, texture, turn};
use super::super::recorder::Recorder;
use super::super::records::Says;
use super::super::textures::Tex;
use super::{held, size};

/// The engine's program that chooses which points of glass get a ray.
const CHOOSES: u64 = 0xd2b1_69b8_2f67_ec5b;
/// Glass as it was drawn, in the table every program can read: the way it faces with how rough it is above that, and its depth.
const LAYER: u32 = 117;

const LOOKS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/glass_panes_look.dxil"));
const EVENS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/glass_panes_even.dxil"));
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R32G32_UINT;
/// Points a look goes on by, and looks for which what one found counts: there are some on their way to the card, and a door may be hidden for a moment.
const EVERY: u32 = 8;
const COUNTS: u32 = 30;
/// Looks without any after which the texture for it goes: it is as large as the picture.
const RESTS: u32 = 1800;
/// Bytes between the rows of a copy.
const ROW: u32 = 256;

/// What a look found: the number of the last one that found some, on the card and where the processor reads it.
struct Found {
    texture: ID3D12Resource,
    _back: ID3D12Resource,
    rows: D3D12_TEXTURE_COPY_LOCATION,
    at: *const u32,
}

impl Found {
    fn new(device: &ID3D12Device) -> Result<Found, String> {
        let back = super::super::sheet::buffer(device, ROW.into(), D3D12_HEAP_TYPE_READBACK)?;
        let mut at = std::ptr::null_mut();
        // SAFETY: a buffer for reading back may stay mapped as long as it is there; it is all nought as it is made.
        unsafe { back.Map(0, None, Some(&mut at)) }.map_err(crate::d3d::err("what double glass is found by"))?;
        let footprint = D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R32_UINT, Width: 1, Height: 1, Depth: 1, RowPitch: ROW };
        let rows = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: nobody counts it, and the buffer lives as long as this does.
            pResource: unsafe { std::mem::transmute_copy(&back) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: 0, Footprint: footprint } },
        };
        Ok(Found { texture: texture(device, [1, 1], DXGI_FORMAT_R32_UINT)?, _back: back, rows, at: at.cast() })
    }

    fn last(&self) -> u32 {
        // SAFETY: a word of the mapped buffer, which the card writes as one.
        unsafe { self.at.read_volatile() }
    }
}

struct Kept {
    looks: Option<Pass>,
    evens: Option<Pass>,
    found: Option<Found>,
    /// What the engine's layer is made anew in, and its size.
    between: Option<([u32; 2], ID3D12Resource)>,
    /// Those that lists on their way may still use.
    left: Vec<(Instant, ID3D12Resource)>,
    /// How many looks there were, and how often two panes got one direction.
    looked: u32,
    evened: u64,
}

// SAFETY: D3D12's objects are free-threaded; the mapped word is only read.
unsafe impl Send for Kept {}

static KEPT: Mutex<Kept> = Mutex::new(Kept { looks: None, evens: None, found: None, between: None, left: Vec::new(), looked: 0, evened: 0 });

/// Whether the engine chooses the rays of glass with this program.
pub(super) fn before(hash: u64) -> bool {
    hash == CHOOSES
}

/// Whether look number `last` found some, not longer than `within` looks ago. (0: none ever did. The numbers may go round.)
fn since(last: u32, now: u32, within: u32) -> bool {
    last != 0 && now.wrapping_sub(last) <= within
}

/// Whether this is glass as we know it.
pub(super) fn fits(layer: &Tex) -> Result<(), String> {
    let of = &layer.title;
    if layer.view_format(17, false, 0) != Some(17) || of.samples > 1 || of.mips > 1 || of.depth > 1 {
        return Err(format!("its layer is another one: {of:?}"));
    }
    Ok(())
}

fn whole(texture: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: only lent for the copy.
        pResource: unsafe { std::mem::transmute_copy(texture) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    }
}

/// Records a look, and the rest if there was such glass a moment ago; the layer is at home, before and after. Whether there was.
pub(super) fn record(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, layer: &Tex) -> Result<bool, String> {
    let of = size(layer);
    let mut kept = held(&KEPT);
    let kept = &mut *kept;
    kept.left.retain(|(since, _)| since.elapsed() < Duration::from_secs(5));
    if kept.looks.is_none() {
        kept.looks = Some(Pass::new(device, LOOKS, 3, 1, 1)?);
        kept.found = Some(Found::new(device)?);
    }
    let (Some(looks), Some(found)) = (&mut kept.looks, &kept.found) else { return Err("no program".into()) };
    let last = found.last();
    kept.looked = kept.looked.wrapping_add(1).max(1);
    let now = kept.looked;
    let read = [Some((&layer.resource, FORMAT))];

    clock::part("double glass looked for");
    turn(list, &found.texture, Is::Home, Is::Written);
    looks.run(device, list, &[of[0], of[1], now], &read, &[(&found.texture, DXGI_FORMAT_R32_UINT)], of.map(|s| s.div_ceil(8 * EVERY)));
    turn(list, &found.texture, Is::Written, Is::Home);
    // SAFETY: both live as long as the process does, and are at home, which a copy takes.
    unsafe { list.CopyTextureRegion(&found.rows, 0, 0, 0, &whole(&found.texture), None) };
    turn(list, &found.texture, Is::Home, Is::Home);

    let there = since(last, now, COUNTS);
    if kept.between.as_ref().is_some_and(|(size, _)| *size != of || !since(last, now, RESTS)) {
        kept.left.extend(kept.between.take().map(|(_, t)| (Instant::now(), t)));
    }
    if !there {
        return Ok(false);
    }
    if kept.evens.is_none() {
        kept.evens = Some(Pass::new(device, EVENS, 3, 1, 1)?);
    }
    if kept.between.is_none() {
        kept.between = Some((of, texture(device, of, FORMAT)?));
    }
    let (Some(evens), Some((_, ours))) = (&mut kept.evens, &kept.between) else { return Err("no program".into()) };
    clock::part("one picture in double glass");
    turn(list, ours, Is::Home, Is::Written);
    evens.run(device, list, &[of[0], of[1], now], &read, &[(ours, FORMAT)], of.map(|s| s.div_ceil(8)));
    turn(list, ours, Is::Written, Is::Home);
    turn(list, &layer.resource, Is::Home, Is::Home);
    // SAFETY: as above; the caller keeps the layer until the list has run.
    unsafe { list.CopyTextureRegion(&whole(&layer.resource), 0, 0, 0, &whole(ours), None) };
    turn(list, &layer.resource, Is::Home, Is::Home);
    turn(list, ours, Is::Home, Is::Home);
    if kept.evened == 0 {
        tracing::info!("double glass: there is some on the screen, and it mirrors one picture from now on");
    }
    kept.evened += 1;
    Ok(true)
}

/// For the log; nothing before the first look.
pub(super) fn line() -> Option<String> {
    let kept = held(&KEPT);
    (kept.looked > 0).then(|| format!("double glass: looked for {} times, {} pictures with some got one direction", kept.looked, kept.evened))
}

/// None was ever seen.
#[cfg(test)]
pub(super) fn forget() {
    let mut kept = held(&KEPT);
    (kept.found, kept.looks, kept.looked, kept.evened) = (None, None, 0, 0);
}

impl Recorder {
    /// Before the engine chooses which points of glass get a ray.
    ///
    /// # Safety
    /// As [`Recorder::smooth_before`].
    pub(super) unsafe fn one_picture_in_double_glass(&mut self, pipe: Pipe) -> Result<(), String> {
        let r = self.shared();
        // SAFETY: the caller's. (This comes before the dispatch gets its arguments: its tables would still be those of the one before.)
        let layer = match unsafe {
            self.tables_now(pipe);
            self.says(pipe, 0, LAYER)
        } {
            Some(Says::Shader { resource, .. }) => r.textures.get(resource.object),
            _ => None,
        };
        let layer = layer.ok_or("its layer is not found")?;
        fits(&layer)?;
        let mut done = Err("there is no list".to_owned());
        // SAFETY: the caller's.
        unsafe { self.aside(std::slice::from_ref(&layer), |list| done = record(&r.device, list, &layer)) };
        done.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_look_found_counts_for_a_while() {
        assert!(!since(0, 5, COUNTS), "none was ever found");
        assert!(since(5, 5, COUNTS) && since(5, 5 + COUNTS, COUNTS) && !since(5, 6 + COUNTS, COUNTS));
        assert!(since(u32::MAX, 3, COUNTS), "the numbers went round");
        assert!(before(CHOOSES) && !before(0));
    }
}

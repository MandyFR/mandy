//! The photos the title takes itself (the shutter of its photo mode), written as PNG files (`LEONIDA_PHOTOS`, on).
//!
//! The title asks the console for a screenshot and says to the player that the photo could not be saved where it gets none.
//! There is no console gallery here: the picture goes to the `Mandy` folder of the player's own Pictures, or to
//! `LEONIDA_PHOTO_DIR`, at the size of the window, without our own menu and figures.
//!
//! The console's screenshot is of what the screen shows as it is asked for, and the title may fade to black right after.
//! So at the next present the picture of the one before is read, which is still on the screen and not drawn over; where
//! that one is black, or there is none, the next picture that is not black, for [`TRIES`] presents. One frame waits for
//! the card then; without a photo asked for, a present keeps a hold of what it shows and does nothing else.
// Adapted: see docs/credits.md.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::{Host, swap_format, transition};
use crate::resource::HostTexture;

/// Presents a photo is tried at before a black picture is taken for what it is.
const TRIES: u32 = 30;

/// Tries left of the photo asked for; 0 for none.
static LEFT: AtomicU32 = AtomicU32::new(0);

/// What a present shows: its first plane, and those laid over it.
struct Shown {
    first: Arc<HostTexture>,
    over: Vec<Arc<HostTexture>>,
}

/// What the last present showed.
static BEFORE: Mutex<Option<Shown>> = Mutex::new(None);

/// Whether the title's photos are saved (`LEONIDA_PHOTOS`, on unless an off word).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PHOTOS"))
}

/// The title asks for a photo of what the screen shows now.
pub fn ask() {
    LEFT.store(TRIES, Ordering::Release);
}

/// What becomes of a picture read with `left` tries to go, this one among them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Take {
    Save,
    Later,
}

fn take(black: bool, left: u32) -> Take {
    if black && left > 1 { Take::Later } else { Take::Save }
}

/// At a present of `first` with the planes `over` over it, before it is shown.
pub(crate) fn at_present(host: &Host, first: &Arc<HostTexture>, over: &[Arc<HostTexture>]) {
    if !on() {
        return;
    }
    let now = Shown { first: first.clone(), over: over.to_vec() };
    let mut last = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let before = last.replace(now);
    let left = LEFT.load(Ordering::Acquire);
    if left == 0 {
        return;
    }
    // The first try is of the picture on the screen, the others of the one about to be.
    let of = if left == TRIES { before.as_ref() } else { last.as_ref() };
    let done = of.and_then(|shown| read(host, shown)).is_some_and(|picture| match take(picture.black(), left) {
        Take::Save => {
            picture.save();
            true
        }
        Take::Later => false,
    });
    if done {
        LEFT.store(0, Ordering::Release);
    } else if LEFT.fetch_sub(1, Ordering::AcqRel) == 1 {
        tracing::warn!("photo: not taken, no picture could be read in {TRIES} presents");
    }
}

/// How a pixel of 32 bits holds its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pixel {
    Rgba8,
    Bgra8,
    /// Ten bits a colour, of the SDR picture.
    Ten,
    /// Ten bits a colour of HDR10's signal.
    Hdr10,
}

impl Pixel {
    fn of(format: DXGI_FORMAT, hdr: bool) -> Option<Pixel> {
        Some(match format {
            DXGI_FORMAT_R8G8B8A8_UNORM => Pixel::Rgba8,
            DXGI_FORMAT_B8G8R8A8_UNORM => Pixel::Bgra8,
            DXGI_FORMAT_R10G10B10A2_UNORM if hdr => Pixel::Hdr10,
            DXGI_FORMAT_R10G10B10A2_UNORM => Pixel::Ten,
            _ => return None,
        })
    }

    /// The three colours as they are stored, from 0 to 255 or to 1023.
    fn parts(self, pixel: [u8; 4]) -> [u32; 3] {
        let [a, b, c, _] = pixel.map(u32::from);
        let whole = u32::from_le_bytes(pixel);
        match self {
            Pixel::Rgba8 => [a, b, c],
            Pixel::Bgra8 => [c, b, a],
            Pixel::Ten | Pixel::Hdr10 => [whole & 0x3FF, whole >> 10 & 0x3FF, whole >> 20 & 0x3FF],
        }
    }

    /// Whether the pixel is black, or as good as: a faded screen is dithered.
    fn black(self, pixel: [u8; 4]) -> bool {
        let most = match self {
            Pixel::Rgba8 | Pixel::Bgra8 => 4,
            Pixel::Ten => 16,
            // 0.05 nits.
            Pixel::Hdr10 => 48,
        };
        self.parts(pixel).iter().all(|&v| v <= most)
    }
}

/// HDR10's signal as an SDR picture: white where the interface's is (`white` nits), and what is brighter pressed into the
/// last fifth instead of cut.
struct Sdr {
    /// The light of each value of the signal, white 1.
    light: Vec<f32>,
}

impl Sdr {
    fn new(white: f32) -> Sdr {
        Sdr { light: (0..1024).map(|v| crate::color::pq_to_nits(v as f32 / 1023.0) / white.max(1.0)).collect() }
    }

    fn rgb(&self, parts: [u32; 3]) -> [u8; 3] {
        /// Rec. 2020 to Rec. 709 primaries, linear (`crate::color::BT709_TO_2020` turned round).
        const TO_709: [[f32; 3]; 3] = [
            [1.660_491, -0.587_641_1, -0.072_849_9],
            [-0.124_550_5, 1.132_899_9, -0.008_349_4],
            [-0.018_150_8, -0.100_578_9, 1.118_729_7],
        ];
        const KNEE: f32 = 0.8;
        let light = parts.map(|v| self.light[v as usize & 0x3FF]);
        TO_709.map(|row| {
            let v = crate::color::dot(row, light).max(0.0);
            let v = if v <= KNEE { v } else { KNEE + (1.0 - KNEE) * (1.0 - (-(v - KNEE) / (1.0 - KNEE)).exp()) };
            let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            (v * 255.0 + 0.5) as u8
        })
    }
}

/// A picture read back from the card: its rows of 32-bit pixels, one behind another.
struct Picture {
    size: [u32; 2],
    pixel: Pixel,
    white: f32,
    pixels: Vec<[u8; 4]>,
}

impl Picture {
    /// Whether it is black at every point of a grid over it.
    fn black(&self) -> bool {
        let [w, h] = self.size.map(|v| v as usize);
        (0..64.min(h)).all(|y| {
            let row = y * h / 64.min(h) * w;
            (0..64.min(w)).all(|x| self.pixel.black(self.pixels[row + x * w / 64.min(w)]))
        })
    }

    /// The picture as a PNG's rows: a filter byte 0, then RGB.
    fn rows(&self) -> Vec<u8> {
        let wide = self.size[0] as usize;
        let sdr = (self.pixel == Pixel::Hdr10).then(|| Sdr::new(self.white));
        let mut rows = Vec::with_capacity(self.pixels.len() * 3 + self.size[1] as usize);
        for row in self.pixels.chunks_exact(wide.max(1)) {
            rows.push(0);
            for &pixel in row {
                let parts = self.pixel.parts(pixel);
                rows.extend(match (&sdr, self.pixel) {
                    (Some(sdr), _) => sdr.rgb(parts),
                    (None, Pixel::Ten) => parts.map(|v| (v >> 2) as u8),
                    (None, _) => parts.map(|v| v as u8),
                });
            }
        }
        rows
    }

    /// Written on a thread of its own: it takes a moment to press.
    fn save(self) {
        let write = move || {
            let folder = folder();
            let path = folder.join(name());
            let png = crate::capture::png(self.size[0], self.size[1], &self.rows());
            // (No path in the log: it has the player's name in it.)
            match std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, png)) {
                Ok(()) => tracing::info!(
                    file = %path.file_name().unwrap_or_default().display(),
                    width = self.size[0],
                    height = self.size[1],
                    "photo: saved in the Mandy folder of Pictures (LEONIDA_PHOTO_DIR names another)"
                ),
                Err(e) => tracing::warn!(error = %e, "photo: not saved"),
            }
        };
        if let Err(e) = std::thread::Builder::new().name("photo".into()).spawn(write) {
            tracing::warn!(error = %e, "photo: not saved; no thread for it");
        }
    }
}

/// Draws `shown` as a present would into a picture of its own and reads it back; waits for the card.
fn read(host: &Host, shown: &Shown) -> Option<Picture> {
    // SAFETY: live resources, here and in the loop.
    let of = |texture: &HostTexture| unsafe { texture.texture.GetDesc() };
    let own = of(&shown.first);
    let format = swap_format(own.Format)?;
    let hdr = crate::hdr::hdr_active();
    let pixel = Pixel::of(format, hdr)?;
    let over: Vec<_> = shown
        .over
        .iter()
        .filter_map(|plane| {
            let desc = of(plane);
            swap_format(desc.Format).map(|viewed| (plane, viewed, (desc.Width as u32, desc.Height)))
        })
        .collect();
    let (width, height) = crate::output_mode::for_planes((own.Width as u32, own.Height), over.iter().map(|p| p.2));
    let target = target(host, [width, height], format)?;
    let list = host.new_list().ok()?;
    // SAFETY: an open list of ours; the title's textures, bracketed to where a draw reads them (`crate::barriers::bracket`);
    // our picture in the states it goes through.
    let back = unsafe {
        let (mut read, mut unread) = crate::barriers::bracket(&shown.first, crate::barriers::ACCESS_SHADER_RESOURCE);
        for plane in &over {
            let (there, from) = crate::barriers::bracket(plane.0, crate::barriers::ACCESS_SHADER_RESOURCE);
            read.extend(there);
            unread.extend(from);
        }
        crate::barriers::record_textures(&list.list, &read);
        let first = &shown.first.texture;
        // The whole of our picture: the window's frame (`planes::aspect_viewport`) makes up for DWM's stretch, which a
        // file does not get.
        let mut drawn = crate::planes::record_framed(host, &list.list, &target, [width, height], format, first, format, false, None);
        for plane in &over {
            drawn &= crate::planes::record_framed(host, &list.list, &target, [width, height], format, &plane.0.texture, plane.1, true, None);
        }
        list.list.ResourceBarrier(&[transition(&target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        let back = crate::capture::read_back(&host.device, &list.list, &target);
        crate::barriers::record_textures(&list.list, &unread);
        back.filter(|_| drawn)
    };
    list.close();
    // (Waited for: it is no flight.)
    host.execute_present_copy(&list);
    let (buffer, footprint) = back?;
    let pitch = footprint.Footprint.RowPitch as usize;
    let mut data = std::ptr::null_mut();
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    // SAFETY: the copy has run; the mapping holds the footprint's rows, the last one without what fills it up.
    unsafe {
        buffer.Map(0, None, Some(&mut data)).ok()?;
        for y in 0..height as usize {
            let row = data.cast::<u8>().add(y * pitch).cast::<[u8; 4]>();
            pixels.extend_from_slice(std::slice::from_raw_parts(row, width as usize));
        }
        buffer.Unmap(0, None);
    }
    Some(Picture { size: [width, height], pixel, white: crate::hdr::paper_white(), pixels })
}

/// A picture of ours to draw into, for one photo.
fn target(host: &Host, size: [u32; 2], format: DXGI_FORMAT) -> Option<ID3D12Resource> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    unsafe {
        host.device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_RENDER_TARGET, None, &mut texture)
            .ok()?;
    }
    texture
}

/// Where photos go.
fn folder() -> PathBuf {
    if let Some(asked) = std::env::var_os("LEONIDA_PHOTO_DIR").filter(|d| !d.is_empty()) {
        return asked.into();
    }
    pictures()
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("Pictures")))
        .unwrap_or_else(|| ".".into())
        .join("Mandy")
}

/// The player's Pictures folder as Windows has it, wherever it was moved to.
fn pictures() -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders");
    let value = wide("My Pictures");
    let mut text = vec![0u16; 1024];
    let mut bytes = (text.len() * 2) as u32;
    // SAFETY: names that end in 0, and a buffer of `bytes` bytes. (The value names other variables: read this way they come
    // back in their place.)
    let failed = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut bytes)
    };
    let len = text.iter().position(|&c| c == 0)?;
    (failed == 0 && len > 0).then(|| String::from_utf16_lossy(&text[..len]).into())
}

/// A photo's file: the time on the player's clock.
fn name() -> String {
    let mut t = windows_sys::Win32::Foundation::SYSTEMTIME::default();
    // SAFETY: an out structure of ours.
    unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
    format!(
        "photo {:04}-{:02}-{:02} {:02}-{:02}-{:02}.{:03}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ten(r: u32, g: u32, b: u32) -> [u8; 4] {
        (r | g << 10 | b << 20 | 3 << 30).to_le_bytes()
    }

    #[test]
    fn a_black_picture_waits_for_a_later_one_and_the_last_is_taken_as_it_is() {
        assert_eq!(take(false, TRIES), Take::Save);
        assert_eq!(take(true, TRIES), Take::Later);
        assert_eq!(take(true, 2), Take::Later);
        assert_eq!(take(true, 1), Take::Save);
    }

    #[test]
    fn the_pixels_of_each_format_come_out_as_rgb() {
        let of = |pixel, pixels: &[[u8; 4]]| Picture { size: [pixels.len() as u32, 1], pixel, white: 200.0, pixels: pixels.to_vec() }.rows();
        assert_eq!(of(Pixel::Rgba8, &[[1, 2, 3, 9], [4, 5, 6, 9]]), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(of(Pixel::Bgra8, &[[1, 2, 3, 9]]), [0, 3, 2, 1]);
        assert_eq!(of(Pixel::Ten, &[ten(1023, 512, 4)]), [0, 255, 128, 1]);
        assert_eq!(Pixel::of(DXGI_FORMAT_R16G16B16A16_FLOAT, true), None);
    }

    /// Black stays black, the interface's white is near white, and what is brighter is no darker and still told apart.
    #[test]
    fn an_hdr_picture_comes_out_as_an_sdr_one() {
        let sdr = Sdr::new(200.0);
        let grey = |nits: f32| {
            let v = (crate::color::nits_to_pq(nits) * 1023.0).round() as u32;
            sdr.rgb([v; 3])
        };
        assert_eq!(grey(0.0), [0; 3]);
        // Grey in one set of primaries is grey in the other.
        for nits in [1.0, 20.0, 100.0, 200.0, 1000.0] {
            let [r, g, b] = grey(nits);
            assert!(r.abs_diff(g) <= 1 && g.abs_diff(b) <= 1, "{nits} nits: {r} {g} {b}");
        }
        // Half of white, linear, is 188 of 255.
        assert!(grey(100.0)[0].abs_diff(188) <= 1);
        let bright: Vec<u8> = [150.0, 200.0, 300.0, 600.0].map(|n| grey(n)[0]).to_vec();
        assert!(bright.is_sorted() && bright[1] > 235 && bright[1] < bright[2], "{bright:?}");
    }

    #[test]
    fn a_faded_screen_is_black_and_a_night_is_not() {
        let mut p = Picture { size: [128, 100], pixel: Pixel::Rgba8, white: 200.0, pixels: vec![[1, 0, 1, 255]; 12_800] };
        assert!(p.black());
        p.pixels[50 * 128 + 64] = [30, 30, 40, 255];
        assert!(!p.black());
        let small = Picture { size: [2, 1], pixel: Pixel::Ten, white: 200.0, pixels: vec![ten(3, 3, 3), ten(40, 0, 0)] };
        assert!(!small.black());
    }

    #[test]
    fn a_photo_is_named_by_the_clock() {
        let n = name();
        assert!(n.starts_with("photo 20") && n.ends_with(".png") && n.len() == "photo 2026-12-26 18-03-22.041.png".len(), "{n}");
        assert!(!n.contains([':', '\\', '/']));
    }
}

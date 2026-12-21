//! Small pictures laid over the frame at places that change with every
//! frame: the names over the other players of an online session, its card
//! and its messages (`leonida_hle::online_hud`). Their owner paints a
//! picture once ([`Picture`]) and answers each present with the pictures to
//! show, where, and how solid ([`Placed`]); a picture is sent to the card
//! once and then only drawn.
//!
//! They are drawn where F3's numbers are ([`super::record`]): over the
//! frame already copied without the interface for frame generation, so the
//! made frames do not smear them.
//!
//! With none shown (no session) nothing here runs: the present's one read
//! of `super::shown` covers it.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::{ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

/// A picture: `width` x `height` pixels of straight RGBA in display values,
/// rows top to bottom.
pub struct Picture {
    /// One of its own for each picture made in this run.
    number: u64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Picture {
    /// None unless it has as many pixels as its size says, and at least one.
    pub fn new(width: u32, height: u32, pixels: Vec<[u8; 4]>) -> Option<Picture> {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let whole = width.checked_mul(height).is_some_and(|n| n > 0 && n as usize == pixels.len());
        whole.then(|| Picture { number: NUMBER.fetch_add(1, Ordering::Relaxed) + 1, width, height, pixels })
    }

    /// From premultiplied RGBA bytes (`leonida_menu::style::Canvas`).
    pub fn premultiplied(width: u32, height: u32, bytes: &[u8]) -> Option<Picture> {
        Picture::new(width, height, super::pill::straight(bytes))
    }
}

/// A picture, where its top left corner goes on the output (moved in where
/// it would pass an edge) and how solid it is, 0 to 1.
#[derive(Clone)]
pub struct Placed {
    pub picture: Arc<Picture>,
    pub at: (i32, i32),
    pub opacity: f32,
}

/// Says what to show on an output `width` x `height`, for each present; the
/// later ones lie over the earlier.
pub type Source = Arc<dyn Fn(u32, u32) -> Vec<Placed> + Send + Sync>;

static SHOWN: AtomicBool = AtomicBool::new(false);
static SOURCE: Mutex<Option<Source>> = Mutex::new(None);

/// Asks `source` at each present from the next on.
pub fn show(source: Source) {
    set(Some(source));
}

/// Shows none from the next present on, and lets their buffers go.
pub fn hide() {
    set(None);
    SENT.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn set(source: Option<Source>) {
    let on = source.is_some();
    *SOURCE.lock().unwrap_or_else(|e| e.into_inner()) = source;
    let _changing = super::CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    SHOWN.store(on, Ordering::Release);
    super::say_shown();
}

pub(super) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// A picture on the card, for an output squeezed by `squeeze` (the window's
/// stretch: [`super::squeeze_of`]).
struct Sent {
    number: u64,
    squeeze: (u32, u32),
    buffer: ID3D12Resource,
    size: (u32, u32),
    /// The present that drew it last ([`PRESENTS`]).
    used: u64,
}

static SENT: Mutex<Vec<Sent>> = Mutex::new(Vec::new());
static PRESENTS: AtomicU64 = AtomicU64::new(0);
/// Presents a picture's buffer is kept for without being drawn: a name that
/// goes behind a corner and comes back is not sent again.
const KEEP: u64 = 240;
/// The most pictures drawn at once.
const MOST: usize = 96;

/// Where a box of `size` goes in `output` when asked for at `at`: moved in
/// where it would pass an edge, against the left or top one if too large.
fn inside(at: (i32, i32), size: (u32, u32), output: (u32, u32)) -> (u32, u32) {
    let one = |at: i32, size: u32, room: u32| (at.max(0) as u32).min(room.saturating_sub(size));
    (one(at.0, size.0, output.0), one(at.1, size.1, output.1))
}

/// Records the pictures over `back` (a copy destination, left so); the
/// buffers they are read from, which the caller keeps until the list ran.
pub(super) fn record(
    host: &crate::host::Host,
    list: &ID3D12GraphicsCommandList,
    back: &ID3D12Resource,
    format: DXGI_FORMAT,
    output: (u32, u32),
) -> Vec<ID3D12Resource> {
    let Some(source) = SOURCE.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return Vec::new() };
    if !super::blend::ready(host, format) {
        return Vec::new();
    }
    // The title's picture is drawn narrower (or lower) in its buffer when the window stretches
    // that, and black beside it: the source is asked for the picture, and what it says goes there.
    let squeeze = super::squeeze_of(output.0, output.1);
    let (fx, fy) = (squeeze.0 as f32 / 4096.0, squeeze.1 as f32 / 4096.0);
    let off = ((1.0 - fx) * 0.5 * output.0 as f32, (1.0 - fy) * 0.5 * output.1 as f32);
    let mut placed = source(output.0, output.1);
    placed.retain(|p| p.opacity > 0.004);
    placed.truncate(MOST);
    let now = PRESENTS.fetch_add(1, Ordering::Relaxed) + 1;
    let mut sent = SENT.lock().unwrap_or_else(|e| e.into_inner());
    let mut draws: Vec<(ID3D12Resource, (u32, u32), (u32, u32), f32)> = Vec::with_capacity(placed.len());
    for p in &placed {
        let known = sent.iter().position(|s| s.number == p.picture.number && s.squeeze == squeeze);
        let i = match known {
            Some(i) => i,
            None => {
                let Some(new) = send(host, &p.picture, squeeze, (fx, fy)) else { continue };
                sent.push(new);
                sent.len() - 1
            }
        };
        let s = &mut sent[i];
        s.used = now;
        let at = inside(p.at, (p.picture.width, p.picture.height), output);
        let at = (at.0 as f32 * fx + off.0, at.1 as f32 * fy + off.1);
        draws.push((s.buffer.clone(), (at.0.round() as u32, at.1.round() as u32), s.size, p.opacity));
    }
    sent.retain(|s| now - s.used < KEEP);
    drop(sent);
    let quads: Vec<_> = draws
        .iter()
        .map(|(picture, at, size, opacity)| super::blend::Quad {
            picture,
            pitch: size.0 * 4,
            at: *at,
            size: *size,
            opacity: *opacity,
        })
        .collect();
    if !super::blend::draw_all(host, list, back, format, output, &quads) {
        return Vec::new();
    }
    drop(quads);
    draws.into_iter().map(|d| d.0).collect()
}

fn send(host: &crate::host::Host, picture: &Picture, squeeze: (u32, u32), by: (f32, f32)) -> Option<Sent> {
    let squeezed;
    let (size, pixels) = if squeeze == (4096, 4096) {
        ((picture.width, picture.height), &picture.pixels)
    } else {
        let whole = super::Picture {
            width: picture.width,
            height: picture.height,
            pixels: picture.pixels.iter().map(|&[r, g, b, _]| [r, g, b]).collect(),
            rgba: Some(picture.pixels.clone()),
        };
        squeezed = super::squeeze(whole, by.0, by.1);
        ((squeezed.width, squeezed.height), squeezed.rgba.as_ref()?)
    };
    let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pixels.len() as u64 * 4)?;
    // SAFETY: the new buffer, mapped, holds the picture's rows; nothing reads it yet.
    unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr().cast::<u8>(), data, pixels.len() * 4) };
    Some(Sent { number: picture.number, squeeze, buffer, size, used: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_has_the_pixels_its_size_says() {
        assert!(Picture::new(2, 2, vec![[0; 4]; 4]).is_some());
        assert!(Picture::new(2, 2, vec![[0; 4]; 3]).is_none());
        assert!(Picture::new(0, 2, Vec::new()).is_none());
        let a = Picture::premultiplied(1, 1, &[64, 0, 0, 128]).unwrap();
        let b = Picture::premultiplied(1, 1, &[64, 0, 0, 128]).unwrap();
        assert_eq!(a.pixels, [[128, 0, 0, 128]]);
        assert_ne!(a.number, b.number, "each is sent on its own");
    }

    #[test]
    fn a_picture_past_an_edge_is_moved_in() {
        let out = (1920, 1080);
        assert_eq!(inside((100, 50), (200, 40), out), (100, 50));
        assert_eq!(inside((-30, -5), (200, 40), out), (0, 0));
        assert_eq!(inside((1900, 1079), (200, 40), out), (1720, 1040));
        assert_eq!(inside((10, 10), (4000, 40), out), (0, 10));
    }

    #[test]
    fn sprites_alone_make_the_present_look_and_none_leave_it_as_it_was() {
        let before = super::super::shown();
        assert!(!shown());
        show(Arc::new(|_, _| Vec::new()));
        assert!(shown() && super::super::shown());
        hide();
        assert!(!shown());
        assert_eq!(super::super::shown(), before);
    }
}

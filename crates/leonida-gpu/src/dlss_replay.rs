//! `leonida dlss-replay <capture> <out>`: DLSS outside the game. The frames
//! a capture of the upscaler's inputs wrote (`LEONIDA_UPSCALER_INPUT_DUMP`,
//! [`crate::upscaler_dump`]) are given again, in their order (DLSS's history
//! carries from one to the next), to a DLSS Super Resolution feature made on
//! a device of this program's own with the game's parameters
//! ([`crate::dlss::Replayed`]: the same creation and evaluation code), and
//! each output is written as a PFM file with a JSON file beside it.
//!
//! `--color-from <dir>` reads each frame's colour from a folder of the same
//! file names (a colour changed off line) in place of the capture's: the
//! picture DLSS really gives for that change, everything else equal.
//!
//! Each input is uploaded in the format the game had where this file can
//! write it back ([`upload_format`]): a capture given again unchanged is the
//! same bits the game's DLSS read. Alpha, which the capture does not keep,
//! is 1. The game's own state the capture does not hold (the context's
//! largest render size, for a capture made before the frame's `"dlss"`
//! object was written) is taken from the options or guessed, and said.

use std::path::{Path, PathBuf};

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

use crate::upscaler_dump::{decoder, pfm, rows};

/// What the command line asks.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The capture's folder (`frame-NNN.json` and the inputs they name).
    pub input: PathBuf,
    /// Where the outputs go (made if missing).
    pub output: PathBuf,
    /// A folder whose files of the same names replace the capture's colour.
    pub color_from: Option<PathBuf>,
    /// The preset (a letter or NGX's number): else the capture's, else
    /// `LEONIDA_DLSS_PRESET` as the game reads it.
    pub preset: Option<String>,
    /// The perf-quality value (a name or NGX's number): else the capture's,
    /// else the one the sizes give.
    pub quality: Option<String>,
    /// The render size the feature is made for: else the capture's, else
    /// the largest render size of its frames.
    pub feature_render: Option<[u32; 2]>,
}

/// `WxH`.
pub fn parse_size(value: &str) -> Result<[u32; 2], String> {
    let (w, h) = value.trim().split_once(['x', 'X']).ok_or_else(|| format!("{value:?} is no WxH size"))?;
    match (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
        (Ok(w), Ok(h)) if w > 0 && h > 0 => Ok([w, h]),
        _ => Err(format!("{value:?} is no WxH size")),
    }
}

/// A perf-quality name or number as NGX numbers them.
pub(crate) fn parse_quality(value: &str) -> Result<i32, String> {
    let v = value.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
    Ok(match v.as_str() {
        "performance" | "maxperf" | "perf" => 0,
        "balanced" => 1,
        "quality" | "maxquality" => 2,
        "ultraperformance" | "ultraperf" => 3,
        "ultraquality" => 4,
        "dlaa" => 5,
        n => match n.parse::<i32>() {
            Ok(n @ 0..=5) => n,
            _ => return Err(format!("{value:?} is no quality (dlaa, quality, balanced, performance, ultra-performance, ultra-quality, or 0 to 5)")),
        },
    })
}

// ----------------------------------------------------------------------------
// JSON, as much as the capture's files need

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn number(&self) -> Option<f64> {
        if let Json::Number(n) = self { Some(*n) } else { None }
    }

    fn text(&self) -> Option<&str> {
        if let Json::String(s) = self { Some(s) } else { None }
    }

    fn truth(&self) -> Option<bool> {
        if let Json::Bool(b) = self { Some(*b) } else { None }
    }

    fn items(&self) -> Option<&[Json]> {
        if let Json::Array(a) = self { Some(a) } else { None }
    }
}

pub(crate) fn parse_json(text: &str) -> Result<Json, String> {
    let mut p = JsonParser { b: text.as_bytes(), at: 0 };
    let v = p.value(0)?;
    p.space();
    if p.at != p.b.len() {
        return Err(format!("JSON: unexpected text at byte {}", p.at));
    }
    Ok(v)
}

struct JsonParser<'a> {
    b: &'a [u8],
    at: usize,
}

impl JsonParser<'_> {
    fn space(&mut self) {
        while self.b.get(self.at).is_some_and(|c| c.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    fn fail<T>(&self, what: &str) -> Result<T, String> {
        Err(format!("JSON: {what} at byte {}", self.at))
    }

    fn eat(&mut self, word: &str) -> bool {
        if self.b[self.at..].starts_with(word.as_bytes()) {
            self.at += word.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > 32 {
            return self.fail("too deep");
        }
        self.space();
        match self.b.get(self.at) {
            None => self.fail("a value missing"),
            Some(b'{') => {
                self.at += 1;
                let mut members = Vec::new();
                self.space();
                if self.eat("}") {
                    return Ok(Json::Object(members));
                }
                loop {
                    self.space();
                    let Json::String(key) = self.value(depth + 1)? else { return self.fail("a key that is no string") };
                    self.space();
                    if !self.eat(":") {
                        return self.fail("':' missing");
                    }
                    members.push((key, self.value(depth + 1)?));
                    self.space();
                    if self.eat(",") {
                        continue;
                    }
                    if self.eat("}") {
                        return Ok(Json::Object(members));
                    }
                    return self.fail("',' or '}' missing");
                }
            }
            Some(b'[') => {
                self.at += 1;
                let mut items = Vec::new();
                self.space();
                if self.eat("]") {
                    return Ok(Json::Array(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.space();
                    if self.eat(",") {
                        continue;
                    }
                    if self.eat("]") {
                        return Ok(Json::Array(items));
                    }
                    return self.fail("',' or ']' missing");
                }
            }
            Some(b'"') => {
                self.at += 1;
                let mut out = Vec::new();
                loop {
                    match self.b.get(self.at) {
                        None => return self.fail("a string not closed"),
                        Some(b'"') => {
                            self.at += 1;
                            return String::from_utf8(out).map(Json::String).map_err(|_| "JSON: a string not UTF-8".to_owned());
                        }
                        Some(b'\\') => {
                            let c = *self.b.get(self.at + 1).ok_or("JSON: an escape cut short")?;
                            self.at += 2;
                            match c {
                                b'"' | b'\\' | b'/' => out.push(c),
                                b'n' => out.push(b'\n'),
                                b't' => out.push(b'\t'),
                                b'r' => out.push(b'\r'),
                                b'b' => out.push(8),
                                b'f' => out.push(12),
                                b'u' => {
                                    let hex = self.b.get(self.at..self.at + 4).ok_or("JSON: \\u cut short")?;
                                    let code = u32::from_str_radix(std::str::from_utf8(hex).unwrap_or("x"), 16)
                                        .map_err(|_| "JSON: a bad \\u escape".to_owned())?;
                                    self.at += 4;
                                    let ch = char::from_u32(code).unwrap_or('\u{fffd}');
                                    out.extend_from_slice(ch.to_string().as_bytes());
                                }
                                _ => return self.fail("an unknown escape"),
                            }
                        }
                        Some(&c) => {
                            out.push(c);
                            self.at += 1;
                        }
                    }
                }
            }
            Some(b't') if self.eat("true") => Ok(Json::Bool(true)),
            Some(b'f') if self.eat("false") => Ok(Json::Bool(false)),
            Some(b'n') if self.eat("null") => Ok(Json::Null),
            Some(c) if *c == b'-' || c.is_ascii_digit() => {
                let start = self.at;
                while self.b.get(self.at).is_some_and(|c| matches!(c, b'-' | b'+' | b'.' | b'e' | b'E') || c.is_ascii_digit()) {
                    self.at += 1;
                }
                let text = std::str::from_utf8(&self.b[start..self.at]).unwrap_or("");
                text.parse::<f64>().map(Json::Number).map_err(|_| format!("JSON: a bad number {text:?} at byte {start}"))
            }
            Some(_) => self.fail("an unexpected character"),
        }
    }
}

// ----------------------------------------------------------------------------
// PFM

/// A picture of floats, its top row first.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// 1 (`Pf`) or 3 (`PF`).
    pub(crate) channels: usize,
    pub(crate) data: Vec<f32>,
}

/// A portable float map: `PF` (three channels) or `Pf` (one), its width,
/// height and scale (negative: little-endian), then its rows bottom first.
pub(crate) fn read_pfm(bytes: &[u8]) -> Result<Picture, String> {
    let mut at = 0;
    let mut tokens = Vec::new();
    while tokens.len() < 4 {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let start = at;
        while bytes.get(at).is_some_and(|c| !c.is_ascii_whitespace()) {
            at += 1;
        }
        if start == at {
            return Err("PFM: the header is cut short".to_owned());
        }
        tokens.push(std::str::from_utf8(&bytes[start..at]).map_err(|_| "PFM: a header that is not text".to_owned())?);
    }
    // One whitespace byte ends the header.
    if !bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        return Err("PFM: the header is cut short".to_owned());
    }
    at += 1;
    let channels = match tokens[0] {
        "PF" => 3,
        "Pf" => 1,
        other => return Err(format!("PFM: {other:?} is no PFM kind (PF or Pf)")),
    };
    let size = |t: &str| t.parse::<u32>().ok().filter(|&n| n > 0).ok_or_else(|| format!("PFM: {t:?} is no size"));
    let (width, height) = (size(tokens[1])?, size(tokens[2])?);
    let scale: f32 = tokens[3].parse().map_err(|_| format!("PFM: {:?} is no scale", tokens[3]))?;
    if scale == 0.0 || !scale.is_finite() {
        return Err("PFM: a scale of 0".to_owned());
    }
    let little = scale < 0.0;
    let row = width as usize * channels;
    let count = row * height as usize;
    let body = &bytes[at..];
    if body.len() != count * 4 {
        return Err(format!("PFM: {} bytes of data where {width}x{height}x{channels} floats are {}", body.len(), count * 4));
    }
    let mut data = vec![0.0f32; count];
    for (i, c) in body.chunks_exact(4).enumerate() {
        let b = [c[0], c[1], c[2], c[3]];
        let v = if little { f32::from_le_bytes(b) } else { f32::from_be_bytes(b) };
        // Rows bottom first in the file, top first here.
        let (y, x) = (i / row, i % row);
        data[(height as usize - 1 - y) * row + x] = v;
    }
    Ok(Picture { width, height, channels, data })
}

// ----------------------------------------------------------------------------
// A frame of the capture

/// One input the frame's JSON names.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Input {
    pub(crate) name: String,
    pub(crate) file: String,
    /// `pfm` or `raw`.
    pub(crate) stored: String,
    pub(crate) format: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bytes_per_row: u64,
}

/// The frame's `"dlss"` object: what the game's evaluation was given beyond
/// the title's description.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DlssGiven {
    pub(crate) feature_render: [u32; 2],
    pub(crate) perf_quality: i32,
    pub(crate) preset: u32,
    pub(crate) auto_exposure: bool,
    pub(crate) ray_reconstruction: bool,
    pub(crate) firefly_clamp: bool,
    pub(crate) bias_mask: bool,
    pub(crate) frame_ms: f32,
    pub(crate) output_format: u32,
}

/// What one frame's JSON says.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) index: u32,
    pub(crate) upscaler: String,
    pub(crate) render: [u32; 2],
    pub(crate) output: [u32; 2],
    pub(crate) jitter: [f32; 2],
    pub(crate) scale: [f32; 2],
    pub(crate) reset: bool,
    pub(crate) pre_exposure: f32,
    pub(crate) frame_ms: f32,
    pub(crate) context_flags: u32,
    pub(crate) dlss: Option<DlssGiven>,
    pub(crate) inputs: Vec<Input>,
}

impl Frame {
    pub(crate) fn input(&self, name: &str) -> Option<&Input> {
        self.inputs.iter().find(|i| i.name == name)
    }
}

fn need<'a>(v: &'a Json, key: &str) -> Result<&'a Json, String> {
    v.get(key).ok_or_else(|| format!("no \"{key}\""))
}

fn uint(v: &Json, key: &str) -> Result<u32, String> {
    need(v, key)?.number().filter(|n| *n >= 0.0 && *n <= f64::from(u32::MAX)).map(|n| n as u32).ok_or_else(|| format!("\"{key}\" is no whole number"))
}

fn size_of(v: &Json, key: &str) -> Result<[u32; 2], String> {
    let items = need(v, key)?.items().filter(|a| a.len() == 2).ok_or_else(|| format!("\"{key}\" is no pair"))?;
    let n = |j: &Json| j.number().filter(|n| *n >= 0.0).map(|n| n as u32).ok_or_else(|| format!("\"{key}\" is no pair of sizes"));
    Ok([n(&items[0])?, n(&items[1])?])
}

/// A pair of floats; a `null` (a value that was not finite) is `fill`.
fn floats_of(v: &Json, key: &str, fill: f32) -> Result<[f32; 2], String> {
    let items = need(v, key)?.items().filter(|a| a.len() == 2).ok_or_else(|| format!("\"{key}\" is no pair"))?;
    let f = |j: &Json| match j {
        Json::Null => Ok(fill),
        Json::Number(n) => Ok(*n as f32),
        _ => Err(format!("\"{key}\" is no pair of numbers")),
    };
    Ok([f(&items[0])?, f(&items[1])?])
}

/// A number; `null` is NaN.
fn float_of(v: &Json, key: &str) -> Result<f32, String> {
    match need(v, key)? {
        Json::Null => Ok(f32::NAN),
        Json::Number(n) => Ok(*n as f32),
        _ => Err(format!("\"{key}\" is no number")),
    }
}

fn truth_of(v: &Json, key: &str) -> Result<bool, String> {
    need(v, key)?.truth().ok_or_else(|| format!("\"{key}\" is no true or false"))
}

pub(crate) fn frame_of(v: &Json) -> Result<Frame, String> {
    let dlss = match v.get("dlss") {
        None | Some(Json::Null) => None,
        Some(d) => Some(DlssGiven {
            feature_render: size_of(d, "feature_render")?,
            perf_quality: need(d, "perf_quality")?.number().map(|n| n as i32).ok_or("\"perf_quality\" is no number")?,
            preset: uint(d, "preset")?,
            auto_exposure: truth_of(d, "auto_exposure")?,
            ray_reconstruction: truth_of(d, "ray_reconstruction")?,
            firefly_clamp: truth_of(d, "firefly_clamp")?,
            bias_mask: truth_of(d, "bias_mask")?,
            frame_ms: float_of(d, "frame_ms")?,
            output_format: uint(d, "output_format")?,
        }),
    };
    let mut inputs = Vec::new();
    for i in need(v, "inputs")?.items().ok_or("\"inputs\" is no list")? {
        let text = |key: &str| need(i, key)?.text().map(str::to_owned).ok_or_else(|| format!("\"{key}\" is no text"));
        inputs.push(Input {
            name: text("name")?,
            file: text("file")?,
            stored: text("stored")?,
            format: uint(i, "dxgi_format")?,
            width: uint(i, "width")?,
            height: uint(i, "height")?,
            bytes_per_row: u64::from(uint(i, "bytes_per_row")?),
        });
    }
    Ok(Frame {
        index: uint(v, "index")?,
        upscaler: need(v, "upscaler")?.text().unwrap_or("").to_owned(),
        render: size_of(v, "render_size")?,
        output: size_of(v, "output_size")?,
        // What the upscaler was sent (after the game's own corrections).
        jitter: floats_of(v, "jitter_sent", 0.0)?,
        scale: floats_of(v, "vectors_scale_sent", 1.0)?,
        reset: truth_of(v, "reset_sent")?,
        pre_exposure: float_of(v, "pre_exposure")?,
        frame_ms: float_of(v, "frame_ms")?,
        context_flags: uint(v, "context_flags")?,
        dlss,
        inputs,
    })
}

/// The capture's frames, in their order: `frame-NNN.json`.
pub(crate) fn frame_files(folder: &Path) -> Result<Vec<(u32, PathBuf)>, String> {
    let read = std::fs::read_dir(folder).map_err(|e| format!("{} ({e})", folder.display()))?;
    let mut found: Vec<(u32, PathBuf)> = read
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let n = name.strip_prefix("frame-")?.strip_suffix(".json")?.parse::<u32>().ok()?;
            Some((n, e.path()))
        })
        .collect();
    found.sort();
    Ok(found)
}

// ----------------------------------------------------------------------------
// Texels written back in the game's format

/// `v` as a float of a 5-bit exponent (bias 15) and `man` mantissa bits,
/// with a sign bit where `signed` (half floats; the 11- and 10-bit floats
/// of `R11G11B10_FLOAT` have none: a negative value is 0). Rounded to the
/// nearest, ties to even; past the largest, infinity.
pub(crate) fn minifloat(v: f32, man: u32, signed: bool) -> u32 {
    let bits = v.to_bits();
    let neg = bits >> 31 != 0;
    let sign = if signed && neg { 1 << (5 + man) } else { 0 };
    let inf = 0x1f << man;
    if v.is_nan() {
        return sign | inf | 1 << (man - 1);
    }
    if neg && !signed {
        return 0;
    }
    let a = bits & 0x7fff_ffff;
    if a >= 0x7f80_0000 {
        return sign | inf;
    }
    let field = (a >> 23) as i32;
    // The value is `m * 2^(e32 - 150)`.
    let (m, e32) = if field == 0 { (u64::from(a & 0x7f_ffff), 1) } else { (u64::from(a & 0x7f_ffff | 0x80_0000), field) };
    let e = e32 - 127 + 15;
    let rne = |x: u64, sh: u32| -> u64 {
        if sh == 0 {
            return x;
        }
        if sh >= 63 {
            return 0;
        }
        let (q, r, half) = (x >> sh, x & ((1 << sh) - 1), 1u64 << (sh - 1));
        if r > half || (r == half && q & 1 == 1) { q + 1 } else { q }
    };
    if e <= 0 || field == 0 {
        // Below the smallest normal: in units of 2^(-14 - man).
        let sh = (136 - man as i32 - e32).max(0) as u32;
        let q = rne(m, sh);
        // A round up to 1 << man is the smallest normal, as written.
        if q >= 1 << (man + 1) {
            return sign | inf;
        }
        return sign | q as u32;
    }
    let mut q = rne(m, 23 - man);
    let mut e = e as u32;
    if q >= 1 << (man + 1) {
        q >>= 1;
        e += 1;
    }
    if e >= 31 {
        return sign | inf;
    }
    sign | e << man | (q as u32 & ((1 << man) - 1))
}

fn unorm(v: f32, max: f32) -> u32 {
    if v.is_nan() { 0 } else { (v.clamp(0.0, 1.0) * max).round() as u32 }
}

/// How an input's floats (red, green, blue, alpha) are uploaded: the
/// format and the bytes of a texel.
pub(crate) struct Upload {
    pub(crate) format: DXGI_FORMAT,
    pub(crate) size: usize,
    encode: fn([f32; 4], &mut [u8]),
}

impl Upload {
    pub(crate) fn texel(&self, rgba: [f32; 4], out: &mut [u8]) {
        (self.encode)(rgba, out);
    }
}

fn put16(out: &mut [u8], i: usize, v: u32) {
    out[2 * i..2 * i + 2].copy_from_slice(&(v as u16).to_le_bytes());
}

fn put32(out: &mut [u8], i: usize, v: u32) {
    out[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
}

/// The format an input read from a PFM file is uploaded in: the game's
/// where it is one of those [`crate::upscaler_dump::decoder`] reads (the
/// values the capture holds go back to the same bits), a depth plane's as
/// `R32_FLOAT`, none for any other.
pub(crate) fn upload_format(original: u32) -> Option<Upload> {
    let u = |format, size, encode| Some(Upload { format, size, encode });
    let f = DXGI_FORMAT(original as i32);
    match f {
        DXGI_FORMAT_R32G32B32A32_FLOAT | DXGI_FORMAT_R32G32B32_FLOAT => {
            u(DXGI_FORMAT_R32G32B32A32_FLOAT, 16, |c, o| (0..4).for_each(|i| put32(o, i, c[i].to_bits())))
        }
        DXGI_FORMAT_R16G16B16A16_FLOAT => u(f, 8, |c, o| (0..4).for_each(|i| put16(o, i, minifloat(c[i], 10, true)))),
        DXGI_FORMAT_R32G32_FLOAT => u(f, 8, |c, o| (0..2).for_each(|i| put32(o, i, c[i].to_bits()))),
        DXGI_FORMAT_R16G16_FLOAT => u(f, 4, |c, o| (0..2).for_each(|i| put16(o, i, minifloat(c[i], 10, true)))),
        DXGI_FORMAT_R11G11B10_FLOAT => u(f, 4, |c, o| {
            let v = minifloat(c[0], 6, false) | minifloat(c[1], 6, false) << 11 | minifloat(c[2], 5, false) << 22;
            put32(o, 0, v);
        }),
        DXGI_FORMAT_R32_FLOAT | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => {
            u(DXGI_FORMAT_R32_FLOAT, 4, |c, o| put32(o, 0, c[0].to_bits()))
        }
        DXGI_FORMAT_R16_FLOAT => u(f, 2, |c, o| put16(o, 0, minifloat(c[0], 10, true))),
        DXGI_FORMAT_R16_UNORM | DXGI_FORMAT_D16_UNORM => u(DXGI_FORMAT_R16_UNORM, 2, |c, o| put16(o, 0, unorm(c[0], 65535.0))),
        DXGI_FORMAT_R8_UNORM => u(f, 1, |c, o| o[0] = unorm(c[0], 255.0) as u8),
        DXGI_FORMAT_R8G8_UNORM => u(f, 2, |c, o| (0..2).for_each(|i| o[i] = unorm(c[i], 255.0) as u8)),
        DXGI_FORMAT_R8G8B8A8_UNORM => u(f, 4, |c, o| (0..4).for_each(|i| o[i] = unorm(c[i], 255.0) as u8)),
        DXGI_FORMAT_B8G8R8A8_UNORM => u(f, 4, |c, o| {
            (0..3).for_each(|i| o[i] = unorm(c[2 - i], 255.0) as u8);
            o[3] = unorm(c[3], 255.0) as u8;
        }),
        DXGI_FORMAT_R10G10B10A2_UNORM => u(f, 4, |c, o| {
            let v = (0..3).fold(0, |v, i| v | unorm(c[i], 1023.0) << (10 * i)) | unorm(c[3], 3.0) << 30;
            put32(o, 0, v);
        }),
        _ => None,
    }
}

/// A picture's texels in `upload`'s format, packed rows (alpha 1, a
/// missing channel 0).
pub(crate) fn encode(picture: &Picture, upload: &Upload) -> Vec<u8> {
    let texels = picture.width as usize * picture.height as usize;
    let mut out = vec![0u8; texels * upload.size];
    for (t, o) in out.chunks_exact_mut(upload.size).enumerate() {
        let c = &picture.data[t * picture.channels..(t + 1) * picture.channels];
        let rgba = if picture.channels == 1 { [c[0], 0.0, 0.0, 1.0] } else { [c[0], c[1], c[2], 1.0] };
        upload.texel(rgba, o);
    }
    out
}

// ----------------------------------------------------------------------------
// The card

struct Gpu {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    alloc: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    done: u64,
}

/// A device on the first NVIDIA adapter (else the first that is not
/// software), its name.
fn gpu() -> Result<(Gpu, String), String> {
    // SAFETY: plain DXGI and D3D12 calls with valid out pointers.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| format!("no DXGI ({e})"))?;
        let mut picked: Option<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> = None;
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(desc) = adapter.GetDesc1() else { continue };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let nvidia = desc.VendorId == 0x10DE;
            let better = picked.as_ref().is_none_or(|(_, d)| nvidia && d.VendorId != 0x10DE);
            if better {
                picked = Some((adapter, desc));
            }
        }
        let (adapter, desc) = picked.ok_or("no graphics adapter")?;
        let name_len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..name_len]);
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).map_err(|e| format!("no D3D12 device on {name} ({e})"))?;
        let device = device.ok_or("no D3D12 device")?;
        let queue: ID3D12CommandQueue = device
            .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
            .map_err(|e| format!("no queue ({e})"))?;
        let alloc: ID3D12CommandAllocator =
            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).map_err(|e| format!("no allocator ({e})"))?;
        let list: ID3D12GraphicsCommandList =
            device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).map_err(|e| format!("no list ({e})"))?;
        list.Close().map_err(|e| format!("the list ({e})"))?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).map_err(|e| format!("no fence ({e})"))?;
        Ok((Gpu { device, queue, alloc, list, fence, done: 0 }, name))
    }
}

impl Gpu {
    fn begin(&self) -> Result<(), String> {
        // SAFETY: the allocator's lists have run (each submission is waited for).
        unsafe {
            self.alloc.Reset().map_err(|e| format!("the allocator ({e})"))?;
            self.list.Reset(&self.alloc, None).map_err(|e| format!("the list ({e})"))
        }
    }

    /// The list closed, run and waited for.
    fn run(&mut self) -> Result<(), String> {
        // SAFETY: a list recorded here; everything it uses is kept by the
        // caller through the wait.
        unsafe {
            self.list.Close().map_err(|e| format!("the list did not close ({e})"))?;
            let list: ID3D12CommandList = self.list.cast().map_err(|e| e.to_string())?;
            // pagein: not gated: a device of this program's own, which holds
            // no texture of the game's paging.
            self.queue.ExecuteCommandLists(&[Some(list)]);
            self.done += 1;
            self.queue.Signal(&self.fence, self.done).map_err(|e| format!("the signal ({e})"))?;
            let since = std::time::Instant::now();
            while self.fence.GetCompletedValue() < self.done {
                if since.elapsed().as_secs() >= 60 {
                    return Err("the card did not finish the frame in 60 s".to_owned());
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            self.device.GetDeviceRemovedReason().map_err(|e| format!("the device was lost ({e})"))
        }
    }

    fn texture(&self, format: DXGI_FORMAT, size: [u32; 2], uav: bool, state: D3D12_RESOURCE_STATES) -> Result<ID3D12Resource, String> {
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: if uav { D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS } else { D3D12_RESOURCE_FLAG_NONE },
            ..Default::default()
        };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }
            .map_err(|e| format!("a {}x{} texture of format {} ({e})", size[0], size[1], format.0))?;
        made.ok_or_else(|| "a texture not made".to_owned())
    }

    fn buffer(&self, kind: D3D12_HEAP_TYPE, size: u64, state: D3D12_RESOURCE_STATES) -> Result<ID3D12Resource, String> {
        let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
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
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }
            .map_err(|e| format!("a buffer of {size} bytes ({e})"))?;
        made.ok_or_else(|| "a buffer not made".to_owned())
    }

    fn footprint(&self, texture: &ID3D12Resource) -> (D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u32, u64, u64) {
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let (mut rows, mut row_bytes, mut total) = (0u32, 0u64, 0u64);
        // SAFETY: a plain query for mip 0 of a live texture.
        unsafe {
            let d = texture.GetDesc();
            self.device.GetCopyableFootprints(&d, 0, 1, 0, Some(&mut layout), Some(&mut rows), Some(&mut row_bytes), Some(&mut total));
        }
        (layout, rows, row_bytes, total)
    }

    fn barrier(&self, resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) {
        let barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: a borrowed pointer the barrier never releases.
                    pResource: unsafe { std::mem::transmute_copy(resource) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        };
        // SAFETY: an open list and a live resource.
        unsafe { self.list.ResourceBarrier(&[barrier]) };
    }

    /// A texture of `format` and `size` holding `packed` rows of
    /// `row_bytes`, recorded into the open list and left readable; the
    /// upload buffer is returned to be kept through the run.
    fn upload(&self, format: DXGI_FORMAT, size: [u32; 2], packed: &[u8], row_bytes: usize) -> Result<(ID3D12Resource, ID3D12Resource), String> {
        let texture = self.texture(format, size, false, D3D12_RESOURCE_STATE_COPY_DEST)?;
        let (layout, rows, fp_row_bytes, total) = self.footprint(&texture);
        if fp_row_bytes as usize != row_bytes || rows as usize * row_bytes != packed.len() {
            return Err(format!(
                "{} bytes in rows of {row_bytes} do not fill a {}x{} texture of format {} ({rows} rows of {fp_row_bytes})",
                packed.len(),
                size[0],
                size[1],
                format.0
            ));
        }
        let buffer = self.buffer(D3D12_HEAP_TYPE_UPLOAD, total, D3D12_RESOURCE_STATE_GENERIC_READ)?;
        // SAFETY: an upload buffer of `total` bytes, mapped, written within
        // its rows, unmapped.
        unsafe {
            let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
            buffer.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut mapped)).map_err(|e| format!("the upload buffer ({e})"))?;
            let base = mapped.cast::<u8>().add(layout.Offset as usize);
            for (y, row) in packed.chunks_exact(row_bytes).enumerate() {
                std::ptr::copy_nonoverlapping(row.as_ptr(), base.add(y * layout.Footprint.RowPitch as usize), row_bytes);
            }
            buffer.Unmap(0, None);
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&buffer),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: layout },
            };
            self.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        }
        // As the game hands DLSS its inputs.
        self.barrier(&texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        Ok((texture, buffer))
    }
}

// ----------------------------------------------------------------------------
// The replay

/// An input ready to upload: its format and packed rows.
struct Ready {
    format: DXGI_FORMAT,
    size: [u32; 2],
    packed: Vec<u8>,
    row_bytes: usize,
    /// The file read.
    file: PathBuf,
}

/// An input of the frame as uploaded: from a PFM file in the game's format
/// where it can be written back ([`upload_format`]), else (a `raw` file)
/// the bytes in the game's format.
fn ready(folder: &Path, input: &Input, from: Option<&Path>) -> Result<Ready, String> {
    let file = from.unwrap_or(folder).join(&input.file);
    let bytes = std::fs::read(&file).map_err(|e| format!("{} ({e})", file.display()))?;
    let size = [input.width, input.height];
    if input.stored == "pfm" {
        let picture = read_pfm(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        if [picture.width, picture.height] != size {
            return Err(format!(
                "{}: {}x{} where the capture's {} is {}x{}",
                file.display(),
                picture.width,
                picture.height,
                input.name,
                size[0],
                size[1]
            ));
        }
        let upload = upload_format(input.format)
            .ok_or_else(|| format!("{}: DXGI format {} is not written back here", file.display(), input.format))?;
        let packed = encode(&picture, &upload);
        Ok(Ready { format: upload.format, size, row_bytes: upload.size * size[0] as usize, packed, file })
    } else {
        Ok(Ready { format: DXGI_FORMAT(input.format as i32), size, row_bytes: input.bytes_per_row as usize, packed: bytes, file })
    }
}

/// What a feature is made for: remade when it changes, as the game remakes
/// its own.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Made {
    render: [u32; 2],
    output: [u32; 2],
    auto_exposure: bool,
    flags: u32,
    quality: Option<i32>,
}

fn json_f32(v: f32) -> String {
    if v.is_finite() { format!("{v}") } else { "null".to_owned() }
}

fn json_text(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What a run did.
pub struct Summary {
    pub frames: usize,
    pub evaluated: usize,
    pub features: usize,
    /// BLAKE3 of every output's bytes, in order: two runs gave the same
    /// pictures where it is the same.
    pub outputs_hash: String,
    pub lines: Vec<String>,
}

/// The replay ([`Options`]).
pub fn run(options: &Options) -> Result<Summary, String> {
    let frames = frame_files(&options.input)?;
    if frames.is_empty() {
        return Err(format!("{}: no frame-NNN.json", options.input.display()));
    }
    let mut parsed = Vec::new();
    for (_, path) in &frames {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{} ({e})", path.display()))?;
        let frame = parse_json(&text).and_then(|v| frame_of(&v)).map_err(|e| format!("{}: {e}", path.display()))?;
        parsed.push((path.clone(), frame));
    }
    let mut lines = Vec::new();
    let first = &parsed[0].1;
    if parsed.iter().any(|(_, f)| f.upscaler != "DLSS") {
        lines.push("note: frames of another upscaler than DLSS in the capture: they are given to DLSS all the same".to_owned());
    }
    if first.dlss.is_none() {
        lines.push(
            "note: the capture has no \"dlss\" object (made before it was written): the feature's render size, \
             quality and preset are guessed (--feature-render, --quality, --preset set them)"
                .to_owned(),
        );
    }
    if parsed.iter().any(|(_, f)| f.dlss.is_some_and(|d| d.ray_reconstruction)) {
        lines.push("note: the game evaluated Ray Reconstruction in this capture; the replay runs Super Resolution".to_owned());
    }
    if parsed.iter().any(|(_, f)| f.dlss.is_some_and(|d| d.firefly_clamp)) {
        lines.push("note: the game clamped the colour (LEONIDA_UPSCALER_FIREFLY_CLAMP); the capture's colour is the title's, before".to_owned());
    }
    let preset = match (&options.preset, first.dlss) {
        (Some(p), _) => crate::dlss::preset_of(p)?,
        (None, Some(d)) => d.preset,
        (None, None) => crate::dlss::preset_asked(),
    };
    let quality = options.quality.as_deref().map(parse_quality).transpose()?;
    let largest = parsed.iter().fold([0, 0], |m, (_, f)| [m[0].max(f.render[0]), m[1].max(f.render[1])]);
    std::fs::create_dir_all(&options.output).map_err(|e| format!("{} ({e})", options.output.display()))?;

    let (mut gpu, adapter) = gpu()?;
    let said = crate::dlss::prepare_on(gpu.device.as_raw(), preset)?;
    lines.push(format!("adapter {adapter}; {said}"));

    let mut feature: Option<(Made, crate::dlss::Replayed)> = None;
    let mut output_texture: Option<(DXGI_FORMAT, [u32; 2], ID3D12Resource)> = None;
    let mut all = blake3::Hasher::new();
    let (mut evaluated, mut features) = (0usize, 0usize);
    let mut written = Vec::new();
    for (path, frame) in &parsed {
        let source = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let given = frame.dlss;
        let mut readies = Vec::new();
        for name in ["colour", "depth", "motion", "exposure", "reactive"] {
            let Some(input) = frame.input(name) else { continue };
            // The reactive mask only where the game gave it to DLSS.
            if name == "reactive" && !given.is_some_and(|d| d.bias_mask) {
                continue;
            }
            let from = if name == "colour" { options.color_from.as_deref() } else { None };
            readies.push((name, ready(&options.input, input, from)?));
        }
        let have = |n: &str| readies.iter().any(|(name, _)| *name == n);
        for n in ["colour", "depth", "motion"] {
            if !have(n) {
                return Err(format!("{source}: no {n} input"));
            }
        }
        let auto_exposure = given.map_or(frame.context_flags & (1 << 5) != 0 || !have("exposure"), |d| d.auto_exposure);
        let made = Made {
            render: options.feature_render.or(given.map(|d| d.feature_render)).unwrap_or(largest),
            output: frame.output,
            auto_exposure,
            flags: frame.context_flags,
            quality: quality.or(given.map(|d| d.perf_quality)),
        };
        let frame_ms = given.map_or_else(|| crate::dlss::sane_frame_ms(frame.frame_ms), |d| d.frame_ms);
        gpu.begin()?;
        let mut kept = Vec::new();
        let mut textures = std::collections::HashMap::new();
        for (name, r) in &readies {
            let (texture, buffer) = gpu.upload(r.format, r.size, &r.packed, r.row_bytes).map_err(|e| format!("{source}: {name}: {e}"))?;
            kept.push(buffer);
            textures.insert(*name, texture);
        }
        // The output: the game's format where a texture of it can be
        // written by DLSS, else half floats.
        let wanted = given.map(|d| DXGI_FORMAT(d.output_format as i32)).filter(|f| decoder(*f).is_some()).unwrap_or(DXGI_FORMAT_R16G16B16A16_FLOAT);
        if output_texture.as_ref().is_none_or(|(f, s, _)| *f != wanted || *s != frame.output) {
            let texture = gpu
                .texture(wanted, frame.output, true, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)
                .or_else(|_| gpu.texture(DXGI_FORMAT_R16G16B16A16_FLOAT, frame.output, true, D3D12_RESOURCE_STATE_UNORDERED_ACCESS))?;
            // SAFETY: a live texture.
            let format = unsafe { texture.GetDesc() }.Format;
            output_texture = Some((wanted, frame.output, texture));
            if format != wanted {
                lines.push(format!("note: the output is made in format {} (format {} refused)", format.0, wanted.0));
            }
        }
        let out = &output_texture.as_ref().expect("made above").2;
        let raw = gpu.list.as_raw();
        let mut new_feature = false;
        if feature.as_ref().is_none_or(|(m, _)| *m != made) {
            drop(feature.take());
            let f = crate::dlss::Replayed::make(raw, made.flags, made.render, made.output, made.auto_exposure, made.quality)
                .map_err(|e| format!("{source}: {e}"))?;
            feature = Some((made, f));
            features += 1;
            new_feature = true;
        }
        let (_, f) = feature.as_ref().expect("made above");
        let reset = frame.reset || new_feature;
        let bias = given.is_some_and(|d| d.bias_mask).then(|| textures.get("reactive").map(ID3D12Resource::as_raw)).flatten();
        let result = f.evaluate(
            raw,
            &crate::dlss::Evaluation {
                color: textures["colour"].as_raw(),
                output: out.as_raw(),
                depth: textures["depth"].as_raw(),
                vectors: textures["motion"].as_raw(),
                exposure: textures.get("exposure").map_or(std::ptr::null_mut(), ID3D12Resource::as_raw),
                bias_mask: bias,
                jitter: frame.jitter,
                scale: frame.scale,
                reset,
                render: frame.render,
                pre_exposure: frame.pre_exposure,
                frame_ms,
            },
        );
        let ok = crate::dlss::succeeded(result);
        // The output read back.
        let (layout, rows_n, row_bytes, total) = gpu.footprint(out);
        let read_back = gpu.buffer(D3D12_HEAP_TYPE_READBACK, total, D3D12_RESOURCE_STATE_COPY_DEST)?;
        gpu.barrier(out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
        // SAFETY: an open list, the output in copy source and our buffer.
        unsafe {
            let to = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&read_back),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: layout },
            };
            let from = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(out),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            gpu.list.CopyTextureRegion(&to, 0, 0, 0, &from, None);
        }
        gpu.barrier(out, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
        gpu.run().map_err(|e| format!("{source}: {e}"))?;
        drop(kept);
        let packed = {
            let mut mapped: *mut std::ffi::c_void = std::ptr::null_mut();
            // SAFETY: a read-back buffer the card has finished writing,
            // mapped whole for reading, unmapped after the copy out.
            unsafe {
                read_back
                    .Map(0, Some(&D3D12_RANGE { Begin: 0, End: total as usize }), Some(&mut mapped))
                    .map_err(|e| format!("the read-back buffer ({e})"))?;
                let bytes = std::slice::from_raw_parts(mapped.cast::<u8>().cast_const(), total as usize);
                let packed = rows(bytes, 0, layout.Footprint.RowPitch as usize, row_bytes as usize, rows_n as usize);
                read_back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
                packed?
            }
        };
        let hash = blake3::hash(&packed);
        all.update(hash.as_bytes());
        let stem = format!("frame-{:03}-output", frame.index);
        let format = layout.Footprint.Format;
        let file = match decoder(format) {
            Some(d) if packed.len() == d.size * layout.Footprint.Width as usize * layout.Footprint.Height as usize => {
                let floats = d.floats(&packed);
                let name = format!("{stem}.pfm");
                let bytes = pfm(layout.Footprint.Width, layout.Footprint.Height, d.channels, &floats);
                std::fs::write(options.output.join(&name), bytes).map_err(|e| format!("{name} ({e})"))?;
                name
            }
            _ => {
                let name = format!("{stem}.raw");
                std::fs::write(options.output.join(&name), &packed).map_err(|e| format!("{name} ({e})"))?;
                name
            }
        };
        let colour = readies.iter().find(|(n, _)| *n == "colour").map(|(_, r)| r.file.display().to_string()).unwrap_or_default();
        let json = format!(
            "{{\n  \"source\": {},\n  \"index\": {},\n  \"colour_file\": {},\n  \"colour_from\": {},\n  \
             \"render_size\": [{}, {}],\n  \"output_size\": [{}, {}],\n  \"feature_render\": [{}, {}],\n  \
             \"perf_quality\": {},\n  \"preset\": {preset},\n  \"create_flags\": {},\n  \"auto_exposure\": {},\n  \
             \"feature_made\": {new_feature},\n  \"jitter\": [{}, {}],\n  \"vectors_scale\": [{}, {}],\n  \"reset\": {reset},\n  \
             \"pre_exposure\": {},\n  \"frame_ms\": {},\n  \"exposure_given\": {},\n  \"bias_mask_given\": {},\n  \
             \"result\": {},\n  \"evaluated\": {ok},\n  \"output\": {{ \"file\": {}, \"dxgi_format\": {}, \"width\": {}, \
             \"height\": {}, \"blake3\": \"{}\" }}\n}}\n",
            json_text(&source),
            frame.index,
            json_text(&colour),
            options.color_from.is_some(),
            frame.render[0],
            frame.render[1],
            frame.output[0],
            frame.output[1],
            made.render[0],
            made.render[1],
            f.quality,
            f.flags,
            made.auto_exposure,
            json_f32(frame.jitter[0]),
            json_f32(frame.jitter[1]),
            json_f32(frame.scale[0]),
            json_f32(frame.scale[1]),
            json_f32(frame.pre_exposure),
            json_f32(frame_ms),
            textures.contains_key("exposure"),
            bias.is_some(),
            json_text(&crate::dlss::result_text(result)),
            json_text(&file),
            format.0,
            layout.Footprint.Width,
            layout.Footprint.Height,
            hash.to_hex(),
        );
        let name = format!("{stem}.json");
        std::fs::write(options.output.join(&name), json).map_err(|e| format!("{name} ({e})"))?;
        evaluated += usize::from(ok);
        if !ok {
            lines.push(format!("{source}: the evaluation failed ({})", crate::dlss::result_text(result)));
        }
        written.push(format!("    {{ \"source\": {}, \"output\": {}, \"evaluated\": {ok}, \"blake3\": \"{}\" }}", json_text(&source), json_text(&file), hash.to_hex()));
    }
    // The feature released before the device.
    drop(feature);
    let outputs_hash = all.finalize().to_hex().to_string();
    let summary = format!(
        "{{\n  \"input\": {},\n  \"color_from\": {},\n  \"preset\": {preset},\n  \"frames\": {},\n  \"evaluated\": {evaluated},\n  \
         \"features_made\": {features},\n  \"outputs_blake3\": \"{outputs_hash}\",\n  \"outputs\": [\n{}\n  ]\n}}\n",
        json_text(&options.input.display().to_string()),
        options.color_from.as_ref().map_or_else(|| "null".to_owned(), |p| json_text(&p.display().to_string())),
        parsed.len(),
        written.join(",\n"),
    );
    std::fs::write(options.output.join("replay.json"), summary).map_err(|e| format!("replay.json ({e})"))?;
    Ok(Summary { frames: parsed.len(), evaluated, features, outputs_hash, lines })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upscaler_dump::{half, small_float};

    #[test]
    fn json_reads_what_the_capture_writes() {
        let v = parse_json(r#"{ "a": [1, -2.5e1, null], "b": { "c": true, "d": "x\"y\\zA" }, "e": [] }"#).unwrap();
        assert_eq!(v.get("a"), Some(&Json::Array(vec![Json::Number(1.0), Json::Number(-25.0), Json::Null])));
        assert_eq!(v.get("b").and_then(|b| b.get("c")), Some(&Json::Bool(true)));
        assert_eq!(v.get("b").and_then(|b| b.get("d")).and_then(Json::text), Some("x\"y\\zA"));
        assert_eq!(v.get("e"), Some(&Json::Array(vec![])));
        for bad in ["{", "[1,]", "{\"a\" 1}", "tru", "\"open", "1 2", "{\"a\": 01x}"] {
            assert!(parse_json(bad).is_err(), "{bad}");
        }
    }

    /// A frame's JSON as `upscaler_dump.rs` writes it (its format strings).
    fn sample(dlss: &str) -> String {
        format!(
            "{{\n  \"session\": 1,\n  \"index\": 7,\n  \"frame\": 1234,\n  \"upscaler\": \"DLSS\",\n  \"dispatch\": 99,\n  \
             \"evaluated\": true,\n  \"render_size\": [1280, 720],\n  \"output_size\": [2560, 1440],\n  \
             \"jitter_title\": [0.25, -0.125],\n  \"jitter_sent\": [0.25, -0.125],\n  \"vectors_scale_title\": [0, 0],\n  \
             \"vectors_scale_sent\": [1, null],\n  \"reset_title\": false,\n  \"reset_sent\": true,\n  \
             \"reset_causes\": [\"no history\"],\n  \"frame_ms\": 16.5,\n  \"pre_exposure\": null,\n  \
             \"camera_near\": 0.1,\n  \"camera_far\": 10000,\n  \"camera_fov_vertical\": 1.0,\n  \
             \"view_space_to_meters\": 1,\n  \"context_flags\": 45,\n  \"dispatch_flags\": 0,\n  \"dlss\": {dlss},\n  \
             \"matrices\": null,\n  \"inputs\": [\n    {{ \"name\": \"colour\", \"file\": \"frame-007-colour.pfm\", \
             \"stored\": \"pfm\", \"channels\": 3, \"dxgi_format\": 26, \"width\": 1280, \"height\": 720, \
             \"bytes_per_row\": 5120, \"state\": 64, \"placed_alias\": false }},\n    {{ \"name\": \"depth\", \
             \"file\": \"frame-007-depth.pfm\", \"stored\": \"pfm\", \"channels\": 1, \"dxgi_format\": 39, \"width\": 1280, \
             \"height\": 720, \"bytes_per_row\": 5120, \"state\": 64, \"placed_alias\": false }}\n  ]\n}}\n"
        )
    }

    #[test]
    fn a_frame_json_gives_what_the_game_sent() {
        let f = frame_of(&parse_json(&sample("null")).unwrap()).unwrap();
        assert_eq!((f.index, f.render, f.output), (7, [1280, 720], [2560, 1440]));
        assert_eq!(f.jitter, [0.25, -0.125]);
        // A scale written null (not finite) is 1, as the game sent it.
        assert_eq!(f.scale, [1.0, 1.0]);
        assert!(f.reset);
        assert!(f.pre_exposure.is_nan());
        assert_eq!((f.frame_ms, f.context_flags, f.dlss), (16.5, 45, None));
        assert_eq!(f.inputs.len(), 2);
        assert_eq!(f.input("depth").map(|i| (i.format, i.file.as_str())), Some((39, "frame-007-depth.pfm")));
        let dlss = "{ \"feature_render\": [2560, 1440], \"perf_quality\": 5, \"preset\": 11, \"create_flags\": 7, \
                    \"auto_exposure\": false, \"ray_reconstruction\": false, \"firefly_clamp\": true, \"bias_mask\": false, \
                    \"exposure_given\": true, \"frame_ms\": 16.5, \"output_format\": 10 }";
        let f = frame_of(&parse_json(&sample(dlss)).unwrap()).unwrap();
        let d = f.dlss.unwrap();
        assert_eq!((d.feature_render, d.perf_quality, d.preset, d.output_format), ([2560, 1440], 5, 11, 10));
        assert!(d.firefly_clamp && !d.auto_exposure);
    }

    #[test]
    fn the_dump_writes_a_dlss_object_the_replay_reads() {
        let sent = crate::upscaler_dump::DlssSent {
            feature_render: [1920, 1080],
            perf_quality: 2,
            preset: 13,
            create_flags: 0xB,
            auto_exposure: true,
            ray_reconstruction: false,
            firefly_clamp: false,
            bias_mask: true,
            exposure_given: false,
            frame_ms: f32::NAN,
            output_format: 26,
        };
        let f = frame_of(&parse_json(&sample(&sent.json())).unwrap()).unwrap();
        let d = f.dlss.unwrap();
        assert_eq!((d.feature_render, d.perf_quality, d.preset, d.output_format), ([1920, 1080], 2, 13, 26));
        assert!(d.auto_exposure && d.bias_mask && d.frame_ms.is_nan());
    }

    #[test]
    fn pfm_files_read_back_what_the_dump_writes() {
        let data: Vec<f32> = (0..6).flat_map(|p| [p as f32, -0.5, 1e-3]).collect();
        let picture = read_pfm(&pfm(3, 2, 3, &data)).unwrap();
        assert_eq!((picture.width, picture.height, picture.channels), (3, 2, 3));
        assert_eq!(picture.data, data);
        let one = read_pfm(&pfm(1, 2, 1, &[4.0, 5.0])).unwrap();
        assert_eq!((one.channels, one.data.clone()), (1, vec![4.0, 5.0]));
        // Big-endian, as other programs write it, top row last.
        let mut big = b"Pf\n1 2\n1.0\n".to_vec();
        big.extend_from_slice(&2.0f32.to_be_bytes());
        big.extend_from_slice(&3.0f32.to_be_bytes());
        assert_eq!(read_pfm(&big).unwrap().data, vec![3.0, 2.0]);
        for bad in [&b"P6\n1 1\n-1.0\n0000"[..], b"PF\n1 1\n-1.0\n0000", b"Pf\n1 1\n", b"Pf\n0 1\n-1.0\n0000", b"Pf\n1 1\n0\n0000"] {
            assert!(read_pfm(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn every_half_float_is_written_back_to_its_bits() {
        for h in 0..=u16::MAX {
            let v = half(h);
            let back = minifloat(v, 10, true);
            if v.is_nan() {
                assert!(half(back as u16).is_nan(), "{h:#x}");
            } else {
                assert_eq!(back, u32::from(h), "{h:#x} ({v})");
            }
        }
        // Rounded to the nearest, ties to even; past the largest, infinity.
        assert_eq!(minifloat(1.0 + 1.0 / 2048.0, 10, true), 0x3C00);
        assert_eq!(minifloat(1.0 + 3.0 / 2048.0, 10, true), 0x3C02);
        assert_eq!(minifloat(70000.0, 10, true), 0x7C00);
        assert_eq!(minifloat(1e-10, 10, true), 0);
    }

    #[test]
    fn every_small_float_is_written_back_to_its_bits() {
        for (man, count) in [(6u32, 1u32 << 11), (5, 1 << 10)] {
            for bits in 0..count {
                let v = small_float(bits, man);
                let back = minifloat(v, man, false);
                if v.is_nan() {
                    assert!(small_float(back, man).is_nan(), "{bits:#x}");
                } else {
                    assert_eq!(back, bits, "{man}: {bits:#x} ({v})");
                }
            }
        }
        assert_eq!(minifloat(-3.0, 6, false), 0);
    }

    #[test]
    fn uploads_give_the_formats_decoder_reads_the_same_values() {
        for format in [
            DXGI_FORMAT_R16G16B16A16_FLOAT,
            DXGI_FORMAT_R11G11B10_FLOAT,
            DXGI_FORMAT_R16G16_FLOAT,
            DXGI_FORMAT_R32G32_FLOAT,
            DXGI_FORMAT_R32_TYPELESS,
            DXGI_FORMAT_R16_UNORM,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_FORMAT_R10G10B10A2_UNORM,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
        ] {
            let d = decoder(format).unwrap();
            let up = upload_format(format.0 as u32).unwrap();
            let picture = |data: Vec<f32>| Picture { width: 2, height: 1, channels: d.channels, data };
            let values = if d.channels == 1 { vec![0.5, 0.3] } else { vec![0.5, 0.3, 0.75, 1.0, 0.0, 0.125] };
            // What the capture would hold: the values as the format keeps
            // them (read through the format uploaded: a depth plane's is
            // R32_FLOAT).
            let packed = encode(&picture(values), &up);
            let captured = decoder(up.format).unwrap().floats(&packed);
            // Given again, the same bits.
            assert_eq!(encode(&picture(captured.clone()), &up), packed, "{}", format.0);
            if !matches!(format, DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R10G10B10A2_UNORM | DXGI_FORMAT_R16_UNORM) {
                // Floats keep these values whole; two channels write the third 0.
                let two = matches!(format, DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R32G32_FLOAT);
                let want: Vec<f32> = if d.channels == 1 { vec![0.5, 0.3] } else { vec![0.5, 0.3, if two { 0.0 } else { 0.75 }, 1.0, 0.0, if two { 0.0 } else { 0.125 }] };
                // Within the format's step (R11G11B10's 6 bits of mantissa).
                let close = captured.iter().zip(&want).all(|(a, b)| (a - b).abs() <= b.abs() / 64.0);
                assert!(close, "{}: {captured:?}", format.0);
            }
        }
        assert!(upload_format(DXGI_FORMAT_BC7_UNORM.0 as u32).is_none());
    }

    #[test]
    fn sizes_and_qualities_are_read_from_the_command_line() {
        assert_eq!(parse_size("2560x1440"), Ok([2560, 1440]));
        assert!(parse_size("2560").is_err() && parse_size("0x5").is_err());
        assert_eq!(parse_quality("DLAA"), Ok(5));
        assert_eq!(parse_quality("ultra-performance"), Ok(3));
        assert_eq!(parse_quality("2"), Ok(2));
        assert!(parse_quality("9").is_err() && parse_quality("best").is_err());
    }

    #[test]
    fn frames_are_found_in_their_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["frame-010.json", "frame-002.json", "frame-002-colour.pfm", "other.json", "frame-001.json"] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }
        let found: Vec<u32> = frame_files(dir.path()).unwrap().into_iter().map(|(n, _)| n).collect();
        assert_eq!(found, vec![1, 2, 10]);
    }

    /// The replay on the card of a capture made here (no game data): needs
    /// an NVIDIA card with DLSS and its model DLL (`LEONIDA_DLSS_PATH`).
    #[test]
    #[ignore = "needs an NVIDIA card with DLSS"]
    fn a_synthetic_capture_replays_the_same_twice() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in");
        write_synthetic(&input, 4, [64, 64], [128, 128]).unwrap();
        let mut hashes = Vec::new();
        for run_ in 0..2 {
            let output = dir.path().join(format!("out{run_}"));
            let s = run(&Options { input: input.clone(), output, ..Options::default() }).unwrap();
            assert_eq!((s.frames, s.evaluated), (4, 4), "{:?}", s.lines);
            hashes.push(s.outputs_hash);
        }
        assert_eq!(hashes[0], hashes[1], "DLSS gave other pictures for the same inputs");
    }

    /// A capture of `frames` frames written as the dump writes one, of made-up
    /// pictures (a gradient with a few bright dots, flat depth, a constant
    /// motion): for the replay's own tests, no game data.
    fn write_synthetic(folder: &Path, frames: u32, render: [u32; 2], output: [u32; 2]) -> Result<(), String> {
        std::fs::create_dir_all(folder).map_err(|e| format!("{} ({e})", folder.display()))?;
        let [w, h] = render;
        let write = |name: &str, bytes: Vec<u8>| std::fs::write(folder.join(name), bytes).map_err(|e| format!("{name} ({e})"));
        for i in 0..frames {
            let mut colour = Vec::with_capacity((w * h * 3) as usize);
            for y in 0..h {
                for x in 0..w {
                    let dot = (x * 7 + y * 13 + i * 3) % 97 == 0;
                    let v = if dot { 40.0 } else { (x as f32 / w as f32) * 0.8 + 0.1 };
                    colour.extend_from_slice(&[v, (y as f32 / h as f32) * 0.5, 0.25]);
                }
            }
            let depth = vec![0.5f32; (w * h) as usize];
            let motion: Vec<f32> = (0..w * h).flat_map(|_| [0.5, 0.0, 0.0]).collect();
            let stem = format!("frame-{i:03}");
            write(&format!("{stem}-colour.pfm"), pfm(w, h, 3, &colour))?;
            write(&format!("{stem}-depth.pfm"), pfm(w, h, 1, &depth))?;
            write(&format!("{stem}-motion.pfm"), pfm(w, h, 3, &motion))?;
            let jitter = [((i % 8) as f32 + 0.5) / 8.0 - 0.5, ((i % 3) as f32 + 0.5) / 3.0 - 0.5];
            let input = |name: &str, channels: u32, format: i32, bytes: u32| {
                format!(
                    "    {{ \"name\": \"{name}\", \"file\": \"{stem}-{name}.pfm\", \"stored\": \"pfm\", \"channels\": {channels}, \
                     \"dxgi_format\": {format}, \"width\": {w}, \"height\": {h}, \"bytes_per_row\": {}, \"state\": 64, \
                     \"placed_alias\": false }}",
                    bytes * w
                )
            };
            let json = format!(
                "{{\n  \"session\": 1,\n  \"index\": {i},\n  \"frame\": {i},\n  \"upscaler\": \"DLSS\",\n  \"dispatch\": {},\n  \
                 \"evaluated\": true,\n  \"render_size\": [{w}, {h}],\n  \"output_size\": [{}, {}],\n  \"jitter_title\": [{}, {}],\n  \
                 \"jitter_sent\": [{}, {}],\n  \"vectors_scale_title\": [1, 1],\n  \"vectors_scale_sent\": [1, 1],\n  \
                 \"reset_title\": {},\n  \"reset_sent\": {},\n  \"reset_causes\": [],\n  \"frame_ms\": 16.6,\n  \"pre_exposure\": 1,\n  \
                 \"camera_near\": 0.1,\n  \"camera_far\": 1000,\n  \"camera_fov_vertical\": 1,\n  \"view_space_to_meters\": 1,\n  \
                 \"context_flags\": 37,\n  \"dispatch_flags\": 0,\n  \"dlss\": null,\n  \"matrices\": null,\n  \"inputs\": [\n{},\n{},\n{}\n  ]\n}}\n",
                i + 1,
                output[0],
                output[1],
                jitter[0],
                jitter[1],
                jitter[0],
                jitter[1],
                i == 0,
                i == 0,
                input("colour", 3, DXGI_FORMAT_R16G16B16A16_FLOAT.0, 8),
                input("depth", 1, DXGI_FORMAT_R32_FLOAT.0, 4),
                input("motion", 3, DXGI_FORMAT_R16G16_FLOAT.0, 4),
            );
            write(&format!("{stem}.json"), json.into_bytes())?;
        }
        Ok(())
    }
}

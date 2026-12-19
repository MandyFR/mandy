//! The dumped targets' values as they are (`LEONIDA_DUMP_TARGETS_RAW`, off
//! unless set, with the target dumps of `crate::capture` only): beside each
//! `frame-<n>-<i>-<resource>-<w>x<h>-f<format>.png`, the same name with
//! other extensions holds what the texture holds, unscaled, so one target
//! can be compared from frame to frame (the PNG scales floats by their
//! largest value, which a bright texel moves).
//!
//! - Float formats: `.pfm`, the values as 32-bit floats (`Pf` one channel,
//!   `PF` three; two channels with blue 0, four without alpha), and for two
//!   or four channels `.f32` with every channel (little-endian, rows top
//!   first, no padding).
//! - Every other format of known size: `.u32` (32-bit integer channels and
//!   24-bit depth words) or `.bin`, the texels' bytes, rows top first, no
//!   padding.
//! - Always `.json`: size, formats, channels, the files and the program of
//!   the last draw or dispatch that wrote the texture in the frame, where
//!   known.
//!
//! The PFM is written as the upscaler input dump (`upscaler_dump.rs`, on
//! the branch `diag212/upscaler-input-dump`) writes its own: little-endian,
//! scale `-1.0`, its rows bottom first.

/// Whether `LEONIDA_DUMP_TARGETS_RAW` is on (read once).
#[cfg(feature = "diagnostics")]
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_DUMP_TARGETS_RAW"))
}

/// The sizes `LEONIDA_DUMP_TARGETS_ONLY` lists (`<w>x<h>`, comma-separated):
/// when set, a dumped frame saves only the targets of those sizes, raw and
/// PNG alike, so a run of frames fits on a small disk.
pub(crate) fn sizes(text: Option<&str>) -> Option<Vec<(u32, u32)>> {
    let list: Vec<(u32, u32)> = text?
        .split(',')
        .filter_map(|s| {
            let (w, h) = s.trim().split_once(['x', 'X'])?;
            Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
        })
        .collect();
    (!list.is_empty()).then_some(list)
}

/// Whether a target of `width` x `height` is saved ([`sizes`]; all without the list).
#[cfg(feature = "diagnostics")]
pub(crate) fn wanted(width: u32, height: u32) -> bool {
    static ONLY: std::sync::OnceLock<Option<Vec<(u32, u32)>>> = std::sync::OnceLock::new();
    ONLY.get_or_init(|| sizes(std::env::var("LEONIDA_DUMP_TARGETS_ONLY").ok().as_deref()))
        .as_ref()
        .is_none_or(|l| l.contains(&(width, height)))
}

/// How a texel of a footprint format is stored: its bytes and, for a float
/// format, how its channels become 32-bit floats.
pub(crate) struct Layout {
    pub(crate) bytes: usize,
    /// Channels written as floats (0 for the formats kept as bytes).
    pub(crate) channels: usize,
    float: Option<fn(&[u8], &mut [f32])>,
    /// The extension of the bytes kept as they are.
    pub(crate) ext: &'static str,
}

fn f32_at(b: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]])
}

fn f16_at(b: &[u8], i: usize) -> f32 {
    half(u16::from_le_bytes([b[2 * i], b[2 * i + 1]]))
}

/// A 16-bit float.
pub(crate) fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let man = f32::from(h & 0x3ff);
    match exp {
        0 => sign * man * 2f32.powi(-24),
        31 if man == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        e => sign * (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

/// An unsigned float of a 5-bit exponent and `man_bits` of mantissa (the
/// 11- and 10-bit floats of `R11G11B10_FLOAT`).
pub(crate) fn small_float(bits: u32, man_bits: u32) -> f32 {
    let exp = ((bits >> man_bits) & 0x1f) as i32;
    let man = (bits & ((1 << man_bits) - 1)) as f32;
    let one = (1u32 << man_bits) as f32;
    match exp {
        0 => man / one * 2f32.powi(-14),
        31 if man == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + man / one) * 2f32.powi(e - 15),
    }
}

/// The layout of a footprint's DXGI format (by number, as `GetCopyableFootprints`
/// gives it: a depth plane comes as its typeless colour format). Typeless
/// formats of a float family read as floats, as the PNG reads them.
pub(crate) fn layout(format: u32) -> Option<Layout> {
    let float = |bytes, channels, f: fn(&[u8], &mut [f32])| Some(Layout { bytes, channels, float: Some(f), ext: "f32" });
    let raw = |bytes, ext| Some(Layout { bytes, channels: 0, float: None, ext });
    match format {
        // R32G32B32A32 typeless, float.
        1 | 2 => float(16, 4, |b, o| (0..4).for_each(|i| o[i] = f32_at(b, i))),
        5 | 6 => float(12, 3, |b, o| (0..3).for_each(|i| o[i] = f32_at(b, i))),
        9 | 10 => float(8, 4, |b, o| (0..4).for_each(|i| o[i] = f16_at(b, i))),
        15 | 16 => float(8, 2, |b, o| (0..2).for_each(|i| o[i] = f32_at(b, i))),
        // R32G8X24 typeless, D32_FLOAT_S8X24, R32_FLOAT_X8X24: the depth word.
        19..=21 => float(8, 1, |b, o| o[0] = f32_at(b, 0)),
        26 => float(4, 3, |b, o| {
            let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            o[0] = small_float(v & 0x7ff, 6);
            o[1] = small_float((v >> 11) & 0x7ff, 6);
            o[2] = small_float(v >> 22, 5);
        }),
        33 | 34 => float(4, 2, |b, o| (0..2).for_each(|i| o[i] = f16_at(b, i))),
        // R32 typeless (a 32-bit depth plane), D32_FLOAT, R32_FLOAT.
        39..=41 => float(4, 1, |b, o| o[0] = f32_at(b, 0)),
        53 | 54 => float(2, 1, |b, o| o[0] = f16_at(b, 0)),
        // 32-bit integer channels, and 24-bit depth with its stencil byte.
        3 | 4 => raw(16, "u32"),
        7 | 8 => raw(12, "u32"),
        17 | 18 => raw(8, "u32"),
        42..=47 => raw(4, "u32"),
        11..=14 | 22 => raw(8, "bin"),
        23..=25 | 27..=32 | 35..=38 | 87..=93 => raw(4, "bin"),
        48..=52 | 55..=59 | 85 | 86 | 115 => raw(2, "bin"),
        60..=65 => raw(1, "bin"),
        _ => None,
    }
}

impl Layout {
    /// The channels of `packed` texels as floats, texel after texel.
    pub(crate) fn floats(&self, packed: &[u8]) -> Option<Vec<f32>> {
        let decode = self.float?;
        let mut out = vec![0.0; packed.len() / self.bytes * self.channels];
        for (texel, o) in packed.chunks_exact(self.bytes).zip(out.chunks_exact_mut(self.channels)) {
            decode(texel, o);
        }
        Some(out)
    }
}

/// `height` rows of `row_bytes` each, `pitch` apart, packed; `None` if the
/// rows run past `bytes`.
pub(crate) fn pack(bytes: &[u8], pitch: usize, row_bytes: usize, height: usize) -> Option<Vec<u8>> {
    let mut packed = Vec::with_capacity(row_bytes * height);
    for y in 0..height {
        packed.extend_from_slice(bytes.get(y * pitch..y * pitch + row_bytes)?);
    }
    Some(packed)
}

/// A portable float map of `channels` (1: `Pf`; otherwise `PF`, from the
/// first three, a missing one 0), little-endian, its rows bottom first;
/// `data` is `channels` floats a texel, rows top first.
pub(crate) fn pfm(width: u32, height: u32, channels: usize, data: &[f32]) -> Vec<u8> {
    let grey = channels == 1;
    let header = format!("{}\n{width} {height}\n-1.0\n", if grey { "Pf" } else { "PF" });
    let (w, h) = (width as usize, height as usize);
    let mut out = Vec::with_capacity(header.len() + w * h * if grey { 4 } else { 12 });
    out.extend_from_slice(header.as_bytes());
    for y in (0..h).rev() {
        for texel in data[y * w * channels..(y + 1) * w * channels].chunks_exact(channels) {
            let written = if grey { 1 } else { 3 };
            for c in 0..written {
                out.extend_from_slice(&texel.get(c).copied().unwrap_or(0.0).to_le_bytes());
            }
        }
    }
    out
}

/// The program that wrote a target last in the frame (its last draw or
/// dispatch as a render target, a written depth or an unordered view; a
/// clear or a copy is not counted): the pipeline's name (its shaders'
/// hashes), whether it is compute, and the last line the recording thread
/// had written to the frame's `frame-<n>-ops.txt` after the command was
/// recorded (the command's own line, or a line of ours just after it).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Writer {
    pub(crate) program: String,
    pub(crate) op: u64,
    pub(crate) compute: bool,
}

/// A JSON string of `s`.
fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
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

/// The target whose raw files are written: where it is in the frame's
/// dump, its size and formats (the resource's and the footprint's, which
/// the bytes are in), and its last writer.
pub(crate) struct Target {
    pub(crate) frame: u64,
    pub(crate) index: usize,
    pub(crate) resource: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: u32,
    pub(crate) footprint_format: u32,
    pub(crate) writer: Option<Writer>,
}

/// What the `.json` beside a target's raw files says: the target, its
/// layout and the files written, by kind (`pfm`, `f32`, `u32`, `bin`).
pub(crate) struct Meta<'a> {
    pub(crate) target: &'a Target,
    pub(crate) layout: &'a Layout,
    pub(crate) files: &'a [(&'static str, String)],
}

pub(crate) fn json(m: &Meta) -> String {
    let files: Vec<String> = m.files.iter().map(|(kind, name)| format!("{}: {}", json_string(kind), json_string(name))).collect();
    let t = m.target;
    let writer = match &t.writer {
        Some(w) => format!(
            "{{ \"program\": {}, \"compute\": {}, \"ops_line\": {} }}",
            json_string(&w.program),
            w.compute,
            w.op
        ),
        None => "null".to_owned(),
    };
    format!(
        "{{\n  \"frame\": {},\n  \"index\": {},\n  \"resource\": {},\n  \"width\": {},\n  \"height\": {},\n  \
         \"dxgi_format\": {},\n  \"footprint_format\": {},\n  \"bytes_per_texel\": {},\n  \"stored\": {},\n  \
         \"channels\": {},\n  \"rows\": \"top first, no padding (PFM: bottom first)\",\n  \"files\": {{ {} }},\n  \
         \"last_writer\": {}\n}}\n",
        t.frame,
        t.index,
        json_string(&t.resource),
        t.width,
        t.height,
        t.format,
        t.footprint_format,
        m.layout.bytes,
        json_string(if m.layout.float.is_some() { "float" } else { m.layout.ext }),
        m.layout.channels,
        files.join(", "),
        writer,
    )
}

/// The files of one target, by extension: from `rows` (`pitch` apart) of
/// the footprint format `format`, `width` x `height` texels. `None` for a
/// format of unknown size or rows past the end.
pub(crate) fn files(format: u32, width: u32, height: u32, pitch: usize, rows: &[u8]) -> Option<(Layout, Vec<(&'static str, Vec<u8>)>)> {
    let layout = layout(format)?;
    let packed = pack(rows, pitch, layout.bytes * width as usize, height as usize)?;
    let mut out = Vec::new();
    match layout.floats(&packed) {
        Some(floats) => {
            out.push(("pfm", pfm(width, height, layout.channels, &floats)));
            if matches!(layout.channels, 2 | 4) {
                out.push(("f32", floats.iter().flat_map(|v| v.to_le_bytes()).collect()));
            }
        }
        None => out.push((layout.ext, packed)),
    }
    Some((layout, out))
}

/// Writes the raw files and the `.json` of the target dumped as
/// `<stem>.png`, from its footprint's `rows`, `pitch` apart.
#[cfg(feature = "diagnostics")]
pub(crate) fn write(folder: &std::path::Path, stem: &str, target: &Target, rows: &[u8], pitch: usize) {
    let Some((layout, files)) = files(target.footprint_format, target.width, target.height, pitch, rows) else {
        tracing::debug!(format = target.footprint_format, stem, "capture: raw values not written, for the format");
        return;
    };
    let mut names = Vec::new();
    for (ext, bytes) in files {
        let name = format!("{stem}.{ext}");
        match std::fs::write(folder.join(&name), bytes) {
            Ok(()) => names.push((ext, name)),
            Err(e) => tracing::warn!(error = %e, name, "capture: raw values not written"),
        }
    }
    let meta = Meta { target, layout: &layout, files: &names };
    if let Err(e) = std::fs::write(folder.join(format!("{stem}.json")), json(&meta)) {
        tracing::warn!(error = %e, stem, "capture: raw values' description not written");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sizes_listed_are_read() {
        assert_eq!(super::sizes(Some("1280x720, 640X360")), Some(vec![(1280, 720), (640, 360)]));
        assert_eq!(super::sizes(Some(" ,junk")), None);
        assert_eq!(super::sizes(None), None);
    }

    use super::*;

    fn floats_of(pfm: &[u8], header: &[u8]) -> Vec<f32> {
        assert_eq!(&pfm[..header.len()], header);
        pfm[header.len()..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
    }

    #[test]
    fn float_formats_keep_their_values_unscaled() {
        // R16G16B16A16_FLOAT: 1, 2, -2, 0.5; a bright 1000 stays 1000.
        let rgba16 = layout(10).unwrap();
        let texel: Vec<u8> = [0x3C00u16, 0x4000, 0xC000, 0x3800].iter().flat_map(|h| h.to_le_bytes()).collect();
        assert_eq!((rgba16.bytes, rgba16.channels), (8, 4));
        assert_eq!(rgba16.floats(&texel).unwrap(), vec![1.0, 2.0, -2.0, 0.5]);
        let bright: Vec<u8> = [0x63D0u16, 0, 0, 0].iter().flat_map(|h| h.to_le_bytes()).collect();
        assert_eq!(rgba16.floats(&bright).unwrap()[0], 1000.0);
        assert!(half(0x7C00).is_infinite() && half(0x7E00).is_nan() && half(0xFC00) == f32::NEG_INFINITY);
        // R11G11B10_FLOAT: 1.0 in each channel, then 3.0 in blue.
        let r11 = layout(26).unwrap();
        let one = (15u32 << 6) | ((15 << 6) << 11) | ((15 << 5) << 22);
        assert_eq!(r11.floats(&one.to_le_bytes()).unwrap(), vec![1.0, 1.0, 1.0]);
        assert_eq!(small_float(16 << 5 | 16, 5), 3.0);
        // R32G32B32A32_FLOAT, R32_FLOAT, R16G16_FLOAT, R16_FLOAT.
        let wide: Vec<u8> = [1.5f32, -7.0, 1e30, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(layout(2).unwrap().floats(&wide).unwrap(), vec![1.5, -7.0, 1e30, 0.0]);
        assert_eq!(layout(41).unwrap().floats(&0.25f32.to_le_bytes()).unwrap(), vec![0.25]);
        assert_eq!(layout(34).unwrap().floats(&[0x00, 0x3C, 0x00, 0xBC]).unwrap(), vec![1.0, -1.0]);
        assert_eq!(layout(54).unwrap().floats(&[0x00, 0x3C]).unwrap(), vec![1.0]);
        // A depth plane (typeless R32) is a float; D32_S8X24 its first word.
        assert_eq!(layout(39).unwrap().floats(&0.5f32.to_le_bytes()).unwrap(), vec![0.5]);
        let ds: Vec<u8> = 0.75f32.to_le_bytes().into_iter().chain([7, 0, 0, 0]).collect();
        assert_eq!(layout(20).unwrap().floats(&ds).unwrap(), vec![0.75]);
    }

    #[test]
    fn integer_formats_are_kept_as_bytes() {
        let r32u = layout(42).unwrap();
        assert_eq!((r32u.bytes, r32u.channels, r32u.ext), (4, 0, "u32"));
        assert!(r32u.floats(&[1, 2, 3, 4]).is_none());
        assert_eq!(layout(3).unwrap().ext, "u32");
        assert_eq!(layout(45).unwrap().ext, "u32");
        assert_eq!((layout(28).unwrap().bytes, layout(28).unwrap().ext), (4, "bin"));
        assert_eq!(layout(61).unwrap().bytes, 1);
        assert!(layout(98).is_none(), "BC7 has no texel size");
        // Two texels a row, a pitch of 12: the padding is left out.
        let rows = [1, 0, 0, 0, 2, 0, 0, 0, 0xEE, 0xEE, 0xEE, 0xEE, 3, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF];
        let (_, written) = files(42, 2, 2, 12, &rows).unwrap();
        assert_eq!(written, vec![("u32", vec![1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF])]);
        // Rows past the end: nothing.
        assert!(files(42, 2, 3, 12, &rows).is_none());
    }

    #[test]
    fn pfm_header_and_rows_bottom_first() {
        // 2x2, three channels: the top row (0, 1), the bottom row (2, 3).
        let data: Vec<f32> = (0..4).flat_map(|p| [p as f32, 0.5, -1.0]).collect();
        let floats = floats_of(&pfm(2, 2, 3, &data), b"PF\n2 2\n-1.0\n");
        assert_eq!(floats.len(), 12);
        assert_eq!(&floats[..6], &[2.0, 0.5, -1.0, 3.0, 0.5, -1.0]);
        assert_eq!(&floats[6..], &[0.0, 0.5, -1.0, 1.0, 0.5, -1.0]);
        // One channel: `Pf`.
        assert_eq!(floats_of(&pfm(1, 2, 1, &[7.0, 8.0]), b"Pf\n1 2\n-1.0\n"), vec![8.0, 7.0]);
        // Four channels: alpha left out; two: blue 0.
        assert_eq!(floats_of(&pfm(1, 1, 4, &[1.0, 2.0, 3.0, 4.0]), b"PF\n1 1\n-1.0\n"), vec![1.0, 2.0, 3.0]);
        assert_eq!(floats_of(&pfm(1, 1, 2, &[1.0, 2.0]), b"PF\n1 1\n-1.0\n"), vec![1.0, 2.0, 0.0]);
    }

    #[test]
    fn four_channel_floats_also_get_every_channel() {
        let texel: Vec<u8> = [0x3C00u16, 0x4000, 0x4200, 0x4400].iter().flat_map(|h| h.to_le_bytes()).collect();
        let (layout, written) = files(10, 1, 1, 8, &texel).unwrap();
        assert_eq!(layout.channels, 4);
        let kinds: Vec<&str> = written.iter().map(|f| f.0).collect();
        assert_eq!(kinds, ["pfm", "f32"]);
        let all: Vec<f32> = written[1].1.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(all, vec![1.0, 2.0, 3.0, 4.0]);
        // Three channels: the PFM alone.
        let (_, written) = files(26, 1, 1, 4, &0u32.to_le_bytes()).unwrap();
        assert_eq!(written.iter().map(|f| f.0).collect::<Vec<_>>(), ["pfm"]);
    }

    #[test]
    fn json_names_files_formats_and_writer() {
        let layout = layout(10).unwrap();
        let names = [("pfm", "a.pfm".to_owned()), ("f32", "a.f32".to_owned())];
        let writer = Writer { program: "[\"ps\\1\"]".to_owned(), op: 42, compute: false };
        let target = Target {
            frame: 9,
            index: 3,
            resource: "0x1234".to_owned(),
            width: 2,
            height: 1,
            format: 10,
            footprint_format: 10,
            writer: Some(writer),
        };
        let text = json(&Meta { target: &target, layout: &layout, files: &names });
        for part in [
            "\"frame\": 9,",
            "\"index\": 3,",
            "\"resource\": \"0x1234\",",
            "\"dxgi_format\": 10,",
            "\"bytes_per_texel\": 8,",
            "\"stored\": \"float\",",
            "\"channels\": 4,",
            "\"files\": { \"pfm\": \"a.pfm\", \"f32\": \"a.f32\" },",
            "\"last_writer\": { \"program\": \"[\\\"ps\\\\1\\\"]\", \"compute\": false, \"ops_line\": 42 }",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        let words = super::layout(42).unwrap();
        let target = Target {
            frame: 1,
            index: 0,
            resource: "r".to_owned(),
            width: 1,
            height: 1,
            format: 42,
            footprint_format: 42,
            writer: None,
        };
        let text = json(&Meta { target: &target, layout: &words, files: &[] });
        assert!(text.contains("\"stored\": \"u32\",") && text.contains("\"last_writer\": null"), "{text}");
        assert_eq!(json_string("a\nb"), "\"a\\u000ab\"");
    }
}

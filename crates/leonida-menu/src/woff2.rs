//! Leonida: a WOFF2 file read back into the TrueType font it packs (W3C WOFF2, sections 4 and 5), for the menu's
//! embedded face ([`crate::embedded`]): the tables are inflated with Brotli, the `glyf` and `loca` tables are rebuilt
//! from their transformed streams and `hmtx` from its transformed form. Only single fonts with TrueType outlines are
//! read (no collections, no CFF); anything else is an error and the caller falls back to the system's fonts.

use std::io::Read;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub &'static str);

type Result<T> = std::result::Result<T, Error>;

/// The tags of the known-table index of a table directory entry (section 4.1).
const KNOWN: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca",
    b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea",
    b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL",
    b"SVG ", b"sbix", b"acnt", b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar",
    b"gvar", b"hsty", b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

/// A reader over bytes, big-endian.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bytes { data, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len()).ok_or(Error("truncated"))?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn i16(&mut self) -> Result<i16> {
        Ok(self.u16()? as i16)
    }

    fn u32(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// UIntBase128 (section 4.1).
    fn base128(&mut self) -> Result<u32> {
        let mut v: u32 = 0;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 0 && b == 0x80 {
                return Err(Error("UIntBase128 with a leading zero"));
            }
            if v & 0xFE00_0000 != 0 {
                return Err(Error("UIntBase128 overflow"));
            }
            v = (v << 7) | u32::from(b & 0x7F);
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(Error("UIntBase128 too long"))
    }

    /// 255UInt16 (section 6.1.1).
    fn u255(&mut self) -> Result<u16> {
        Ok(match self.u8()? {
            253 => self.u16()?,
            254 => u16::from(self.u8()?) + 506,
            255 => u16::from(self.u8()?) + 253,
            c => u16::from(c),
        })
    }
}

/// A table of the directory.
struct Entry {
    tag: [u8; 4],
    orig: u32,
    /// The length in the inflated stream (the transformed length where transformed).
    stored: u32,
    transformed: bool,
}

/// The TrueType font `woff2` packs.
pub fn decode(woff2: &[u8]) -> Result<Vec<u8>> {
    let mut r = Bytes::new(woff2);
    if r.take(4)? != b"wOF2" {
        return Err(Error("not WOFF2"));
    }
    let flavor = r.u32()?;
    if flavor == u32::from_be_bytes(*b"ttcf") {
        return Err(Error("font collections are not read"));
    }
    let _length = r.u32()?;
    let tables = r.u16()?;
    let _reserved = r.u16()?;
    let _sfnt_size = r.u32()?;
    let compressed = r.u32()? as usize;
    r.take(4 + 5 * 4)?; // versions, metadata and private block
    let mut dir = Vec::with_capacity(usize::from(tables));
    for _ in 0..tables {
        let flags = r.u8()?;
        let tag = match flags & 0x3F {
            0x3F => {
                let t = r.take(4)?;
                [t[0], t[1], t[2], t[3]]
            }
            i => *KNOWN[usize::from(i)],
        };
        let version = flags >> 6;
        let orig = r.base128()?;
        // glyf and loca: version 0 is the transform, 3 none; the others: 0 none.
        let transformed = if &tag == b"glyf" || &tag == b"loca" { version == 0 } else { version != 0 };
        let stored = if transformed { r.base128()? } else { orig };
        dir.push(Entry { tag, orig, stored, transformed });
    }
    let packed = r.take(compressed)?;
    let mut stream = Vec::new();
    brotli_decompressor::Decompressor::new(packed, 4096)
        .read_to_end(&mut stream)
        .map_err(|_| Error("bad Brotli stream"))?;
    // Each table's bytes, in directory order.
    let mut at = 0usize;
    let mut raw: Vec<&[u8]> = Vec::with_capacity(dir.len());
    for e in &dir {
        let end = at.checked_add(e.stored as usize).filter(|&x| x <= stream.len()).ok_or(Error("short stream"))?;
        raw.push(&stream[at..end]);
        at = end;
    }
    let find = |tag: &[u8; 4]| dir.iter().position(|e| &e.tag == tag);
    let mut out: Vec<([u8; 4], Vec<u8>)> = Vec::with_capacity(dir.len());
    let mut glyf_loca = None;
    let mut x_mins: Vec<i16> = Vec::new();
    if let Some(g) = find(b"glyf").filter(|&g| dir[g].transformed) {
        let (glyf, loca, mins) = rebuild_glyf(raw[g])?;
        x_mins = mins;
        glyf_loca = Some((glyf, loca));
    }
    for (i, e) in dir.iter().enumerate() {
        let bytes = match &e.tag {
            b"glyf" if e.transformed => glyf_loca.as_ref().map(|g| g.0.clone()).ok_or(Error("glyf"))?,
            b"loca" if e.transformed => glyf_loca.as_ref().map(|g| g.1.clone()).ok_or(Error("loca"))?,
            b"hmtx" if e.transformed => {
                let hhea = find(b"hhea").map(|h| raw[h]).ok_or(Error("no hhea"))?;
                let maxp = find(b"maxp").map(|m| raw[m]).ok_or(Error("no maxp"))?;
                rebuild_hmtx(raw[i], hhea, maxp, &x_mins)?
            }
            _ if e.transformed => return Err(Error("unknown transform")),
            _ => raw[i].to_vec(),
        };
        if !e.transformed && bytes.len() != e.orig as usize {
            return Err(Error("table length"));
        }
        out.push((e.tag, bytes));
    }
    Ok(assemble(flavor, out))
}

/// The `glyf` and `loca` tables from the transformed `glyf` (section 5.1), and each glyph's xMin (for `hmtx`).
fn rebuild_glyf(data: &[u8]) -> Result<(Vec<u8>, Vec<u8>, Vec<i16>)> {
    let mut h = Bytes::new(data);
    let _reserved = h.u16()?;
    let options = h.u16()?;
    let glyphs = usize::from(h.u16()?);
    let index_format = h.u16()?;
    let mut sizes = [0usize; 7];
    for s in &mut sizes {
        *s = h.u32()? as usize;
    }
    let mut streams: Vec<Bytes> = Vec::with_capacity(7);
    for s in sizes {
        streams.push(Bytes::new(h.take(s)?));
    }
    let overlap = if options & 1 != 0 { Some(h.take(glyphs.div_ceil(8))?) } else { None };
    let [mut contours, mut points, mut flags, mut glyph_s, mut composite, mut bbox_s, mut instructions]: [Bytes; 7] =
        streams.try_into().map_err(|_| Error("streams"))?;
    let bitmap = bbox_s.take(4 * glyphs.div_ceil(32))?;
    let has_bbox = |g: usize| bitmap[g / 8] & (0x80 >> (g % 8)) != 0;
    let mut glyf = Vec::new();
    let mut offsets = Vec::with_capacity(glyphs + 1);
    let mut x_mins = vec![0i16; glyphs];
    for g in 0..glyphs {
        offsets.push(glyf.len());
        let n = contours.i16()?;
        if n == 0 {
            if has_bbox(g) {
                return Err(Error("an empty glyph with a box"));
            }
            continue;
        }
        let start = glyf.len();
        if n < 0 {
            // A composite: its components as they are, its box given.
            if !has_bbox(g) {
                return Err(Error("a composite without a box"));
            }
            let b = bbox_s.take(8)?;
            x_mins[g] = i16::from_be_bytes([b[0], b[1]]);
            glyf.extend_from_slice(&(-1i16).to_be_bytes());
            glyf.extend_from_slice(b);
            let mut with_instructions = false;
            loop {
                let f = composite.u16()?;
                let mut len = 4; // glyph index and two byte-sized arguments
                if f & 0x0001 != 0 {
                    len += 2;
                }
                if f & 0x0008 != 0 {
                    len += 2;
                } else if f & 0x0040 != 0 {
                    len += 4;
                } else if f & 0x0080 != 0 {
                    len += 8;
                }
                with_instructions |= f & 0x0100 != 0;
                glyf.extend_from_slice(&f.to_be_bytes());
                glyf.extend_from_slice(composite.take(len)?);
                if f & 0x0020 == 0 {
                    break;
                }
            }
            if with_instructions {
                let len = glyph_s.u255()?;
                glyf.extend_from_slice(&len.to_be_bytes());
                glyf.extend_from_slice(instructions.take(usize::from(len))?);
            }
        } else {
            let n = n as usize;
            let mut ends = Vec::with_capacity(n);
            let mut total = 0usize;
            for _ in 0..n {
                total += usize::from(points.u255()?);
                ends.push(total.checked_sub(1).ok_or(Error("a contour without points"))?);
            }
            let flag_bytes = flags.take(total)?;
            let (mut x, mut y) = (0i32, 0i32);
            let mut pts = Vec::with_capacity(total);
            for &fl in flag_bytes {
                let on = fl & 0x80 == 0;
                let f = u32::from(fl & 0x7F);
                let sign = |bit: u32, v: i32| if bit & 1 != 0 { v } else { -v };
                let (dx, dy) = if f < 10 {
                    let b0 = i32::from(glyph_s.u8()?);
                    (0, sign(f, (((f & 14) as i32) << 7) + b0))
                } else if f < 20 {
                    let b0 = i32::from(glyph_s.u8()?);
                    (sign(f, ((((f - 10) & 14) as i32) << 7) + b0), 0)
                } else if f < 84 {
                    let b0 = (f - 20) as i32;
                    let b1 = i32::from(glyph_s.u8()?);
                    (sign(f, 1 + (b0 & 0x30) + (b1 >> 4)), sign(f >> 1, 1 + ((b0 & 0x0C) << 2) + (b1 & 0x0F)))
                } else if f < 120 {
                    let b0 = (f - 84) as i32;
                    let (b1, b2) = (i32::from(glyph_s.u8()?), i32::from(glyph_s.u8()?));
                    (sign(f, 1 + ((b0 / 12) << 8) + b1), sign(f >> 1, 1 + (((b0 % 12) >> 2) << 8) + b2))
                } else if f < 124 {
                    let b = glyph_s.take(3)?;
                    let (b0, b1, b2) = (i32::from(b[0]), i32::from(b[1]), i32::from(b[2]));
                    (sign(f, (b0 << 4) + (b1 >> 4)), sign(f >> 1, ((b1 & 0x0F) << 8) + b2))
                } else {
                    let b = glyph_s.take(4)?;
                    let v = |i: usize| (i32::from(b[i]) << 8) + i32::from(b[i + 1]);
                    (sign(f, v(0)), sign(f >> 1, v(2)))
                };
                x += dx;
                y += dy;
                pts.push((x, y, on));
            }
            let len = glyph_s.u255()?;
            let code = instructions.take(usize::from(len))?;
            let bbox = if has_bbox(g) {
                let b = bbox_s.take(8)?;
                [0, 2, 4, 6].map(|i| i16::from_be_bytes([b[i], b[i + 1]]))
            } else {
                let xs = || pts.iter().map(|p| p.0);
                let ys = || pts.iter().map(|p| p.1);
                [
                    xs().min().unwrap_or(0),
                    ys().min().unwrap_or(0),
                    xs().max().unwrap_or(0),
                    ys().max().unwrap_or(0),
                ]
                .map(|v| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16)
            };
            x_mins[g] = bbox[0];
            glyf.extend_from_slice(&(n as i16).to_be_bytes());
            for v in bbox {
                glyf.extend_from_slice(&v.to_be_bytes());
            }
            for e in &ends {
                glyf.extend_from_slice(&(*e as u16).to_be_bytes());
            }
            glyf.extend_from_slice(&len.to_be_bytes());
            glyf.extend_from_slice(code);
            // Every point with full 16-bit deltas: plain to write, read alike by every reader.
            let overlaps = overlap.is_some_and(|o| o[g / 8] & (0x80 >> (g % 8)) != 0);
            for (k, p) in pts.iter().enumerate() {
                let mut f = u8::from(p.2);
                if k == 0 && overlaps {
                    f |= 0x40;
                }
                glyf.push(f);
            }
            for axis in [0usize, 1] {
                let mut last = 0i32;
                for p in &pts {
                    let v = if axis == 0 { p.0 } else { p.1 };
                    glyf.extend_from_slice(&((v - last) as i16).to_be_bytes());
                    last = v;
                }
            }
        }
        // Each glyph on a four-byte boundary (an even one is enough for the short loca).
        while (glyf.len() - start) % 4 != 0 {
            glyf.push(0);
        }
    }
    offsets.push(glyf.len());
    let mut loca = Vec::with_capacity(offsets.len() * 4);
    for o in offsets {
        if index_format == 0 {
            let half = u16::try_from(o / 2).map_err(|_| Error("glyf too large for a short loca"))?;
            loca.extend_from_slice(&half.to_be_bytes());
        } else {
            loca.extend_from_slice(&(o as u32).to_be_bytes());
        }
    }
    Ok((glyf, loca, x_mins))
}

/// The `hmtx` table from its transformed form (section 5.4): the side bearings left out are the glyphs' xMin.
fn rebuild_hmtx(data: &[u8], hhea: &[u8], maxp: &[u8], x_mins: &[i16]) -> Result<Vec<u8>> {
    let metrics = usize::from(Bytes { data: hhea, at: 34 }.u16()?);
    let glyphs = usize::from(Bytes { data: maxp, at: 4 }.u16()?);
    let mut r = Bytes::new(data);
    let flags = r.u8()?;
    let advances: Vec<u16> = (0..metrics).map(|_| r.u16()).collect::<Result<_>>()?;
    let xmin = |g: usize| x_mins.get(g).copied().unwrap_or(0);
    let lsb: Vec<i16> = if flags & 1 == 0 {
        (0..metrics).map(|_| r.i16()).collect::<Result<_>>()?
    } else {
        (0..metrics).map(xmin).collect()
    };
    let rest: Vec<i16> = if flags & 2 == 0 {
        (metrics..glyphs).map(|_| r.i16()).collect::<Result<_>>()?
    } else {
        (metrics..glyphs).map(xmin).collect()
    };
    let mut out = Vec::with_capacity(metrics * 4 + rest.len() * 2);
    for (a, l) in advances.iter().zip(&lsb) {
        out.extend_from_slice(&a.to_be_bytes());
        out.extend_from_slice(&l.to_be_bytes());
    }
    for l in rest {
        out.extend_from_slice(&l.to_be_bytes());
    }
    Ok(out)
}

/// The sfnt: its header, the table records by tag and the tables, each on a four-byte boundary.
fn assemble(flavor: u32, mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|t| t.0);
    let n = tables.len() as u16;
    let mut pow = 1u16;
    let mut log = 0u16;
    while pow * 2 <= n {
        pow *= 2;
        log += 1;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&flavor.to_be_bytes());
    for v in [n, pow * 16, log, n * 16 - pow * 16] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, bytes) in &tables {
        let mut sum = 0u32;
        for chunk in bytes.chunks(4) {
            let mut w = [0u8; 4];
            w[..chunk.len()].copy_from_slice(chunk);
            sum = sum.wrapping_add(u32::from_be_bytes(w));
        }
        out.extend_from_slice(tag);
        out.extend_from_slice(&sum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        offset += bytes.len().div_ceil(4) * 4;
    }
    for (_, bytes) in &tables {
        out.extend_from_slice(bytes);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_length_numbers_read_as_the_format_says() {
        assert_eq!(Bytes::new(&[0x3F]).base128(), Ok(63));
        assert_eq!(Bytes::new(&[0x81, 0x00]).base128(), Ok(128));
        assert!(Bytes::new(&[0x80, 0x01]).base128().is_err(), "no leading zero");
        assert_eq!(Bytes::new(&[200]).u255(), Ok(200));
        assert_eq!(Bytes::new(&[255, 3]).u255(), Ok(256));
        assert_eq!(Bytes::new(&[254, 4]).u255(), Ok(510));
        assert_eq!(Bytes::new(&[253, 0x12, 0x34]).u255(), Ok(0x1234));
    }

    #[test]
    fn what_is_not_a_woff2_file_is_refused() {
        assert!(decode(b"OTTO and more bytes than that").is_err());
        assert!(decode(b"").is_err());
    }
}

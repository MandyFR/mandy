//! Survey shader containers: bitcode, console additions and native code.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use leonida_game::sgd5;
use leonida_shader::gfx10::{self, Instruction};
use leonida_shader::{Container, DxilProgram, FourCC, HwStage, ShaderError, native_programs};

use crate::out::{say, say_err};

/// Files above this size are skipped (read whole into memory for now).
pub(crate) const MAX_FILE: u64 = 2 << 30;

/// A shader container in a file: as is, or packed in an SGD5 record.
pub(crate) enum Source<'a> {
    Raw { offset: usize, data: &'a [u8] },
    Packed(sgd5::Record<'a>),
}

impl Source<'_> {
    /// The container bytes; `None` if a packed record is corrupt.
    pub(crate) fn bytes(&self) -> Option<Cow<'_, [u8]>> {
        match self {
            Source::Raw { data, .. } => Some(Cow::Borrowed(data)),
            Source::Packed(r) => r.unpack().map(Cow::Owned),
        }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Source::Raw { offset, .. } => format!("@{offset:#x}"),
            Source::Packed(r) => format!("@{:#x} {}", r.offset, r.name.unwrap_or("?")),
        }
    }
}

/// A standalone shader file supplies its full byte range, like a runtime
/// shader descriptor. A packed record supplies its unpacked range. For a
/// container embedded in another file only its DXBC header gives the length.
pub(crate) fn sources<'a>(path: &Path, data: &'a [u8]) -> Vec<Source<'a>> {
    let shader_file = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            ["cdxil", "dxbc", "dxil", "cso"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        });
    let mut found = scan_sources(data);
    if let [
        Source::Raw {
            offset: 0,
            data: bytes,
        },
    ] = found.as_mut_slice()
        && (shader_file || data[bytes.len()..].iter().all(|&b| b == 0))
    {
        *bytes = data;
    }
    found
}

/// Scan only unclaimed bytes. A DXBC's table and parts own their contents, and
/// an SGD5 frame owns its compressed stream even if decompression later fails.
fn scan_sources(data: &[u8]) -> Vec<Source<'_>> {
    enum Header<'a> {
        Dxbc(Container<'a>),
        Sgd5(sgd5::Record<'a>),
    }
    let mut raw: Vec<(usize, &[u8])> = Vec::new();
    let mut packed = Vec::new();
    let has_packed = sgd5::is_sgd5(data);
    let dxbc_magic = memchr::memmem::Finder::new(b"DXBC");
    // Scan the gaps between the current container's validated ranges in file order.
    let mut occupied = Vec::<std::ops::Range<usize>>::new();
    let mut cursor = 0;
    while cursor < data.len() {
        let range = occupied.pop().unwrap_or(data.len()..data.len());
        let remaining = &data[cursor..];
        let gap = &remaining[..range.start.saturating_sub(cursor)];
        let dxbc_at = |at: usize| {
            // A later, independent header and offset table can disprove an earlier
            // part offset that points into this container, just as an SGD5 frame can.
            Container::parse(&remaining[at..])
                .ok()
                .filter(|c| c.header_len() <= gap.len() - at)
                .map(|c| (at, Header::Dxbc(c)))
        };
        let header = if has_packed {
            memchr::memchr2_iter(b'D', sgd5::MARKER[0], gap).find_map(|at| {
                if gap[at] == b'D' {
                    return dxbc_at(at);
                }
                let r = sgd5::record_at(remaining, at)?;
                let header = r.header_range();
                // The header must fit in the gap. Its stream can disprove a later part offset.
                (header.end <= gap.len()).then_some((header.start, Header::Sgd5(r)))
            })
        } else {
            dxbc_magic.find_iter(gap).find_map(dxbc_at)
        };
        let Some((at, header)) = header else {
            cursor = cursor.max(range.end);
            continue;
        };
        let offset = cursor + at;
        // A separate source in padding disproves the previous container's declared extent.
        if raw
            .last()
            .is_some_and(|(previous, bytes)| previous + bytes.len() > offset)
        {
            raw.pop();
        }
        occupied.clear();
        match header {
            Header::Dxbc(c) => {
                occupied.extend(
                    c.occupied_ranges()
                        .map(|r| offset + r.start..offset + r.end),
                );
                occupied.sort_unstable_by_key(|r| std::cmp::Reverse(r.start));
                cursor = offset;
                raw.push((offset, c.data));
            }
            Header::Sgd5(mut r) => {
                r.offset += cursor;
                cursor = r.packed_range().end;
                packed.push(Source::Packed(r));
            }
        }
    }
    // Existing callers process packed records before the independent raw containers.
    packed.extend(
        raw.into_iter()
            .map(|(offset, data)| Source::Raw { offset, data }),
    );
    packed
}

#[derive(Default)]
struct Totals {
    containers: usize,
    with_dxil_part: usize,
    with_bitcode: usize,
    standard_layout: usize,
    xdat: usize,
    xbop: usize,
    kinds: BTreeMap<String, usize>,
    with_native: usize,
    native_stages: BTreeMap<HwStage, usize>,
    native_errors: BTreeMap<String, usize>,
    decoded: usize,
    instructions: usize,
    unnamed: BTreeMap<String, usize>,
    decode_errors: BTreeMap<&'static str, usize>,
    files_with_shaders: usize,
}

pub fn run(paths: Vec<PathBuf>, verbose: bool, disasm: bool) -> Result<()> {
    let paths = crate::default_paths(paths)?;
    let mut t = Totals::default();
    for root in &paths {
        for entry in walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if entry.metadata().map(|m| m.len()).unwrap_or(0) > MAX_FILE {
                say_err!("skipping large file {}", path.display());
                continue;
            }
            let Ok(data) = std::fs::read(path) else {
                continue;
            };
            let mut found_here = 0;
            for source in sources(path, &data) {
                let Some(bytes) = source.bytes() else {
                    say_err!("corrupt record {}{}", path.display(), source.label());
                    continue;
                };
                let Ok(container) = Container::parse(&bytes) else {
                    continue;
                };
                found_here += 1;
                t.containers += 1;
                let dxil = container
                    .part(FourCC::DXIL)
                    .or(container.part(FourCC::ACCC));
                t.with_dxil_part += usize::from(dxil.is_some());
                let program = dxil.and_then(|p| DxilProgram::parse(p.data).ok());
                let mut listing = Vec::new();
                // Independent of the bitcode: titles may strip it.
                let native = match dxil.map(|p| native_programs(p.data)) {
                    Some(Ok(programs)) if !programs.is_empty() => {
                        t.with_native += 1;
                        let mut list = Vec::new();
                        for n in &programs {
                            *t.native_stages.entry(n.stage).or_default() += 1;
                            list.push(format!("{:?} {} B", n.stage, n.code.len()));
                            if disasm {
                                listing.push(format!("    {:?} stage I/O: {:?}", n.stage, n.io));
                                listing.extend(n.layout.iter().map(|p| format!("    {p:?}")));
                                listing.extend(n.used.iter().map(|u| format!("    {u:?}")));
                            }
                            match gfx10::decode(&n.code) {
                                Ok(insts) => {
                                    t.decoded += 1;
                                    t.instructions += insts.len();
                                    for i in insts.iter().filter(|i| i.name().is_none()) {
                                        let key = format!("{:?} {:#x}", i.encoding, i.opcode);
                                        *t.unnamed.entry(key).or_default() += 1;
                                    }
                                    if disasm {
                                        listing.extend(
                                            insts.iter().map(|i| format_instruction(i, n.wave64)),
                                        );
                                    }
                                }
                                Err(e) => {
                                    let reason = match e {
                                        ShaderError::Isa { reason, .. } => reason,
                                        _ => "other",
                                    };
                                    *t.decode_errors.entry(reason).or_default() += 1;
                                    list.push(format!("({e})"));
                                }
                            }
                        }
                        format!(", native {}", list.join(" "))
                    }
                    Some(Err(e)) => {
                        *t.native_errors.entry(e.to_string()).or_default() += 1;
                        format!(", native: {e}")
                    }
                    _ => String::new(),
                };
                let line = match &program {
                    Some(p) => {
                        t.with_bitcode += 1;
                        let x = p.xbox_extras();
                        t.standard_layout += usize::from(p.is_standard_layout());
                        t.xdat += usize::from(x.xdat);
                        t.xbop += usize::from(x.xbop);
                        *t.kinds.entry(format!("{:?}", p.kind)).or_default() += 1;
                        format!(
                            "{:?} sm{}.{} bitcode {} B, xdat {}, xbop {}",
                            p.kind,
                            p.shader_model.0,
                            p.shader_model.1,
                            p.bitcode.len(),
                            x.xdat,
                            x.xbop
                        )
                    }
                    None => "no parsable DXIL program".to_owned(),
                } + &native;
                if verbose {
                    // As a run's log and a replay name it (`hash=`).
                    let hash = blake3::hash(&bytes).to_hex();
                    say!(
                        "{}{} #{}: {line}",
                        path.display(),
                        source.label(),
                        &hash[..16]
                    );
                    for l in &listing {
                        say!("{l}");
                    }
                }
            }
            t.files_with_shaders += usize::from(found_here > 0);
        }
    }
    say!(
        "containers found       {} (in {} files)",
        t.containers,
        t.files_with_shaders
    );
    say!("  with DXIL part       {}", t.with_dxil_part);
    say!("  with LLVM bitcode    {}", t.with_bitcode);
    say!("  PC-standard layout   {}", t.standard_layout);
    say!("  XDAT prefix          {}", t.xdat);
    say!("  xbop trailer         {}", t.xbop);
    for (k, n) in &t.kinds {
        say!("  {k:<20} {n}");
    }
    say!("  with native code     {}", t.with_native);
    for (stage, n) in &t.native_stages {
        say!("    {:<18} {n}", format!("{stage:?}"));
    }
    for (e, n) in &t.native_errors {
        say!("  native unreadable    {n}: {e}");
    }
    if t.with_native > 0 {
        say!(
            "  decoded programs     {} ({} instructions)",
            t.decoded,
            t.instructions
        );
        for (e, n) in &t.decode_errors {
            say!("  decode failed        {n}: {e}");
        }
        let mut unnamed: Vec<_> = t.unnamed.iter().collect();
        unnamed.sort_by_key(|&(_, n)| std::cmp::Reverse(*n));
        for (op, n) in unnamed.iter().take(10) {
            say!("  opcode not in table  {op} x{n}");
        }
    }
    if t.containers == 0 {
        say!("(none found: shaders may sit in compressed or encrypted archives)");
    }
    Ok(())
}

fn format_instruction(i: &Instruction, wave64: bool) -> String {
    let words: Vec<_> = i.words.iter().map(|w| format!("{w:08X}")).collect();
    let text = match i.name() {
        Some(_) => i.text(wave64),
        None => format!("<{:?} {:#x}>", i.encoding, i.opcode),
    };
    format!("    {:06x}: {:<44} {text}", i.offset, words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One complete SGD5 record with a single DEFLATE stored block.
    fn record(payload: &[u8]) -> Vec<u8> {
        let len = u16::try_from(payload.len()).unwrap();
        let n = 12 + 5 + u32::from(len);
        let mut framed = vec![0, 0x3c];
        for word in [n, 0x000d_dce7, n, u32::from(len)] {
            framed.extend(word.to_le_bytes());
        }
        framed.push(1);
        framed.extend(len.to_le_bytes());
        framed.extend((!len).to_le_bytes());
        framed.extend(payload);
        framed
    }

    fn offsets(file: &[u8]) -> (Vec<usize>, Vec<usize>) {
        let mut raw = Vec::new();
        let mut packed = Vec::new();
        for source in sources(Path::new("archive.bin"), file) {
            match source {
                Source::Raw { offset, .. } => raw.push(offset),
                Source::Packed(r) => packed.push(r.offset),
            }
        }
        (raw, packed)
    }

    #[test]
    fn packed_payloads_can_contain_raw_and_packed_signatures() {
        let raw = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"fixture")]);
        let inner = record(&raw);
        let outer = record(&inner);
        let before = 4 + raw.len();
        let next = before + outer.len();
        let after = next + inner.len();
        let file = [b"SGD5", raw.as_slice(), &outer, &inner, &raw, &raw].concat();
        assert_eq!(
            offsets(&file),
            (
                vec![4, after, after + raw.len()],
                vec![before + 6, next + 6]
            )
        );
    }

    #[test]
    fn a_record_marker_in_a_dxbc_part_cannot_claim_the_next_shader() {
        let raw = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"fixture")]);
        let packed = record(&raw);
        let lookalike = |size| {
            [size, 0x000d_dce7, size, 4, u32::MAX]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>()
        };
        // A short claim, a claim reaching the next record, and an actual stored block inside PRIV.
        for private in [
            lookalike(16),
            lookalike(16 + packed.len() as u32),
            packed.clone(),
        ] {
            let mut with_private = leonida_shader::dxbc::build(&[
                (FourCC::ACCC, b"fixture"),
                (FourCC(*b"PRIV"), &private),
            ]);
            with_private[32..40].rotate_left(4); // same parts, table in reverse file order
            let middle = 4 + packed.len();
            let next = middle + with_private.len();
            let file = [b"SGD5", packed.as_slice(), &with_private, &packed, &raw].concat();
            assert_eq!(
                offsets(&file),
                (vec![middle, next + packed.len()], vec![4 + 6, next + 6])
            );
        }
    }

    #[test]
    fn an_overlong_dxbc_size_does_not_cover_an_independent_neighbor() {
        let header = leonida_shader::dxbc::build(&[(FourCC(*b"PRIV"), b"SGD5")]);
        let raw = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"neighbor")]);
        let start = header.len();
        for (neighbor, expected) in [
            (record(&raw), (vec![], vec![start + 6])),
            (raw, (vec![start], vec![])),
        ] {
            let mut file = [&header[..], &neighbor].concat();
            let size = file.len() as u32;
            file[24..28].copy_from_slice(&size.to_le_bytes());
            assert_eq!(offsets(&file), expected);
        }
    }

    #[test]
    fn a_frame_in_a_gap_owns_its_whole_stored_block() {
        let raw = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"fixture")]);
        let frame = record(&raw);
        let part = Container::parse(&raw).unwrap().parts[0].offset;
        // The earlier DXBC table points into the stored block, past the real record header.
        let mut overlap = raw[..part].to_vec();
        let frame_start = overlap.len();
        overlap.extend_from_slice(&frame);
        let size = overlap.len() as u32;
        let part_in_frame = (overlap.len() - raw.len() + part) as u32;
        overlap[24..28].copy_from_slice(&size.to_le_bytes());
        overlap[32..36].copy_from_slice(&part_in_frame.to_le_bytes());
        assert!(Container::parse(&overlap).is_ok());
        let file = [b"SGD5", overlap.as_slice(), &raw].concat();
        assert_eq!(
            offsets(&file),
            (vec![4 + overlap.len()], vec![4 + frame_start + 6])
        );
    }

    #[test]
    fn overlapping_headers_cannot_borrow_bytes_from_a_packed_payload() {
        let raw = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"fixture")]);
        let next = record(b"next record");
        let outer = record(&next[..6]); // the apparent next record's leading length is inside
        let mut overlaps = raw.clone();
        let size = (overlaps.len() + outer.len()) as u32;
        overlaps[24..28].copy_from_slice(&size.to_le_bytes());
        let file = [
            b"SGD5",
            overlaps.as_slice(),
            &outer,
            &next[6..],
            &next,
            &raw,
        ]
        .concat();
        let real_end = file.len() - raw.len();
        assert_eq!(
            offsets(&file),
            (
                vec![real_end],
                vec![4 + raw.len() + 6, real_end - next.len() + 6]
            )
        );
    }

    #[test]
    fn bad_record_headers_leave_later_shaders_discoverable() {
        let raw = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"fixture")]);
        let good = record(b"next record");
        let mut bad = good.clone();
        for (first, second, unpacked) in [
            (20, 19, 1),
            (11, 11, 1),
            (u32::MAX, u32::MAX, 1),
            (20, 20, u32::MAX),
        ] {
            bad[2..6].copy_from_slice(&first.to_le_bytes());
            bad[10..14].copy_from_slice(&second.to_le_bytes());
            bad[14..18].copy_from_slice(&unpacked.to_le_bytes());
            let file = [b"SGD5", bad.as_slice(), &raw, &good, &bad[..13]].concat();
            assert_eq!(
                offsets(&file),
                (vec![4 + bad.len()], vec![4 + bad.len() + raw.len() + 6])
            );
        }
    }

    #[test]
    fn corrupt_deflate_is_reported_once_and_scanning_continues() {
        let raw = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"fixture")]);
        let mut corrupt = record(&raw);
        corrupt[18] = 0xff; // reserved DEFLATE block type, valid framing
        let file = [b"SGD5", corrupt.as_slice(), &raw].concat();
        let found = sources(Path::new("archive.bin"), &file);
        assert!(matches!(&found[0], Source::Packed(r) if r.unpack().is_none()));
        assert_eq!(offsets(&file), (vec![4 + corrupt.len()], vec![10]));
    }

    #[test]
    fn raw_archives_do_not_discover_shader_signatures_inside_parts() {
        let nested = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"inside")]);
        let first = leonida_shader::dxbc::build(&[(FourCC(*b"PRIV"), &nested)]);
        let second = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"neighbor")]);
        for suffix in [&b""[..], b"SGD5"] {
            let file = [&first[..], &second, suffix].concat();
            for name in ["archive.bin", "shader.dxbc"] {
                let parsed = sources(Path::new(name), &file);
                let bytes: Vec<_> = parsed.iter().map(|s| s.bytes().unwrap()).collect();
                assert_eq!(
                    bytes,
                    [&first[..], &second[..]],
                    "{name}, suffix {suffix:?}"
                );
            }
        }
    }

    #[test]
    fn raw_padding_cannot_hide_an_independent_shader() {
        let first = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"first")]);
        let second = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"neighbor")]);
        for suffix in [&b""[..], b"SGD5"] {
            let mut file = [&first[..], &second, suffix].concat();
            let extent = (first.len() + second.len()) as u32;
            file[24..28].copy_from_slice(&extent.to_le_bytes());
            for name in ["archive.bin", "shader.dxbc"] {
                let parsed = sources(Path::new(name), &file);
                assert!(
                    matches!(parsed.as_slice(), [Source::Raw { offset, data }]
                    if *offset == first.len() && *data == second),
                    "{name}, suffix {suffix:?}"
                );
            }
        }
    }

    #[test]
    fn raw_shader_ranges_follow_the_input_boundary() {
        let dxbc = leonida_shader::dxbc::build(&[(FourCC::ACCC, b"fixture")]);
        let mut file = dxbc.clone();
        file.extend([0; 16]);
        let check = |path: &str, file: &[u8], expected: &[u8]| {
            let found = sources(Path::new(path), file);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].bytes().unwrap().as_ref(), expected, "{path}");
        };
        check("no-extension", &file, &file);
        file[dxbc.len()] = 0xa5;
        check("shader.CDXIL", &file, &file);
        check("containing-file.bin", &file, &dxbc);
        file.insert(0, 0);
        check("containing-file.bin", &file, &dxbc);
    }
}

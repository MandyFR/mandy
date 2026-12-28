//! Survey shader containers: bitcode, console additions and native code.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use leonida_game::sgd5;
use leonida_shader::gfx10::{self, Instruction};
use leonida_shader::{Container, DxilProgram, FourCC, HwStage, ShaderError, native_programs};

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

    /// How long its translation takes beside the others', known before it is unpacked: the square of its length in the
    /// file. Over the 25,694 shaders of a recorded start (173 s) the seconds gone were never more than 9 %
    /// of them from this sum's share; how many were done said 84 % after a third of the time, for the small ones come
    /// first, and their lengths 73 %.
    pub(crate) fn weight(&self) -> u64 {
        let len = match self {
            Source::Raw { data, .. } => data.len(),
            Source::Packed(r) => r.packed_len(),
        } as u64;
        len * len
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Source::Raw { offset, .. } => format!("@{offset:#x}"),
            Source::Packed(r) => format!("@{:#x} {}", r.offset, r.name.unwrap_or("?")),
        }
    }
}

/// The packed records of SGD5 data, and every container stored as is (the
/// executable keeps some records uncompressed), found by its magic.
pub(crate) fn sources(data: &[u8]) -> Vec<Source<'_>> {
    let mut out: Vec<Source<'_>> = Vec::new();
    if sgd5::is_sgd5(data) {
        out.extend(sgd5::records(data).map(Source::Packed));
    }
    // Exactly the bytes the parser checked: what follows a container is not
    // part of it (nor of its hash).
    let raw = memchr::memmem::find_iter(data, b"DXBC").filter_map(|offset| {
        let size = Container::parse(&data[offset..]).ok()?.size;
        Some(Source::Raw {
            offset,
            data: &data[offset..offset + size],
        })
    });
    out.extend(raw);
    out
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
                eprintln!("skipping large file {}", path.display());
                continue;
            }
            let Ok(data) = std::fs::read(path) else {
                continue;
            };
            let mut found_here = 0;
            for source in sources(&data) {
                let Some(bytes) = source.bytes() else {
                    eprintln!("corrupt record {}{}", path.display(), source.label());
                    continue;
                };
                let Ok(container) = Container::parse(&bytes) else {
                    continue;
                };
                found_here += 1;
                t.containers += 1;
                let dxil = container.part(FourCC::DXIL);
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
                            match gfx10::decode(&n.code) {
                                Ok(insts) => {
                                    t.decoded += 1;
                                    t.instructions += insts.len();
                                    for i in insts.iter().filter(|i| i.name().is_none()) {
                                        let key = format!("{:?} {:#x}", i.encoding, i.opcode);
                                        *t.unnamed.entry(key).or_default() += 1;
                                    }
                                    if disasm {
                                        // What a rule that replaces code is keyed by.
                                        listing.push(format!(
                                            "    code {} B, FNV-1a {:#018x}",
                                            n.code.len(),
                                            leonida_shader::emit::code_key(&n.code)
                                        ));
                                        listing
                                            .extend(n.layout.iter().map(|p| format!("    {p:?}")));
                                        listing.extend(n.used.iter().map(|u| format!("    {u:?}")));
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
                    println!("{}{}: {line}", path.display(), source.label());
                    for l in &listing {
                        println!("{l}");
                    }
                }
            }
            t.files_with_shaders += usize::from(found_here > 0);
        }
    }
    println!(
        "containers found       {} (in {} files)",
        t.containers, t.files_with_shaders
    );
    println!("  with DXIL part       {}", t.with_dxil_part);
    println!("  with LLVM bitcode    {}", t.with_bitcode);
    println!("  PC-standard layout   {}", t.standard_layout);
    println!("  XDAT prefix          {}", t.xdat);
    println!("  xbop trailer         {}", t.xbop);
    for (k, n) in &t.kinds {
        println!("  {k:<20} {n}");
    }
    println!("  with native code     {}", t.with_native);
    for (stage, n) in &t.native_stages {
        println!("    {:<18} {n}", format!("{stage:?}"));
    }
    for (e, n) in &t.native_errors {
        println!("  native unreadable    {n}: {e}");
    }
    if t.with_native > 0 {
        println!(
            "  decoded programs     {} ({} instructions)",
            t.decoded, t.instructions
        );
        for (e, n) in &t.decode_errors {
            println!("  decode failed        {n}: {e}");
        }
        let mut unnamed: Vec<_> = t.unnamed.iter().collect();
        unnamed.sort_by_key(|&(_, n)| std::cmp::Reverse(*n));
        for (op, n) in unnamed.iter().take(10) {
            println!("  opcode not in table  {op} x{n}");
        }
    }
    if t.containers == 0 {
        println!("(none found: shaders may sit in compressed or encrypted archives)");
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

    /// A shader weighs the square of its length in the file, packed or not, without being unpacked.
    #[test]
    fn a_shaders_weight_is_the_square_of_its_length_in_the_file() {
        assert_eq!(Source::Raw { offset: 0, data: &[7; 300] }.weight(), 90_000);
        // A record: its length, the marker, the length again, what it unpacks to, 50 bytes packed.
        let mut file = vec![0u8; 8];
        for word in [62u32, 0x000D_DCE7, 62, 4000] {
            file.extend(word.to_le_bytes());
        }
        file.extend([1u8; 50]);
        let records: Vec<_> = sgd5::records(&file).map(Source::Packed).collect();
        assert_eq!(records.iter().map(Source::weight).collect::<Vec<_>>(), [2_500]);
        assert!(records[0].bytes().is_none(), "nothing that unpacks");
    }
    use leonida_gpu::shader_replace::Left;
    use leonida_shader::emit::{self, postfx::Strips};

    /// How many of the game's own programs the `depth_of_field` and `heat_haze` options change, and that each
    /// still translates, to something else: `LEONIDA_GAME_DIR`'s `shaders.rpf`, read where it is.
    /// `cargo test -p leonida -- --ignored --nocapture the_screen_effects`.
    #[test]
    #[ignore = "reads the player's own copy of the game (LEONIDA_GAME_DIR)"]
    fn the_screen_effects_are_a_few_programs_of_the_game() {
        let Some(dir) = std::env::var_os("LEONIDA_GAME_DIR") else {
            println!("SKIP: LEONIDA_GAME_DIR is not set");
            return;
        };
        let data = std::fs::read(PathBuf::from(dir).join("shaders.rpf")).expect("shaders.rpf");
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let mut seen = std::collections::HashSet::new();
        for (what, asked) in [
            ("depth of field", Strips { dof: true, ..Strips::default() }),
            ("heat haze", Strips { heat_haze: true, ..Strips::default() }),
        ] {
            seen.clear();
            let mut found = 0;
            for source in sources(&data) {
                let Some(bytes) = source.bytes() else { continue };
                if !emit::postfx::strips_for(&bytes, asked).any() || !seen.insert(blake3::hash(&bytes)) {
                    continue;
                }
                let kept = emit::translate(&bytes).expect("translates");
                emit::postfx::leave_out(asked);
                let left_out = emit::translate(&bytes);
                emit::postfx::leave_out(Strips::default());
                found += 1;
                let hash = &blake3::hash(&bytes).to_hex()[..16];
                // One that has a hand-written program in its place runs as its translation then.
                let replaced = std::fs::read_dir(&folder)
                    .expect("shaders/replace")
                    .flatten()
                    .any(|file| file.file_name().to_string_lossy().starts_with(hash));
                println!("  {what} #{hash} {}{}", source.label(), if replaced { " (replaced)" } else { "" });
                assert!(left_out.expect("translates without it").dxil != kept.dxil);
                let left = Left { strips: asked, vignette: false };
                let left = leonida_gpu::shader_replace::left_to_translation_named(hash, left);
                assert_eq!(left, replaced, "{hash}: `shader_replace`'s two programs");
            }
            println!("{what}: {found} programs");
            assert!((1..100).contains(&found), "{what}: {found}");
        }
    }

    /// The game's own programs the `no_vignette` option changes: each still translates, to other code, and one with a
    /// hand-written program in its place gives way to that translation (else the option does nothing on screen).
    /// `cargo test -p leonida -- --ignored --nocapture the_permanent_vignette`.
    #[test]
    #[ignore = "reads the player's own copy of the game (LEONIDA_GAME_DIR)"]
    fn the_permanent_vignette_is_in_the_final_programs_of_the_game() {
        let Some(dir) = std::env::var_os("LEONIDA_GAME_DIR") else {
            println!("SKIP: LEONIDA_GAME_DIR is not set");
            return;
        };
        let data = std::fs::read(PathBuf::from(dir).join("shaders.rpf")).expect("shaders.rpf");
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
        let mut seen = std::collections::HashSet::new();
        let (mut found, mut set_aside) = (0, 0);
        for source in sources(&data) {
            let Some(bytes) = source.bytes() else { continue };
            if !seen.insert(blake3::hash(&bytes)) {
                continue;
            }
            emit::vignette::leave_out(true);
            let without = emit::vignette::changes(&bytes).then(|| emit::translate(&bytes));
            emit::vignette::leave_out(false);
            let Some(without) = without else { continue };
            let kept = emit::translate(&bytes).expect("translates");
            assert!(without.expect("translates without it").dxil != kept.dxil);
            found += 1;
            let hash = &blake3::hash(&bytes).to_hex()[..16];
            let replaced = folder.join(format!("{hash}.pixel.hlsl")).is_file();
            set_aside += usize::from(replaced);
            println!("  #{hash} {}{}", source.label(), if replaced { " (replaced)" } else { "" });
            let left = Left { strips: Strips::default(), vignette: true };
            assert_eq!(leonida_gpu::shader_replace::left_to_translation_named(hash, left), replaced, "{hash}");
            // What `leonida-gpu` `pipeline/vignette.rs` asks before it reads a program's code.
            assert!(bytes.len() <= 16_384 && memchr::memmem::find(&bytes, b"Composite").is_some(), "{hash}");
        }
        println!("{} programs, {found} with the vignette, {set_aside} of them replaced", seen.len());
        assert_eq!((found, set_aside), (13, 2));
    }
}

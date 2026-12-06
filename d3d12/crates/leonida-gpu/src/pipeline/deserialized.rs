//! Device method 0x218: a compute pipeline the title loads precompiled.
//!
//! `LEONIDA_DESERIALIZED_PIPELINES` (off by default; unset, `0` or anything else keeps both methods failing as
//! before): `1` and `2` build the compute pipelines of 0x218 only; `3` builds both 0x218 and the graphics
//! pipelines of method 0x1c8 (see [`super::deserialized_graphics`]). The graphics method still differs from the
//! normal path in five states (alpha-to-coverage, strip cut, the MSAA rasterizer fields, the sense of `FACE`, the
//! order of the input elements), listed in `switches.md`: they are why `3` stays off.
//!
//! Clean-room: written from a behaviour note, the kit was not read by the
//! author of this code.
//!
//! The title passes `(this, description, interface id, out)`. The description
//! is nine 64-bit words: the root signature, then pointer and size of four
//! pieces: the command-processor packet (the compute registers), the
//! pipeline metadata, the GPU code and the shader metadata. They are the four
//! entries (kinds 0, 1, 6 and 7) of the `FSPX` format that
//! [`leonida_shader::native_programs`] already reads, so the pieces are copied
//! into a container made the same way for the same input (an `ACCC` part
//! holding an `FSPX`), and that container takes the path of `create_compute`:
//! shared by content. The shader is translated at the creation (on the title's thread; the result is kept,
//! so the first dispatch finds it made): one that does not translate is answered `E_NOTIMPL` with `out`
//! null, as with the switch off, and the title keeps its fallback for it.
//!
//! Off by default: the method then fails exactly as it did (`out` null,
//! `E_NOTIMPL`), because the title goes without these pipelines, and answering
//! success with a pipeline we cannot build would take that fallback away.
//!
//! shortcut: the pipeline metadata is copied but not read, and the root
//! signature word is ignored as in `create_compute`. The graphics method 0x1c8
//! is in [`super::deserialized_graphics`].

use std::sync::atomic::{AtomicU64, Ordering};

use leonida_shader::dxbc::{self, FourCC};

use crate::object::{E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, HRESULT, Iid, S_OK, This};

/// Words of the description, 8 bytes each.
const WORDS: usize = 9;
/// The packet's size: the compute registers (`FSPX` kind 0).
const PACKET_SIZE: usize = 0x1c;
/// The largest code accepted.
const MAX_CODE: usize = 1 << 20;
/// The largest metadata of the pipeline or of the shader accepted.
const MAX_META: usize = 64 << 10;
/// The shader metadata's header, of which the code's dword count is the word at 8.
const SHADER_META_MIN: usize = 0x18;
/// `FSPX` header, entry size and the kinds written, in this order.
const FSPX_HEADER: usize = 0x10;
const FSPX_ENTRY: usize = 16;
const KINDS: [u32; 4] = [0, 1, 6, 7];

/// Why a description was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// The description, the packet, the code or the shader metadata is null.
    NullPointer,
    /// A size the pieces cannot have.
    SizeOutOfBounds,
    /// A piece of title memory could not be read.
    Unreadable,
    /// The code's size is not the dword count of the shader metadata times 4.
    Inconsistent,
}

const REFUSALS: [(Refusal, &str); 4] = [
    (Refusal::NullPointer, "null pointer"),
    (Refusal::SizeOutOfBounds, "size out of bounds"),
    (Refusal::Unreadable, "unreadable"),
    (Refusal::Inconsistent, "code size disagrees"),
];

/// Counters for the journal.
static CALLS: AtomicU64 = AtomicU64::new(0);
static MADE: AtomicU64 = AtomicU64::new(0);
static REFUSED: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
static UNKNOWN_INTERFACE: AtomicU64 = AtomicU64::new(0);
/// Descriptions whose shader does not translate, answered `E_NOTIMPL`.
static UNTRANSLATED: AtomicU64 = AtomicU64::new(0);
static DISTINCT: AtomicU64 = AtomicU64::new(0);

/// Whether `LEONIDA_DESERIALIZED_PIPELINES` turns the method on: `1` (compute),
/// `2` (the same for compute; no graphics measurement was written) or `3` (compute and graphics,
/// [`graphics_enabled`]). Unset, `0` or anything else is off.
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = enabled_for(std::env::var_os("LEONIDA_DESERIALIZED_PIPELINES").as_deref());
        tracing::info!(
            on,
            "deserialized pipelines {}: device method 0x218 (compute)",
            if on { "on" } else { "off" }
        );
        on
    })
}

fn enabled_for(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1" || v == "2" || v == "3")
}

/// Whether the graphics method 0x1c8 is on: `LEONIDA_DESERIALIZED_PIPELINES=3` only.
pub(crate) fn graphics_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = graphics_enabled_for(std::env::var_os("LEONIDA_DESERIALIZED_PIPELINES").as_deref());
        tracing::info!(
            on,
            "deserialized pipelines {}: device method 0x1c8 (graphics)",
            if on { "on" } else { "off" }
        );
        // The index of known-shaders.bin is read from now on, not at the first call.
        #[cfg(windows)]
        if on {
            super::deserialized_graphics::start_file_index();
        }
        on
    })
}

fn graphics_enabled_for(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "3")
}

/// Reads `len` bytes of title memory at `at`; `None` if a page is not readable.
pub(super) fn read_title(at: usize, len: usize) -> Option<Vec<u8>> {
    if at == 0 {
        return None;
    }
    let mut bytes = vec![0u8; len];
    #[cfg(windows)]
    let read = crate::host::read_into(at as *const u8, &mut bytes);
    // Tests on other platforms read their own memory.
    #[cfg(all(not(windows), test))]
    let read = {
        // SAFETY: the test passes a mapped buffer of `len` bytes.
        unsafe { std::ptr::copy_nonoverlapping(at as *const u8, bytes.as_mut_ptr(), len) };
        true
    };
    #[cfg(all(not(windows), not(test)))]
    let read = false;
    read.then_some(bytes)
}

/// The container for the pieces (a part `ACCC` holding an `FSPX`), the same
/// bytes for the same pieces.
fn container(packet: &[u8], pipeline: &[u8], code: &[u8], shader: &[u8]) -> Vec<u8> {
    let pieces = [packet, pipeline, code, shader];
    let mut offset = FSPX_HEADER + FSPX_ENTRY * pieces.len();
    let total = offset + pieces.iter().map(|p| p.len()).sum::<usize>();
    let mut fspx = Vec::with_capacity(total);
    fspx.extend_from_slice(b"FSPX");
    fspx.extend_from_slice(&1u32.to_le_bytes());
    fspx.extend_from_slice(&(pieces.len() as u32).to_le_bytes());
    fspx.extend_from_slice(&(total as u32).to_le_bytes());
    for (kind, piece) in KINDS.iter().zip(pieces) {
        fspx.extend_from_slice(&kind.to_le_bytes());
        fspx.extend_from_slice(&(offset as u32).to_le_bytes());
        fspx.extend_from_slice(&(piece.len() as u32).to_le_bytes());
        fspx.extend_from_slice(&0u32.to_le_bytes());
        offset += piece.len();
    }
    for piece in pieces {
        fspx.extend_from_slice(piece);
    }
    dxbc::build(&[(FourCC::ACCC, &fspx)])
}

/// The container of the description at `desc` (an address in title memory).
fn read_description(desc: usize) -> Result<Vec<u8>, Refusal> {
    let words = read_title(desc, 8 * WORDS).ok_or(if desc == 0 {
        Refusal::NullPointer
    } else {
        Refusal::Unreadable
    })?;
    let word = |i: usize| -> u64 {
        u64::from_le_bytes(words[8 * i..8 * i + 8].try_into().expect("8 bytes"))
    };
    // (pointer, size) of the packet, the pipeline metadata, the code, the shader metadata.
    let piece = |i: usize| (word(1 + 2 * i) as usize, word(2 + 2 * i));
    let sizes_ok = |size: u64, max: usize| usize::try_from(size).ok().filter(|&s| s <= max);
    let (packet_at, packet_size) = piece(0);
    let (pipeline_at, pipeline_size) = piece(1);
    let (code_at, code_size) = piece(2);
    let (shader_at, shader_size) = piece(3);
    // Nulls first, then sizes, then reads, so that a refusal's cause is stable.
    if packet_at == 0 || code_at == 0 || shader_at == 0 || code_size == 0 {
        return Err(Refusal::NullPointer);
    }
    if pipeline_at == 0 && pipeline_size != 0 {
        return Err(Refusal::NullPointer);
    }
    if packet_size != PACKET_SIZE as u64 {
        return Err(Refusal::SizeOutOfBounds);
    }
    let code_size = sizes_ok(code_size, MAX_CODE).ok_or(Refusal::SizeOutOfBounds)?;
    let pipeline_size = sizes_ok(pipeline_size, MAX_META).ok_or(Refusal::SizeOutOfBounds)?;
    let shader_size = sizes_ok(shader_size, MAX_META)
        .filter(|&s| s >= SHADER_META_MIN)
        .ok_or(Refusal::SizeOutOfBounds)?;
    let packet = read_title(packet_at, PACKET_SIZE).ok_or(Refusal::Unreadable)?;
    let pipeline = if pipeline_size == 0 {
        Vec::new()
    } else {
        read_title(pipeline_at, pipeline_size).ok_or(Refusal::Unreadable)?
    };
    let code = read_title(code_at, code_size).ok_or(Refusal::Unreadable)?;
    let shader = read_title(shader_at, shader_size).ok_or(Refusal::Unreadable)?;
    // The shader metadata names the code's size in dwords (`FSPX` kind 7, +8).
    let dwords = u32::from_le_bytes(shader[8..12].try_into().expect("4 bytes"));
    if dwords as usize * 4 != code.len() {
        return Err(Refusal::Inconsistent);
    }
    Ok(container(&packet, &pipeline, &code, &shader))
}

/// Device method 0x218, `(this, description, interface id, out)`.
pub(crate) extern "system" fn deserialize_compute(
    this: This,
    desc: *const u8,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    if !enabled() {
        return crate::device::unknown_pipeline::<0x218>(this, desc, iid, out);
    }
    make(desc as usize, iid, out)
}

/// The method with the switch taken as on.
fn make(desc: usize, iid: *const Iid, out: *mut This) -> HRESULT {
    make_with(desc, iid, out, &super::translate_all)
}

/// [`make`] with the check that the shaders translate given (a test's stand-in for the translator).
fn make_with(
    desc: usize,
    iid: *const Iid,
    out: *mut This,
    translates: &dyn Fn(&[std::sync::Arc<super::Shader>]) -> bool,
) -> HRESULT {
    if !out.is_null() {
        // SAFETY: the title's out pointer (a local of its own).
        unsafe { *out = std::ptr::null() };
    }
    let calls = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    let hr = match read_description(desc) {
        Ok(bytes) => {
            let key = *blake3::hash(&bytes).as_bytes();
            let new = {
                static SEEN: std::sync::Mutex<Option<std::collections::HashSet<[u8; 32]>>> =
                    std::sync::Mutex::new(None);
                SEEN.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert_with(Default::default)
                    .insert(key)
            };
            if new {
                DISTINCT.fetch_add(1, Ordering::Relaxed);
            }
            let shaders = vec![super::shader("compute", &bytes)];
            // A shader that does not translate: the old answer (`E_NOTIMPL`, `out` null), so that the
            // title keeps its fallback. Success here would take it away and its draws would be lost.
            if super::translates_guarded(translates, &shaders) {
                let hr = super::hand_out(
                    shaders,
                    #[cfg(windows)]
                    None,
                    iid,
                    out,
                );
                if hr == E_NOINTERFACE {
                    UNKNOWN_INTERFACE.fetch_add(1, Ordering::Relaxed);
                } else if hr == S_OK {
                    MADE.fetch_add(1, Ordering::Relaxed);
                }
                hr
            } else {
                UNTRANSLATED.fetch_add(1, Ordering::Relaxed);
                E_NOTIMPL
            }
        }
        Err(why) => {
            REFUSED[REFUSALS.iter().position(|r| r.0 == why).unwrap_or(0)]
                .fetch_add(1, Ordering::Relaxed);
            E_INVALIDARG
        }
    };
    if calls <= 4 || calls.is_power_of_two() {
        let refused = |i: usize| REFUSED[i].load(Ordering::Relaxed);
        tracing::info!(
            calls,
            made = MADE.load(Ordering::Relaxed),
            refused_null_pointer = refused(0),
            refused_size_out_of_bounds = refused(1),
            refused_unreadable = refused(2),
            refused_code_size_disagrees = refused(3),
            refused_unknown_interface = UNKNOWN_INTERFACE.load(Ordering::Relaxed),
            refused_shader_not_translated = UNTRANSLATED.load(Ordering::Relaxed),
            distinct_containers = DISTINCT.load(Ordering::Relaxed),
            "deserialized compute pipelines (0x218)"
        );
    }
    hr
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{S_FALSE, S_OK};
    use leonida_shader::native::StageIo;

    /// Pieces written by hand: a packet for an 8x4x1 wave32 group with
    /// RSRC1 granules 3, RSRC2 0x10; a pipeline metadata; two code dwords; a
    /// shader metadata (header and the hash record) naming those two dwords.
    struct Pieces {
        packet: Vec<u8>,
        pipeline: Vec<u8>,
        code: Vec<u8>,
        shader: Vec<u8>,
    }

    fn pieces() -> Pieces {
        let mut packet = vec![0u8; PACKET_SIZE];
        for (i, n) in [8u16, 4, 1].iter().enumerate() {
            packet[0x0c + 2 * i..0x0e + 2 * i].copy_from_slice(&n.to_le_bytes());
        }
        packet[0x12..0x14].copy_from_slice(&(1u16 << 4).to_le_bytes());
        packet[0x14..0x18].copy_from_slice(&3u32.to_le_bytes());
        packet[0x18..0x1c].copy_from_slice(&0x10u32.to_le_bytes());
        let mut shader = vec![0u8; 0x18 + 0x20];
        shader[0..4].copy_from_slice(&0x403u32.to_le_bytes());
        shader[8..12].copy_from_slice(&2u32.to_le_bytes());
        shader[0x18] = 0x43;
        Pieces {
            packet,
            pipeline: vec![0xA5; 0x14],
            code: vec![0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88],
            shader,
        }
    }

    /// The nine words of a description, tied by lifetime to the [`Pieces`] they point into.
    struct Description<'a> {
        w: [u64; WORDS],
        _pieces: std::marker::PhantomData<&'a Pieces>,
    }

    impl std::ops::Deref for Description<'_> {
        type Target = [u64; WORDS];
        fn deref(&self) -> &[u64; WORDS] {
            &self.w
        }
    }

    /// The nine words for `p`, pointing at its vectors.
    fn description(p: &Pieces) -> Description<'_> {
        let w = [
            0,
            p.packet.as_ptr() as u64,
            p.packet.len() as u64,
            p.pipeline.as_ptr() as u64,
            p.pipeline.len() as u64,
            p.code.as_ptr() as u64,
            p.code.len() as u64,
            p.shader.as_ptr() as u64,
            p.shader.len() as u64,
        ];
        Description { w, _pieces: std::marker::PhantomData }
    }

    fn container_of(words: &[u64; WORDS]) -> Result<Vec<u8>, Refusal> {
        read_description(words.as_ptr() as usize)
    }

    fn iid() -> &'static Iid {
        &super::super::PIPELINE_IIDS[0]
    }

    fn container_bytes(p: &Pieces) -> Vec<u8> {
        container_of(&description(p)).expect("accepted")
    }

    /// The program an `ACCC` part of `bytes` holds.
    fn program(bytes: &[u8]) -> leonida_shader::NativeProgram {
        let c = leonida_shader::Container::parse(bytes).expect("a container");
        let part = c.part(FourCC::ACCC).expect("an ACCC part");
        let mut programs = leonida_shader::native_programs(part.data).expect("programs");
        assert_eq!(programs.len(), 1);
        programs.remove(0)
    }

    /// T1: the method succeeds, the object is a compute pipeline, the key is
    /// stable and changes with one byte of code.
    #[test]
    fn t1_makes_a_compute_pipeline() {
        let mut p = pieces();
        let words = description(&p);
        let mut out = std::ptr::null();
        let hr = body(&words, &mut out);
        assert_eq!(hr, S_OK);
        assert!(!out.is_null());
        let made = super::super::pipeline(out);
        assert_eq!(made.shaders.len(), 1);
        assert_eq!(made.shaders[0].stage, "compute");
        let first = made.shaders[0].hash.clone();
        let mut again = std::ptr::null();
        assert_eq!(body(&words, &mut again), S_OK);
        assert_eq!(super::super::pipeline(again).shaders[0].hash, first);
        p.code[3] ^= 1;
        let changed = description(&p);
        let mut other = std::ptr::null();
        assert_eq!(body(&changed, &mut other), S_OK);
        assert_ne!(super::super::pipeline(other).shaders[0].hash, first);
    }

    fn body(words: &[u64; WORDS], out: &mut This) -> HRESULT {
        make_with(words.as_ptr() as usize, iid(), out, &|_| true)
    }

    /// A translator that panics is a shader that does not translate, not a dead process.
    #[test]
    fn t8_panicking_translator_is_not_implemented() {
        let p = pieces();
        let words = description(&p);
        let mut out = 0x10 as This;
        let hr = make_with(words.as_ptr() as usize, iid(), &mut out, &|_| panic!("translator bug"));
        assert_eq!(hr, E_NOTIMPL);
        assert!(out.is_null());
    }

    /// A shader that does not translate: `E_NOTIMPL`, `out` null, counted, nothing handed out.
    #[test]
    fn t7_untranslatable_shader_is_not_implemented() {
        let p = pieces();
        let words = description(&p);
        let before = UNTRANSLATED.load(Ordering::Relaxed);
        let mut out = 0x10 as This;
        let seen = std::cell::Cell::new(0);
        let hr = make_with(words.as_ptr() as usize, iid(), &mut out, &|shaders| {
            seen.set(shaders.len());
            assert_eq!(shaders[0].stage, "compute");
            false
        });
        assert_eq!(hr, E_NOTIMPL);
        assert!(out.is_null());
        assert_eq!(seen.get(), 1);
        assert!(UNTRANSLATED.load(Ordering::Relaxed) > before);
        // The same description with a translator that accepts it is made.
        let mut out = std::ptr::null();
        assert_eq!(body(&words, &mut out), S_OK);
        assert!(!out.is_null());
    }

    /// T2: every refusal, with `out` left null.
    #[test]
    fn t2_refusals() {
        let p = pieces();
        let good = description(&p);
        let refuse = |edit: &dyn Fn(&mut [u64; WORDS]), why: Refusal| {
            let mut words = *good;
            edit(&mut words);
            assert_eq!(container_of(&words), Err(why));
        };
        refuse(&|w| w[5] = 0, Refusal::NullPointer);
        refuse(&|w| w[1] = 0, Refusal::NullPointer);
        refuse(&|w| w[7] = 0, Refusal::NullPointer);
        refuse(&|w| w[6] = 0, Refusal::NullPointer);
        refuse(&|w| w[3] = 0, Refusal::NullPointer);
        refuse(&|w| w[6] = u64::MAX, Refusal::SizeOutOfBounds);
        refuse(&|w| w[6] = (MAX_CODE + 4) as u64, Refusal::SizeOutOfBounds);
        refuse(&|w| w[2] = 0x20, Refusal::SizeOutOfBounds);
        refuse(&|w| w[4] = (MAX_META + 1) as u64, Refusal::SizeOutOfBounds);
        refuse(&|w| w[8] = (MAX_META + 1) as u64, Refusal::SizeOutOfBounds);
        refuse(&|w| w[8] = 0x10, Refusal::SizeOutOfBounds);
        // A code of 4 bytes against a shader metadata that says 2 dwords.
        refuse(&|w| w[6] = 4, Refusal::Inconsistent);
        assert_eq!(read_description(0), Err(Refusal::NullPointer));
        // A piece in no mapped memory: the page below the first 64 KiB.
        #[cfg(windows)]
        refuse(&|w| w[5] = 0x1000, Refusal::Unreadable);
        #[cfg(windows)]
        assert_eq!(read_description(0x1000), Err(Refusal::Unreadable));

        // The refused call itself: error code, out null.
        let mut bad = *good;
        bad[5] = 0;
        let mut out = 0x10 as This;
        assert_eq!(body(&bad, &mut out), E_INVALIDARG);
        assert!(out.is_null());
        // Out null with a known interface: S_FALSE, nothing handed out.
        assert_eq!(
            make_with(good.as_ptr() as usize, iid(), std::ptr::null_mut(), &|_| true),
            S_FALSE
        );
        // An unknown interface: refused, out null.
        let mut out = std::ptr::null();
        let unknown: Iid = crate::object::guid(1, 2, 3, [4; 8]);
        assert_eq!(make_with(good.as_ptr() as usize, &unknown, &mut out, &|_| true), E_NOINTERFACE);
        assert!(out.is_null());
    }

    /// T3: the container reads back as a compute program with what the
    /// packet holds, and its code size is checked against the metadata.
    #[test]
    fn t3_container_reads_back() {
        let p = pieces();
        let bytes = container_bytes(&p);
        let program = program(&bytes);
        assert!(!program.wave64);
        // RSRC1 granules 3 -> 4 granules of 8 VGPRs.
        assert_eq!(program.vgprs, 32);
        assert_eq!(program.code, p.code);
        let StageIo::Cs(cs) = program.io else {
            panic!("not a compute program");
        };
        assert_eq!(cs.threads, [8, 4, 1]);
        assert_eq!(cs.rsrc2, 0x10);
        // The dword count times 4 is the code's size, or the pieces are refused.
        let mut shifted = pieces();
        shifted.code.extend_from_slice(&[0; 4]);
        assert_eq!(
            container_of(&description(&shifted)),
            Err(Refusal::Inconsistent)
        );
    }

    /// Splitting: each kind's entry holds exactly its piece, in the order
    /// 0, 1, 6, 7 with rising offsets, and the same pieces give the same bytes.
    #[test]
    fn container_is_deterministic_and_split() {
        let p = pieces();
        let a = container_bytes(&p);
        assert_eq!(a, container_bytes(&p));
        let c = leonida_shader::Container::parse(&a).unwrap();
        assert_eq!(c.parts.len(), 1);
        let fspx = c.part(FourCC::ACCC).unwrap().data;
        assert_eq!(&fspx[0..4], b"FSPX");
        let u32_at = |at: usize| u32::from_le_bytes(fspx[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((u32_at(4), u32_at(8), u32_at(12)), (1, 4, fspx.len()));
        let expect = [&p.packet, &p.pipeline, &p.code, &p.shader];
        let mut last = 0;
        for (i, (kind, piece)) in KINDS.iter().zip(expect).enumerate() {
            let at = FSPX_HEADER + FSPX_ENTRY * i;
            assert_eq!(u32_at(at), *kind as usize);
            assert_eq!(u32_at(at + 12), 0);
            let (offset, size) = (u32_at(at + 4), u32_at(at + 8));
            assert!(offset > last || i == 0);
            last = offset;
            assert_eq!(&fspx[offset..offset + size], piece.as_slice());
        }
    }

    /// T4: a container written by hand, entry by entry, gives the same
    /// native program as the made one.
    #[test]
    fn t4_same_program_as_a_hand_written_container() {
        let p = pieces();
        let mut fspx = b"FSPX".to_vec();
        let all = [&p.packet, &p.pipeline, &p.code, &p.shader];
        let total = 0x50 + all.iter().map(|x| x.len()).sum::<usize>();
        for v in [1u32, 4, total as u32] {
            fspx.extend_from_slice(&v.to_le_bytes());
        }
        let mut at = 0x50u32;
        for (kind, piece) in [0u32, 1, 6, 7].into_iter().zip(all) {
            for v in [kind, at, piece.len() as u32, 0] {
                fspx.extend_from_slice(&v.to_le_bytes());
            }
            at += piece.len() as u32;
        }
        for piece in all {
            fspx.extend_from_slice(piece);
        }
        let by_hand = dxbc::build(&[(FourCC::ACCC, &fspx)]);
        assert_eq!(by_hand, container_bytes(&p));
        assert_eq!(program(&by_hand), program(&container_bytes(&p)));
    }

    /// T5: the switch is off unless set to 1, 2 or 3 (graphics only with 3); with it off the method
    /// is `unknown_pipeline`, which answers `E_NOTIMPL` with `out` null.
    #[test]
    fn t5_off_keeps_the_old_answer() {
        use std::ffi::OsStr;
        assert!(!enabled_for(None));
        for v in ["", "0", "off", "true", "11"] {
            assert!(!enabled_for(Some(OsStr::new(v))), "{v:?}");
        }
        for v in ["1", "2", "3"] {
            assert!(enabled_for(Some(OsStr::new(v))), "{v:?}");
        }
        for v in ["", "0", "1", "2", "33", "on"] {
            assert!(!graphics_enabled_for(Some(OsStr::new(v))), "{v:?}");
        }
        assert!(!graphics_enabled_for(None));
        assert!(graphics_enabled_for(Some(OsStr::new("3"))));
        let mut out = 0x10 as This;
        let hr = crate::device::unknown_pipeline::<0x218>(
            std::ptr::null(),
            std::ptr::null(),
            iid(),
            &mut out,
        );
        assert_eq!(hr, crate::object::E_NOTIMPL);
        assert!(out.is_null());
    }

    /// T6: `unknown_pipeline::<0x1c8>`, which the graphics method is with the switch below 3,
    /// hands out nothing.
    #[test]
    fn t6_graphics_still_hands_out_nothing() {
        let mut out = 0x10 as This;
        let hr = crate::device::unknown_pipeline::<0x1c8>(
            std::ptr::null(),
            std::ptr::null(),
            iid(),
            &mut out,
        );
        assert_eq!(hr, crate::object::E_NOTIMPL);
        assert!(out.is_null());
    }
}

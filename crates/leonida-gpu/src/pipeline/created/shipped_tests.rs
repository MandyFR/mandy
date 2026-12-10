use std::collections::HashSet;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::Arc;

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

use super::super::super::{Shader, make::key_of, shader};
use super::super::{
    FILE, GraphicsState, INPUT_LAYOUT, Record, SHADERS_FILE, SHADERS_TAG, TAG, listed, read_listed, visit_listed,
};
use super::*;

/// Hand-made stand-ins for containers: never a title's shader. Each is
/// used under one stage only (the shared container map keeps the first).
const VERTEX: &[u8] = b"hand-made vertex stand-in, not a shader";
const PIXEL: &[u8] = b"hand-made pixel stand-in, not a shader";
const COMPUTE: &[u8] = b"hand-made compute stand-in, not a shader";
const ABSENT: &[u8] = b"hand-made pixel stand-in that no game holds";
const OWN: &[u8] = b"hand-made pixel stand-in of the player's own";
/// The game an import is made against, as the caller names it.
const GAME: &str = "a game's files";

fn short(container: &[u8]) -> u64 {
    u64::from_be_bytes(blake3::hash(container).as_bytes()[..8].try_into().unwrap())
}

fn temp_dir(tag: &str) -> PathBuf {
    static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "leonida-shipped-{tag}-{}-{}-{seq}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A subobject as the title's stream holds it: its type, then the
/// structure at +4.
fn title_sub<T: Copy>(kind: u32, value: T) -> Vec<u8> {
    let mut bytes = vec![0u8; 4 + size_of::<T>()];
    bytes[..4].copy_from_slice(&kind.to_le_bytes());
    // SAFETY: the buffer holds `size_of::<T>()` bytes after the type.
    unsafe { bytes.as_mut_ptr().add(4).cast::<T>().write_unaligned(value) };
    bytes
}

/// A graphics state as the title's stream passes it, every field off its
/// default.
struct Title {
    blend: D3D12_BLEND_DESC,
    sample_mask: u32,
    rasterizer: D3D12_RASTERIZER_DESC,
    depth: D3D12_DEPTH_STENCIL_DESC1,
    strip_cut: i32,
    topology: i32,
    targets: D3D12_RT_FORMAT_ARRAY,
    depth_format: u32,
    samples: DXGI_SAMPLE_DESC,
    inputs: Vec<(CString, [u32; 6])>,
}

fn title(bounds: bool) -> Title {
    let mut blend = D3D12_BLEND_DESC {
        AlphaToCoverageEnable: true.into(),
        IndependentBlendEnable: true.into(),
        ..Default::default()
    };
    for (i, t) in blend.RenderTarget.iter_mut().enumerate() {
        let i = i as i32;
        *t = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: (i % 2 == 1).into(),
            LogicOpEnable: false.into(),
            SrcBlend: D3D12_BLEND(5 + i % 3),
            DestBlend: D3D12_BLEND(6),
            BlendOp: D3D12_BLEND_OP(1 + i % 5),
            SrcBlendAlpha: D3D12_BLEND(2),
            DestBlendAlpha: D3D12_BLEND(1),
            BlendOpAlpha: D3D12_BLEND_OP(2),
            LogicOp: D3D12_LOGIC_OP(4 + i),
            RenderTargetWriteMask: 0x0b ^ i as u8,
        };
    }
    let rasterizer = D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_WIREFRAME,
        CullMode: D3D12_CULL_MODE_FRONT,
        FrontCounterClockwise: true.into(),
        DepthBias: -7,
        DepthBiasClamp: 0.25,
        SlopeScaledDepthBias: -1.5,
        DepthClipEnable: false.into(),
        MultisampleEnable: true.into(),
        AntialiasedLineEnable: false.into(),
        ForcedSampleCount: 0,
        ConservativeRaster: D3D12_CONSERVATIVE_RASTERIZATION_MODE_ON,
    };
    let face = |a, b, c, f| D3D12_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D12_STENCIL_OP(a),
        StencilDepthFailOp: D3D12_STENCIL_OP(b),
        StencilPassOp: D3D12_STENCIL_OP(c),
        StencilFunc: D3D12_COMPARISON_FUNC(f),
    };
    let depth = D3D12_DEPTH_STENCIL_DESC1 {
        DepthEnable: true.into(),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ZERO,
        DepthFunc: D3D12_COMPARISON_FUNC(4),
        StencilEnable: true.into(),
        StencilReadMask: 0x0f,
        StencilWriteMask: 0xf0,
        FrontFace: face(2, 3, 4, 5),
        BackFace: face(6, 7, 8, 1),
        DepthBoundsTestEnable: bounds.into(),
    };
    let mut targets = D3D12_RT_FORMAT_ARRAY { NumRenderTargets: 3, ..Default::default() };
    targets.RTFormats[..3].copy_from_slice(&[DXGI_FORMAT(28), DXGI_FORMAT(10), DXGI_FORMAT(2)]);
    Title {
        blend,
        sample_mask: 0x0f,
        rasterizer,
        depth,
        strip_cut: 1,
        topology: 3,
        targets,
        // The console's 16-bit depth: the host's 24-bit stands in (`pc_format`).
        depth_format: 118,
        samples: DXGI_SAMPLE_DESC { Count: 4, Quality: 0 },
        inputs: vec![
            (CString::new("POSITION").unwrap(), [0, 118, 0, 0, 0, 0]),
            (CString::new("TEXCOORD").unwrap(), [3, 16, 1, 12, 1, 1]),
        ],
    }
}

impl Title {
    /// The state the title's stream gives this base (`GraphicsState::read`,
    /// as `create_stream` reads it).
    fn state(&self) -> GraphicsState {
        let mut g = GraphicsState::default();
        for sub in [
            title_sub(8, self.blend),
            title_sub(9, self.sample_mask),
            title_sub(10, self.rasterizer),
            title_sub(21, self.depth),
            title_sub(13, self.strip_cut),
            title_sub(14, self.topology),
            title_sub(15, self.targets),
            title_sub(16, self.depth_format),
            title_sub(17, self.samples),
        ] {
            let kind = u32::from_le_bytes(sub[..4].try_into().unwrap());
            // SAFETY: a whole subobject of that type.
            assert!(unsafe { g.read(kind, sub.as_ptr()) });
        }
        let elements: Vec<D3D12_INPUT_ELEMENT_DESC> = self
            .inputs
            .iter()
            .map(|(name, f)| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(name.as_ptr().cast()),
                SemanticIndex: f[0],
                Format: DXGI_FORMAT(f[1] as i32),
                InputSlot: f[2],
                AlignedByteOffset: f[3],
                InputSlotClass: D3D12_INPUT_CLASSIFICATION(f[4] as i32),
                InstanceDataStepRate: f[5],
            })
            .collect();
        let layout = D3D12_INPUT_LAYOUT_DESC { pInputElementDescs: elements.as_ptr(), NumElements: elements.len() as u32 };
        let mut sub = [0u64; 3];
        sub[0] = u64::from(INPUT_LAYOUT);
        // SAFETY: the description at +8; the elements and names outlive the read.
        unsafe {
            sub.as_mut_ptr().cast::<u8>().add(8).cast::<D3D12_INPUT_LAYOUT_DESC>().write_unaligned(layout);
            assert!(g.read(INPUT_LAYOUT, sub.as_ptr().cast()));
        }
        g
    }

    /// The state as the earlier line's book wrote it (its
    /// `GraphicsState::put`): what its reading made of the title's stream,
    /// the host's formats in place of the console's.
    fn old_bytes(&self) -> Vec<u8> {
        let pc = crate::resource::pc_format;
        let mut out = vec![u8::from(self.depth.DepthBoundsTestEnable.as_bool())];
        out.extend(self.rasterizer.DepthBiasClamp.to_le_bytes());
        out.extend(self.rasterizer.SlopeScaledDepthBias.to_le_bytes());
        let b = &self.blend;
        let mut n: Vec<u32> = vec![b.AlphaToCoverageEnable.0 as u32, b.IndependentBlendEnable.0 as u32];
        for t in &b.RenderTarget {
            n.extend([
                t.BlendEnable.0 as u32,
                t.LogicOpEnable.0 as u32,
                t.SrcBlend.0 as u32,
                t.DestBlend.0 as u32,
                t.BlendOp.0 as u32,
                t.SrcBlendAlpha.0 as u32,
                t.DestBlendAlpha.0 as u32,
                t.BlendOpAlpha.0 as u32,
                t.LogicOp.0 as u32,
                u32::from(t.RenderTargetWriteMask),
            ]);
        }
        n.push(self.sample_mask);
        let r = &self.rasterizer;
        n.extend([
            r.FillMode.0 as u32,
            r.CullMode.0 as u32,
            r.FrontCounterClockwise.0 as u32,
            r.DepthBias as u32,
            r.DepthClipEnable.0 as u32,
            r.MultisampleEnable.0 as u32,
            r.AntialiasedLineEnable.0 as u32,
            r.ForcedSampleCount,
            r.ConservativeRaster.0 as u32,
        ]);
        let d = &self.depth;
        n.extend([
            d.DepthEnable.0 as u32,
            d.DepthWriteMask.0 as u32,
            d.DepthFunc.0 as u32,
            d.StencilEnable.0 as u32,
            u32::from(d.StencilReadMask),
            u32::from(d.StencilWriteMask),
        ]);
        for f in [&d.FrontFace, &d.BackFace] {
            n.extend([
                f.StencilFailOp.0 as u32,
                f.StencilDepthFailOp.0 as u32,
                f.StencilPassOp.0 as u32,
                f.StencilFunc.0 as u32,
            ]);
        }
        n.extend([self.strip_cut as u32, self.topology as u32, self.targets.NumRenderTargets]);
        n.extend(self.targets.RTFormats.iter().map(|f| pc(f.0 as u32)));
        n.extend([pc(self.depth_format), self.samples.Count, self.samples.Quality]);
        assert_eq!(n.len(), 120);
        out.extend(n.iter().flat_map(|v| v.to_le_bytes()));
        out.push(self.inputs.len() as u8);
        for (name, f) in &self.inputs {
            out.push(name.as_bytes().len() as u8);
            out.extend(name.as_bytes());
            for (i, v) in f.iter().enumerate() {
                out.extend((if i == 1 { pc(*v) } else { *v }).to_le_bytes());
            }
        }
        out
    }
}

fn key_bytes(hex: &str) -> [u8; 16] {
    std::array::from_fn(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
}

/// A recipe's record as the earlier line's book wrote it: per shader its
/// stage (bit 7: a masked twin, its row after the hash) and the BLAKE3 of
/// its container.
fn old_record(key: &[u8; 16], shaders: &[(u8, bool, &[u8])], state: Option<&[u8]>) -> Vec<u8> {
    let mut r = key.to_vec();
    r.push(shaders.len() as u8);
    for &(stage, masked, container) in shaders {
        r.push(if masked { stage | 0x80 } else { stage });
        r.extend(blake3::hash(container).as_bytes());
        if masked {
            r.extend(1u32.to_le_bytes());
        }
    }
    r.push(u8::from(state.is_some()));
    if let Some(state) = state {
        r.extend(state);
    }
    r
}

/// An earlier line's recipes file: per recipe its length, origin, tags.
fn old_file(records: &[(u8, &[u8])]) -> Vec<u8> {
    let mut f = b"LNPRCP01".to_vec();
    for (origin, r) in records {
        f.extend((3 + r.len() as u32).to_le_bytes());
        f.push(*origin);
        f.extend(0x0101u16.to_le_bytes());
        f.extend(*r);
    }
    f
}

fn file_of(tag: &[u8; 8], bodies: &[&[u8]]) -> Vec<u8> {
    let mut file = tag.to_vec();
    for body in bodies {
        file.extend((body.len() as u32).to_le_bytes());
        file.extend(*body);
    }
    file
}

fn key_text(shaders: &[Arc<Shader>], g: Option<&GraphicsState>) -> String {
    key_of(shaders.iter().map(|s| (s.stage, s.hash.as_str())), g)
}

/// A graphics recipe as the title created it on the earlier line, and the
/// key and state this base gives the same creation.
fn graphics_recipe(bounds: bool) -> (Vec<u8>, String, String) {
    let t = title(bounds);
    let g = t.state();
    let key = key_text(&[shader("vertex", VERTEX), shader("pixel", PIXEL)], Some(&g));
    let record = old_record(&key_bytes(&key), &[(0, false, VERTEX), (1, false, PIXEL)], Some(&t.old_bytes()));
    (record, key, g.describe())
}

fn compute_recipe() -> (Vec<u8>, String) {
    let key = key_text(&[shader("compute", COMPUTE)], None);
    (old_record(&key_bytes(&key), &[(5, false, COMPUTE)], None), key)
}

/// Each converted record reads back, through the reading the title's
/// creations take, as the state the title's stream gives, under the
/// recipe's own key; with and without depth bounds.
#[test]
fn a_converted_graphics_record_reads_back_as_the_titles_state_under_its_key() {
    for bounds in [false, true] {
        let (record, key, described) = graphics_recipe(bounds);
        let (list, counts) = convert(&old_file(&[(0, &record)])).unwrap();
        assert_eq!(
            counts,
            Converted { read: 1, keys_matched: 1, written: 1, containers: 2, ..Converted::default() },
            "bounds {bounds}"
        );
        let mut seen = 0;
        let whole = visit_listed(&list, |l| {
            seen += 1;
            assert_eq!(l.key(), key, "bounds {bounds}");
            assert_eq!(l.graphics().unwrap().describe(), described, "bounds {bounds}");
            assert_eq!(l.shaders(), [("vertex", short(VERTEX)), ("pixel", short(PIXEL))]);
        });
        assert_eq!((seen, whole), (1, list.len() as u64), "bounds {bounds}");
        assert_eq!(described.contains(" depth-bounds"), bounds);
    }
}

/// A recipe without a graphics state (a compute pipeline) is a creation
/// without a stream, keyed without a state.
#[test]
fn a_compute_recipe_converts_to_a_creation_without_a_stream() {
    let (record, key) = compute_recipe();
    let (list, counts) = convert(&old_file(&[(0, &record)])).unwrap();
    assert_eq!(counts, Converted { read: 1, keys_matched: 1, written: 1, containers: 1, ..Converted::default() });
    let mut keys = Vec::new();
    visit_listed(&list, |l| {
        assert!(l.graphics().is_none());
        keys.push(l.key());
    });
    assert_eq!(keys, [key]);
}

/// Masked twins (this base makes quad mask variants instead) and states
/// the earlier line keyed as `depth-bounds-always` are counted and left
/// out; the rest is written.
#[test]
fn masked_twins_and_depth_bounds_always_are_left_out() {
    let (compute, key) = compute_recipe();
    let mut always = title(true);
    always.depth.DepthEnable = false.into();
    let always = old_record(&[7; 16], &[(0, false, VERTEX), (1, false, PIXEL)], Some(&always.old_bytes()));
    let masked = old_record(&[9; 16], &[(0, false, VERTEX), (1, true, PIXEL)], Some(&title(false).old_bytes()));
    let (list, counts) = convert(&old_file(&[(0, &always), (0, &compute), (1, &masked)])).unwrap();
    assert_eq!(
        counts,
        Converted {
            read: 3,
            masked: 1,
            depth_bounds_always: 1,
            keys_matched: 1,
            written: 1,
            containers: 1,
            ..Converted::default()
        }
    );
    let mut keys = Vec::new();
    visit_listed(&list, |l| keys.push(l.key()));
    assert_eq!(keys, [key]);
}

/// A recipe whose key does not come back from its converted record is
/// counted and left out.
#[test]
fn a_record_whose_key_does_not_come_back_is_left_out() {
    let (compute, _) = compute_recipe();
    let mut wrong = compute.clone();
    wrong[..16].copy_from_slice(&[0xaa; 16]);
    let (graphics, key, _) = graphics_recipe(false);
    let (list, counts) = convert(&old_file(&[(0, &wrong), (0, &graphics)])).unwrap();
    assert_eq!(
        counts,
        Converted { read: 2, keys_matched: 1, keys_mismatched: 1, written: 1, containers: 2, ..Converted::default() }
    );
    let mut keys = Vec::new();
    visit_listed(&list, |l| keys.push(l.key()));
    assert_eq!(keys, [key]);
}

/// A recipes file with anything that is not a recipe is refused whole.
#[test]
fn a_recipes_file_with_anything_else_is_refused_whole() {
    let (record, ..) = graphics_recipe(true);
    let good = old_file(&[(0, &record)]);
    assert!(convert(&good).is_ok());
    assert!(convert(&good[1..]).is_err(), "its first bytes");
    assert!(convert(&good[..good.len() - 1]).is_err(), "cut short");
    let mut longer = record.clone();
    longer.push(0);
    assert!(convert(&old_file(&[(0, &longer)])).is_err(), "a byte more");
    assert!(convert(&old_file(&[(2, &record)])).is_err(), "an origin of 2");
    // The graphics flag follows the key, the count and two shaders of 33 bytes.
    let flag = 16 + 1 + 2 * 33;
    for (at, value, what) in [(17, 9, "an unknown stage"), (flag, 2, "a graphics flag of 2"), (flag + 1, 2, "depth bounds of 2")] {
        let mut bad = record.clone();
        bad[at] = value;
        assert!(convert(&old_file(&[(0, &bad)])).is_err(), "{what}");
    }
    let mut t = title(false);
    t.inputs[0].0 = CString::new("POS ITION").unwrap();
    let spaced = old_record(&[1; 16], &[(0, false, VERTEX)], Some(&t.old_bytes()));
    assert!(convert(&old_file(&[(0, &spaced)])).is_err(), "a name that is not an identifier");
}

/// The bytes a shader container starts with are nowhere in a list
/// written: a list that would hold them is refused.
#[test]
fn a_list_holding_the_first_bytes_of_a_shader_format_is_refused() {
    let mut t = title(false);
    t.inputs[1].0 = CString::new("DXBC").unwrap();
    let g = t.state();
    let key = key_text(&[shader("vertex", VERTEX)], Some(&g));
    let record = old_record(&key_bytes(&key), &[(0, false, VERTEX)], Some(&t.old_bytes()));
    let refused = convert(&old_file(&[(0, &record)])).unwrap_err();
    assert!(refused.contains("shader format"), "{refused}");
}

/// Each subobject written is as long as the D3D12 structure the reading
/// takes from it.
#[test]
fn synthesized_subobjects_are_as_long_as_their_d3d12_structures() {
    let mut lengths = std::collections::BTreeMap::new();
    for bounds in [false, true] {
        let (record, ..) = graphics_recipe(bounds);
        let (list, _) = convert(&old_file(&[(0, &record)])).unwrap();
        visit_listed(&list, |l| {
            let mut raw = l.state.unwrap();
            while !raw.is_empty() {
                let kind = u32::from_le_bytes(raw[..4].try_into().unwrap());
                let len = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
                lengths.insert(kind, len);
                raw = &raw[8 + len..];
            }
        });
    }
    let expected = [
        (8, size_of::<D3D12_BLEND_DESC>()),
        (9, 4),
        (10, size_of::<D3D12_RASTERIZER_DESC>()),
        (11, size_of::<D3D12_DEPTH_STENCIL_DESC>()),
        (13, 4),
        (14, 4),
        (15, size_of::<D3D12_RT_FORMAT_ARRAY>()),
        (16, 4),
        (17, size_of::<DXGI_SAMPLE_DESC>()),
        (21, size_of::<D3D12_DEPTH_STENCIL_DESC1>()),
    ];
    for (kind, len) in expected {
        assert_eq!(lengths.get(&kind), Some(&len), "subobject {kind}");
    }
    assert!(lengths.contains_key(&INPUT_LAYOUT));
}

/// A creation's record as this base lists it.
fn creation(shaders: &[&Arc<Shader>], mask: Option<u32>) -> Vec<u8> {
    let mut r = Record::new(mask.is_some());
    for s in shaders {
        r.shader(s);
    }
    if let Some(mask) = mask {
        let mut sub = [0u8; 8];
        sub[..4].copy_from_slice(&9u32.to_le_bytes());
        sub[4..].copy_from_slice(&mask.to_le_bytes());
        // SAFETY: a whole sample mask subobject.
        unsafe { r.subobject(9, sub.as_ptr(), 8) };
    }
    r.body()
}

fn key_of_body(body: &[u8]) -> String {
    listed(body).unwrap().key()
}

/// The shipped list's records the player's list lacks go in after the
/// player's own (a torn last record of the player's is cut, as the game's
/// own save cuts it), with the containers they name that the player's
/// store lacked, each once; a record whose container is not found is left
/// out and noted, so the next import passes over it without looking again.
/// The game then reads every record with its containers.
#[test]
fn an_import_adds_the_records_the_player_lacks_and_their_containers_once() {
    let dir = temp_dir("import");
    let (vertex, pixel, compute) = (shader("vertex", VERTEX), shader("pixel", PIXEL), shader("compute", COMPUTE));
    let (absent, own) = (shader("pixel", ABSENT), shader("pixel", OWN));
    let r1 = creation(&[&vertex, &pixel], Some(0x0f));
    let r2 = creation(&[&compute], None);
    let r3 = creation(&[&absent], None);
    let r4 = creation(&[&vertex], Some(1));
    let r5 = creation(&[&own], None);
    let mut player = file_of(TAG, &[&r4, &r5]);
    player.extend(64u32.to_le_bytes());
    player.extend([1, 2, 3]);
    std::fs::write(dir.join(FILE), &player).unwrap();
    std::fs::write(dir.join(SHADERS_FILE), file_of(SHADERS_TAG, &[VERTEX, OWN])).unwrap();
    let shipped = file_of(TAG, &[&r1, &r2, &r3, &r4]);

    let mut import = Import::plan(&dir, shipped.clone(), GAME).unwrap();
    assert_eq!(import.still_needed(), 3);
    assert!(import.needs(short(PIXEL)) && !import.needs(short(VERTEX)));
    assert!(!import.take(OWN).unwrap(), "not named by a record to add");
    assert!(!import.take(VERTEX).unwrap(), "stored already");
    assert!(import.take(PIXEL).unwrap());
    assert!(!import.take(PIXEL).unwrap(), "once");
    assert!(import.take(COMPUTE).unwrap());
    assert_eq!(import.still_needed(), 1);
    assert_eq!(
        import.finish().unwrap(),
        Imported { shipped: 4, known: 1, wanted: 3, needed: 3, containers: 2, added: 2, missing: 1, ..Imported::default() }
    );
    assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), file_of(TAG, &[&r4, &r5, &r1, &r2]));
    assert_eq!(std::fs::read(dir.join(SHADERS_FILE)).unwrap(), file_of(SHADERS_TAG, &[VERTEX, OWN, PIXEL, COMPUTE]));

    let read = read_listed(&dir, Arc::new).unwrap();
    assert_eq!(read.without_shader, 0);
    let keys: HashSet<String> = [&r4, &r5, &r1, &r2].iter().map(|b| key_of_body(b)).collect();
    assert_eq!(read.keys, keys);

    let again = Import::plan(&dir, shipped, GAME).unwrap();
    assert_eq!(again.still_needed(), 0);
    assert_eq!(again.finish().unwrap(), Imported { shipped: 4, known: 3, missing_before: 1, ..Imported::default() });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fresh install (no lists yet): a dry run counts and writes nothing;
/// the import then makes both files.
#[test]
fn an_import_into_a_fresh_folder_makes_both_files_and_a_dry_run_writes_nothing() {
    let dir = temp_dir("fresh").join("pipelines");
    let (vertex, pixel, compute) = (shader("vertex", VERTEX), shader("pixel", PIXEL), shader("compute", COMPUTE));
    let (r1, r2) = (creation(&[&vertex, &pixel], Some(3)), creation(&[&compute], None));
    let shipped = file_of(TAG, &[&r1, &r2]);
    let import = Import::plan(&dir, shipped.clone(), GAME).unwrap();
    assert_eq!(
        import.dry(&HashSet::from([short(VERTEX), short(PIXEL)])),
        Imported { shipped: 2, wanted: 2, needed: 3, containers: 2, added: 1, missing: 1, ..Imported::default() }
    );
    assert!(!dir.exists(), "a dry run writes nothing");
    let mut import = import;
    for container in [COMPUTE, PIXEL, VERTEX] {
        assert!(import.take(container).unwrap());
    }
    assert_eq!(
        import.finish().unwrap(),
        Imported { shipped: 2, wanted: 2, needed: 3, containers: 3, added: 2, ..Imported::default() }
    );
    assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), file_of(TAG, &[&r1, &r2]));
    assert_eq!(std::fs::read(dir.join(SHADERS_FILE)).unwrap(), file_of(SHADERS_TAG, &[COMPUTE, PIXEL, VERTEX]));
    assert_eq!(read_listed(&dir, Arc::new).unwrap().without_shader, 0);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A list or store this build does not read (another tag) is never
/// written over: the import is refused and the file is left as it is.
#[test]
fn an_import_leaves_a_file_it_does_not_read_as_it_is() {
    let compute = shader("compute", COMPUTE);
    let shipped = file_of(TAG, &[&creation(&[&compute], None)]);
    for file in [FILE, SHADERS_FILE] {
        let dir = temp_dir("other-tag");
        let other = b"NOTATAG1\x02\x00\x00\x00\x00\x00".to_vec();
        std::fs::write(dir.join(file), &other).unwrap();
        assert!(Import::plan(&dir, shipped.clone(), GAME).is_err(), "{file}");
        assert_eq!(std::fs::read(dir.join(file)).unwrap(), other, "{file}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    let dir = temp_dir("bad-shipped");
    assert!(Import::plan(&dir, b"NOTATAG1".to_vec(), GAME).is_err(), "a shipped list of another kind");
    let mut torn = shipped.clone();
    torn.pop();
    assert!(Import::plan(&dir, torn, GAME).is_err(), "a shipped list cut short");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A list another program appended to, or rewrote at the same length,
/// after the plan read it is not written over: the import stops with an
/// error and the other's records stay.
#[test]
fn an_import_keeps_records_appended_to_the_list_meanwhile() {
    let (compute, own, vertex) = (shader("compute", COMPUTE), shader("pixel", OWN), shader("vertex", VERTEX));
    let (ours, theirs, mine) = (creation(&[&compute], None), creation(&[&own], None), creation(&[&vertex], None));
    assert_eq!(theirs.len(), mine.len());
    for before in [None, Some(&mine)] {
        let dir = temp_dir("meanwhile");
        std::fs::write(dir.join(SHADERS_FILE), file_of(SHADERS_TAG, &[COMPUTE, OWN, VERTEX])).unwrap();
        if let Some(mine) = before {
            std::fs::write(dir.join(FILE), file_of(TAG, &[mine])).unwrap();
        }
        let import = Import::plan(&dir, file_of(TAG, &[&ours]), GAME).unwrap();
        assert_eq!(import.still_needed(), 0);
        std::fs::write(dir.join(FILE), file_of(TAG, &[&theirs])).unwrap();
        assert!(import.finish().is_err(), "{}", before.is_some());
        assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), file_of(TAG, &[&theirs]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A store another program appended to, or rewrote at the same length,
/// after the plan read it is not written over.
#[test]
fn a_store_changed_since_the_plan_is_not_written_over() {
    const SAME_LENGTH: &[u8] = b"hand-made VERTEX stand-in, not a shader";
    assert_eq!(SAME_LENGTH.len(), VERTEX.len());
    let pixel = shader("pixel", PIXEL);
    let needs_pixel = creation(&[&pixel], None);
    for theirs in [file_of(SHADERS_TAG, &[VERTEX, OWN]), file_of(SHADERS_TAG, &[SAME_LENGTH])] {
        let dir = temp_dir("store-changed");
        std::fs::write(dir.join(SHADERS_FILE), file_of(SHADERS_TAG, &[VERTEX])).unwrap();
        let mut import = Import::plan(&dir, file_of(TAG, &[&needs_pixel]), GAME).unwrap();
        assert!(import.needs(short(PIXEL)));
        std::fs::write(dir.join(SHADERS_FILE), &theirs).unwrap();
        assert!(import.take(PIXEL).is_err());
        assert_eq!(std::fs::read(dir.join(SHADERS_FILE)).unwrap(), theirs);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A shipped key met twice is added once.
#[test]
fn a_shipped_key_met_twice_is_added_once() {
    let dir = temp_dir("twice");
    let compute = shader("compute", COMPUTE);
    let record = creation(&[&compute], None);
    std::fs::write(dir.join(SHADERS_FILE), file_of(SHADERS_TAG, &[COMPUTE])).unwrap();
    let done = Import::plan(&dir, file_of(TAG, &[&record, &record]), GAME).unwrap().finish().unwrap();
    assert_eq!((done.wanted, done.added), (1, 1));
    assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), file_of(TAG, &[&record]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A creation whose stream holds one render target, in `format`.
fn target_creation(shader: &Arc<Shader>, format: u32) -> Vec<u8> {
    let mut r = Record::new(true);
    r.shader(shader);
    let mut targets = D3D12_RT_FORMAT_ARRAY { NumRenderTargets: 1, ..Default::default() };
    targets.RTFormats[0] = DXGI_FORMAT(format as i32);
    let sub = title_sub(15, targets);
    // SAFETY: a whole render target formats subobject.
    unsafe { r.subobject(15, sub.as_ptr(), sub.len()) };
    r.body()
}

/// The player's list holds the title's own target formats where the
/// shipped list holds the stand-ins the recording card took (86 and 115:
/// 28, 67: 10). Keying the player's records takes the stand-ins without
/// asking the host device (none is made in this process): the shipped
/// records are known, not appended again.
#[test]
fn a_players_record_in_a_format_the_host_may_refuse_is_keyed_without_the_device() {
    let dir = temp_dir("stand-ins");
    let pixel = shader("pixel", PIXEL);
    let player: Vec<Vec<u8>> = [86, 115, 67].into_iter().map(|f| target_creation(&pixel, f)).collect();
    let shipped: Vec<Vec<u8>> = [28, 10].into_iter().map(|f| target_creation(&pixel, f)).collect();
    std::fs::write(dir.join(FILE), file_of(TAG, &[&player[0], &player[1], &player[2]])).unwrap();
    let asked = crate::resource::HOST_ASKED.with(std::cell::Cell::get);
    let import = Import::plan(&dir, file_of(TAG, &[&shipped[0], &shipped[1]]), GAME).unwrap();
    // The plan runs on this thread: the host was never asked about a format.
    assert_eq!(crate::resource::HOST_ASKED.with(std::cell::Cell::get), asked, "the host was asked");
    assert_eq!(import.dry(&HashSet::new()), Imported { shipped: 2, known: 2, ..Imported::default() });
    let _ = std::fs::remove_dir_all(&dir);
}

/// Depth bounds on, depth off and no depth format: the earlier line keyed
/// it as `depth-bounds`, as this base does, so it is kept.
#[test]
fn depth_bounds_with_depth_off_and_no_depth_format_are_kept() {
    let mut t = title(true);
    t.depth.DepthEnable = false.into();
    t.depth_format = 0;
    let g = t.state();
    let key = key_text(&[shader("vertex", VERTEX), shader("pixel", PIXEL)], Some(&g));
    let record = old_record(&key_bytes(&key), &[(0, false, VERTEX), (1, false, PIXEL)], Some(&t.old_bytes()));
    let (_, counts) = convert(&old_file(&[(0, &record)])).unwrap();
    assert_eq!(counts, Converted { read: 1, keys_matched: 1, written: 1, containers: 2, ..Converted::default() });
}

/// After an import finished, the next start has nothing to plan while the
/// shipped list, the game's files and the lists it wrote are the same (the
/// game appending to the lists changes nothing); another list, another
/// game, or lists rewritten or removed are planned again.
#[test]
fn a_finished_import_is_up_to_date_until_the_list_the_game_or_the_lists_change() {
    let dir = temp_dir("marker");
    let (vertex, pixel, compute, own) =
        (shader("vertex", VERTEX), shader("pixel", PIXEL), shader("compute", COMPUTE), shader("pixel", OWN));
    let (r1, r2) = (creation(&[&vertex, &pixel], Some(3)), creation(&[&compute], None));
    let shipped = file_of(TAG, &[&r1, &r2]);
    assert!(!Import::up_to_date(&dir, &shipped, GAME).unwrap(), "never imported");
    let mut import = Import::plan(&dir, shipped.clone(), GAME).unwrap();
    for container in [VERTEX, PIXEL, COMPUTE] {
        assert!(import.take(container).unwrap());
    }
    assert!(!Import::up_to_date(&dir, &shipped, GAME).unwrap(), "not finished");
    import.finish().unwrap();
    assert!(Import::up_to_date(&dir, &shipped, GAME).unwrap());

    let append = |file: &str, body: &[u8]| {
        let mut bytes = std::fs::read(dir.join(file)).unwrap();
        bytes.extend((body.len() as u32).to_le_bytes());
        bytes.extend(body);
        std::fs::write(dir.join(file), bytes).unwrap();
    };
    append(SHADERS_FILE, OWN);
    append(FILE, &creation(&[&own], None));
    assert!(Import::up_to_date(&dir, &shipped, GAME).unwrap(), "after the game's own appends");
    assert!(!Import::up_to_date(&dir, &shipped, "another game").unwrap(), "another game");
    assert!(!Import::up_to_date(&dir, &file_of(TAG, &[&r1]), GAME).unwrap(), "another shipped list");

    for file in [FILE, SHADERS_FILE] {
        let kept = std::fs::read(dir.join(file)).unwrap();
        let mut rewritten = kept.clone();
        rewritten[TAG.len() + 5] ^= 1;
        std::fs::write(dir.join(file), &rewritten).unwrap();
        assert!(!Import::up_to_date(&dir, &shipped, GAME).unwrap(), "{file} rewritten");
        std::fs::remove_file(dir.join(file)).unwrap();
        assert!(!Import::up_to_date(&dir, &shipped, GAME).unwrap(), "{file} removed");
        std::fs::write(dir.join(file), &kept).unwrap();
        assert!(Import::up_to_date(&dir, &shipped, GAME).unwrap(), "{file} as it was");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A record left out for a container the game's files lack is passed over
/// only against the same files: a repaired or updated game is looked in
/// again, and the record goes in once its container is found.
#[test]
fn records_left_out_are_passed_over_only_against_the_same_game() {
    let dir = temp_dir("notes");
    let absent = shader("pixel", ABSENT);
    let shipped = file_of(TAG, &[&creation(&[&absent], None)]);
    assert_eq!(Import::plan(&dir, shipped.clone(), GAME).unwrap().finish().unwrap().missing, 1);
    assert_eq!(
        Import::plan(&dir, shipped.clone(), GAME).unwrap().dry(&HashSet::new()),
        Imported { shipped: 1, missing_before: 1, ..Imported::default() }
    );
    let repaired = "the game's files, repaired";
    let mut import = Import::plan(&dir, shipped.clone(), repaired).unwrap();
    assert_eq!(import.still_needed(), 1);
    assert!(import.take(ABSENT).unwrap());
    assert_eq!(
        import.finish().unwrap(),
        Imported { shipped: 1, wanted: 1, needed: 1, containers: 1, added: 1, ..Imported::default() }
    );
    assert_eq!(
        Import::plan(&dir, shipped, repaired).unwrap().dry(&HashSet::new()),
        Imported { shipped: 1, known: 1, ..Imported::default() }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

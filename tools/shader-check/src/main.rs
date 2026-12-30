//! Asks each graphics card's driver to make a pipeline of every replacement shader Mandy ships (`shader-replace`), and
//! writes what it answers in `shader-check.txt`. No game is needed and nothing is drawn. See `README.md`.

mod dxil;

use std::io::{BufRead, BufReader, Write};
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use dxil::{Binding, Kind, Shader};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_OUTOFMEMORY};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode};
use windows::core::Interface;

const FOLDER: &str = "shader-replace";
const REPORT: &str = "shader-check.txt";
/// How long a driver may take over one pipeline before its process is ended.
const PATIENCE: Duration = Duration::from_secs(120);
/// After as many crashes, a card is left.
const CRASHES: usize = 20;

/// Programs Mandy replaces on some cards only (`leonida-gpu`, `shader_replace.rs`: `NVIDIA_ONLY`, `FACE_RIG`).
const NVIDIA_ONLY: &str = "577248728544d74b";
const WINE_ONLY: &str = "0aa7934094794dbf";

const AMD: u32 = 0x1002;
const NVIDIA: u32 = 0x10de;
const INTEL: u32 = 0x8086;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(folder) = folder() else {
        println!("No \"{FOLDER}\" folder beside this program: put it in Mandy's folder.");
        println!("Pas de dossier « {FOLDER} » à côté de ce programme : mettez-le dans le dossier de Mandy.");
        return wait();
    };
    if let [word, card, from] = &args[..]
        && word == "--card"
        && let (Ok(card), Ok(from)) = (card.parse(), from.parse())
    {
        return present(&folder, card, from);
    }
    let text = report();
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(REPORT)));
    match beside.map(|to| std::fs::write(to, &text)) {
        Some(Ok(())) => {
            println!("\nDone. Please send the file {REPORT}, beside this program.");
            println!("Terminé. Envoyez le fichier {REPORT}, à côté de ce programme.");
        }
        _ => println!("\n{REPORT} could not be written here. Please copy the text above."),
    }
    wait();
}

fn wait() {
    println!("\nPress Enter to close. / Appuyez sur Entrée pour fermer.");
    let _ = std::io::stdin().read_line(&mut String::new());
}

/// `shader-replace` beside the program.
fn folder() -> Option<PathBuf> {
    let at = std::env::current_exe().ok()?.parent()?.join(FOLDER);
    at.is_dir().then_some(at)
}

/// The whole report, also shown.
fn report() -> String {
    let mut text = format!("Mandy shader check {}\n", env!("CARGO_PKG_VERSION"));
    let cards = cards();
    if cards.is_empty() {
        text += "no Direct3D 12 card found\n";
    }
    for card in 0..cards.len() {
        let part = one_card(card).unwrap_or_else(|e| format!("card {card}: not checked, {}\n", e.kind()));
        text += "\n";
        text += &part;
    }
    print!("\n{text}");
    text
}

/// Runs a card's checks in a process of their own, so that a driver that crashes or hangs costs one shader. That process
/// says, one line each: `card <text>`, `total <n>`, then `try <n> <file>` before each shader and `ok`, `refused <why>` or
/// `skipped <why>` after it.
fn one_card(card: usize) -> std::io::Result<String> {
    let (mut head, mut refused, mut skipped) = (Vec::new(), Vec::new(), Vec::<(String, Vec<String>)>::new());
    let (mut accepted, mut crashes, mut from, mut total) = (0, 0, 0, 0);
    loop {
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--card", &card.to_string(), &from.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (send, lines) = channel();
        let out = child.stdout.take().expect("piped");
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).try_for_each(|l| send.send(l)));
        let mut trying: Option<String> = None;
        let end = loop {
            let line = match lines.recv_timeout(PATIENCE) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => break "no answer in two minutes",
                Err(RecvTimeoutError::Disconnected) => break "THE DRIVER CRASHED",
            };
            let (word, rest) = line.split_once(' ').unwrap_or((&line, ""));
            match word {
                "card" if from == 0 => head.push(rest.to_owned()),
                "total" => total = rest.parse().unwrap_or(0),
                "try" => {
                    let (n, file) = rest.split_once(' ').unwrap_or((rest, "?"));
                    from = n.parse::<usize>().unwrap_or(from) + 1;
                    print!("\rcard {}: {from} of {total}   ", card + 1);
                    let _ = std::io::stdout().flush();
                    trying = Some(file.to_owned());
                }
                "ok" => {
                    accepted += 1;
                    trying = None;
                }
                "refused" => refused.push(format!("{}: {rest}", trying.take().unwrap_or_default())),
                "skipped" => {
                    let file = trying.take().unwrap_or_default();
                    match skipped.iter_mut().find(|(why, _)| why == rest) {
                        Some((_, files)) => files.push(file),
                        None => skipped.push((rest.to_owned(), vec![file])),
                    }
                }
                _ => {}
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        let Some(file) = trying else { break };
        refused.push(format!("{file}: {end}"));
        crashes += 1;
        if crashes == CRASHES {
            head.push(format!("left after {CRASHES} crashes, at shader {from}"));
            break;
        }
    }
    let left_out: usize = skipped.iter().map(|(_, files)| files.len()).sum();
    let mut text = format!("card {}: {}\n", card + 1, head.join("\n  "));
    text += &format!("  RESULT: {accepted} accepted, {} refused, {left_out} not presented, of {total}\n", refused.len());
    refused.iter().for_each(|r| text += &format!("  REFUSED {r}\n"));
    for (why, files) in &skipped {
        text += &format!("  not presented, {why}: {}\n", files.len());
        files.iter().for_each(|f| text += &format!("    {f}\n"));
    }
    if from < total && crashes < CRASHES {
        text += &format!("  STOPPED at shader {from}: the rest was not checked\n");
    }
    Ok(text)
}

/// The cards with a driver of their own that make a Direct3D 12 device, each model once.
fn cards() -> Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> {
    // SAFETY: plain DXGI calls, each result checked.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return Vec::new() };
        let mut found: Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> = Vec::new();
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let Ok(desc) = adapter.GetDesc1() else { continue };
            // A virtual screen's driver lists the card behind it again, under another number.
            let model = |d: &DXGI_ADAPTER_DESC1| (d.VendorId, d.DeviceId, d.SubSysId, d.Revision);
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0
                && !found.iter().any(|(_, d)| model(d) == model(&desc))
                && D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, std::ptr::null_mut::<Option<ID3D12Device>>()).is_ok()
            {
                found.push((adapter, desc));
            }
        }
        found
    }
}

/// What decides whether a shader is presented to a card.
struct Card {
    device: ID3D12Device,
    vendor: u32,
    most_lanes: u32,
    rays: bool,
    barycentrics: bool,
}

/// The process of one card: presents the shaders from the `from`th.
fn present(folder: &Path, card: usize, from: usize) {
    // SAFETY: it only sets this process's error mode: a crash of the driver ends it with no dialog.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    let Some((adapter, desc)) = cards().into_iter().nth(card) else { return };
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: a live adapter and a place for the device.
    let made = unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) };
    let (Ok(()), Some(device)) = (made, device) else { return };
    let mut waves = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
    feature(&device, D3D12_FEATURE_D3D12_OPTIONS1, &mut waves);
    let mut rays = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    feature(&device, D3D12_FEATURE_D3D12_OPTIONS5, &mut rays);
    let mut more = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
    feature(&device, D3D12_FEATURE_D3D12_OPTIONS3, &mut more);
    let mut small = D3D12_FEATURE_DATA_D3D12_OPTIONS4::default();
    feature(&device, D3D12_FEATURE_D3D12_OPTIONS4, &mut small);
    // A runtime that does not know a model refuses the question.
    let model = [0x69, 0x68, 0x67, 0x66, 0x65, 0x60].into_iter().find_map(|m| {
        let mut model = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL(m) };
        feature(&device, D3D12_FEATURE_SHADER_MODEL, &mut model).then_some(model.HighestShaderModel.0)
    });
    let model = model.unwrap_or(0);
    // SAFETY: a live adapter.
    let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.unwrap_or(0);
    let wide = desc.VendorId != AMD && wide_heap(&device);
    let name = String::from_utf16_lossy(&desc.Description);
    say(&format!("card {}", name.trim_end_matches('\0')));
    let [a, b, c, d] = [48, 32, 16, 0].map(|shift| driver >> shift & 0xffff);
    say(&format!("card driver {a}.{b}.{c}.{d}"));
    say(&format!(
        "card shader model {}.{}, waves of {} to {} lanes, ray tracing tier {}.{}, {} view heap",
        model >> 4,
        model & 15,
        waves.WaveLaneCountMin,
        waves.WaveLaneCountMax,
        rays.RaytracingTier.0 / 10,
        rays.RaytracingTier.0 % 10,
        if wide { "large" } else { "portable only" }
    ));
    let barycentrics = more.BarycentricsSupported.as_bool();
    let yes = |b: bool| if b { "yes" } else { "no" };
    say(&format!(
        "card barycentrics {}, 16-bit types {}",
        yes(barycentrics),
        yes(small.Native16BitShaderOpsSupported.as_bool())
    ));
    let card = Card {
        device,
        vendor: desc.VendorId,
        most_lanes: waves.WaveLaneCountMax,
        rays: rays.RaytracingTier.0 >= D3D12_RAYTRACING_TIER_1_1.0,
        barycentrics,
    };
    let files = files(folder, wide, card.vendor);
    say(&format!("total {}", files.len()));
    if model < 0x66 {
        say("card this Windows or this driver has no shader model 6.6: nothing can be checked");
        return;
    }
    for (n, file) in files.iter().enumerate().skip(from) {
        say(&format!("try {n} {file}"));
        let began = Instant::now();
        match std::fs::read(folder.join(file)).ok().and_then(|code| Some((dxil::read(&code)?, code))) {
            None => say("skipped the file cannot be read"),
            Some((shader, code)) => match left_out(&card, file, &shader) {
                Some(why) => say(&format!("skipped {why}")),
                None => match pipeline(&card.device, &shader, &code) {
                    Ok(()) => say("ok"),
                    Err(why) => say(&format!("refused {why}, after {} ms", began.elapsed().as_millis())),
                },
            },
        }
        // SAFETY: a live device.
        if unsafe { card.device.GetDeviceRemovedReason() }.is_err() {
            // The next process goes on with a new device.
            std::process::exit(3);
        }
    }
}

/// A line to the process that waits for it, at once: the driver may end this one next.
fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        std::process::exit(2);
    }
}

fn feature<T>(device: &ID3D12Device, which: D3D12_FEATURE, data: &mut T) -> bool {
    // SAFETY: `data` is the structure of `which`, with its size.
    unsafe { device.CheckFeatureSupport(which, std::ptr::from_mut(data).cast(), size_of::<T>() as u32) }.is_ok()
}

/// Whether the card holds the view heap Mandy asks for first on a card that is not AMD's (`probe_view_limit`).
fn wide_heap(device: &ID3D12Device) -> bool {
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        NumDescriptors: 1 << 21,
        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        NodeMask: 0,
    };
    // SAFETY: plain heap creation; the heap is released at once.
    unsafe { device.CreateDescriptorHeap::<ID3D12DescriptorHeap>(&desc) }.is_ok()
}

include!("../../../crates/leonida-gpu/src/title_forms.rs");

/// The shaders Mandy may take on such a card, sorted: the folder's own always, as it takes those on every card as long as one
/// of them has no variant for the large heap (`missing_wide_variants`); those variants on a card that holds that heap; the raw
/// ones; NVIDIA's own; the same of the builds without what we add to a program, which a variable takes ([`TITLE_FORMS`]);
/// a Radeon's ([`EXACT`]); and an Intel card's that trace ([`SOUND`]).
fn files(folder: &Path, wide: bool, vendor: u32) -> Vec<String> {
    let (mut found, nvidia, radeon) = (Vec::new(), vendor == NVIDIA, vendor == AMD);
    let own = [("", true), ("heap-2097152/", wide), ("raw/", true), ("nvidia-od/", nvidia)].map(|(at, taken)| (at.to_owned(), taken));
    let titles = TITLE_FORMS.iter().flat_map(|(_, title)| {
        [("", true), ("heap-2097152/", wide), ("nvidia-od/", nvidia)].map(|(at, taken)| (format!("{title}/{at}"), taken))
    });
    let forms = std::iter::once(String::new()).chain(TITLE_FORMS.iter().map(|(_, title)| format!("{title}/")));
    let exact = forms.map(|form| (format!("{EXACT}/{form}"), radeon));
    let typed = TITLE_FORMS.iter().filter(|(switch, _)| *switch == RAW_ATOMICS).map(|(_, title)| format!("{title}/"));
    let sound = std::iter::once(String::new()).chain(typed);
    let sound = sound.flat_map(|form| [("", true), ("heap-2097152/", wide)].map(|(at, fits)| (format!("{SOUND}/{form}{at}"), fits && vendor == INTEL)));
    for (within, taken) in own.into_iter().chain(titles).chain(exact).chain(sound) {
        let entries = std::fs::read_dir(folder.join(&within)).into_iter().flatten().flatten();
        let names = entries.filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.ends_with(".dxil"));
        found.extend(names.filter(|_| taken).map(|n| format!("{within}{n}")));
    }
    found.sort();
    found
}

/// Why Mandy would not use the shader on this card, or why it cannot be asked for.
fn left_out(card: &Card, file: &str, shader: &Shader) -> Option<&'static str> {
    if file.contains(NVIDIA_ONLY) && card.vendor != NVIDIA {
        Some("Mandy uses it on NVIDIA cards only")
    } else if file.contains(WINE_ONLY) {
        Some("Mandy uses it under Wine only")
    } else if shader.wave > card.most_lanes {
        Some("the card has no waves that wide, Mandy does not use it")
    } else if shader.rays && !card.rays {
        Some("the card has no ray tracing tier 1.1")
    } else if shader.barycentrics && !card.barycentrics {
        Some("the card has no barycentrics, Mandy does not start on it")
    } else if file.contains(".pixel.") && vertex_shader(shader).is_none() {
        Some("no vertex shader here has its inputs")
    } else {
        None
    }
}

/// A vertex shader of ours that writes what the pixel shader reads.
fn vertex_shader(pixel: &Shader) -> Option<&'static [u8]> {
    const OURS: [&[u8]; 3] = [
        include_bytes!(concat!(env!("OUT_DIR"), "/plain.dxil")),
        include_bytes!(concat!(env!("OUT_DIR"), "/instance.dxil")),
        include_bytes!(concat!(env!("OUT_DIR"), "/surface.dxil")),
    ];
    OURS.into_iter().find(|code| dxil::read(code).is_some_and(|v| dxil::links(&v.outputs, &pixel.inputs)))
}

/// Has the driver make the pipeline, and asks it for the code it made.
fn pipeline(device: &ID3D12Device, shader: &Shader, code: &[u8]) -> Result<(), String> {
    let root = root_signature(device, &shader.bindings).map_err(|e| format!("root signature, {}", words(&e)))?;
    let bytecode = |code: &[u8]| D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() };
    let vertex = (!shader.inputs.is_empty()).then(|| vertex_shader(shader)).flatten();
    let made: windows::core::Result<ID3D12PipelineState> = if let Some(vertex) = vertex {
        let targets = shader.outputs.iter().filter(|o| o.name == "SV_TARGET").count();
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root)),
            VS: bytecode(vertex),
            PS: bytecode(code),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: targets as u32,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        for i in 0..targets.min(8) {
            desc.RTVFormats[i] = DXGI_FORMAT_R16G16B16A16_FLOAT;
            desc.BlendState.RenderTarget[i].RenderTargetWriteMask = 15;
        }
        // SAFETY: the description and the code it points to outlive the call; the root signature is dropped after it.
        unsafe {
            let made = device.CreateGraphicsPipelineState(&desc);
            ManuallyDrop::drop(&mut desc.pRootSignature);
            made
        }
    } else {
        let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root)),
            CS: bytecode(code),
            ..Default::default()
        };
        // SAFETY: as above.
        unsafe {
            let made = device.CreateComputePipelineState(&desc);
            ManuallyDrop::drop(&mut desc.pRootSignature);
            made
        }
    };
    let made = made.map_err(|e| words(&e))?;
    // A driver may put its work off: its code is there only once it is done. One that keeps none is not at fault.
    // SAFETY: a live pipeline.
    let _ = unsafe { made.GetCachedBlob() };
    Ok(())
}

/// Its number and its name in Windows' headers: Windows' own words are in the tester's language.
fn words(e: &windows::core::Error) -> String {
    let name = match e.code() {
        E_INVALIDARG => "E_INVALIDARG",
        E_FAIL => "E_FAIL",
        E_OUTOFMEMORY => "E_OUTOFMEMORY",
        DXGI_ERROR_DEVICE_REMOVED => "DXGI_ERROR_DEVICE_REMOVED",
        DXGI_ERROR_DEVICE_HUNG => "DXGI_ERROR_DEVICE_HUNG",
        DXGI_ERROR_DRIVER_INTERNAL_ERROR => "DXGI_ERROR_DRIVER_INTERNAL_ERROR",
        _ => "",
    };
    format!("{:#010x} {name}", e.code().0).trim_end().to_owned()
}

/// A table for each binding, and the heaps read by index.
fn root_signature(device: &ID3D12Device, bindings: &[Binding]) -> windows::core::Result<ID3D12RootSignature> {
    let ranges: Vec<_> = bindings
        .iter()
        .map(|b| D3D12_DESCRIPTOR_RANGE {
            RangeType: match b.kind {
                Kind::Sampler => D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
                Kind::Constants => D3D12_DESCRIPTOR_RANGE_TYPE_CBV,
                Kind::Read => D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
                Kind::Write => D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            },
            NumDescriptors: b.count,
            BaseShaderRegister: b.register,
            RegisterSpace: b.space,
            OffsetInDescriptorsFromTableStart: 0,
        })
        .collect();
    let tables: Vec<_> = ranges
        .iter()
        .map(|range| D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: range },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        })
        .collect();
    let desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: tables.len() as u32,
        pParameters: tables.as_ptr(),
        NumStaticSamplers: 0,
        pStaticSamplers: std::ptr::null(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED
            | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED,
    };
    let mut blob = None;
    // SAFETY: the description and all it points to live until the calls return; the blob is the call's own.
    unsafe {
        D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
        let blob = blob.expect("serialized");
        device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folders_own_shaders_are_always_among_those_presented() {
        let folder = std::env::temp_dir().join(format!("shader-check-{}", std::process::id()));
        for within in ["", "heap-2097152", "raw", "nvidia-od"] {
            std::fs::create_dir_all(folder.join(within)).unwrap();
            std::fs::write(folder.join(within).join("a.compute.dxil"), "").unwrap();
            std::fs::write(folder.join(within).join("a.compute.views"), "").unwrap();
        }
        let [all, own, raw] = ["heap-2097152/a.compute.dxil", "a.compute.dxil", "raw/a.compute.dxil"].map(String::from);
        std::fs::create_dir_all(folder.join(EXACT)).unwrap();
        std::fs::write(folder.join(EXACT).join("a.compute.dxil"), "").unwrap();
        assert_eq!(files(&folder, false, INTEL), [own.clone(), raw.clone()]);
        assert_eq!(files(&folder, false, AMD), [own.clone(), format!("{EXACT}/a.compute.dxil"), raw.clone()]);
        assert_eq!(files(&folder, true, INTEL), [own, all, raw]);
        assert_eq!(files(&folder, true, NVIDIA).len(), 4);
        for (n, (_, title)) in TITLE_FORMS.iter().enumerate() {
            for within in ["", "heap-2097152", "nvidia-od"] {
                std::fs::create_dir_all(folder.join(title).join(within)).unwrap();
                std::fs::write(folder.join(title).join(within).join("a.compute.dxil"), "").unwrap();
            }
            let own = format!("{title}/a.compute.dxil");
            assert!(files(&folder, false, INTEL).contains(&own) && files(&folder, true, NVIDIA).len() == 4 + 3 * (n + 1));
        }
        // What gives the card sound rays alone is an Intel card's.
        let others = [AMD, NVIDIA].map(|vendor| files(&folder, true, vendor));
        for within in [SOUND.to_owned(), format!("{SOUND}/heap-2097152"), format!("{SOUND}/typed-atomics")] {
            std::fs::create_dir_all(folder.join(&within)).unwrap();
            std::fs::write(folder.join(&within).join("a.compute.dxil"), "").unwrap();
            assert!(files(&folder, true, INTEL).contains(&format!("{within}/a.compute.dxil")), "{within}");
        }
        assert!(!files(&folder, false, INTEL).contains(&format!("{SOUND}/heap-2097152/a.compute.dxil")));
        assert_eq!([AMD, NVIDIA].map(|vendor| files(&folder, true, vendor)), others);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

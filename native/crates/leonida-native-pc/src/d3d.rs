//! What everybody who calls Direct3D needs here.
use windows::Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device, ID3D12Fence};

/// An error of Windows' with what was tried.
pub(crate) fn err(what: &str) -> impl FnOnce(windows::core::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Signals `fence` on `queue`, and once more if that fails while the card is still there: the work ahead of it is on the queue, and is not sent again.
/// (Origin: NOTICE.md.)
///
/// # Safety
/// Both are alive.
pub(crate) unsafe fn signal(queue: &ID3D12CommandQueue, fence: &ID3D12Fence, value: u64) -> windows::core::Result<()> {
    let there = || {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain questions to live objects.
        unsafe { fence.GetDevice(&mut device).is_ok() && device.is_some_and(|d| d.GetDeviceRemovedReason().is_ok()) }
    };
    // SAFETY: the caller's.
    once_more(|| unsafe { queue.Signal(fence, value) }, there)
}

fn once_more<E: std::fmt::Display>(mut signal: impl FnMut() -> Result<(), E>, there: impl FnOnce() -> bool) -> Result<(), E> {
    signal().or_else(|e| {
        if !there() {
            return Err(e);
        }
        tracing::warn!("PC renderer: a queue's fence could not be signalled ({e}): once more");
        signal()
    })
}

/// The device of the tests, and the few things they all make.
#[cfg(test)]
pub(crate) mod tests {
    use std::mem::ManuallyDrop;

    use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_12_0};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::core::{IUnknown, Interface, PCSTR, s};

    use super::err;

    #[test]
    fn a_failed_signal_is_tried_once_more_only_while_the_card_is_there() {
        let run = |fails: u32, there: bool| {
            let mut calls = 0;
            let done = super::once_more(
                || {
                    calls += 1;
                    if calls <= fails { Err(calls) } else { Ok(()) }
                },
                || there,
            );
            (done, calls)
        };
        assert_eq!(run(1, true), (Ok(()), 2));
        assert_eq!(run(2, true), (Err(2), 2));
        assert_eq!(run(1, false), (Err(1), 1));
        assert_eq!(super::once_more(|| Ok::<_, u32>(()), || panic!("not asked after a success")), Ok(()));
    }

    /// `LEONIDA_NATIVE_D3D_DEBUG`: 1 has Direct3D's debug layer watch the tests' devices, `gpu` what programs do on the card too (many times slower).
    pub(crate) fn debugged() -> bool {
        std::env::var("LEONIDA_NATIVE_D3D_DEBUG").is_ok_and(|v| !matches!(v.trim(), "" | "0"))
    }

    /// `LEONIDA_NATIVE_TEST_RUNTIME`: a folder with Microsoft's `D3D12Core.dll`, as players have it beside the game. The tests' devices are of that one then, not of
    /// the one Windows has, which may be older. For its debug layer `d3d12SDKLayers.dll` of the same version belongs there too, and that wants `DXGIDebug.dll`,
    /// which comes with Windows' "Graphics Tools" alone: without that one there is no layer, whatever the folder has.
    /// (Not by two exports of the test program, as the game's has them: with those and no such folder there is no device at all.)
    fn runtime() -> Option<&'static str> {
        static ASKED: std::sync::LazyLock<Option<String>> = std::sync::LazyLock::new(|| std::env::var("LEONIDA_NATIVE_TEST_RUNTIME").ok().filter(|v| !v.is_empty()));
        ASKED.as_deref()
    }

    /// Has the process take the runtime in `folder` for every device, before it has one. (Not a device of that runtime's own factory each time: those are new
    /// ones, and what the renderer made with a card's device it keeps for the process.) The run says which one it has, once: without that line it is Windows'.
    fn takes(folder: &str) -> windows::core::Result<()> {
        use std::io::Write;

        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        // (Whole: Windows and Direct3D look for the rest of a name in different places.)
        let folder = std::path::absolute(folder).expect("a folder's name");
        let folder = format!("{}\\", folder.to_str().expect("a folder's name in letters").trim_end_matches('\\'));
        // SAFETY: the library says its own version in a word it exports; plain creations, with texts that live for the calls.
        unsafe {
            let core = LoadLibraryW(&windows::core::HSTRING::from(format!("{folder}D3D12Core.dll")))?;
            let version = GetProcAddress(core, s!("D3D12SDKVersion")).ok_or_else(windows::core::Error::from_thread)? as *const u32;
            let mut all: Option<ID3D12SDKConfiguration1> = None;
            D3D12GetInterface(&CLSID_D3D12SDKConfiguration, &mut all)?;
            let named = std::ffi::CString::new(folder.as_str()).expect("a folder's name");
            let factory: ID3D12DeviceFactory = all.expect("just made").CreateDeviceFactory(version.read(), PCSTR(named.as_ptr().cast()))?;
            factory.ApplyToGlobalState()?;
            let _ = writeln!(std::io::stderr(), "NOTE: the tests' devices are of Direct3D {} in {folder}", version.read());
        }
        Ok(())
    }

    /// What Direct3D says where it has no debug layer.
    static LACKS: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    /// The debug layer is turned on, if there is one.
    fn watch(debug: windows::core::Result<ID3D12Debug>) {
        let debug = match debug {
            Ok(debug) => debug,
            Err(why) => {
                let _ = LACKS.set(why.to_string());
                return unwatched();
            }
        };
        // SAFETY: before the device it is for.
        unsafe {
            debug.EnableDebugLayer();
            if std::env::var("LEONIDA_NATIVE_D3D_DEBUG").is_ok_and(|v| v.trim() == "gpu") {
                debug.cast::<ID3D12Debug1>().expect("validation on the card's side").SetEnableGPUBasedValidation(true);
            }
        }
    }

    /// Makes a device for a test (`None`: Windows' first card): the runtime and the debug layer are those that were asked for.
    pub(crate) fn create(card: Option<&IUnknown>, least: D3D_FEATURE_LEVEL) -> windows::core::Result<ID3D12Device> {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if let Some(folder) = runtime() {
                takes(folder).expect("LEONIDA_NATIVE_TEST_RUNTIME, and no Direct3D can be taken from there");
            }
            if debugged() {
                let mut debug: Option<ID3D12Debug> = None;
                // SAFETY: a plain question.
                watch(unsafe { D3D12GetDebugInterface(&mut debug) }.and_then(|()| debug.ok_or_else(windows::core::Error::empty)));
            }
        });
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain creation.
        unsafe { D3D12CreateDevice(card, least, &mut device) }?;
        device.ok_or_else(windows::core::Error::empty)
    }

    fn asked() -> &'static str {
        static ASKED: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| std::env::var("LEONIDA_NATIVE_TEST_CARD").unwrap_or_default());
        &ASKED
    }

    /// The tests that draw with this PC's card, or show a window, are for by hand (`LEONIDA_NATIVE_TEST_CARD=1`): somebody may be playing or measuring
    /// beside them. Without it they pass by, or draw on the processor (`=software`; not all of them can there).
    pub(crate) fn may_use_the_card() -> bool {
        asked() == "1"
    }

    /// Whether somebody asked for a real card of this PC, its first one or Intel's. (A word that is neither, `software` among them, opens none.)
    pub(crate) fn may_open_a_real_card() -> bool {
        is_a_real_card(asked())
    }

    fn is_a_real_card(asked: &str) -> bool {
        matches!(asked, "1" | "intel")
    }

    #[test]
    fn a_real_card_is_opened_for_who_asks_for_one() {
        assert_eq!(["1", "intel", "software", "", "0"].map(is_a_real_card), [true, true, false, false, false]);
    }

    /// Whether they were asked to draw at all, wherever.
    pub(crate) fn may_draw() -> bool {
        !asked().is_empty()
    }

    /// Whether they draw on the processor.
    pub(crate) fn on_software() -> bool {
        asked() == "software"
    }

    /// How long a buffer without memory of its own is where `bytes` are wanted. Windows' software card makes none of 4 GiB, which the game's windows and the
    /// pool beside its structures for rays have, but one that is a tile shorter. Nothing a test makes reaches into that last tile.
    pub(crate) fn longest(bytes: u64) -> u64 {
        if on_software() { bytes.min((4 << 30) - (64 << 10)) } else { bytes }
    }

    /// Nobody can say what the debug layer thinks of a device: a test that wants no complaint of it has looked at nothing. Said once a run, for no test is
    /// red for it. (Not by `eprintln!`: the test program keeps to itself what a green test prints.)
    pub(crate) fn unwatched() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            use std::io::Write;
            let why = match (debugged(), runtime()) {
                (false, _) => "the debug layer is off (LEONIDA_NATIVE_D3D_DEBUG=1 turns it on)".to_owned(),
                (_, Some(folder)) => format!("no debug layer for the Direct3D in {folder} (d3d12SDKLayers.dll there, and DXGIDebug.dll of Windows' \"Graphics Tools\")"),
                _ => "no debug layer on this PC (Windows' \"Graphics Tools\")".to_owned(),
            };
            let lacks = LACKS.get().map_or(String::new(), |lacks| format!(", {lacks}"));
            let _ = writeln!(std::io::stderr(), "NOTE: {why}{lacks}: complaints of Direct3D's are not checked in this run");
        });
    }

    /// The device tests draw with, if there is to be one.
    pub(crate) fn open(least: D3D_FEATURE_LEVEL) -> Option<ID3D12Device> {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter, IDXGIFactory4};
        // SAFETY: plain creations.
        unsafe {
            match asked() {
                // (A test that was asked to use the card and passes without one says nothing is wrong and has looked at nothing.)
                "1" => Some(create(None, least).expect("LEONIDA_NATIVE_TEST_CARD=1, and the card is missing or was lost by a test before")),
                "software" => {
                    crate::render::testgpu::software_turn();
                    // (Passing by without it would be green, and nothing was looked at. What one test lost is lost for the whole process while anybody has it.)
                    let soft = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).and_then(|factory| factory.EnumWarpAdapter::<IDXGIAdapter>());
                    let soft: IUnknown = soft.and_then(|soft| soft.cast()).expect("LEONIDA_NATIVE_TEST_CARD=software, and Windows has no software card here");
                    let device = create(Some(&soft), least).and_then(|device| device.GetDeviceRemovedReason().map(|()| device));
                    Some(device.unwrap_or_else(|why| panic!("no device of Windows' software card ({why}): an earlier test took it away, run this one alone")))
                }
                // (For what Intel's driver does, on a PC whose first card is another.)
                "intel" => {
                    let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
                    let its = (0..).map_while(|n| factory.EnumAdapters(n).ok()).find(|a| a.GetDesc().is_ok_and(|d| d.VendorId == 0x8086));
                    let its: IUnknown = its.expect("a card of Intel's").cast().expect("a card");
                    Some(create(Some(&its), least).expect("LEONIDA_NATIVE_TEST_CARD=intel, and it makes no device"))
                }
                _ => None,
            }
        }
    }

    /// A device (the process has one for all tests); `None` on a PC without. With `LEONIDA_NATIVE_D3D_DEBUG=1` the debug layer watches it ([`complaints`]):
    /// run the tests on one thread then, or one hears what another did.
    pub(crate) fn device() -> Option<ID3D12Device> {
        open(D3D_FEATURE_LEVEL_12_0)
    }

    /// What the debug layer has said against the use of `device` since the last call: its warnings, errors and worse.
    pub(crate) fn complaints(device: &ID3D12Device) -> Vec<String> {
        let Ok(q) = device.cast::<ID3D12InfoQueue>() else {
            unwatched();
            return Vec::new();
        };
        let mut all = Vec::new();
        // SAFETY: plain queries; a message is read into memory of the size it asks for.
        unsafe {
            for i in 0..q.GetNumStoredMessages() {
                let mut len = 0usize;
                let _ = q.GetMessage(i, None, &mut len);
                let mut memory = vec![0u64; len.div_ceil(8)];
                let m = memory.as_mut_ptr().cast::<D3D12_MESSAGE>();
                if q.GetMessage(i, Some(m), &mut len).is_ok() && (*m).Severity.0 <= D3D12_MESSAGE_SEVERITY_WARNING.0 {
                    let text = std::slice::from_raw_parts((*m).pDescription, (*m).DescriptionByteLength.saturating_sub(1));
                    all.push(String::from_utf8_lossy(text).into_owned());
                }
            }
            q.ClearStoredMessages();
        }
        all
    }

    pub(crate) fn buffer(
        device: &ID3D12Device,
        heap: D3D12_HEAP_TYPE,
        size: u64,
        flags: D3D12_RESOURCE_FLAGS,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<ID3D12Resource, String> {
        let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: flags,
            ..Default::default()
        };
        let mut out: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation.
        unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut out) }.map_err(err("a buffer"))?;
        out.ok_or_else(|| "a buffer: none made".to_owned())
    }

    pub(crate) fn mapped(resource: &ID3D12Resource) -> Result<usize, String> {
        let mut at = std::ptr::null_mut();
        // SAFETY: a buffer the processor sees, mapped for its life.
        unsafe { resource.Map(0, None, Some(&mut at)) }.map_err(err("a mapping"))?;
        if at.is_null() { Err("a mapping: null".into()) } else { Ok(at as usize) }
    }

    pub(crate) fn transition(resource: &ID3D12Resource, before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER {
        D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: a borrowed pointer, which the barrier never gives back.
                    pResource: unsafe { std::mem::transmute_copy(resource) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        }
    }

    /// A device of Windows' software card, which every PC has.
    pub(crate) fn software_device() -> ID3D12Device {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};
        crate::render::testgpu::software_turn();
        // SAFETY: plain creations.
        let soft: IDXGIAdapter1 = unsafe { CreateDXGIFactory1::<IDXGIFactory4>().unwrap().EnumWarpAdapter() }.unwrap();
        create(Some(&soft.cast().unwrap()), D3D_FEATURE_LEVEL_12_0).unwrap()
    }

    /// What the renderer made with a card's device it keeps for the process, whoever asked for that device: there may be no second one, whichever runtime it is of.
    #[test]
    fn a_card_has_one_device_in_a_process() {
        let [one, again] = [0, 1].map(|_| software_device());
        assert_eq!(one.as_raw(), again.as_raw());
    }

    /// Where the layer is asked for and does not watch (it is missing, or was turned on behind the device), this one is red; the others only have the note.
    #[test]
    fn the_debug_layer_says_what_is_wrong_when_it_is_asked_for() {
        if !debugged() {
            return;
        }
        let device = device().unwrap_or_else(software_device);
        let lacks = LACKS.get().map_or("it was turned on too late", String::as_str);
        assert!(device.cast::<ID3D12InfoQueue>().is_ok(), "LEONIDA_NATIVE_D3D_DEBUG asks for Direct3D's debug layer, and it does not watch: {lacks}");
        complaints(&device);
        // (A buffer cannot be of a format.)
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: 256,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut out: Option<ID3D12Resource> = None;
        // SAFETY: a creation that is refused.
        let made = unsafe { device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut out) };
        assert!(made.is_err() && !complaints(&device).is_empty());
        assert!(complaints(&device).is_empty());
    }
}

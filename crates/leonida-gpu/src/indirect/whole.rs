//! What this card does with an indirect dispatch of more groups in x than Direct3D 12 allows.
//!
//! The limit is 65,535 groups a dimension ([`super::PART`]). A direct `Dispatch` past it is refused
//! by the runtime. The record of an indirect one is the card's to read: nothing checks it, and what
//! happens is the driver's. Measured with [`measure`] (`the_cards_here_run_or_cut_a_long_dispatch`):
//! an RTX 4070 Laptop (driver 621.40) and an Intel Arc of a processor (31.0.101.5007) run every
//! group in x, 600,000 of 600,000, on a direct and on a compute queue; Microsoft's software card
//! runs the first 65,535. (In y the RTX takes the low 16 bits: 65,536 groups run none.) No AMD card
//! has answered yet.
//!
//! So it is asked, once a start, of the card the title runs on: where every group runs, a record of
//! any length is executed as the title made it, and where not, the programs whose records can pass
//! the limit run in parts ([`super::parts_of`]).

use std::sync::atomic::{AtomicU64, Ordering::*};

use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Interface;

/// The groups asked of the card: more than the parts of a dispatch hold ([`super::SPLIT`]), and than
/// any record seen (520,092: the screen probes' rays at 3840x2160 and the quality above the console's).
pub(super) const ASKED: u32 = 600_000;

/// One thread a group: how many ran, and the sum of their numbers.
const SOURCE: &str = "
RWStructuredBuffer<uint> ran : register(u0);
[numthreads(1, 1, 1)]
void main(uint3 group : SV_GroupID) {
    uint was;
    InterlockedAdd(ran[0], 1u, was);
    InterlockedAdd(ran[1], group.x, was);
}
";

/// What ran of [`ASKED`] groups: their number and the sum of theirs, modulo 2^32.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Ran {
    pub(super) groups: u32,
    sum: u32,
}

impl Ran {
    /// Every group, each with a number of its own.
    pub(super) fn all(self) -> bool {
        let sum = u64::from(ASKED) * u64::from(ASKED - 1) / 2;
        self.groups == ASKED && self.sum == sum as u32
    }
}

/// The answer: not there yet, or the groups that ran with bit 32, and bit 33 where that is all.
static ANSWER: AtomicU64 = AtomicU64::new(0);

/// Whether the card runs a long dispatch whole: no until it has said so.
pub(crate) fn runs() -> bool {
    ANSWER.load(Relaxed) >> 33 & 1 != 0
}

/// Asks the host's card, on the thread that makes the clamp ahead ([`super::warm`]).
pub(super) fn ask(device: &ID3D12Device) {
    match measure(device) {
        Ok(ran) => {
            ANSWER.store(u64::from(ran.groups) | 1 << 32 | u64::from(ran.all()) << 33, Relaxed);
            tracing::info!(
                ran = ran.groups,
                asked = ASKED,
                "indirect: {}",
                if ran.all() {
                    "this card runs a dispatch of more than 65,535 groups whole: executed as the title made it"
                } else {
                    "this card cuts a dispatch of more than 65,535 groups: those that can pass it run in parts"
                }
            );
        }
        Err(e) => tracing::warn!(error = %e, "indirect: the card was not asked about long dispatches: they run in parts"),
    }
}

/// What `device` runs of [`ASKED`] groups in x: the fewer of its direct and its compute queue.
pub(super) fn measure(device: &ID3D12Device) -> windows::core::Result<Ran> {
    let direct = measure_on(device, D3D12_COMMAND_LIST_TYPE_DIRECT)?;
    let compute = measure_on(device, D3D12_COMMAND_LIST_TYPE_COMPUTE)?;
    Ok(if direct.all() { compute } else { direct })
}

fn measure_on(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> windows::core::Result<Ran> {
    let made = super::make_from(device, SOURCE)?;
    let ran = buffer(device, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)?;
    let back = buffer(device, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE)?;
    let record = buffer(device, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_FLAG_NONE)?;
    // SAFETY: a device of ours and objects made here, kept until the queue is through with them (or for good, if it
    // is not in time); the mapped buffers hold more than the words written and read.
    unsafe {
        let mut at = std::ptr::null_mut();
        record.Map(0, None, Some(&mut at))?;
        at.cast::<[u32; 3]>().write([ASKED, 1, 1]);
        record.Unmap(0, None);
        let arguments = [D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() }];
        let mut signature: Option<ID3D12CommandSignature> = None;
        device.CreateCommandSignature(
            &D3D12_COMMAND_SIGNATURE_DESC {
                ByteStride: super::PART_BYTES as u32,
                NumArgumentDescs: 1,
                pArgumentDescs: arguments.as_ptr(),
                NodeMask: 0,
            },
            None,
            &mut signature,
        )?;
        // (It goes at the end of this function, while others may make theirs.)
        let queue = crate::queues::Queue::of_kind(device, kind)?;
        let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &allocator, None)?;
        list.SetComputeRootSignature(&made.root);
        list.SetPipelineState(&made.pso);
        // (u0 of the root signature every pass of this module has.)
        list.SetComputeRootUnorderedAccessView(3, ran.GetGPUVirtualAddress());
        list.ExecuteIndirect(signature.as_ref(), 1, &record, 0, None, 0);
        list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: std::mem::transmute_copy(&ran),
                    Subresource: 0,
                    StateBefore: D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    StateAfter: D3D12_RESOURCE_STATE_COPY_SOURCE,
                }),
            },
        }]);
        list.CopyBufferRegion(&back, 0, &ran, 0, BYTES);
        list.Close()?;
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        let event = CreateEventW(None, false, false, None)?;
        // pagein: not gated: the list uses the three small buffers made above and no texture.
        queue.ExecuteCommandLists(&[Some(list.cast()?)]);
        let waited = queue.Signal(&fence, 1).and_then(|()| fence.SetEventOnCompletion(1, event));
        let done = waited.is_ok() && WaitForSingleObject(event, 10_000) == WAIT_OBJECT_0;
        if !done {
            // Still the card's to use.
            std::mem::forget((made, ran, back, record, signature, queue, allocator, list));
            return Err(waited.err().unwrap_or_else(windows::core::Error::empty));
        }
        let _ = CloseHandle(event);
        device.GetDeviceRemovedReason()?;
        let mut at = std::ptr::null_mut();
        back.Map(0, None, Some(&mut at))?;
        let [groups, sum] = at.cast::<[u32; 2]>().read();
        back.Unmap(0, None);
        Ok(Ran { groups, sum })
    }
}

/// The bytes of each buffer here.
const BYTES: u64 = 256;

/// A buffer of [`BYTES`], zeroed (committed).
fn buffer(device: &ID3D12Device, heap: D3D12_HEAP_TYPE, flags: D3D12_RESOURCE_FLAGS) -> windows::core::Result<ID3D12Resource> {
    let state = match heap {
        D3D12_HEAP_TYPE_UPLOAD => D3D12_RESOURCE_STATE_GENERIC_READ,
        D3D12_HEAP_TYPE_READBACK => D3D12_RESOURCE_STATE_COPY_DEST,
        _ => D3D12_RESOURCE_STATE_COMMON,
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: BYTES,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut made: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a buffer.
    unsafe {
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() },
            D3D12_HEAP_FLAG_NONE,
            &desc,
            state,
            None,
            &mut made,
        )?;
    }
    made.ok_or_else(windows::core::Error::empty)
}

/// Every adapter of this PC a device can be made on, with its name and vendor.
#[cfg(test)]
pub(super) fn devices() -> Vec<(String, u32, ID3D12Device)> {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory4};
    let mut found = Vec::new();
    // SAFETY: plain enumeration and device creation.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory1().expect("a DXGI factory");
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(i) else { break };
            let desc = adapter.GetDesc1().expect("its description");
            let mut device: Option<ID3D12Device> = None;
            if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).is_ok() {
                let name = String::from_utf16_lossy(&desc.Description);
                found.push((name.trim_end_matches('\0').to_owned(), desc.VendorId, device.expect("a device")));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dispatch_is_whole_when_each_group_ran_once() {
        let sum = (0..ASKED).fold(0u32, u32::wrapping_add);
        assert!(Ran { groups: ASKED, sum }.all());
        assert!(!Ran { groups: ASKED, sum: sum ^ 1 }.all(), "one twice in place of another");
        let first = (0..super::super::PART).fold(0u32, u32::wrapping_add);
        assert!(!Ran { groups: super::super::PART, sum: first }.all(), "cut at the limit");
        assert!(!Ran { groups: 0, sum: 0 }.all());
        assert!(ASKED > super::super::SPLIT * super::super::PART, "more than any record is run in parts for");
    }

    /// What each card of this PC does: `cargo test -p leonida-gpu --lib -- --ignored --nocapture long_dispatch`.
    #[test]
    #[ignore = "requires a D3D12 device"]
    fn the_cards_here_run_or_cut_a_long_dispatch() {
        let devices = devices();
        assert!(!devices.is_empty());
        for (name, vendor, device) in devices {
            for (queue, kind) in [("direct", D3D12_COMMAND_LIST_TYPE_DIRECT), ("compute", D3D12_COMMAND_LIST_TYPE_COMPUTE)] {
                let ran = measure_on(&device, kind).expect("measured");
                println!("{name} ({vendor:#06x}), {queue} queue: {} of {ASKED} groups, whole: {}", ran.groups, ran.all());
                assert!(ran.all() || ran.groups < ASKED, "{name}: every group, but not each once");
            }
        }
    }
}

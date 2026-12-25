//! The empty top level with one instance no ray reaches (`LEONIDA_RT_EMPTY_TOP`), on AMD cards.
//!
//! The empty top level is bound where a program traces a structure the title has not built, and shown in the view
//! heap's slots of such structures. A top level of no instances is legal, but Radeon cards stopped (`0x887A0006`, no
//! page fault) walking one, one to three seconds into the world, other ports found: an RX 6650 XT and an RX 7900 XT.
//! With one instance of a triangle ten thousand kilometres away the walk is an ordinary one, and every ray of the
//! title's still misses, so no program computes anything else.
//!
//! By default on an AMD card under Windows alone; on every other card the top level has no instances, as before.
// Adapted: see docs/credits.md.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_UNKNOWN};
use windows::core::Interface;

/// How far out the triangle lies on each axis, in metres, the title's unit: even a ray without an end would have to be
/// aimed at one metre 17,000 km away. Below 2^24, so that corners a metre apart are not one point.
const FAR: f32 = 1.0e7;

/// The triangle's corners.
const TRIANGLE: [f32; 9] = [FAR, -FAR, FAR, FAR + 1.0, -FAR, FAR, FAR, -FAR, FAR + 1.0];

/// Where the instance's description lies in the inputs' buffer, behind the corners: on 16 bytes, as an array of them
/// has to; and the buffer's bytes.
const INSTANCE_AT: usize = 64;
const INPUTS: u64 = 128;
const _: () = assert!(size_of::<[f32; 9]>() <= INSTANCE_AT);
const _: () = assert!(INSTANCE_AT + size_of::<D3D12_RAYTRACING_INSTANCE_DESC>() <= INPUTS as usize);

/// `LEONIDA_RT_EMPTY_TOP` (`asked`: `1` the far instance, `0` none), else whether the card is an AMD one on Windows.
fn far_wanted_for(asked: Option<&str>, radeon: bool) -> bool {
    leonida_shader::emit::amd::switch_word(asked).unwrap_or(radeon)
}

/// [`far_wanted_for`] on this run and card.
pub(super) fn far_wanted() -> bool {
    far_wanted_for(std::env::var("LEONIDA_RT_EMPTY_TOP").ok().as_deref(), crate::radeon::on_windows().is_some())
}

/// The one instance, of the bottom level at `bottom`: where it is (no transform), seen by every ray's mask, so that
/// the card walks it as any other.
fn instance(bottom: u64) -> D3D12_RAYTRACING_INSTANCE_DESC {
    D3D12_RAYTRACING_INSTANCE_DESC {
        Transform: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        // The mask, over the instance's id.
        _bitfield1: 0xFF << 24,
        _bitfield2: 0,
        AccelerationStructure: bottom,
    }
}

/// The top level and the bottom level it names, built on a list of ours and run now; `None` where not `wanted`, or
/// where it cannot be made (the caller makes the one of no instances).
pub(super) fn make(
    host: &'static crate::host::Host,
    device: &ID3D12Device5,
    wanted: bool,
) -> Option<(ID3D12Resource, ID3D12Resource)> {
    if !wanted {
        return None;
    }
    let made = build(host, device);
    match &made {
        Some(_) => tracing::info!(
            "host ray tracing: the empty top level holds one instance no ray reaches (LEONIDA_RT_EMPTY_TOP=0: none)"
        ),
        None => tracing::warn!("host ray tracing: the empty top level's far instance could not be made; it has none"),
    }
    made
}

fn build(host: &'static crate::host::Host, device: &ID3D12Device5) -> Option<(ID3D12Resource, ID3D12Resource)> {
    let (inputs, data) = host.shared_buffer(crate::hostmem::Pool::RayTracing, INPUTS)?;
    // SAFETY: a live buffer.
    let at = unsafe { inputs.GetGPUVirtualAddress() };
    // SAFETY: the mapping of a buffer of `INPUTS` bytes, the corners at its start.
    unsafe { std::ptr::copy_nonoverlapping(TRIANGLE.as_ptr().cast::<u8>(), data, size_of_val(&TRIANGLE)) };
    let geometry = D3D12_RAYTRACING_GEOMETRY_DESC {
        Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
        Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
        Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
            Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                Transform3x4: 0,
                IndexFormat: DXGI_FORMAT_UNKNOWN,
                VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                IndexCount: 0,
                VertexCount: 3,
                IndexBuffer: 0,
                VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: at, StrideInBytes: 12 },
            },
        },
    };
    let of = |kind, what| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: kind,
        NumDescs: 1,
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
        Anonymous: what,
        ..Default::default()
    };
    let bottom_of = of(
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { pGeometryDescs: &geometry },
    );
    let top_of = of(
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 { InstanceDescs: at + INSTANCE_AT as u64 },
    );
    let sizes = |inputs: &D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS| {
        let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
        // SAFETY: inputs whose one description lives through the call.
        unsafe { device.GetRaytracingAccelerationStructurePrebuildInfo(inputs, &mut info) };
        info
    };
    let (bottom_size, top_size) = (sizes(&bottom_of), sizes(&top_of));
    const STATE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE;
    let bottom = super::buffer(bottom_size.ResultDataMaxSizeInBytes, STATE, "ray tracing structure")?;
    let top = super::buffer(top_size.ResultDataMaxSizeInBytes, STATE, "ray tracing structure")?;
    crate::host::name(&bottom, || "host ray tracing: the empty top level's far instance".into());
    crate::host::name(&top, || "host ray tracing: the empty top level".into());
    // One for the two builds, one behind the other.
    let scratch = super::buffer(
        bottom_size.ScratchDataSizeInBytes.max(top_size.ScratchDataSizeInBytes).max(256),
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        "ray tracing scratch",
    )?;
    // SAFETY: the mapping of a buffer of `INPUTS` bytes, the description behind the corners; a live buffer.
    unsafe {
        let instance = instance(bottom.GetGPUVirtualAddress());
        data.add(INSTANCE_AT).cast::<D3D12_RAYTRACING_INSTANCE_DESC>().write_unaligned(instance);
    }
    let list = host.new_list().ok()?;
    let l4 = list.list.cast::<ID3D12GraphicsCommandList4>().ok()?;
    // SAFETY: an open list of ours and live buffers. The top level's build reads the bottom level and takes the same
    // scratch, so it is behind the bottom level's; what binds the top level is on a later list.
    unsafe {
        let build = |dest: &ID3D12Resource, inputs| {
            let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
                DestAccelerationStructureData: dest.GetGPUVirtualAddress(),
                Inputs: inputs,
                SourceAccelerationStructureData: 0,
                ScratchAccelerationStructureData: scratch.GetGPUVirtualAddress(),
            };
            l4.BuildRaytracingAccelerationStructure(&desc, None);
        };
        build(&bottom, bottom_of);
        l4.ResourceBarrier(&[super::uav_barrier()]);
        build(&top, top_of);
    }
    list.keep(&scratch);
    list.keep(&inputs);
    list.close();
    host.execute(&[&list]);
    Some((top, bottom))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_radeon_has_the_far_instance_and_no_other_card_unless_asked() {
        assert!(far_wanted_for(None, true));
        assert!(!far_wanted_for(None, false), "an NVIDIA or Intel card, or Wine: no instances, as before");
        assert!(!far_wanted_for(Some("0"), true));
        assert!(far_wanted_for(Some("1"), false));
        assert!(far_wanted_for(Some(""), true) && !far_wanted_for(Some(""), false));
    }

    /// Both levels built on the machine's own card, which is kept.
    #[test]
    #[ignore = "requires D3D12 with ray tracing (device test)"]
    fn the_far_instance_builds_on_the_card() {
        let host = crate::host::host().expect("a D3D12 host");
        let device = host.device.cast::<ID3D12Device5>().expect("ID3D12Device5");
        let vendor = host.adapter_vendor_id().unwrap_or(0);
        let (top, bottom) = make(host, &device, true).expect("the two levels");
        assert_ne!(unsafe { top.GetGPUVirtualAddress() }, unsafe { bottom.GetGPUVirtualAddress() });
        // SAFETY: a plain query of a live device.
        let kept = unsafe { host.device.GetDeviceRemovedReason() };
        assert!(kept.is_ok(), "vendor {vendor:#06x}: {kept:?}");
        eprintln!("built on the card of vendor {vendor:#06x}, device {:#06x}", host.device_id().unwrap_or(0));
    }

    #[test]
    fn the_instance_is_where_it_is_and_every_ray_asks_it() {
        let d = instance(0x1234_5600);
        assert_eq!(d._bitfield1, 0xFF00_0000);
        assert_eq!(d._bitfield2, 0);
        assert_eq!(d.AccelerationStructure, 0x1234_5600);
        assert_eq!(d.Transform, [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn the_triangle_is_out_of_reach_and_has_an_area() {
        let at = |i: usize| [TRIANGLE[3 * i], TRIANGLE[3 * i + 1], TRIANGLE[3 * i + 2]];
        for i in 0..3 {
            assert!(at(i).iter().all(|v| v.abs() >= 1.0e6), "{:?}", at(i));
        }
        let edge = |i: usize| [at(i)[0] - at(0)[0], at(i)[1] - at(0)[1], at(i)[2] - at(0)[2]];
        assert_eq!((edge(1), edge(2)), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
    }
}

//! What Radeon cards want of rays that the others do without.
//!
//! **The empty structure has an instance no ray reaches.** It is what a program gets where the engine names no structure, or one nobody has built. One of
//! no instances is allowed, but Radeon cards stopped for good walking it (no fault, one to three seconds into the world: an RX 6650 XT and an RX 7900 XT).
//! With one instance of a triangle ten thousand kilometres away the walk is an ordinary one, and every ray still misses. (`LEONIDA_RT_EMPTY_TOP`: 1 or 0.)
//!
//! **Full barriers stand around the two gathers of far light.** The card reads how many groups they have, and the engine's own barriers order what writes
//! that. Radeon cards stopped there all the same on the way into the world. A barrier orders work and changes no result. (`LEONIDA_RT_GATHER_BARRIER`: 1
//! or 0.)
//!
//! **Memory behind the structures' addresses stays there** ([`super::super::field`]). Taken away some seconds after nobody had anything in it, an RX 9060 XT
//! was lost in the rays of the first of those gathers in three of four runs of another port, and in none where it stayed. What a dense place took is
//! kept, for the next one. (`LEONIDA_RT_STAYS_MAPPED`: 1 or 0.)
//!
//! All as the usual engine has them (`leonida-gpu`, `rt/nothing.rs`, `rt/gathers.rs`, `sparse.rs`), and not under Wine, whose driver is another. (origin:
//! NOTICE.md)
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32G32B32_FLOAT, DXGI_FORMAT_UNKNOWN};

use super::*;

/// How far out the triangle lies on each axis, in metres. Below 2^24, so that corners a metre apart are not one point.
const FAR: f32 = 1.0e7;
const TRIANGLE: [f32; 9] = [FAR, -FAR, FAR, FAR + 1.0, -FAR, FAR, FAR, -FAR, FAR + 1.0];
/// Where the instance is described, behind the corners, and the bytes of both.
const INSTANCE_AT: usize = 64;
const BYTES: usize = INSTANCE_AT + size_of::<D3D12_RAYTRACING_INSTANCE_DESC>();
const _: () = assert!(size_of::<[f32; 9]>() <= INSTANCE_AT);

/// The screen probes' gather and the irradiance cache's.
const GATHERS: [u64; 2] = [0x3592_426e_3e91_42d8, 0xb58e_b3ca_6ee4_6427];

/// Whether the card is a Radeon with AMD's own driver.
fn wanted(name: &str, radeon: Option<Radeon>) -> bool {
    asked(name, radeon.is_some() && !crate::panels::on_wine())
}

/// Whether the empty structure is to have its instance.
pub(super) fn far(radeon: Option<Radeon>) -> bool {
    wanted("LEONIDA_RT_EMPTY_TOP", radeon)
}

/// Whether memory of a [`Field`] stays as long as the card has room.
pub(in crate::render) fn stays_mapped() -> bool {
    wanted("LEONIDA_RT_STAYS_MAPPED", crate::render::card::radeon())
}

/// Whether a compute program is one of the two that stand between barriers on this card.
pub(in crate::render) fn gathers(compute: Option<u64>) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = || wanted("LEONIDA_RT_GATHER_BARRIER", crate::render::card::radeon());
    #[cfg(test)]
    let on = on();
    #[cfg(not(test))]
    let on = *ON.get_or_init(on);
    let _ = &ON;
    compute.is_some_and(|hash| GATHERS.contains(&hash)) && on
}

/// The one instance: where it is, seen by every ray's mask, so that the card walks it as any other.
fn instance(bottom: u64) -> D3D12_RAYTRACING_INSTANCE_DESC {
    D3D12_RAYTRACING_INSTANCE_DESC {
        Transform: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        // (The mask, over the instance's number.)
        _bitfield1: 0xff << 24,
        _bitfield2: 0,
        AccelerationStructure: bottom,
    }
}

/// The far triangle's own structure, and what the empty one is built of.
pub(super) struct Far {
    from: Mapped,
    geometry: [D3D12_RAYTRACING_GEOMETRY_DESC; 1],
    bottom: u64,
    scratch: ID3D12Resource,
}

impl Far {
    pub(super) fn new(device: &ID3D12Device, own: &ID3D12Device5, structures: &Field) -> Result<Far, String> {
        let from = Mapped::new(device, BYTES as u64)?;
        let geometry = [D3D12_RAYTRACING_GEOMETRY_DESC {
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
                    VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE { StartAddress: from.va, StrideInBytes: 12 },
                },
            },
        }];
        let [bytes, notes, _] = ask(own, &inputs(BOTTOM, FAST_TRACE, 1, 0, &geometry));
        let (bottom, scratch) = (structures.va + structures.take(bytes)?, own_buffer(device, notes)?);
        // SAFETY: the whole mapping, which is ours; both fit ([`BYTES`]).
        unsafe {
            std::ptr::copy_nonoverlapping(TRIANGLE.as_ptr().cast::<u8>(), from.cpu as *mut u8, size_of_val(&TRIANGLE));
            ((from.cpu + INSTANCE_AT) as *mut D3D12_RAYTRACING_INSTANCE_DESC).write_unaligned(instance(bottom));
        }
        Ok(Far { from, geometry, bottom, scratch })
    }

    /// What the empty structure is built as.
    pub(super) fn top(&self) -> D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        inputs(TOP, FAST_TRACE, 1, self.from.va + INSTANCE_AT as u64, &[])
    }

    /// Builds the triangle's structure; what names it is built behind this.
    ///
    /// # Safety
    /// `list` is being recorded, and this lives until it has run.
    pub(super) unsafe fn build(&self, list: &ID3D12GraphicsCommandList7) {
        let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
            DestAccelerationStructureData: self.bottom,
            Inputs: inputs(BOTTOM, FAST_TRACE, 1, 0, &self.geometry),
            SourceAccelerationStructureData: 0,
            // SAFETY: a live buffer.
            ScratchAccelerationStructureData: unsafe { self.scratch.GetGPUVirtualAddress() },
        };
        // SAFETY: the caller's list; memory of ours for all of it.
        unsafe { list.BuildRaytracingAccelerationStructure(&desc, None) };
        barrier_at_builds(list, BETWEEN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::card::TEST_RADEON;

    #[test]
    fn a_radeon_has_both_and_no_other_card() {
        assert!(!far(None) && !GATHERS.iter().any(|&hash| gathers(Some(hash))));
        for card in [Radeon::Rdna2, Radeon::Rdna3, Radeon::Later] {
            TEST_RADEON.set(Some(card));
            let has = (far(Some(card)), GATHERS.map(|hash| gathers(Some(hash))), gathers(None), gathers(Some(0x186d_e577_8eb5_55c8)));
            TEST_RADEON.set(None);
            assert_eq!(has, (true, [true; 2], false, false), "{card:?}");
        }
    }

    #[test]
    fn the_triangle_is_out_of_reach_and_has_an_area() {
        assert!(TRIANGLE.iter().all(|v| v.abs() >= 1.0e6));
        let edge = |i: usize| [0, 1, 2].map(|n| TRIANGLE[3 * i + n] - TRIANGLE[n]);
        assert_eq!((edge(1), edge(2)), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
        let one = instance(0x1234_5600);
        assert_eq!((one._bitfield1 >> 24, one._bitfield2, one.AccelerationStructure), (0xff, 0, 0x1234_5600));
    }
}

//! Runs Stable's car shader on Native's present list. The frame keeps the generation context alive until that list is done.
use super::{Pass, Work, generate, old, passes, scale};
use std::sync::Once;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const CODE: [&[u8]; 7] = [
    include_bytes!(concat!(env!("OUT_DIR"), "/fgcar-0.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/fgcar-1.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/fgcar-2.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/fgcar-3.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/fgcar-4.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/fgcar-5.dxil")),
    include_bytes!(concat!(env!("OUT_DIR"), "/fgcar-6.dxil")),
];

#[derive(Default)]
pub(super) struct Correction {
    passes: Vec<Pass>,
    // Keep resources of earlier sizes while their lists can still be in flight.
    images: Vec<Images>,
    previous: Option<(usize, usize, f32)>,
}

struct Images {
    key: ([u32; 2], DXGI_FORMAT),
    scratch: [ID3D12Resource; 2],
    given: [ID3D12Resource; 2],
    light: [ID3D12Resource; 2],
    mark: ID3D12Resource,
    figures: ID3D12Resource,
}

impl Images {
    fn new(device: &ID3D12Device, key: ([u32; 2], DXGI_FORMAT)) -> Result<Self, String> {
        let (size, motion) = key;
        let scratch = |format| passes::texture(device, size, format);
        let given = |format| {
            generate::texture(
                device,
                &generate::plain(size, format, D3D12_RESOURCE_FLAG_NONE),
            )
        };
        Ok(Self {
            key,
            scratch: [scratch(DXGI_FORMAT_R32_FLOAT)?, scratch(motion)?],
            given: [given(DXGI_FORMAT_R32_FLOAT)?, given(motion)?],
            light: [
                scratch(DXGI_FORMAT_R16_FLOAT)?,
                scratch(DXGI_FORMAT_R16_FLOAT)?,
            ],
            mark: scratch(DXGI_FORMAT_R8_UINT)?,
            figures: passes::texture(device, [12, 1], DXGI_FORMAT_R32_UINT)?,
        })
    }
}

/// Same zoom bounds as Stable. Native already gets the vertical field of view from the frame inputs.
fn zoom(before: Option<f32>, now: f32) -> f32 {
    let sane = |fov: f32| fov > 0.01 && fov < 3.1;
    match before {
        Some(before) if sane(before) && sane(now) => {
            ((before / 2.0).tan() / (now / 2.0).tan()).clamp(0.9, 1.1)
        }
        _ => 1.0,
    }
}

impl Correction {
    pub(super) fn record(
        &mut self,
        list: &ID3D12GraphicsCommandList7,
        work: &Work,
        prepared: Option<&[ID3D12Resource; 2]>,
    ) -> Result<Option<[ID3D12Resource; 2]>, String> {
        let previous = self.previous.take();
        let (copies, said) = (&work.inputs.copies, &work.inputs.said);
        let (depth_in, vectors_in) = prepared
            .map_or((&copies.depth, &copies.vectors), |[depth, vectors]| {
                (depth, vectors)
            });
        // SAFETY: plain queries on live resources.
        let (original, depth, motion, picture) = unsafe {
            (
                copies.depth.GetDesc(),
                depth_in.GetDesc(),
                vectors_in.GetDesc(),
                work.picture.GetDesc(),
            )
        };
        let stencil = match original.Format {
            DXGI_FORMAT_R32G8X24_TYPELESS | DXGI_FORMAT_D32_FLOAT_S8X24_UINT => {
                DXGI_FORMAT_X32_TYPELESS_G8X24_UINT
            }
            DXGI_FORMAT_R24G8_TYPELESS | DXGI_FORMAT_D24_UNORM_S8_UINT => {
                DXGI_FORMAT_X24_TYPELESS_G8_UINT
            }
            _ => {
                static MISSING: Once = Once::new();
                MISSING.call_once(|| tracing::info!("frame generation: no stencil in FSR's depth copy, using Native's usual inputs"));
                return Ok(None);
            }
        };
        let size = said.render;
        if said.vectors_size != size
            || [original, depth, motion]
                .iter()
                .any(|d| d.Width < u64::from(size[0]) || d.Height < size[1])
        {
            return Ok(None);
        }
        let motion = match passes::plain(motion.Format) {
            format @ (DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R32G32_FLOAT) => format,
            _ => return Ok(None),
        };
        let mut device = None;
        // SAFETY: plain query.
        unsafe { copies.depth.GetDevice(&mut device) }
            .map_err(crate::d3d::err("the card of FSR's depth"))?;
        let device = device.ok_or("no card for FSR's depth")?;
        if self.passes.is_empty() {
            self.passes = CODE
                .iter()
                .map(|code| Pass::new(&device, code, 14, 5, 5))
                .collect::<Result<_, _>>()?;
        }
        let key = (size, motion);
        let i = if let Some(i) = self.images.iter().position(|images| images.key == key) {
            i
        } else {
            self.images.push(Images::new(&device, key)?);
            self.images.len() - 1
        };
        let images = &self.images[i];
        let before = previous.filter(|(was, _, _)| *was == i && !work.reset);
        let now = before.map_or(0, |(_, light, _)| 1 - light);
        let picture_format = match picture.Format {
            srgb @ (DXGI_FORMAT_R8G8B8A8_UNORM_SRGB | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB) => srgb,
            format => passes::plain(format),
        };
        let [sx, sy] = scale(said);
        // Stable takes the whole interface-free picture. Native supplies that same view before it adds the interface.
        let settings = [
            size[0],
            size[1],
            sx.to_bits(),
            sy.to_bits(),
            u32::from(said.inverted),
            u32::from(before.is_some()),
            u32::from(picture_format == DXGI_FORMAT_R16G16B16A16_FLOAT),
            zoom(before.map(|(_, _, fov)| fov), said.fov).to_bits(),
            0,
            0,
            1.0f32.to_bits(),
            1.0f32.to_bits(),
            6.0f32.to_bits(),
            1,
        ];
        let reads = [
            Some((&copies.depth, stencil)),
            Some((vectors_in, motion)),
            Some((depth_in, passes::plain(depth.Format))),
            Some((work.picture, picture_format)),
            Some((&images.light[1 - now], DXGI_FORMAT_R16_FLOAT)),
        ];
        let writes = [
            (&images.scratch[0], DXGI_FORMAT_R32_FLOAT),
            (&images.scratch[1], motion),
            (&images.light[now], DXGI_FORMAT_R16_FLOAT),
            (&images.mark, DXGI_FORMAT_R8_UINT),
            (&images.figures, DXGI_FORMAT_R32_UINT),
        ];
        let resources = [
            depth_in,
            vectors_in,
            work.picture,
            &images.light[1 - now],
            &copies.depth,
        ];
        // Without the preparation, the depth and stencil views share the same texture.
        let reads_at_home = &resources[..4 + usize::from(prepared.is_some())];
        let writes_at_home = writes.map(|(texture, _)| texture);
        let src = [&images.scratch[0], &images.scratch[1]];
        let dst = [&images.given[0], &images.given[1]];
        let (home, read, written) = (
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
        let (source, dest) = (
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_COPY_DEST,
        );
        let behind = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            ..Default::default()
        };
        // SAFETY: the open list starts with all textures at home. They remain alive with the frame or the context.
        unsafe {
            old(list, reads_at_home, home, read);
            old(list, &writes_at_home, home, written);
            for (pass, program) in self.passes.iter_mut().enumerate() {
                if pass == 5 && before.is_none() {
                    continue;
                }
                let groups = if pass == 0 || pass == 3 {
                    [1, 1]
                } else {
                    size.map(|n| n.div_ceil(8))
                };
                program.run(&device, list, &settings, &reads, &writes, groups);
                list.ResourceBarrier(std::slice::from_ref(&behind));
            }
            // Like Stable, hand the library copies without the UAV resource flag.
            old(list, &src, written, source);
            old(list, &dst, home, dest);
            for (to, from) in dst.into_iter().zip(src) {
                list.CopyResource(to, from);
            }
            old(list, &dst, dest, home);
            old(list, &src, source, home);
            old(
                list,
                &[&images.light[now], &images.mark, &images.figures],
                written,
                home,
            );
            old(list, reads_at_home, read, home);
        }
        self.previous = Some((i, now, said.fov));
        Ok(Some(images.given.clone()))
    }
}

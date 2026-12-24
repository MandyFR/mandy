//! The software adapter, for the tests of ray reconstruction's passes: a device and a list of ours,
//! textures filled from bytes, and what a pass wrote read back.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

use super::decode::{GROUP, Pass, READ, srv, uav};

pub(super) fn half(bits: u16) -> f32 {
    let (sign, exp, frac) = (f32::from(bits >> 15) * -2.0 + 1.0, i32::from((bits >> 10) & 0x1F), f32::from(bits & 0x3FF));
    match exp {
        0 => sign * frac * 2f32.powi(-24),
        31 if frac == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + frac / 1024.0) * 2f32.powi(exp - 15),
    }
}

/// `v` as half precision bits, for the values that are exact there.
pub(super) fn to_half(v: f32) -> u16 {
    if v.is_nan() {
        return 0x7E00;
    }
    if v == 0.0 {
        return 0;
    }
    let sign: u16 = if v < 0.0 { 0x8000 } else { 0 };
    let m = v.abs();
    let exp = m.log2().floor() as i32;
    assert!((-14..=15).contains(&exp), "{v}");
    let bits = sign | (((exp + 15) as u16) << 10) | (((m / 2f32.powi(exp) - 1.0) * 1024.0).round() as u16);
    assert_eq!(half(bits), v, "{v} is not exact in half precision");
    bits
}

/// The green, blue and alpha bytes the title keeps a normal in: octahedral, 12 bits a side.
pub(super) fn pack_normal(n: [f32; 3]) -> [u8; 3] {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    let mut e = [n[0] / l1, n[1] / l1];
    if n[2] < 0.0 {
        let sign = |v: f32| if v >= 0.0 { 1.0 } else { -1.0 };
        e = [(1.0 - e[1].abs()) * sign(e[0]), (1.0 - e[0].abs()) * sign(e[1])];
    }
    let q = e.map(|v| (((v * 0.5 + 0.5) * 4095.0).round() as u32).min(4095));
    [(q[0] & 0xFF) as u8, (((q[0] >> 8) & 0xF) | ((q[1] & 0xF) << 4)) as u8, (q[1] >> 4) as u8]
}

/// The software adapter, with a list of ours to record into, held by one test at a time ([`warp`]).
pub(super) struct Gpu {
    pub(super) device: ID3D12Device,
    queue: ID3D12CommandQueue,
    pub(super) list: ID3D12GraphicsCommandList,
    /// Kept alive with the list that records into it, and the upload buffers until the run.
    _allocator: ID3D12CommandAllocator,
    keep: Vec<ID3D12Resource>,
    /// (Last: let go once the rest is.)
    _one: std::sync::MutexGuard<'static, ()>,
}

/// The software adapter where there is one, for the caller alone until it lets it go: the adapter falls where
/// two make their shaders at once (`crate::cardwrite::tests::one_device_test`). A test that has it and asks again
/// waits for itself.
pub(super) fn warp() -> Option<Gpu> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, IDXGIAdapter, IDXGIFactory4};
    let one = crate::cardwrite::tests::one_device_test();
    // SAFETY: plain creation calls on the software adapter, where there is one.
    unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(Default::default()).ok()?;
        let adapter = factory.EnumWarpAdapter::<IDXGIAdapter>().ok()?;
        let mut device: Option<ID3D12Device> = None;
        D3D12CreateDevice(&adapter, windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0, &mut device).ok()?;
        let device = device?;
        let queue = device
            .CreateCommandQueue::<ID3D12CommandQueue>(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
            .ok()?;
        let allocator = device.CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
        let list = device
            .CreateCommandList::<_, _, ID3D12GraphicsCommandList>(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None::<&ID3D12PipelineState>)
            .ok()?;
        Some(Gpu { device, queue, list, _allocator: allocator, keep: Vec::new(), _one: one })
    }
}

impl Gpu {
    pub(super) fn buffer(&mut self, bytes: u64, kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: bytes,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation into our own out value.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.unwrap();
        made.unwrap()
    }

    pub(super) fn texture(&mut self, size: [u32; 2], format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(size[0]),
            Height: size[1],
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: flags,
            ..Default::default()
        };
        let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
        let mut made: Option<ID3D12Resource> = None;
        // SAFETY: a plain creation into our own out value.
        unsafe { self.device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut made) }.unwrap();
        made.unwrap()
    }

    /// A texture of `format` holding `bytes` (`bpp` a pixel), readable by a compute shader.
    pub(super) fn input(&mut self, size: [u32; 2], format: DXGI_FORMAT, bpp: usize, bytes: &[u8]) -> ID3D12Resource {
        assert_eq!(bytes.len(), size[0] as usize * size[1] as usize * bpp);
        let texture = self.texture(size, format, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);
        let pitch = (size[0] as usize * bpp).next_multiple_of(256);
        let upload = self.buffer((pitch * size[1] as usize) as u64, D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ);
        // SAFETY: the buffer is mapped for its own length, written inside it, unmapped; the
        // copy is of resources of ours that live through the run.
        unsafe {
            let mut at = std::ptr::null_mut();
            upload.Map(0, None, Some(&mut at)).unwrap();
            for (y, row) in bytes.chunks(size[0] as usize * bpp).enumerate() {
                std::ptr::copy_nonoverlapping(row.as_ptr(), at.cast::<u8>().add(y * pitch), row.len());
            }
            upload.Unmap(0, None);
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&upload),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: 0,
                        Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                            Format: format,
                            Width: size[0],
                            Height: size[1],
                            Depth: 1,
                            RowPitch: pitch as u32,
                        },
                    },
                },
            };
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: std::mem::transmute_copy(&texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
            };
            self.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            self.list.ResourceBarrier(&[crate::host::transition(&texture, D3D12_RESOURCE_STATE_COPY_DEST, READ)]);
        }
        self.keep.push(upload);
        texture
    }

    /// Closes the list, runs it and waits for it.
    pub(super) fn run(&mut self) {
        // SAFETY: the list is closed, run and waited for on a fence and an event of ours.
        unsafe {
            self.list.Close().unwrap();
            let fence = self.device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let lists = [Some(self.list.cast::<ID3D12CommandList>().unwrap())];
            self.queue.ExecuteCommandLists(&lists);
            self.queue.Signal(&fence, 1).unwrap();
            let event = windows::Win32::System::Threading::CreateEventW(None, false, false, windows::core::PCWSTR::null()).unwrap();
            fence.SetEventOnCompletion(1, event).unwrap();
            windows::Win32::System::Threading::WaitForSingleObject(event, 60_000);
            let _ = windows::Win32::Foundation::CloseHandle(event);
            assert_eq!(fence.GetCompletedValue(), 1, "the work did not finish");
        }
    }
}

impl Gpu {
    /// Runs `pass` over `size` pixels, with the root constants `words`, over views of `inputs` (null
    /// ones where there is no texture) and textures of `outputs` made here, all 0.25 before it: what
    /// they hold behind it, by pixel (0 in the channels a format has not).
    pub(super) fn dispatch(
        &mut self,
        pass: &Pass,
        words: &[u32],
        size: [u32; 2],
        inputs: &[(Option<&ID3D12Resource>, DXGI_FORMAT)],
        outputs: &[DXGI_FORMAT],
    ) -> Vec<Vec<[f32; 4]>> {
        let unordered = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let outs: Vec<ID3D12Resource> =
            outputs.iter().map(|&f| self.texture(size, f, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, unordered)).collect();
        let mut backs = Vec::new();
        // SAFETY: an open list of ours; views of our live textures in a heap of ours that lives
        // through the run.
        let heap = unsafe {
            let heap = self
                .device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: (inputs.len() + outputs.len()) as u32,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            let step = self.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
            let cpu = heap.GetCPUDescriptorHandleForHeapStart();
            let at = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + i * step };
            for (i, (texture, format)) in inputs.iter().enumerate() {
                self.device.CreateShaderResourceView(*texture, Some(&srv(*format)), at(i));
            }
            // (A clear names a view the card reads, and one in a heap it does not.)
            let clears = self
                .device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: outputs.len() as u32,
                    ..Default::default()
                })
                .unwrap();
            let l = &self.list;
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            for (i, (out, format)) in outs.iter().zip(outputs).enumerate() {
                let aside = D3D12_CPU_DESCRIPTOR_HANDLE { ptr: clears.GetCPUDescriptorHandleForHeapStart().ptr + i * step };
                let seen = heap.GetGPUDescriptorHandleForHeapStart().ptr + ((inputs.len() + i) * step) as u64;
                for view in [at(inputs.len() + i), aside] {
                    self.device.CreateUnorderedAccessView(out, None::<&ID3D12Resource>, Some(&uav(*format)), view);
                }
                l.ClearUnorderedAccessViewFloat(D3D12_GPU_DESCRIPTOR_HANDLE { ptr: seen }, aside, out, &[0.25; 4], &[]);
            }
            l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]);
            l.SetComputeRootSignature(&pass.root);
            l.SetPipelineState(&pass.pso);
            l.SetComputeRoot32BitConstants(0, words.len() as u32, words.as_ptr().cast(), 0);
            l.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
            l.Dispatch(size[0].div_ceil(GROUP), size[1].div_ceil(GROUP), 1);
            heap
        };
        for (out, format) in outs.iter().zip(outputs) {
            backs.push(self.back(out, unordered, size, *format));
        }
        self.run();
        drop(heap);
        backs.iter().map(Back::read).collect()
    }

    /// Records the copy of `texture`, in `state`, into a buffer to be read once the list has run.
    fn back(&mut self, texture: &ID3D12Resource, state: D3D12_RESOURCE_STATES, size: [u32; 2], format: DXGI_FORMAT) -> Back {
        let (channels, bytes) = match format {
            DXGI_FORMAT_R16_FLOAT => (1, 2),
            DXGI_FORMAT_R16G16_FLOAT => (2, 2),
            DXGI_FORMAT_R32G32_FLOAT => (2, 4),
            DXGI_FORMAT_R16G16B16A16_FLOAT => (4, 2),
            other => panic!("{other:?}"),
        };
        let pitch = (size[0] as usize * channels * bytes).next_multiple_of(256);
        let buffer = self.buffer((pitch * size[1] as usize) as u64, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: the same pointer, not counted: a copy location does not own its resource.
            pResource: unsafe { std::mem::transmute_copy(&buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                    Offset: 0,
                    Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: format, Width: size[0], Height: size[1], Depth: 1, RowPitch: pitch as u32 },
                },
            },
        };
        // SAFETY: an open list of ours; a live texture and a buffer that holds its rows.
        unsafe {
            self.list.ResourceBarrier(&[crate::host::transition(texture, state, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            self.list.CopyTextureRegion(&to, 0, 0, 0, &super::water::whole(texture), None);
        }
        Back { buffer, size, pitch, channels, bytes }
    }
}

impl Gpu {
    /// Runs the list and reads `textures` back, each in its state, `bpp` bytes a texel.
    pub(super) fn bytes<const N: usize>(
        &mut self,
        textures: [(&ID3D12Resource, D3D12_RESOURCE_STATES); N],
        size: [u32; 2],
        bpp: usize,
    ) -> [Vec<u8>; N] {
        let backs = textures.map(|(texture, state)| {
            let pitch = (size[0] as usize * bpp).next_multiple_of(256);
            let bytes = (pitch * size[1] as usize) as u64;
            let buffer = self.buffer(bytes, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST);
            // SAFETY: an open list of ours; a live texture, and a buffer that holds its rows.
            unsafe {
                self.list.ResourceBarrier(&[crate::host::transition(texture, state, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                let to = D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(&buffer),
                    Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                    Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                        PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                            Offset: 0,
                            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                                Format: texture.GetDesc().Format,
                                Width: size[0],
                                Height: size[1],
                                Depth: 1,
                                RowPitch: pitch as u32,
                            },
                        },
                    },
                };
                self.list.CopyTextureRegion(&to, 0, 0, 0, &super::water::whole(texture), None);
            }
            (buffer, pitch)
        });
        self.run();
        backs.map(|(buffer, pitch)| {
            let mut at = std::ptr::null_mut();
            // SAFETY: the buffer is mapped for its own length and read inside it.
            unsafe {
                buffer.Map(0, None, Some(&mut at)).unwrap();
                let rows = std::slice::from_raw_parts(at.cast::<u8>(), pitch * size[1] as usize);
                let out = rows.chunks(pitch).flat_map(|row| row[..size[0] as usize * bpp].to_vec()).collect();
                buffer.Unmap(0, None);
                out
            }
        })
    }
}

struct Back {
    buffer: ID3D12Resource,
    size: [u32; 2],
    pitch: usize,
    channels: usize,
    bytes: usize,
}

impl Back {
    fn read(&self) -> Vec<[f32; 4]> {
        let mut at = std::ptr::null_mut();
        // SAFETY: the buffer is mapped for its own length and read inside it.
        unsafe {
            self.buffer.Map(0, None, Some(&mut at)).unwrap();
            let bytes = std::slice::from_raw_parts(at.cast::<u8>(), self.pitch * self.size[1] as usize);
            let value = |i: usize, c: usize| {
                let [x, y] = [i % self.size[0] as usize, i / self.size[0] as usize];
                let from = &bytes[y * self.pitch + (x * self.channels + c) * self.bytes..];
                match self.bytes {
                    2 => half(u16::from_le_bytes([from[0], from[1]])),
                    _ => f32::from_le_bytes([from[0], from[1], from[2], from[3]]),
                }
            };
            let out = (0..(self.size[0] * self.size[1]) as usize)
                .map(|i| std::array::from_fn(|c| if c < self.channels { value(i, c) } else { 0.0 }))
                .collect();
            self.buffer.Unmap(0, None);
            out
        }
    }
}

/// (Without the lock the second has it at once, and the whole test program ends now and then.)
#[test]
fn the_software_adapter_is_one_test_s_at_a_time() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let Some(first) = warp() else {
        eprintln!("no WARP adapter: not tested");
        return;
    };
    let let_go = AtomicBool::new(false);
    std::thread::scope(|s| {
        let second = s.spawn(|| warp().map(|_| let_go.load(SeqCst)));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let_go.store(true, SeqCst);
        drop(first);
        assert_eq!(second.join().unwrap(), Some(true), "the second had it while the first did");
    });
}

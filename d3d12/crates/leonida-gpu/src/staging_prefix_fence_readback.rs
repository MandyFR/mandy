use super::{BLOCK, REST, STAGING, StagingPiece, Upload, lock, staging};
use crate::host::Host;
use std::path::Path;
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::*;

const PREFIX: usize = 512;
const EXPANDED: usize = 1536;
const NEIGHBOR: usize = 512;

#[test]
#[ignore = "requires an isolated native D3D12 technical slot"]
fn staging_prefix_and_neighbor_after_graphics_fence() {
    let host = crate::host::host().expect("native D3D12 device");
    let warp = crate::switch::on("LEONIDA_D3D12_WARP");
    let vendor = if warp { 0x1414 } else { 0x10de };
    assert_eq!(host.adapter_vendor_id(), Some(vendor), "requested D3D12 adapter");

    let fence: ID3D12Fence = unsafe {
        // This fixture owns the fence and signals it only on the graphics queue.
        host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).expect("graphics readback fence")
    };
    let (upload, mapped) = host.upload_buffer(BLOCK).expect("synthetic staging block");
    // The test alone owns the mapping. Mark the unused suffix so a full clear fails.
    unsafe { mapped.write_bytes(0x5c, EXPANDED + NEIGHBOR) };
    {
        let mut pool = lock(&STAGING);
        assert_eq!(pool.blocks(), 0, "use a fresh test process");
        pool.add(Upload(upload.clone(), mapped), 0);
    }

    let (old, resource, offset, old_bytes) = staging(host, PREFIX as u64).expect("old prefix");
    assert_eq!((offset, &resource), (0, &upload));
    // The old staging piece owns exactly this mapped range.
    unsafe { old_bytes.write_bytes(0xa5, PREFIX) };
    let old_data = read_after_fence(host, &fence, 1, &resource, offset, PREFIX);
    assert_eq!(old_data, [0xa5; PREFIX]);
    save_sample("seed.gpu.bin", &old_data);
    release_for_reuse(old);

    let (expanded, resource, offset, expanded_bytes) =
        staging(host, EXPANDED as u64).expect("expanded staging allocation");
    assert_eq!((offset, &resource), (0, &upload));
    let prefix_data = read_after_fence(host, &fence, 2, &resource, offset, EXPANDED);
    save_sample("prefix.gpu.bin", &prefix_data);
    assert_eq!(&prefix_data[..PREFIX], &[0; PREFIX], "clear the reused prefix");
    assert_eq!(&prefix_data[PREFIX..], &[0x5c; EXPANDED - PREFIX], "preserve the untouched tail");

    let (neighbor, adjacent, neighbor_at, neighbor_bytes) =
        staging(host, NEIGHBOR as u64).expect("live neighbor");
    assert_eq!((neighbor_at, &adjacent), (EXPANDED as u64, &upload));
    // The two live mappings are disjoint and the previous GPU readback completed.
    unsafe {
        expanded_bytes.write_bytes(0xb6, EXPANDED);
        neighbor_bytes.write_bytes(0xe7, NEIGHBOR);
    }
    release_for_reuse(expanded);

    let (reused, resource, offset, _) = staging(host, EXPANDED as u64).expect("reuse beside neighbor");
    assert_eq!((offset, &resource), (0, &upload));
    let neighbor_data =
        read_after_fence(host, &fence, 3, &resource, offset, EXPANDED + NEIGHBOR);
    save_sample("neighbor.gpu.bin", &neighbor_data);
    assert_eq!(&neighbor_data[..EXPANDED], &[0; EXPANDED]);
    assert_eq!(&neighbor_data[EXPANDED..], &[0xe7; NEIGHBOR], "preserve the live neighbor");
    drop((reused, neighbor));

    println!("staging_prefix_fence vendor={vendor:04x} fences=1,2,3 seed=512 prefix_zero=512 tail_preserved=1024 second_zero=1536 neighbor_preserved=512");
}

fn release_for_reuse(piece: StagingPiece) {
    // Drop follows the normal free-range policy. The next allocation reclaims it.
    drop(piece);
    std::thread::sleep(Duration::from_millis(REST + 20));
}

fn read_after_fence(
    host: &Host,
    fence: &ID3D12Fence,
    value: u64,
    input: &ID3D12Resource,
    offset: u64,
    length: usize,
) -> Vec<u8> {
    let output = host.read_back_buffer(length as u64).expect("readback buffer");
    let list = host.new_list().expect("graphics command list");
    // The caller holds the input and both copy spans are inside their buffers.
    unsafe { list.list.CopyBufferRegion(&output, 0, input, offset, length as u64) };
    list.close();
    host.execute_sync_internal(&list);
    // The signal follows the preceding copy on the same queue. Map only once it completes.
    unsafe {
        host.queue().Signal(fence, value).expect("signal the graphics queue");
        fence.SetEventOnCompletion(value, HANDLE::default()).expect("wait for the readback fence");
        assert_eq!(fence.GetCompletedValue(), value, "graphics fence completed");
        let mut mapped = std::ptr::null_mut();
        output.Map(0, Some(&D3D12_RANGE { Begin: 0, End: length }), Some(&mut mapped))
            .expect("map readback");
        assert!(!mapped.is_null());
        let data = std::slice::from_raw_parts(mapped.cast::<u8>(), length).to_vec();
        output.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        data
    }
}

fn save_sample(name: &str, data: &[u8]) {
    let root = std::env::var_os("LEONIDA_STAGING_PREFIX_READBACK_DIR").expect("readback directory");
    std::fs::write(Path::new(&root).join(name), data).expect("save the synthetic readback");
}

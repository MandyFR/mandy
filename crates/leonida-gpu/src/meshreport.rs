//! The mesh count report (diagnostics builds, `LEONIDA_MESH_EXACT=report` or `verify`, `leonida_shader::emit::mesh_exact`):
//! how many vertices and primitives the title's mesh programs send, beside the maxima they
//! declare, and in `verify` what the program's own counts would leave out (must be 0).
//!
//! Thread 0 of each group adds its counts to one of a few buckets of a buffer every view heap
//! shows at one slot (`leonida_shader::emit::mesh_report_slot`, [`show`]; the loop report's slot,
//! which then is not shown). The buffer lies in memory the CPU maps: [`report`], with the
//! diagnostics report, sums the buckets and says what was added since the last one. The counts
//! wrap at 2^32, which the differences allow for.

use std::sync::{Mutex, OnceLock};

use leonida_shader::emit::{MESH_REPORT_BUCKETS, MESH_REPORT_DWORDS, mesh_report_cell as cell};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::host::host;
use crate::hostmem::Pool;

const BUCKETS: usize = MESH_REPORT_BUCKETS as usize;
const STRIDE: usize = MESH_REPORT_DWORDS as usize;
const CELLS: usize = cell::USED as usize;

struct Made {
    buffer: ID3D12Resource,
    data: usize,
}

// SAFETY: D3D12 objects are free-threaded; `data` is a persistent mapping.
unsafe impl Send for Made {}
// SAFETY: as above.
unsafe impl Sync for Made {}

static MADE: OnceLock<Option<Made>> = OnceLock::new();

/// Whether translations add to the report.
pub(crate) fn on() -> bool {
    leonida_shader::emit::mesh_exact().counts()
}

/// Shows the report's buffer in view heap `heap` at `slot`.
pub(crate) fn show(heap: &crate::descriptor::host::HostHeap, slot: u32) {
    let bytes = (BUCKETS * STRIDE * 4) as u64;
    let made = MADE.get_or_init(|| {
        let (buffer, data) = host()?.shared_buffer(Pool::Diagnostics, bytes)?;
        crate::host::name(&buffer, || "mesh count report".into());
        tracing::info!(
            slot,
            mode = leonida_shader::emit::mesh_exact().name(),
            "mesh count report: the maxima stay live, the programs' own counts are added up (LEONIDA_MESH_EXACT)"
        );
        Some(Made { buffer, data: data as usize })
    });
    if let Some(made) = made {
        heap.raw_uav_at(slot, &made.buffer, 0, bytes);
    }
}

/// What each bucket held at the last report.
static LAST: Mutex<[[u32; CELLS]; BUCKETS]> = Mutex::new([[0; CELLS]; BUCKETS]);

/// What was added to each cell between `last` and `now`, over every bucket.
fn added(last: &[[u32; CELLS]; BUCKETS], now: &[[u32; CELLS]; BUCKETS]) -> [u64; CELLS] {
    std::array::from_fn(|c| last.iter().zip(now).map(|(l, n)| u64::from(n[c].wrapping_sub(l[c]))).sum())
}

/// Says what the mesh programs counted since the last report, and the translation's tally
/// by class.
pub(crate) fn report() {
    let Some(Some(made)) = MADE.get() else { return };
    let data = made.data as *const u32;
    let now: [[u32; CELLS]; BUCKETS] = std::array::from_fn(|b| {
        // SAFETY: the mapping of BUCKETS * STRIDE dwords; each is read whole.
        std::array::from_fn(|c| unsafe { data.add(b * STRIDE + c).read_volatile() })
    });
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let n = added(&last, &now);
    *last = now;
    drop(last);
    let of = |c: u32| n[c as usize];
    let share = |x: u64, y: u64| if y == 0 { 0.0 } else { 100.0 * x as f64 / y as f64 };
    tracing::info!(
        groups = of(cell::GROUPS),
        vertices = of(cell::VERTICES),
        vertices_declared = of(cell::VERTICES_DECLARED),
        vertices_used = format_args!("{:.1} %", share(of(cell::VERTICES), of(cell::VERTICES_DECLARED))),
        primitives = of(cell::PRIMITIVES),
        primitives_declared = of(cell::PRIMITIVES_DECLARED),
        primitives_used = format_args!("{:.1} %", share(of(cell::PRIMITIVES), of(cell::PRIMITIVES_DECLARED))),
        groups_without_counts = of(cell::FALLBACK_GROUPS),
        "  mesh count report"
    );
    let wrong = [cell::OVER_MAX, cell::UNEQUAL, cell::CUT_PRIMITIVES, cell::CUT_VERTICES, cell::CUT_INDICES].map(of);
    if wrong != [0; 5] {
        let [over_max, unequal, cut_primitives, cut_vertices, cut_indices] = wrong;
        tracing::warn!(over_max, unequal, cut_primitives, cut_vertices, cut_indices, "  mesh count report: must all be 0");
    }
    if let Some(line) = leonida_shader::emit::mesh_exact_summary() {
        tracing::info!("  {line}");
    }
}

#[cfg(test)]
#[test]
fn additions_are_counted_over_every_bucket_and_past_2_32() {
    let mut last = [[0u32; CELLS]; BUCKETS];
    let mut now = last;
    last[3][1] = u32::MAX - 1;
    now[3][1] = 3;
    now[7][1] = 10;
    now[7][0] = 2;
    let n = added(&last, &now);
    assert_eq!((n[0], n[1], n[2]), (2, 15, 0));
}

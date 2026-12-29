//! The alias pool's layout that keeps on the host what the console keeps of
//! two members sharing a page (`crate::poolheap`, "What a member keeps").
//!
//! - `LEONIDA_ALIAS_OVERLAP_LIMIT`: two members overlap in the heap by no
//!   more than the title bytes they have in common, scaled to the host
//!   copies' sizes. In tiles, a tile is shared only as the page both cover
//!   whole, and a copy's tiles past its pages are its own; placed, the packer
//!   is bound by the bytes.
//! - `LEONIDA_ALIAS_HDR_APART`: of two writable 2D textures of different HDR
//!   formats that do not lie on the same whole pages in the same order, the
//!   smaller shares with no member at all.
//!
//! Both are off unless asked for: the formats kept on their own
//! (`LEONIDA_ALIAS_OWN`) take the same fringes away for less memory.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT,
};

use super::{PAGE, Span};

/// Which of the two rules hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rules {
    pub(super) limit: bool,
    pub(super) hdr: bool,
}

impl Rules {
    pub(super) fn any(self) -> bool {
        self.limit || self.hdr
    }

    pub(super) fn current() -> Self {
        Self { limit: crate::perf_flags::alias_overlap_limit(), hdr: crate::perf_flags::alias_hdr_apart() }
    }
}

/// A member as this layout sees it.
pub(super) struct Item<'a> {
    pub(super) address: usize,
    pub(super) desc: D3D12_RESOURCE_DESC,
    /// Its title bytes.
    pub(super) bytes: u64,
    pub(super) size: u64,
    pub(super) alignment: u64,
    pub(super) heap: usize,
    /// In tiles: placed whole, not reserved.
    pub(super) whole: bool,
    /// The title's page under each of its tiles (`super::page_slots`).
    pub(super) pages: &'a [Option<[usize; 2]>],
    /// Its title bytes on each page mapped under it, in address order.
    pub(super) spans: &'a [Span],
}

/// The layout made.
pub(super) struct Laid {
    /// Each member's offset (of one in tiles, 0).
    pub(super) offsets: Vec<u64>,
    /// In tiles, the heap tiles of each reserved member.
    pub(super) maps: Vec<Option<Vec<u32>>>,
    /// Each heap's top and alignment.
    pub(super) tops: Vec<(u64, u64)>,
    /// Members kept on their own for their HDR format.
    pub(super) isolated: usize,
    /// Members whose copy must have exactly the tiles laid out: they share
    /// them whole with a texture of another HDR format.
    pub(super) exact: Vec<bool>,
}

/// The layout of `items` under `rules`, in tiles or placed in `heaps` heaps.
/// `shares` says who shares a page, and at the end who may share memory.
pub(super) fn lay_out(items: &[Item], shares: &mut [Vec<bool>], rules: Rules, tiled: bool, heaps: usize) -> Laid {
    let n = items.len();
    let descs: Vec<D3D12_RESOURCE_DESC> = items.iter().map(|o| o.desc).collect();
    let sizes: Vec<u64> = items.iter().map(|o| o.size).collect();
    // (A place without a page is covered by nobody: its tile is its own.)
    let pages_of: Vec<Vec<[usize; 2]>> =
        items.iter().map(|o| o.pages.iter().map(|p| p.unwrap_or_default()).collect()).collect();
    let covered: Vec<Vec<bool>> = items.iter().map(|o| covered_pages(o.pages, o.spans)).collect();
    let mut isolated = if rules.hdr { isolate(&descs, &sizes, &pages_of, &covered, shares) } else { 0 };
    let max_overlap: Option<Vec<Vec<u64>>> = rules.limit.then(|| {
        let spans: Vec<&[Span]> = items.iter().map(|o| o.spans).collect();
        let common = common_bytes(&spans);
        let allowed = |i: usize, j: usize| {
            allowed_overlap(common[i][j], items[i].bytes, sizes[i], items[j].bytes, sizes[j])
        };
        (0..n).map(|i| (0..n).map(|j| if shares[i][j] { allowed(i, j) } else { 0 }).collect()).collect()
    });
    let alignment = |of: &mut dyn Iterator<Item = u64>| of.max().unwrap_or(PAGE as u64);
    loop {
        let (offsets, maps, tops) = if tiled {
            let whole: Vec<bool> = items.iter().map(|o| o.whole).collect();
            let sized: Vec<(u64, u64)> = items.iter().map(|o| (o.size, o.alignment)).collect();
            let budget: Vec<Vec<u32>> = match &max_overlap {
                Some(allowed) => allowed
                    .iter()
                    .map(|row| row.iter().map(|&b| u32::try_from(b / PAGE as u64).unwrap_or(u32::MAX)).collect())
                    .collect(),
                None => vec![vec![u32::MAX; n]; n],
            };
            let tiles = Tiles { whole: &whole, pages_of: &pages_of, covered: &covered, shares, budget: &budget };
            let (offsets, maps, top) = tile_layout(&sized, &tiles);
            let mut tops = vec![(0, PAGE as u64); heaps];
            tops[0] = (top * PAGE as u64, alignment(&mut items.iter().filter(|o| o.whole).map(|o| o.alignment)));
            (offsets, maps, tops)
        } else {
            let blocks: Vec<(u64, u64, usize, usize)> =
                items.iter().map(|o| (o.size, o.alignment, o.heap, o.address)).collect();
            let (offsets, placed, _) = pack_alias_heaps(&blocks, shares, max_overlap.as_deref(), heaps);
            let tops = placed
                .iter()
                .map(|there| {
                    (
                        there.iter().map(|p| p.1).max().unwrap_or(0),
                        alignment(&mut there.iter().map(|p| items[p.2].alignment)),
                    )
                })
                .collect();
            (offsets, vec![None; n], tops)
        };
        // A pair that covers the same pages may still have been laid out on
        // parts of each other, for what shares with one of them alone.
        let more = if rules.hdr {
            keep_apart(&descs, &sizes, shares, |i, j| match (&maps[i], &maps[j]) {
                (Some(a), Some(b)) => partly_shared(a, b),
                (None, None) => {
                    partly_placed((items[i].heap, offsets[i], sizes[i]), (items[j].heap, offsets[j], sizes[j]))
                }
                _ => false,
            })
        } else {
            0
        };
        if more == 0 {
            let exact = (0..n)
                .map(|i| rules.hdr && (0..n).any(|j| shares[i][j] && cross_format_hdr(&descs[i], &descs[j])))
                .collect();
            return Laid { offsets, maps, tops, isolated, exact };
        }
        isolated += more;
    }
}

fn isolate(
    descs: &[D3D12_RESOURCE_DESC],
    sizes: &[u64],
    pages_of: &[Vec<[usize; 2]>],
    covered: &[Vec<bool>],
    shares: &mut [Vec<bool>],
) -> usize {
    let cover = |i: usize| Cover { pages: &pages_of[i], covered: &covered[i], host: sizes[i] };
    keep_apart(descs, sizes, shares, |i, j| !fully_overlapping(&cover(i), &cover(j)))
}

fn keep_apart(
    descs: &[D3D12_RESOURCE_DESC],
    sizes: &[u64],
    shares: &mut [Vec<bool>],
    partial: impl Fn(usize, usize) -> bool,
) -> usize {
    let n = descs.len();
    let mut apart = vec![false; n];
    for i in 0..n {
        for j in (i + 1)..n {
            if shares[i][j] && cross_format_hdr(&descs[i], &descs[j]) && partial(i, j) {
                apart[if sizes[i] <= sizes[j] { i } else { j }] = true;
            }
        }
    }
    for i in (0..n).filter(|&i| apart[i]) {
        for j in 0..n {
            shares[i][j] = false;
            shares[j][i] = false;
        }
    }
    apart.iter().filter(|&&a| a).count()
}

fn cross_format_hdr(a: &D3D12_RESOURCE_DESC, b: &D3D12_RESOURCE_DESC) -> bool {
    let rw = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let hdr_rw = |d: &D3D12_RESOURCE_DESC| {
        d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && (d.Flags & rw).0 != 0
            && matches!(d.Format, DXGI_FORMAT_R11G11B10_FLOAT | DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R32G32B32A32_FLOAT)
    };
    a.Format != b.Format && hdr_rw(a) && hdr_rw(b)
}

struct Cover<'a> {
    pages: &'a [[usize; 2]],
    covered: &'a [bool],
    host: u64,
}

fn fully_overlapping(a: &Cover, b: &Cover) -> bool {
    let whole = |c: &Cover| {
        c.covered.len() == c.pages.len() && c.covered.iter().all(|&on| on) && c.host == c.pages.len() as u64 * PAGE as u64
    };
    a.pages == b.pages && whole(a) && whole(b)
}

fn partly_shared(a: &[u32], b: &[u32]) -> bool {
    a != b && a.iter().any(|t| b.contains(t))
}

fn partly_placed((heap_a, at_a, size_a): (usize, u64, u64), (heap_b, at_b, size_b): (usize, u64, u64)) -> bool {
    heap_a == heap_b && (at_a, size_a) != (at_b, size_b) && at_a < at_b + size_b && at_b < at_a + size_a
}

/// Which of a member's places it covers whole: only there may another member
/// go on its tile. Of a page mapped twice, the first place is the one asked
/// (`spans` in address order): the page whole at the second does not make
/// the first one's tile whole.
fn covered_pages(pages: &[Option<[usize; 2]>], spans: &[Span]) -> Vec<bool> {
    pages
        .iter()
        .map(|&page| page.and_then(|page| spans.iter().find(|s| s.0 == page)).is_some_and(|&(_, lo, hi)| lo == 0 && hi == PAGE))
        .collect()
}

fn common_bytes(spans: &[&[Span]]) -> Vec<Vec<u64>> {
    let n = spans.len();
    let mut on_page: HashMap<[usize; 2], Vec<(usize, usize, usize)>> = HashMap::new();
    for (i, its) in spans.iter().enumerate() {
        for &(page, lo, hi) in its.iter() {
            on_page.entry(page).or_default().push((i, lo, hi));
        }
    }
    let mut common = vec![vec![0u64; n]; n];
    for there in on_page.values() {
        for &(i, a0, a1) in there {
            for &(j, b0, b1) in there {
                if i != j && a1.min(b1) > a0.max(b0) {
                    common[i][j] += (a1.min(b1) - a0.max(b0)) as u64;
                }
            }
        }
    }
    common
}

struct Tiles<'a> {
    whole: &'a [bool],
    pages_of: &'a [Vec<[usize; 2]>],
    covered: &'a [Vec<bool>],
    shares: &'a [Vec<bool>],
    budget: &'a [Vec<u32>],
}

struct TileHeap {
    on: Vec<Vec<usize>>,
    keyed: HashMap<[usize; 2], Vec<usize>>,
    used: Vec<Vec<u32>>,
}

impl TileHeap {
    fn joins(&self, t: usize, i: usize, rules: &Tiles, more: &HashMap<usize, u32>) -> bool {
        self.on[t].iter().all(|&j| {
            j != i && rules.shares[i][j] && self.used[i][j] + more.get(&j).copied().unwrap_or(0) < rules.budget[i][j]
        })
    }

    fn join(&mut self, t: usize, i: usize) {
        for k in 0..self.on[t].len() {
            let j = self.on[t][k];
            self.used[i][j] += 1;
            self.used[j][i] += 1;
        }
        self.on[t].push(i);
    }

    fn fresh(&mut self, i: usize, page: Option<[usize; 2]>) -> usize {
        self.on.push(vec![i]);
        let t = self.on.len() - 1;
        if let Some(page) = page {
            self.keyed.entry(page).or_default().push(t);
        }
        t
    }
}

fn tile_layout(sizes: &[(u64, u64)], rules: &Tiles) -> (Vec<u64>, Vec<Option<Vec<u32>>>, u64) {
    let tile = PAGE as u64;
    let n = sizes.len();
    let tiles_of = |i: usize| sizes[i].0.div_ceil(tile) as usize;
    let shared_page = |i: usize, k: usize| rules.pages_of[i].get(k).copied().filter(|_| rules.covered[i].get(k) == Some(&true));
    let mut heap = TileHeap { on: Vec::new(), keyed: HashMap::new(), used: vec![vec![0; n]; n] };
    let mut offsets = vec![0u64; n];
    let mut wholes: Vec<usize> = (0..n).filter(|&i| rules.whole[i]).collect();
    wholes.sort_by_key(|&i| (std::cmp::Reverse(sizes[i].0), i));
    for i in wholes {
        let (count, step) = (tiles_of(i), (sizes[i].1 / tile).max(1) as usize);
        let takes = |heap: &TileHeap, at: usize| {
            let mut more: HashMap<usize, u32> = HashMap::new();
            (0..count).all(|k| {
                let t = at + k;
                if heap.on.get(t).is_none_or(Vec::is_empty) {
                    return true;
                }
                let joins = shared_page(i, k).is_some_and(|p| heap.keyed.get(&p).is_some_and(|ts| ts.contains(&t)))
                    && heap.joins(t, i, rules, &more);
                if joins {
                    for &j in &heap.on[t] {
                        *more.entry(j).or_default() += 1;
                    }
                }
                joins
            })
        };
        let mut at = 0;
        while !takes(&heap, at) {
            at += step;
        }
        if heap.on.len() < at + count {
            heap.on.resize(at + count, Vec::new());
        }
        for k in 0..count {
            let t = at + k;
            if heap.on[t].is_empty() {
                heap.on[t].push(i);
                if let Some(page) = shared_page(i, k) {
                    heap.keyed.entry(page).or_default().push(t);
                }
            } else {
                heap.join(t, i);
            }
        }
        offsets[i] = at as u64 * tile;
    }
    let mut maps: Vec<Option<Vec<u32>>> = vec![None; n];
    let none = HashMap::new();
    for i in (0..n).filter(|&i| !rules.whole[i]) {
        let mut map = Vec::with_capacity(tiles_of(i));
        for k in 0..tiles_of(i) {
            let page = shared_page(i, k);
            let found = page.and_then(|p| heap.keyed.get(&p)?.iter().copied().find(|&t| heap.joins(t, i, rules, &none)));
            let t = match found {
                Some(t) => {
                    heap.join(t, i);
                    t
                }
                None => heap.fresh(i, page),
            };
            map.push(t as u32);
        }
        maps[i] = Some(map);
    }
    (offsets, maps, heap.on.len() as u64)
}

/// Evaluates one deterministic placement `(order, max_overlap_fit)` for
/// `items = [(size, alignment, heap, tie_key)]` under the strict overlap rule
/// (`i` and `j` may overlap iff `shares[i][j]` and the overlap does not exceed
/// `max_overlap[i][j]` when bounded), returning `(offsets, placed, total_heap_bytes)`.
fn pack_one_order(
    items: &[(u64, u64, usize, usize)],
    shares: &[Vec<bool>],
    max_overlap: Option<&[Vec<u64>]>,
    heaps_n: usize,
    order: &[usize],
    max_overlap_fit: bool,
) -> (Vec<u64>, Vec<Vec<(u64, u64, usize)>>, u64) {
    let mut placed: Vec<Vec<(u64, u64, usize)>> = vec![Vec::new(); heaps_n];
    let mut ends: Vec<Vec<u64>> = vec![vec![0]; heaps_n];
    let mut heap_top: Vec<u64> = vec![0; heaps_n];
    let mut offsets = vec![0u64; items.len()];
    for &i in order {
        let (size, alignment, heap, _) = items[i];
        let there = &mut placed[heap];
        let cur_top = heap_top[heap];
        let at = if !max_overlap_fit {
            ends[heap]
                .iter()
                .map(|&end| end.next_multiple_of(alignment))
                .find(|&at| {
                    there.iter().all(|&(from, to, j)| {
                        if to <= at || from >= at + size {
                            return true;
                        }
                        if !shares[i][j] {
                            return false;
                        }
                        match max_overlap {
                            Some(lim) => to.min(at + size) - from.max(at) <= lim[i][j],
                            None => true,
                        }
                    })
                })
                .unwrap_or(0)
        } else {
            let mut best: Option<(u64, u64, u64)> = None;
            let mut last_at = u64::MAX;
            for &end in &ends[heap] {
                let at = end.next_multiple_of(alignment);
                if at == last_at {
                    continue;
                }
                last_at = at;
                let end_at = at + size;
                let mut valid = true;
                let mut overlap = 0u64;
                for &(from, to, j) in there.iter() {
                    if to <= at || from >= end_at {
                        continue;
                    }
                    if !shares[i][j] {
                        valid = false;
                        break;
                    }
                    let ov = to.min(end_at) - from.max(at);
                    if let Some(lim) = max_overlap
                        && ov > lim[i][j]
                    {
                        valid = false;
                        break;
                    }
                    overlap += ov;
                }
                if !valid {
                    continue;
                }
                let new_top = cur_top.max(end_at);
                let better = match best {
                    None => true,
                    Some((b_top, b_ov, b_at)) => {
                        new_top < b_top
                            || (new_top == b_top && (overlap > b_ov || (overlap == b_ov && at < b_at)))
                    }
                };
                if better {
                    best = Some((new_top, overlap, at));
                }
            }
            best.map_or(0, |(_, _, at)| at)
        };
        offsets[i] = at;
        let end = at + size;
        there.push((at, end, i));
        heap_top[heap] = heap_top[heap].max(end);
        let ends = &mut ends[heap];
        if let Err(spot) = ends.binary_search(&end) {
            ends.insert(spot, end);
        }
    }
    let total_bytes: u64 = placed
        .iter()
        .map(|there| {
            let top = there
                .iter()
                .map(|p| p.1)
                .max()
                .unwrap_or(0)
                .max(PAGE as u64)
                .next_multiple_of(PAGE as u64);
            let align = there
                .iter()
                .map(|p| items[p.2].1)
                .max()
                .unwrap_or(PAGE as u64);
            top.next_multiple_of(align)
        })
        .sum();
    (offsets, placed, total_bytes)
}

/// The offsets of `items` (as [`pack_one_order`] has them) placed by size times how many others of their heap
/// each may not overlap, the largest first, each where the heap grows least and then where it lies over the most.
/// For the layout of a card without tiles: of the 639 members at 1080p, FSR Quality as a Series X, the heap is of
/// 643 MiB so, and of 685 with the largest first at the lowest offset. The other orders of [`pack_alias_heaps`]
/// take twice as much there and are left out.
pub(super) fn pack_by_conflicts(items: &[(u64, u64, usize, usize)], shares: &[Vec<bool>], heaps_n: usize) -> Vec<u64> {
    let apart_from = |i: usize| (0..items.len()).filter(|&j| j != i && items[j].2 == items[i].2 && !shares[i][j]).count() as u64;
    let mut order: Vec<(u64, usize)> = (0..items.len()).map(|i| (items[i].0.saturating_mul(apart_from(i) + 1), i)).collect();
    order.sort_by_key(|&(weight, i)| (std::cmp::Reverse(weight), items[i].3));
    let order: Vec<usize> = order.into_iter().map(|(_, i)| i).collect();
    pack_one_order(items, shares, None, heaps_n, &order, true).0
}

/// Packs alias-pool members across several fast deterministic orderings and
/// overlap-fit heuristics, returning the smallest valid layout alongside the
/// original greedy baseline's total byte size.
fn pack_alias_heaps(
    items: &[(u64, u64, usize, usize)],
    shares: &[Vec<bool>],
    max_overlap: Option<&[Vec<u64>]>,
    heaps_n: usize,
) -> (Vec<u64>, Vec<Vec<(u64, u64, usize)>>, u64) {
    let n = items.len();
    let mut size_order: Vec<usize> = (0..n).collect();
    size_order.sort_by_key(|&i| (std::cmp::Reverse(items[i].0), items[i].3));

    let baseline = pack_one_order(items, shares, max_overlap, heaps_n, &size_order, false);
    let baseline_bytes = baseline.2;
    if n <= 2 {
        return (baseline.0, baseline.1, baseline_bytes);
    }

    let mut conflict_weight = vec![0u64; n];
    let mut conflict_degree = vec![0u64; n];
    let mut sharing_degree = vec![0usize; n];
    for i in 0..n {
        let mut cw = 0u64;
        let mut cd = 0u64;
        let mut sd = 0usize;
        for j in 0..n {
            if i == j || items[i].2 != items[j].2 {
                continue;
            }
            let can_overlap = shares[i][j] && max_overlap.is_none_or(|lim| lim[i][j] > 0);
            if can_overlap {
                sd += 1;
            } else {
                cw = cw.saturating_add(items[j].0);
                cd += 1;
            }
        }
        conflict_weight[i] = cw;
        conflict_degree[i] = cd;
        sharing_degree[i] = sd;
    }

    let mut cw_order: Vec<usize> = (0..n).collect();
    cw_order.sort_by_key(|&i| (std::cmp::Reverse(conflict_weight[i]), std::cmp::Reverse(items[i].0), items[i].3));

    let mut pinned_order: Vec<usize> = (0..n).collect();
    pinned_order.sort_by_key(|&i| (sharing_degree[i], std::cmp::Reverse(items[i].0), items[i].3));

    let mut prod_order: Vec<usize> = (0..n).collect();
    prod_order.sort_by_key(|&i| (std::cmp::Reverse(items[i].0.saturating_mul(conflict_degree[i] + 1)), items[i].3));

    let mut best = baseline;
    for (order, max_ov) in [
        (&size_order, true),
        (&cw_order, false),
        (&cw_order, true),
        (&pinned_order, false),
        (&pinned_order, true),
        (&prod_order, true),
    ] {
        let cand = pack_one_order(items, shares, max_overlap, heaps_n, order, max_ov);
        if cand.2 < best.2 {
            best = cand;
        }
    }
    (best.0, best.1, baseline_bytes)
}

/// Maximum host byte overlap allowed between two alias-pool members that share `common`
/// console bytes, scaled to the smaller of each member's host size fraction.
fn allowed_overlap(common: u64, bytes_a: u64, size_a: u64, bytes_b: u64, size_b: u64) -> u64 {
    let scaled = |bytes: u64, size: u64| {
        (common.min(bytes) as u128 * size as u128 / bytes.max(1) as u128) as u64
    };
    scaled(bytes_a, size_a).min(scaled(bytes_b, size_b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_RESOURCE_FLAG_NONE};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8_UNORM;

    #[test]
    fn allowed_overlap_scales_common_console_bytes_to_host_size() {
        assert_eq!(allowed_overlap(1 << 20, 4 << 20, 4 << 20, 2 << 20, 3 << 20), 1 << 20);
        assert_eq!(allowed_overlap(0, 4 << 20, 4 << 20, 2 << 20, 2 << 20), 0);
        assert_eq!(allowed_overlap(2 << 20, 4 << 20, 4 << 20, 2 << 20, 2 << 20), 2 << 20);
    }

    #[test]
    fn multi_order_packer_respects_sharing_alignment_and_beats_or_matches_greedy() {
        let m = PAGE as u64;
        let items = vec![
            (4 * m, m, 0, 0x1000),
            (3 * m, m, 0, 0x2000),
            (3 * m, m, 0, 0x3000),
            (3 * m, m, 0, 0x4000),
            (3 * m, m, 0, 0x5000),
        ];
        let mut shares = vec![vec![false; 5]; 5];
        for (a, b) in [(0, 1), (0, 2), (1, 3), (2, 4), (3, 4)] {
            shares[a][b] = true;
            shares[b][a] = true;
        }
        let (offsets, placed, baseline) = pack_alias_heaps(&items, &shares, None, 1);
        let packed_top = placed[0].iter().map(|p| p.1).max().unwrap_or(0);
        assert!(packed_top <= baseline, "packed {packed_top} exceeded baseline {baseline}");
        for &(a_from, a_to, i) in &placed[0] {
            assert_eq!(offsets[i], a_from);
            assert_eq!(a_from % items[i].1, 0);
            for &(b_from, b_to, j) in &placed[0] {
                if i != j && a_from < b_to && b_from < a_to {
                    assert!(shares[i][j], "non-sharing items {i} and {j} overlapped");
                }
            }
        }
    }

    const T: u64 = PAGE as u64;

    fn xorshift(seed: u64) -> impl FnMut(u64) -> u64 {
        let mut seed = seed;
        move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        }
    }

    fn tiles_of_layout(sizes: &[(u64, u64)], whole: &[bool], offsets: &[u64], maps: &[Option<Vec<u32>>], top: u64) -> Vec<Vec<usize>> {
        let mut on: Vec<Vec<usize>> = vec![Vec::new(); top as usize];
        for i in 0..sizes.len() {
            if whole[i] {
                for t in offsets[i] / T..(offsets[i] + sizes[i].0).div_ceil(T) {
                    on[t as usize].push(i);
                }
            } else {
                for &t in maps[i].as_ref().expect("a tiled member's map") {
                    on[t as usize].push(i);
                }
            }
        }
        on
    }

    fn assert_tiles_shared_only_by_sharers(on: &[Vec<usize>], shares: &[Vec<bool>]) {
        for there in on {
            for &i in there {
                for &j in there {
                    assert!(i == j || shares[i][j], "members {i} and {j} share nothing yet lie on one tile");
                }
            }
        }
    }

    fn shares_of(pages_of: &[Vec<[usize; 2]>]) -> Vec<Vec<bool>> {
        let n = pages_of.len();
        (0..n).map(|i| (0..n).map(|j| i != j && pages_of[i].iter().any(|p| pages_of[j].contains(p))).collect()).collect()
    }

    /// A member's places, each with its page.
    fn mapped(pages: &[[usize; 2]]) -> Vec<Option<[usize; 2]>> {
        pages.iter().copied().map(Some).collect()
    }

    fn covered_all(pages_of: &[Vec<[usize; 2]>]) -> Vec<Vec<bool>> {
        pages_of.iter().map(|pages| vec![true; pages.len()]).collect()
    }

    fn unbounded(n: usize) -> Vec<Vec<u32>> {
        vec![vec![u32::MAX; n]; n]
    }

    fn layout(
        sizes: &[(u64, u64)],
        whole: &[bool],
        pages_of: &[Vec<[usize; 2]>],
        shares: &[Vec<bool>],
    ) -> (Vec<u64>, Vec<Option<Vec<u32>>>, u64) {
        let (covered, budget) = (covered_all(pages_of), unbounded(sizes.len()));
        tile_layout(sizes, &Tiles { whole, pages_of, covered: &covered, shares, budget: &budget })
    }

    fn assert_shared_tiles_hold_a_page_all_cover(
        on: &[Vec<usize>],
        pages_of: &[Vec<[usize; 2]>],
        covered: &[Vec<bool>],
    ) {
        let covers = |m: usize, p: &[usize; 2]| pages_of[m].iter().zip(&covered[m]).any(|(q, &full)| full && q == p);
        for there in on.iter().filter(|there| there.len() > 1) {
            assert!(
                pages_of[there[0]].iter().any(|p| there.iter().all(|&m| covers(m, p))),
                "a shared tile holds members with no fully covered common page: {there:?}"
            );
        }
    }

    fn pair_tiles(on: &[Vec<usize>], i: usize, j: usize) -> u32 {
        on.iter().filter(|there| there.contains(&i) && there.contains(&j)).count() as u32
    }

    #[test]
    fn a_heap_tile_holds_only_members_that_share_a_page() {
        let page = |n: usize| [1, n];
        let sizes = [(2 * T, T), (3 * T, T), (T, T)];
        let whole = [true, false, false];
        let pages_of = vec![vec![page(1), page(2)], vec![page(1)], vec![page(3)]];
        let mut shares = vec![vec![false; 3]; 3];
        shares[0][1] = true;
        shares[1][0] = true;
        let (offsets, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        assert_eq!(offsets[0], 0);
        assert!(maps[0].is_none());
        assert_eq!(maps[1].as_deref(), Some(&[0, 2, 3][..]));
        assert_eq!(maps[2].as_deref(), Some(&[4][..]));
        assert_eq!(top, 5);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sizes, &whole, &offsets, &maps, top), &shares);
    }

    #[test]
    fn random_pools_never_put_members_that_share_nothing_on_one_tile() {
        let mut rnd = xorshift(0x2545_f491_4f6c_dd1d);
        for _ in 0..200 {
            let n = 2 + rnd(30) as usize;
            let pool = 4 + rnd(60) as usize;
            let mut sizes = Vec::new();
            let mut whole = Vec::new();
            let mut pages_of: Vec<Vec<[usize; 2]>> = Vec::new();
            for _ in 0..n {
                let mut its: Vec<[usize; 2]> = Vec::new();
                for _ in 0..1 + rnd(8) {
                    let page = [0, rnd(pool as u64) as usize];
                    if !its.contains(&page) {
                        its.push(page);
                    }
                }
                let tiles = (its.len() as u64 + rnd(4)).saturating_sub(1).max(1);
                sizes.push((tiles * T, T << rnd(2)));
                whole.push(rnd(4) == 0);
                pages_of.push(its);
            }
            let shares = shares_of(&pages_of);
            let covered: Vec<Vec<bool>> = pages_of.iter().map(|pages| pages.iter().map(|_| rnd(3) != 0).collect()).collect();
            let budget: Vec<Vec<u32>> = (0..n).map(|_| (0..n).map(|_| rnd(4) as u32).collect()).collect();
            let budget: Vec<Vec<u32>> = (0..n).map(|i| (0..n).map(|j| budget[i.min(j)][i.max(j)]).collect()).collect();
            let rules = Tiles { whole: &whole, pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
            let (offsets, maps, top) = tile_layout(&sizes, &rules);
            for i in 0..n {
                if whole[i] {
                    assert!(maps[i].is_none());
                    assert_eq!(offsets[i] % sizes[i].1, 0);
                } else {
                    let map = maps[i].as_ref().expect("a tiled member's map");
                    assert_eq!(map.len() as u64, sizes[i].0 / T);
                    let mut seen = map.clone();
                    seen.sort_unstable();
                    seen.dedup();
                    assert_eq!(seen.len(), map.len());
                }
            }
            let on = tiles_of_layout(&sizes, &whole, &offsets, &maps, top);
            assert_tiles_shared_only_by_sharers(&on, &shares);
            assert_shared_tiles_hold_a_page_all_cover(&on, &pages_of, &covered);
            for i in 0..n {
                for j in (i + 1)..n {
                    assert!(pair_tiles(&on, i, j) <= budget[i][j], "members {i} and {j} share more tiles than their bytes allow");
                }
            }
        }
    }

    #[test]
    fn overflow_tiles_never_alias_and_a_whole_member_joins_only_its_own_page() {
        let page = |n: usize| [1, n];
        let sizes = [(2 * T, T), (3 * T, T), (T, T), (2 * T, T)];
        let whole = [true, false, false, true];
        let pages_of = vec![vec![page(1), page(2)], vec![page(1)], vec![page(3)], vec![page(2), page(1)]];
        let shares = shares_of(&pages_of);
        let (offsets, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        assert_eq!(offsets[0], 0);
        assert_eq!(offsets[3], T, "a whole member lands only where its own pages are");
        let m1 = maps[1].as_ref().expect("member 1's map");
        assert_eq!(m1[0], 0);
        assert!(m1[1..].iter().all(|&t| t >= 3), "overflow tiles are fresh: {m1:?}");
        let on = tiles_of_layout(&sizes, &whole, &offsets, &maps, top);
        assert_eq!(on[1], [0, 3]);
        assert_eq!(on[2], [3]);
        assert_shared_tiles_hold_a_page_all_cover(&on, &pages_of, &covered_all(&pages_of));
        assert_eq!(top, 6);
    }

    #[test]
    fn members_on_disjoint_bytes_of_one_page_never_share_its_tile() {
        let p = [4, 9];
        let half = PAGE / 2;
        let spans: [Vec<Span>; 2] = [vec![(p, 0, half)], vec![(p, half, PAGE)]];
        let pages_of = vec![vec![p], vec![p]];
        let shares = shares_of(&pages_of);
        assert!(shares[0][1], "both lie on one page");
        let covered: Vec<Vec<bool>> = pages_of.iter().zip(&spans).map(|(pages, its)| covered_pages(&mapped(pages), its)).collect();
        assert_eq!(covered, [[false], [false]]);
        let common = common_bytes(&[&spans[0], &spans[1]]);
        assert_eq!(common[0][1], 0);
        let allowed = allowed_overlap(common[0][1], half as u64, T, half as u64, T);
        let budget = vec![vec![0, (allowed / T) as u32], vec![(allowed / T) as u32, 0]];
        let sizes = [(T, T), (T, T)];
        for (covered, budget) in [(covered.clone(), budget.clone()), (covered_all(&pages_of), budget), (covered, unbounded(2))] {
            let rules = Tiles { whole: &[false, false], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
            let (_, maps, top) = tile_layout(&sizes, &rules);
            assert_ne!(maps[0], maps[1], "disjoint bytes of one page got one host tile");
            assert_eq!(top, 2);
        }
        let full: [Vec<Span>; 2] = [vec![(p, 0, PAGE)], vec![(p, 0, PAGE)]];
        let covered: Vec<Vec<bool>> = pages_of.iter().zip(&full).map(|(pages, its)| covered_pages(&mapped(pages), its)).collect();
        let common = common_bytes(&[&full[0], &full[1]]);
        let both = (allowed_overlap(common[0][1], T, T, T, T) / T) as u32;
        let budget = vec![vec![0, both], vec![both, 0]];
        let rules = Tiles { whole: &[false, false], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
        let (_, maps, top) = tile_layout(&sizes, &rules);
        assert_eq!((maps[0].as_deref(), maps[1].as_deref(), top), (Some(&[0][..]), Some(&[0][..]), 1));
    }

    #[test]
    fn detached_tiled_partner_gets_disjoint_tiles_when_shares_cleared() {
        let sizes = [(4 * T, T), (2 * T, T)];
        let whole = [false, false];
        let pages_of = vec![vec![[0, 0], [0, 1], [0, 2], [0, 3]], Vec::new()];
        let shares = vec![vec![false; 2]; 2];
        let (_, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        let a = maps[0].as_ref().expect("a's map");
        let b = maps[1].as_ref().expect("b's map");
        assert_eq!((a.len(), b.len()), (4, 2));
        assert!(b.iter().all(|t| !a.contains(t)), "incompatible pair must not share tiles: {a:?} vs {b:?}");
        assert_eq!(top, 6);
    }

    fn texture(format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, flags: windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
        D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Format: format, Flags: flags, ..Default::default() }
    }

    #[test]
    fn only_cross_format_writable_hdr_2d_pairs_are_kept_from_partial_overlap() {
        let storage = texture(DXGI_FORMAT_R32G32B32A32_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let target = texture(DXGI_FORMAT_R11G11B10_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS | D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let hdr16 = texture(DXGI_FORMAT_R16G16B16A16_FLOAT, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        assert!(cross_format_hdr(&storage, &target) && cross_format_hdr(&target, &storage));
        assert!(cross_format_hdr(&hdr16, &target));
        assert!(!cross_format_hdr(&hdr16, &hdr16));
        let volume = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D, ..target };
        let r8 = D3D12_RESOURCE_DESC { Format: DXGI_FORMAT_R8_UNORM, ..target };
        let sampled = D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_NONE, ..target };
        for other in [r8, sampled, volume] {
            assert!(!cross_format_hdr(&hdr16, &other) && !cross_format_hdr(&other, &hdr16));
        }
    }

    #[test]
    fn a_full_overlap_is_the_same_whole_pages_in_the_same_order_over_as_many_host_tiles() {
        let cover = |pages: &'static [[usize; 2]], covered: &'static [bool], host: u64| Cover { pages, covered, host };
        let both = cover(&[[0, 0], [0, 1]], &[true, true], 2 * T);
        assert!(fully_overlapping(&both, &cover(&[[0, 0], [0, 1]], &[true, true], 2 * T)));
        assert!(!fully_overlapping(&both, &cover(&[[0, 1], [0, 0]], &[true, true], 2 * T)), "another page order");
        assert!(!fully_overlapping(&both, &cover(&[[0, 0], [0, 1]], &[true, false], 2 * T)), "a half page");
        assert!(!fully_overlapping(&cover(&[[0, 0], [0, 1]], &[true, false], 2 * T), &both));
        assert!(!fully_overlapping(&both, &cover(&[[0, 0], [0, 1]], &[true, true], 3 * T)), "a host tile past the pages");
        assert!(!fully_overlapping(&cover(&[[0, 0], [0, 1]], &[true, true], 3 * T), &cover(&[[0, 0], [0, 1]], &[true, true], 3 * T)));
        assert!(!fully_overlapping(&both, &cover(&[[0, 0]], &[true], T)));
    }

    #[test]
    fn a_half_page_each_way_keeps_cross_format_hdr_members_from_every_tile() {
        let descs = vec![rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT), rw_texture(DXGI_FORMAT_R11G11B10_FLOAT)];
        let half = PAGE / 2;
        let (p0, p1) = ([5, 0], [5, 1]);
        let spans: [Vec<Span>; 2] = [vec![(p0, 0, PAGE), (p1, 0, half)], vec![(p1, half, PAGE), (p0, 0, PAGE)]];
        let pages_of = vec![vec![p0, p1], vec![p1, p0]];
        let covered: Vec<Vec<bool>> = pages_of.iter().zip(&spans).map(|(pages, its)| covered_pages(&mapped(pages), its)).collect();
        assert_eq!(covered, vec![vec![true, false], vec![false, true]]);
        let sizes = vec![2 * T, 2 * T];
        let mut shares = shares_of(&pages_of);
        assert!(shares[0][1]);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered, &mut shares), 1);
        assert!(!shares[0][1] && !shares[1][0]);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let rules = Tiles { whole: &[false, false], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &unbounded(2) };
        let (_, maps, top) = tile_layout(&sized, &rules);
        let (a, b) = (maps[0].clone().expect("map"), maps[1].clone().expect("map"));
        assert_eq!(a.iter().filter(|t| b.contains(t)).count(), 0, "shared tiles: {a:?} {b:?}");
        assert_eq!(top, 4);
    }

    #[test]
    fn a_layout_that_splits_an_exact_hdr_pair_keeps_it_apart() {
        let descs = vec![
            texture(DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET),
            rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT),
            rw_texture(DXGI_FORMAT_R11G11B10_FLOAT),
        ];
        let (r8, a, b) = (0, 1, 2);
        let pages_of = vec![vec![[6, 0]], vec![[6, 0], [6, 1]], vec![[6, 0], [6, 1]]];
        let sizes = vec![T, 2 * T, 2 * T];
        let covered = covered_all(&pages_of);
        let mut shares = shares_of(&pages_of);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered, &mut shares), 0, "the same whole pages over as many tiles");
        shares[r8][a] = false;
        shares[a][r8] = false;
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let budget = unbounded(3);
        let rules = Tiles { whole: &[false; 3], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
        let (_, maps, _) = tile_layout(&sized, &rules);
        let map = |i: usize| maps[i].clone().expect("map");
        assert!(partly_shared(&map(a), &map(b)), "B takes R8's tile for the first page: {:?} {:?}", map(a), map(b));
        let partial = |i: usize, j: usize| partly_shared(&map(i), &map(j));
        assert_eq!(keep_apart(&descs, &sizes, &mut shares, partial), 1);
        assert!(!shares[a][b] && !shares[b][a]);
        let rules = Tiles { whole: &[false; 3], pages_of: &pages_of, covered: &covered, shares: &shares, budget: &budget };
        let (_, maps, _) = tile_layout(&sized, &rules);
        let (ma, mb) = (maps[a].clone().expect("map"), maps[b].clone().expect("map"));
        assert!(ma.iter().all(|t| !mb.contains(t)), "{ma:?} {mb:?}");
        assert_eq!(keep_apart(&descs, &sizes, &mut shares, |i, j| partly_shared(maps[i].as_ref().unwrap(), maps[j].as_ref().unwrap())), 0);
        assert!(partly_placed((0, 0, 2 * T), (0, T, 2 * T)));
        assert!(!partly_placed((0, 0, 2 * T), (0, 0, 2 * T)), "the same bytes alias whole");
        assert!(!partly_placed((0, 0, 2 * T), (0, 2 * T, 2 * T)));
        assert!(!partly_placed((0, 0, 2 * T), (1, T, 2 * T)), "another heap");
    }

    struct Pool {
        descs: Vec<D3D12_RESOURCE_DESC>,
        sizes: Vec<u64>,
        pages_of: Vec<Vec<[usize; 2]>>,
    }

    const HDR16: usize = 0;
    const HDR11: usize = 1;
    const SAME16: usize = 2;
    const MASK: usize = 3;

    fn hdr_pool() -> Pool {
        let rw = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        let pages = |from: usize, to: usize| (from..to).map(|p| [0, p]).collect::<Vec<_>>();
        Pool {
            descs: vec![
                texture(DXGI_FORMAT_R16G16B16A16_FLOAT, rw),
                texture(DXGI_FORMAT_R11G11B10_FLOAT, rw),
                texture(DXGI_FORMAT_R16G16B16A16_FLOAT, rw),
                texture(DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET),
            ],
            sizes: vec![4 * T, 2 * T, 4 * T, 2 * T],
            pages_of: vec![pages(0, 4), pages(2, 4), pages(0, 4), pages(0, 2)],
        }
    }

    fn overlap(a: (u64, u64), b: (u64, u64)) -> bool {
        a.0 < b.1 && b.0 < a.1
    }

    #[test]
    fn hdr_cross_format_rw_pairs_never_partly_overlap_in_the_placed_packer() {
        let Pool { descs, sizes, pages_of } = hdr_pool();
        let mut shares = shares_of(&pages_of);
        assert!(shares[HDR16][HDR11] && shares[SAME16][HDR11]);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 1);
        assert!(!shares[HDR16][HDR11] && !shares[HDR11][HDR16] && !shares[SAME16][HDR11]);
        assert!(shares[HDR16][SAME16] && shares[HDR16][MASK]);
        assert_eq!(pages_of[HDR11].len(), 2);
        let items: Vec<(u64, u64, usize, usize)> = sizes.iter().enumerate().map(|(i, &s)| (s, T, 0, i)).collect();
        for limit in [None, Some(vec![vec![u64::MAX; 4]; 4])] {
            let (offsets, _, _) = pack_alias_heaps(&items, &shares, limit.as_deref(), 1);
            let span = |i: usize| (offsets[i], offsets[i] + sizes[i]);
            assert!(!overlap(span(HDR16), span(HDR11)));
            assert!(!overlap(span(SAME16), span(HDR11)));
            assert!(overlap(span(HDR16), span(SAME16)), "an exact-match pair still aliases");
            assert!(overlap(span(HDR16), span(MASK)), "a non-HDR pair still aliases");
        }
    }

    #[test]
    fn hdr_cross_format_rw_pairs_never_partly_overlap_in_the_tiled_packer() {
        let Pool { descs, sizes, pages_of } = hdr_pool();
        let mut shares = shares_of(&pages_of);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 1);
        assert_eq!(pages_of[HDR11].len(), 2);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let whole = [false; 4];
        let (offsets, maps, top) = layout(&sized, &whole, &pages_of, &shares);
        let map = |i: usize| maps[i].clone().expect("a tiled member's map");
        assert!(map(HDR11).iter().all(|t| !map(HDR16).contains(t) && !map(SAME16).contains(t)));
        assert_eq!(map(HDR16), map(SAME16), "an exact-match pair still aliases");
        assert!(map(MASK).iter().all(|t| map(HDR16).contains(t)), "a non-HDR pair still aliases");
        assert_eq!(top, 6);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sized, &whole, &offsets, &maps, top), &shares);
    }

    fn rw_texture(format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT) -> D3D12_RESOURCE_DESC {
        texture(format, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
    }

    #[test]
    fn two_hdr_members_kept_from_a_third_never_share_tiles_with_each_other() {
        let (a, b, c) = (0, 1, 2);
        let descs = vec![
            rw_texture(DXGI_FORMAT_R32G32B32A32_FLOAT),
            rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT),
            rw_texture(DXGI_FORMAT_R11G11B10_FLOAT),
        ];
        let page = |n: usize| [2, n];
        let pages_of = vec![vec![page(0), page(1), page(2), page(3)], vec![page(1), page(2)], vec![page(1), page(2)]];
        let sizes = vec![4 * T, 2 * T, 2 * T];
        let mut shares = shares_of(&pages_of);
        assert!(shares[b][c]);
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 2);
        assert_eq!(pages_of[b].len(), 2, "the console pages stay as the title gave them");
        assert!(!shares[a][b] && !shares[a][c] && !shares[b][c]);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let whole = [false; 3];
        let (offsets, maps, top) = layout(&sized, &whole, &pages_of, &shares);
        let map = |i: usize| maps[i].clone().expect("a tiled member's map");
        assert!(map(b).iter().all(|t| !map(c).contains(t)), "B and C share tiles: {:?} {:?}", map(b), map(c));
        assert!(map(b).iter().chain(&map(c)).all(|t| !map(a).contains(t)));
        assert_eq!(top, 8);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sized, &whole, &offsets, &maps, top), &shares);
    }

    #[test]
    fn equal_console_pages_over_unequal_host_tiles_keep_hdr_members_apart() {
        let descs = vec![rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT), rw_texture(DXGI_FORMAT_R11G11B10_FLOAT)];
        let pages_of = vec![vec![[3, 0], [3, 1]], vec![[3, 0], [3, 1]]];
        let mut shares = shares_of(&pages_of);
        assert_eq!(isolate(&descs, &[2 * T, 2 * T], &pages_of, &covered_all(&pages_of), &mut shares), 0, "equal pages and tiles alias");
        assert!(shares[0][1]);
        let sizes = vec![2 * T, 3 * T];
        assert_eq!(isolate(&descs, &sizes, &pages_of, &covered_all(&pages_of), &mut shares), 1);
        assert!(!shares[0][1] && !shares[1][0]);
        let sized: Vec<(u64, u64)> = sizes.iter().map(|&s| (s, T)).collect();
        let (_, maps, top) = layout(&sized, &[false, false], &pages_of, &shares);
        let (m0, m1) = (maps[0].clone().expect("map"), maps[1].clone().expect("map"));
        assert!(m0.iter().all(|t| !m1.contains(t)), "{m0:?} {m1:?}");
        assert_eq!(top, 5);
    }

    fn series_s_manifest() -> (Vec<(u64, u64)>, Vec<bool>, Vec<Vec<[usize; 2]>>) {
        const REGIONS: usize = 28;
        const REGION_PAGES: usize = 205;
        let mut rnd = xorshift(0x5e71_e5_0644);
        let mut sizes = Vec::new();
        let mut whole = Vec::new();
        let mut pages_of = Vec::new();
        for k in 0..644usize {
            let len = 8 + rnd(48) as usize;
            let start = (k % REGIONS) * REGION_PAGES + rnd((REGION_PAGES - len) as u64) as usize;
            let mut its: Vec<[usize; 2]> = (start..start + len).map(|p| [7, p]).collect();
            let cut = rnd(len as u64) as usize;
            its.rotate_left(cut);
            let extra = u64::from(k % 8 == 0);
            sizes.push(((len as u64 + extra) * T, T));
            whole.push(k % 16 == 0);
            pages_of.push(its);
        }
        (sizes, whole, pages_of)
    }

    #[test]
    fn a_644_member_series_s_manifest_packs_under_400_mb_in_tiles() {
        let (sizes, whole, pages_of) = series_s_manifest();
        let own: u64 = sizes.iter().map(|s| s.0).sum();
        assert!(own >= 1_057 << 20, "the manifest holds {} MB with memory of its own each", own >> 20);
        let shares = shares_of(&pages_of);
        let (offsets, maps, top) = layout(&sizes, &whole, &pages_of, &shares);
        let held = top * T;
        assert!(held < 400 << 20, "644 members took {} MB of tiles", held >> 20);
        assert_tiles_shared_only_by_sharers(&tiles_of_layout(&sizes, &whole, &offsets, &maps, top), &shares);
        for (i, map) in maps.iter().enumerate() {
            if let Some(map) = map {
                assert_eq!(map.len() as u64, sizes[i].0 / T);
            }
        }
    }

    /// What the fringe at night came from: B's first page is A's, B's second
    /// page is its own and the title reads it after it has written A. A's copy
    /// is larger than its pages, and the layout before put its further tile on
    /// B's second page.
    #[test]
    fn a_member_keeps_the_pages_the_other_does_not_cover() {
        let target = texture(DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let (p0, p1) = ([1, 0], [1, 1]);
        let pages = [vec![p0], vec![p0, p1]];
        let places = pages.each_ref().map(|its| mapped(its));
        let spans: [Vec<Span>; 2] = [vec![(p0, 0, PAGE)], vec![(p0, 0, PAGE), (p1, 0, PAGE)]];
        let item = |i: usize| Item {
            address: i << 20,
            desc: target,
            bytes: pages[i].len() as u64 * T,
            size: 2 * T,
            alignment: T,
            heap: 0,
            whole: false,
            pages: &places[i],
            spans: &spans[i],
        };
        let items = [item(0), item(1)];
        for tiled in [true, false] {
            let mut shares = shares_of(&pages);
            let laid = lay_out(&items, &mut shares, Rules { limit: true, hdr: true }, tiled, 1);
            // (Placed, at the start of the heap or behind the other only.)
            assert_eq!((laid.isolated, laid.tops[0].0), (0, if tiled { 3 * T } else { 4 * T }), "tiled {tiled}");
            if tiled {
                let (a, b) = (laid.maps[0].as_ref().expect("a map"), laid.maps[1].as_ref().expect("a map"));
                assert_eq!(a[0], b[0], "the page both cover is one tile");
                assert!(!a.contains(&b[1]) && !b.contains(&a[1]));
            }
        }
        let shares = shares_of(&pages);
        let input: Vec<super::super::tiles::Member> = (0..2)
            .map(|i| super::super::tiles::Member { tiles: 2, align: 1, whole: false, pages: places[i].clone() })
            .collect();
        assert_eq!(super::super::tiles::lay_out(&input, &shares).top, 2, "the layout before overlapped them whole");
    }

    /// A hole or a page mapped twice in a member moves none of the tiles
    /// behind it, whichever member is placed whole.
    #[test]
    fn a_hole_or_a_page_mapped_twice_moves_no_other_tile() {
        let target = texture(DXGI_FORMAT_R8_UNORM, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET);
        let (a, b) = ([3, 0], [3, 1]);
        for spans in [vec![(a, 0, PAGE), (b, 0, PAGE)], vec![(a, 0, PAGE), (a, 0, PAGE), (b, 0, PAGE)]] {
            let places = [vec![Some(a), None, Some(b)], vec![Some(b)]];
            let spans: [Vec<Span>; 2] = [spans, vec![(b, 0, PAGE)]];
            assert_eq!(covered_pages(&places[0], &spans[0]), [true, false, true]);
            for whole in [false, true] {
                let item = |i: usize| Item {
                    address: i << 20,
                    desc: target,
                    bytes: spans[i].len() as u64 * T,
                    size: places[i].len() as u64 * T,
                    alignment: T,
                    heap: 0,
                    whole: whole && i == 0,
                    pages: &places[i],
                    spans: &spans[i],
                };
                let mut shares = shares_of(&[vec![a, b], vec![b]]);
                let laid = lay_out(&[item(0), item(1)], &mut shares, Rules { limit: true, hdr: false }, true, 1);
                assert_eq!(laid.tops[0].0, 3 * T);
                assert_eq!(laid.maps[1].as_deref(), Some(&[2][..]), "whole {whole}");
                assert_eq!(laid.maps[0].as_deref(), (!whole).then_some(&[0, 1, 2][..]));
            }
        }
        // The page whole at its second place only: its tile, at the first one, is not.
        let spans: Vec<Span> = vec![(a, PAGE / 2, PAGE), (a, 0, PAGE)];
        assert_eq!(covered_pages(&[Some(a), None], &spans), [false, false]);
    }

    /// The layout with the HDR rule, both ways, is sound and marks the pairs
    /// that must keep their count of tiles.
    #[test]
    fn hdr_members_on_the_same_pages_share_and_must_keep_their_tiles() {
        let descs = [rw_texture(DXGI_FORMAT_R16G16B16A16_FLOAT), rw_texture(DXGI_FORMAT_R11G11B10_FLOAT)];
        let pages = vec![[3, 0], [3, 1]];
        let places = mapped(&pages);
        let spans: Vec<Span> = pages.iter().map(|&p| (p, 0, PAGE)).collect();
        for (second, isolated, top) in [(2 * T, 0, 2 * T), (3 * T, 1, 5 * T)] {
            let item = |i: usize, size: u64| Item {
                address: i << 20,
                desc: descs[i],
                bytes: 2 * T,
                size,
                alignment: T,
                heap: 0,
                whole: false,
                pages: &places,
                spans: &spans,
            };
            let items = [item(0, 2 * T), item(1, second)];
            let mut shares = shares_of(&[pages.clone(), pages.clone()]);
            let laid = lay_out(&items, &mut shares, Rules { limit: true, hdr: true }, true, 1);
            assert_eq!((laid.isolated, laid.tops[0].0), (isolated, top));
            assert_eq!(laid.exact, [isolated == 0; 2]);
        }
    }
}

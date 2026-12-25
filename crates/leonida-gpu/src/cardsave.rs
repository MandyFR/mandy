//! One line on where the card's memory goes, for the switches that spare it:
//! with `LEONIDA_CARD_POOLS=1`, every frame line has beside it the card's use,
//! what each pool holds, and how full the layer's own heaps are, with or
//! without the switches, so that two runs compare term by term.
//!
//! It only reads counts the modules keep anyway; off, it is one read of a
//! switch each frame line.

use std::sync::OnceLock;

pub(crate) mod account;

/// `LEONIDA_CARD_POOLS=1`: [`line`] is written.
fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_CARD_POOLS"))
}

fn mb(bytes: u64) -> u64 {
    bytes >> 20
}

/// The line, by the frame line (`crate::hostmem::second`).
pub(crate) fn line() {
    if !wanted() {
        return;
    }
    let account = crate::hostmem::now();
    let pools = account
        .largest(crate::hostmem::Place::Card)
        .iter()
        .map(|&(pool, bytes)| format!("{} {}", pool.name(), mb(bytes)))
        .collect::<Vec<_>>()
        .join(", ");
    let card = crate::cardmem::figures().map_or_else(
        || "no figures".to_owned(),
        |f| format!("{} of a budget of {}, target {}", mb(f.used), mb(f.unplanned), mb(f.target())),
    );
    tracing::info!(
        "the card's memory by use, MB (LEONIDA_CARD_POOLS): in use {card}; pools: {pools}; {}",
        parts().join("; ")
    );
}

/// What the layer's own heaps hold, a part each.
fn parts() -> Vec<String> {
    let [shared, fixed, geometry, small] = crate::heaps::card_heaps();
    let heaps = |[n, bytes, taken]: [u64; 3]| format!("{n} heaps {} taken {}", mb(bytes), mb(taken));
    let placed = format!(
        "placed buffers: {}, ray tracing's {}, geometry's {}, ray tracing's small ones {}, nothing in them {}",
        heaps(shared),
        heaps(fixed),
        heaps(geometry),
        heaps(small),
        mb([shared, fixed, geometry, small].iter().map(|h| h[1] - h[2]).sum()),
    );
    let [owned, objects] = crate::ownedslab::card_slabs();
    let (live, kept) = crate::copyslab::stats();
    let [ranges, cleared] = crate::copyslab::clears();
    let copies = format!(
        "copies' heaps: of memory the GPU owns {} alive {}, of buffer objects {} alive {}, small ones {} alive {} \
         ({ranges} ranges cleared since the start, {} MB)",
        mb(owned[1]),
        mb(owned[0]),
        mb(objects[1]),
        mb(objects[0]),
        mb(kept),
        mb(live),
        mb(cleared),
    );
    let alive = |i: usize| crate::host::ALIVE[i].load(std::sync::atomic::Ordering::Relaxed);
    let [on_card, trimmed, trimmed_bytes, missed] = crate::host::coldspare::counts();
    let scratch = format!(
        "lists' scratch chunks: {} in all, {} of it kept by no list ({} on the card with LEONIDA_BIND_SPARE_TRIM, \
         {trimmed} of {} MB released cold and {missed} made since the start)",
        mb(alive(2)),
        mb(alive(4)),
        mb(on_card),
        mb(trimmed_bytes),
    );
    let ([leased, slabs, slab_count], [compacted, from, to, given_up]) = crate::rt::prebuilt_memory();
    let structures = format!(
        "prebuilt structures: {slab_count} buffers {} taken {} idle {} (slabs of {} MiB, LEONIDA_RT_SLAB_2M; \
         {compacted} compacted since the start from {} to {}, {given_up} given up)",
        mb(slabs),
        mb(leased),
        mb(slabs.saturating_sub(leased)),
        crate::rt::prebuilt_slab_size() >> 20,
        mb(from),
        mb(to),
    );
    let chunks = format!(
        "{} idle chunks unmapped early (LEONIDA_SPARSE_FAST_IDLE), {} tables of bottom levels let go \
         (LEONIDA_RT_TRIM_TABLES)",
        crate::sparse::early(),
        crate::rt::tables_trimmed(),
    );
    let [placed_n, placed_bytes, refused_n, refused_bytes] = crate::cardmem::admitted();
    let admitted = format!(
        "copies of title memory: {placed_n} asks of {} let on the card and {refused_n} of {} kept in the PC's memory \
         since the start",
        mb(placed_bytes),
        mb(refused_bytes),
    );
    vec![placed, copies, admitted, scratch, structures, chunks]
}

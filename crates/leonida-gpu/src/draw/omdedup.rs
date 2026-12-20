//! A title's `OMSetRenderTargets` that sets on the host list the targets it
//! has already (`LEONIDA_TARGETS_DEDUP`, off by default): the same views
//! (their records, whatever handles name them), of the same host textures,
//! set last on the same host list with no reset since. The call is not
//! passed on: no host views made, no call to the driver.
//!
//! The host list's targets are known from the last set this state made on
//! it ([`Sent`]); every other set on the list is followed by one of the
//! state's own before the next draw: a pass of the layer's
//! (`State::after_foreign`, `HostList::pass_state_left` at the next bind),
//! a cut onto another host list (`State::replay`), a reset (`State::clear`).
//! D3D12 has no `ClearState` the title calls here and no bundles. Ported
//! from a GPL-3.0 port (see docs/credits.md).

use std::sync::atomic::{AtomicU64, Ordering};

use crate::host::HostList;

static SKIPPED: AtomicU64 = AtomicU64::new(0);
static SET: AtomicU64 = AtomicU64::new(0);

/// Whether the switch is on (read once).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = switch_of(std::env::var("LEONIDA_TARGETS_DEDUP").ok().as_deref());
        if on {
            tracing::info!("perf: a set of the render targets the host list has already is not passed on (LEONIDA_TARGETS_DEDUP)");
        }
        on
    })
}

fn switch_of(value: Option<&str>) -> bool {
    value.map(str::trim).is_some_and(|v| ["1", "on", "true", "yes"].iter().any(|w| v.eq_ignore_ascii_case(w)))
}

/// Counts a set passed on to the host list.
pub(super) fn count_set() {
    if on() {
        SET.fetch_add(1, Ordering::Relaxed);
    }
}

/// Counts a set not passed on.
pub(super) fn count_skipped() {
    SKIPPED.fetch_add(1, Ordering::Relaxed);
}

/// With `LEONIDA_PHASE_STATS=1`, with its line: the sets of the targets not
/// passed on and passed on, a frame.
pub(crate) fn report(frames: u64) {
    let skipped = SKIPPED.swap(0, Ordering::Relaxed);
    let set = SET.swap(0, Ordering::Relaxed);
    if !on() || frames == 0 {
        return;
    }
    let n = frames as f64;
    tracing::info!(
        "targets dedup (LEONIDA_TARGETS_DEDUP), per frame over {frames} frames: {:.1} OMSetRenderTargets avoided, {:.1} \
         passed on",
        skipped as f64 / n,
        set as f64 / n,
    );
}

/// A host list by its address and its number (`HostList::id`, taken anew
/// at every reset).
pub(super) type ListKey = (usize, u64);

pub(super) fn list_key(list: &HostList) -> ListKey {
    (std::ptr::from_ref(list) as usize, list.id())
}

/// What the state set last on a host list: the list, and the host textures
/// of the views (`0` for a view without one), colours in order and depth.
#[derive(Default)]
pub(super) struct Sent {
    pub(super) list: Option<ListKey>,
    pub(super) hosts: Vec<usize>,
    pub(super) depth_host: usize,
}

impl Sent {
    /// Forgets what the list has (a reset).
    pub(super) fn clear(&mut self) {
        self.list = None;
        self.hosts.clear();
        self.depth_host = 0;
    }
}

/// Whether setting colour views `views` and depth view `depth` on host list
/// `list` sets what the list has: the state set `had` and `had_depth` there
/// last (`set`: and has targets), as `sent` says, and the views' host
/// textures now are `hosts` and `depth_host`.
#[allow(clippy::too_many_arguments)]
pub(super) fn unchanged<R: PartialEq>(
    sent: &Sent,
    set: bool,
    list: ListKey,
    had: &[R],
    had_depth: Option<&R>,
    views: &[Option<R>],
    depth: Option<&R>,
    hosts: impl ExactSizeIterator<Item = usize>,
    depth_host: usize,
) -> bool {
    set && sent.list == Some(list)
        && had.len() == views.len()
        && had.iter().zip(views).all(|(a, b)| b.as_ref() == Some(a))
        && had_depth == depth
        && sent.depth_host == depth_host
        && hosts.len() == sent.hosts.len()
        && hosts.zip(&sent.hosts).all(|(a, &b)| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(list: ListKey, hosts: &[usize], depth_host: usize) -> Sent {
        Sent { list: Some(list), hosts: hosts.to_vec(), depth_host }
    }

    #[test]
    fn switch_is_off_unless_asked() {
        assert!(!switch_of(None));
        assert!(!switch_of(Some("0")));
        assert!(!switch_of(Some("off")));
        assert!(switch_of(Some("1")));
        assert!(switch_of(Some(" TRUE ")));
    }

    #[test]
    fn the_same_set_on_the_same_list_only() {
        let list = (0x10, 3);
        let s = sent(list, &[0xa, 0xb], 0xd);
        let same = |s: &Sent, set: bool, list: ListKey, views: &[u32], depth: Option<&u32>, hosts: &[usize], dh: usize| {
            let views: Vec<Option<u32>> = views.iter().copied().map(Some).collect();
            unchanged(s, set, list, &[1, 2], Some(&9), &views, depth, hosts.iter().copied(), dh)
        };
        assert!(same(&s, true, list, &[1, 2], Some(&9), &[0xa, 0xb], 0xd));
        // Another view, another count, another depth view or none.
        assert!(!same(&s, true, list, &[1, 3], Some(&9), &[0xa, 0xb], 0xd));
        assert!(!same(&s, true, list, &[1], Some(&9), &[0xa], 0xd));
        assert!(!same(&s, true, list, &[1, 2], Some(&8), &[0xa, 0xb], 0xd));
        assert!(!same(&s, true, list, &[1, 2], None, &[0xa, 0xb], 0));
        // The same views of another host texture (a texture released and
        // another made at its address).
        assert!(!same(&s, true, list, &[1, 2], Some(&9), &[0xa, 0xc], 0xd));
        assert!(!same(&s, true, list, &[1, 2], Some(&9), &[0xa, 0xb], 0xe));
        // A reset (another number), another host list (a cut), no targets
        // set (a reset of the state).
        assert!(!same(&s, true, (0x10, 4), &[1, 2], Some(&9), &[0xa, 0xb], 0xd));
        assert!(!same(&s, true, (0x20, 3), &[1, 2], Some(&9), &[0xa, 0xb], 0xd));
        assert!(!same(&s, false, list, &[1, 2], Some(&9), &[0xa, 0xb], 0xd));
        // Forgotten: nothing is known of the list.
        let mut c = sent(list, &[0xa, 0xb], 0xd);
        c.clear();
        assert!(!same(&c, true, list, &[1, 2], Some(&9), &[0xa, 0xb], 0xd));
    }
}

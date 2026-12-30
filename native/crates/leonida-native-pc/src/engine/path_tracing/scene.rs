//! What rays go through, and what it is made of, as the engine's own programs are given it in this frame. From an earlier port (origin: NOTICE.md).

use super::{Hits, Scene, base, global, read, sites::*, traced};

/// Bytes of a record.
pub(super) const RECORD: u64 = 116;

impl Hits {
    /// Whether they are those of these structures.
    pub(crate) fn valid_for(&self, roots: [u64; 2], epoch: u64) -> bool {
        self.epoch == epoch
            && self.roots == roots
            && !roots.contains(&0)
            && self.records != 0
            && self.count > 0
            && self.bytes >= u64::from(self.count) * RECORD
            && self.records.checked_add(self.bytes).is_some()
    }
}

/// The places of the near structure and of the far one.
pub(super) fn pair(count: u32, selector: u32, expected: u8) -> Option<[usize; 2]> {
    (selector != 0 && selector == u32::from(expected) && selector < count && count <= 64).then_some([0, selector as usize])
}

/// Where the records of place `index` of the ring lie, how many bytes they are, and their number as programs are told it.
///
/// # Safety
/// `ring` is one of the engine's, with its buffers, or null.
pub(super) unsafe fn ring_entry(ring: usize, index: u32) -> Option<(u64, u64, u16)> {
    if ring == 0 || index >= 16 {
        return None;
    }
    // SAFETY: the caller's.
    unsafe {
        let buffer = read::<usize>(ring + 8 * index as usize);
        if buffer == 0 {
            return None;
        }
        let at = read::<u64>(buffer + 0x38);
        let count = read::<u32>(buffer + 8);
        // (The lower 12 bits are a record's bytes.)
        let stride = u64::from(read::<u16>(buffer + 0xc) & 0xfff);
        if at == 0 || count == 0 || stride != RECORD {
            return None;
        }
        let bytes = u64::from(count) * stride;
        at.checked_add(bytes)?;
        Some((at, bytes, count.min(u32::from(u16::MAX)) as u16))
    }
}

/// How far the near structure goes: by the settings in use, or by those that are asked for.
///
/// # Safety
/// `scene` is one of the engine's.
pub(super) unsafe fn near_radius(scene: usize) -> Option<f32> {
    // SAFETY: the caller's.
    [0x2b0, 0x140].into_iter().map(|offset| unsafe { read::<f32>(scene + offset + 0xe4) }).find(|r| r.is_finite() && *r > 0.0)
}

/// # Safety
/// `scene` is the engine's scene, which stays as it is meanwhile, or null.
pub(super) unsafe fn resolve(scene: usize, selector: u8, expected: u8, valid: impl Fn(usize, u32) -> bool) -> Option<Scene> {
    if scene == 0 {
        return None;
    }
    // SAFETY: the caller's.
    unsafe {
        let count = read::<u32>(scene + 0x10c);
        let pair = pair(count, selector.into(), expected)?;
        let views = read::<usize>(scene + 8);
        let builds = read::<usize>(scene + 0x18);
        if views == 0
            || builds == 0
            || read::<u32>(scene + 4) < count
            || read::<u32>(scene + 0x14) < count
            || pair.iter().any(|&i| !valid(scene, i as u32))
        {
            return None;
        }
        let roots = pair.map(|i| read::<u64>(builds + 0x70 * i + 0x18));
        let views = pair.map(|i| read::<usize>(views + 8 * i));
        if roots.contains(&0) || views.contains(&0) {
            return None;
        }
        let handles = views.map(|v| read::<u64>(v + 0x18));
        if handles.contains(&0) {
            return None;
        }
        Some(Scene { handles, roots, near_radius: near_radius(scene)? })
    }
}

/// The scene of this frame.
///
/// # Safety
/// On the thread that records the frame's light, while it does.
pub(super) unsafe fn current() -> Option<Scene> {
    let base = base();
    // SAFETY: functions and variables of the engine's, which it uses itself at this time.
    unsafe {
        let selector: unsafe extern "system" fn() -> u8 = std::mem::transmute(base + SELECTOR_GETTER);
        let valid: unsafe extern "system" fn(usize, u32) -> u8 = std::mem::transmute(base + VALID_PARTITION);
        resolve(global(MAIN_SCENE), selector(), read(base + SELECTOR), |scene, i| valid(scene, i) != 0)
    }
}

/// What it is made of, for programs that trace.
///
/// # Safety
/// As [`current`].
pub(super) unsafe fn hits(scene: Scene) -> Option<Hits> {
    let epoch = traced::epoch();
    // SAFETY: as in `current`.
    unsafe {
        let ring = global(HIT_RING);
        if ring == 0 {
            return None;
        }
        let index: unsafe extern "system" fn(usize) -> u32 = std::mem::transmute(base() + RING_INDEX);
        let place = index(ring);
        let (records, bytes, count) = ring_entry(ring, place)?;
        (epoch == traced::epoch()).then_some(Hits { epoch, roots: scene.roots, records, bytes, count, ring: place })
    }
}

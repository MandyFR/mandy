//! Texture first-use tracking for cross-queue GPU synchronization.
use std::collections::{BTreeSet, HashMap};

pub(crate) type TextureId = u64;
pub(crate) type QueueId = u8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Upload { texture: TextureId },
    Invalidate { texture: TextureId },
    Read { texture: TextureId },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FirstUse {
    pub(crate) texture: TextureId,
    pub(crate) generation: u64,
    pub(crate) upload_queue: QueueId,
    pub(crate) upload_fence: u64,
    pub(crate) reading_queue: QueueId,
    pub(crate) fence: u64,
    pub(crate) present_frame: u64,
    pub(crate) present_fence: u64,
}

const MAX_TRACKED: usize = 8192;
const MAX_PENDING: usize = MAX_TRACKED;

#[derive(Clone, Copy)]
struct Resident {
    generation: u64,
    upload_queue: QueueId,
    upload_fence: u64,
    claimed: bool,
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    texture: TextureId,
    generation: u64,
    upload_queue: QueueId,
    upload_fence: u64,
    reading_queue: QueueId,
    fence: u64,
    present_frame: Option<u64>,
    present_fence: Option<u64>,
}

pub(crate) struct Tracker {
    next_generation: u64,
    last_signal: [u64; 2],
    completed: [u64; 2],
    residents: HashMap<TextureId, Resident>,
    order: BTreeSet<(u64, TextureId)>,
    pending: Vec<Candidate>,
}

impl Tracker {
    pub(crate) fn new() -> Self {
        Self {
            next_generation: 1,
            last_signal: [0; 2],
            completed: [0; 2],
            residents: HashMap::new(),
            order: BTreeSet::new(),
            pending: Vec::new(),
        }
    }

    pub(crate) fn submit(&mut self, queue: QueueId, fence: u64, events: impl IntoIterator<Item = Event>) {
        if queue > 1 || fence == 0 || fence == u64::MAX {
            return;
        }
        let qi = queue as usize;
        if fence <= self.last_signal[qi] {
            return;
        }
        self.last_signal[qi] = fence;

        for event in events {
            match event {
                Event::Upload { texture } => self.on_upload(queue, fence, texture),
                Event::Invalidate { texture } => self.on_invalidate(queue, texture),
                Event::Read { texture } => self.on_read(queue, fence, texture),
            }
        }
    }

    pub(crate) fn complete(&mut self, queue: QueueId, value: u64) {
        if queue > 1 || value == u64::MAX {
            return;
        }
        let qi = queue as usize;
        if value > self.completed[qi] {
            self.completed[qi] = value;
        }
    }

    pub(crate) fn present(&mut self, frame: u64, accepted: bool, submitted_before: [u64; 2]) -> Vec<FirstUse> {
        let graphics_present = submitted_before[0];
        if !accepted || graphics_present == 0 || graphics_present == u64::MAX {
            return Vec::new();
        }

        let mut output = Vec::new();
        let old_pending = std::mem::take(&mut self.pending);
        let mut kept = Vec::with_capacity(old_pending.len());

        for mut candidate in old_pending {
            let done = self.completed[candidate.reading_queue as usize] >= candidate.fence;
            let ordered = match candidate.reading_queue {
                0 => candidate.fence < graphics_present,
                1 => done && candidate.fence <= submitted_before[1],
                _ => false,
            };
            if ordered && candidate.present_frame.is_none() {
                candidate.present_frame = Some(frame);
                candidate.present_fence = Some(graphics_present);
            }
            if let (true, Some(present_frame), Some(present_fence)) =
                (done, candidate.present_frame, candidate.present_fence)
            {
                output.push(FirstUse {
                    texture: candidate.texture,
                    generation: candidate.generation,
                    upload_queue: candidate.upload_queue,
                    upload_fence: candidate.upload_fence,
                    reading_queue: candidate.reading_queue,
                    fence: candidate.fence,
                    present_frame,
                    present_fence,
                });
                self.remove_consumed_matching(candidate.texture, candidate.generation);
            } else {
                kept.push(candidate);
            }
        }

        self.pending = kept;
        output
    }

    pub(crate) fn forget(&mut self, texture: TextureId) {
        if texture == 0 {
            return;
        }
        self.remove_resident_state(texture);
    }

    pub(crate) fn gap(&mut self) {
        self.residents.clear();
        self.order.clear();
        self.pending.clear();
    }

    fn on_upload(&mut self, queue: QueueId, fence: u64, texture: TextureId) {
        if texture == 0 {
            return;
        }
        self.reconcile_pending_for_write(queue, texture);

        let new_generation = match self.try_allocate_generation() {
            Some(value) => value,
            None => {
                self.remove_resident_state(texture);
                return;
            }
        };

        if let Some(resident) = self.residents.get_mut(&texture) {
            self.order.remove(&(resident.generation, texture));
            resident.generation = new_generation;
            resident.upload_queue = queue;
            resident.upload_fence = fence;
            resident.claimed = false;
        } else {
            if self.residents.len() >= MAX_TRACKED {
                self.evict_oldest_resident();
            }
            self.residents.insert(
                texture,
                Resident {
                    generation: new_generation,
                    upload_queue: queue,
                    upload_fence: fence,
                    claimed: false,
                },
            );
        }
        self.order.insert((new_generation, texture));
    }

    fn on_invalidate(&mut self, queue: QueueId, texture: TextureId) {
        if texture == 0 {
            return;
        }
        self.reconcile_pending_for_write(queue, texture);
        self.remove_resident_state(texture);
    }

    fn on_read(&mut self, queue: QueueId, fence: u64, texture: TextureId) {
        if texture == 0 {
            return;
        }

        let resident = match self.residents.get(&texture) {
            Some(resident) => *resident,
            None => return,
        };

        if resident.claimed {
            return;
        }

        if queue != resident.upload_queue
            && self.completed[resident.upload_queue as usize] < resident.upload_fence
        {
            return;
        }

        if self
            .pending
            .iter()
            .any(|candidate| candidate.texture == texture && candidate.generation == resident.generation)
        {
            return;
        }

        if self.pending.len() >= MAX_PENDING {
            return;
        }

        self.pending.push(Candidate {
            texture,
            generation: resident.generation,
            upload_queue: resident.upload_queue,
            upload_fence: resident.upload_fence,
            reading_queue: queue,
            fence,
            present_frame: None,
            present_fence: None,
        });

        if let Some(resident_mut) = self.residents.get_mut(&texture) {
            if resident_mut.generation == resident.generation {
                resident_mut.claimed = true;
            }
        }
    }

    fn reconcile_pending_for_write(&mut self, queue: QueueId, texture: TextureId) {
        let completed = self.completed;
        self.pending.retain(|candidate| {
            candidate.texture != texture
                || candidate.reading_queue == queue
                || completed[candidate.reading_queue as usize] >= candidate.fence
        });
    }

    fn try_allocate_generation(&mut self) -> Option<u64> {
        let generation = self.next_generation;
        self.next_generation = self.next_generation.checked_add(1)?;
        Some(generation)
    }

    fn remove_resident_state(&mut self, texture: TextureId) {
        if let Some(resident) = self.residents.remove(&texture) {
            self.order.remove(&(resident.generation, texture));
        }
    }

    fn remove_consumed_matching(&mut self, texture: TextureId, generation: u64) {
        if self.residents.get(&texture).is_some_and(|resident| resident.generation == generation) {
            self.remove_resident_state(texture);
        }
    }

    fn evict_oldest_resident(&mut self) {
        if let Some((_, texture)) = self.order.pop_first() {
            self.residents.remove(&texture);
        }
    }
}

mod runtime;
pub(crate) use runtime::{Recording, enabled, fresh_texture_id, lost, presented, retire_texture, submitted};

#[cfg(test)]
mod tests;

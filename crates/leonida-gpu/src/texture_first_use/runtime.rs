use super::{Event, FirstUse, TextureId, Tracker};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const ENV: &str = "LEONIDA_TEXTURE_FIRST_USE";
const MAX_EVENTS: usize = 4096;

fn gate() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| matches!(std::env::var(ENV), Ok(v) if v == "1"))
}

fn tracker() -> Option<&'static Mutex<Tracker>> {
    if !gate() {
        return None;
    }
    static TRACKER: OnceLock<Mutex<Tracker>> = OnceLock::new();
    Some(TRACKER.get_or_init(|| Mutex::new(Tracker::new())))
}

fn lock(t: &'static Mutex<Tracker>) -> std::sync::MutexGuard<'static, Tracker> {
    t.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn enabled() -> bool {
    gate()
}

pub(crate) fn fresh_texture_id() -> u64 {
    if !gate() {
        return 0;
    }
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| current.checked_add(1)).unwrap_or(0)
}

pub(crate) fn retire_texture(id: TextureId) {
    if let Some(t) = tracker() {
        lock(t).forget(id);
    }
}

pub(crate) fn submitted(queue: usize, fence: u64, events: impl IntoIterator<Item = Event>) {
    if queue > 1 || fence == u64::MAX {
        return;
    }
    if let Some(t) = tracker() {
        lock(t).submit(queue as u8, fence, events);
    }
}

pub(crate) fn lost() {
    if let Some(t) = tracker() {
        lock(t).gap();
    }
}

pub(crate) fn presented(frame: u64, accepted: bool, cutoffs: [u64; 2], completed: [u64; 2]) -> Vec<FirstUse> {
    let Some(t) = tracker() else {
        return Vec::new();
    };
    let events = {
        let mut g = lock(t);
        if completed.contains(&u64::MAX) {
            return Vec::new();
        }
        g.complete(0, completed[0]);
        g.complete(1, completed[1]);
        g.present(frame, accepted, cutoffs)
    };
    if accepted {
        for fu in &events {
            tracing::info!(
                target: "leonida_gpu::texture_first_use",
                texture = fu.texture,
                generation = fu.generation,
                upload_queue = fu.upload_queue,
                upload_fence = fu.upload_fence,
                reading_queue = fu.reading_queue,
                fence = fu.fence,
                present_frame = fu.present_frame,
                present_fence = fu.present_fence,
                "texture first use"
            );
        }
    }
    events
}

#[derive(Default)]
pub(crate) struct Recording {
    active: bool,
    log: Vec<Event>,
    candidates: Vec<u64>,
    lost: bool,
}

impl Recording {
    pub(crate) fn reset(&mut self) {
        self.active = false;
        self.log.clear();
        self.candidates.clear();
        self.lost = false;
    }

    pub(crate) fn begin(&mut self) {
        self.active = true;
        self.candidates.clear();
    }

    pub(crate) fn candidate(&mut self, texture: u64) {
        if !self.active || self.lost || texture == 0 {
            return;
        }
        if self.candidates.len() >= MAX_EVENTS {
            self.lost = true;
            self.candidates.clear();
            return;
        }
        if !self.candidates.contains(&texture) {
            self.candidates.push(texture);
        }
    }

    pub(crate) fn invalidate(&mut self, texture: u64) {
        if self.lost || texture == 0 {
            return;
        }
        self.push(Event::Invalidate { texture });
    }

    pub(crate) fn end(&mut self, recorded: bool) {
        if !self.active {
            return;
        }

        if recorded {
            let candidates = std::mem::take(&mut self.candidates);
            for texture in candidates {
                self.push(Event::Read { texture });
            }
        }

        self.candidates.clear();
        self.active = false;
    }

    pub(crate) fn snapshot(&self) -> Option<Vec<Event>> {
        if self.lost {
            None
        } else {
            Some(self.log.clone())
        }
    }

    fn push(&mut self, event: Event) {
        if self.lost {
            return;
        }
        if self.log.last() == Some(&event) {
            return;
        }
        if self.log.len() >= MAX_EVENTS {
            self.lost = true;
            self.log.clear();
            return;
        }
        self.log.push(event);
    }
}

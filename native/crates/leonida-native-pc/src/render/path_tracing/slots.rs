//! What every place of the engine's heap of views shows, for programs that open places by numbers they find in memory: they look here first. Read anew
//! from the engine's records only where a view changed. From an earlier port (origin: NOTICE.md).
use crate::render::{
    decode, hooks,
    records::{Says, Words},
    views::{TITLE, Views},
};

pub(super) const RAW_BUFFER: u8 = 1;
pub(super) const TEXTURE: u8 = 2;
pub(super) const TYPED_WORDS: u8 = 3;
const THERE: u32 = 1 << 16;
/// The kind of view that shows a flat texture.
const TEXTURE_2D: u32 = 4;

/// Three words for a place (`shaders/path_tracing/hits.hlsli`, `PtValidateSlot`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub(super) struct Slot {
    says: u32,
    /// How far behind the card's view the engine's begins; for a typed one, an element's bytes.
    pub(super) bias: u32,
    pub(super) bytes: u32,
}

impl Slot {
    /// `bytes`: of the engine's view.
    pub(super) fn new(kind: u8, turn: u16, shift: u32, bytes: u64) -> Slot {
        let bytes = u32::try_from(bytes).unwrap_or(u32::MAX);
        let (bias, bytes) = match kind {
            TYPED_WORDS => (4, bytes),
            RAW_BUFFER => (shift, bytes),
            _ => (0, 0),
        };
        Slot { says: u32::from(kind) << 24 | THERE | u32::from(turn), bias, bytes }
    }

    pub(super) fn kind(self) -> u8 {
        (self.says >> 24) as u8
    }

    pub(super) fn is_there(self) -> bool {
        self.says & THERE != 0
    }
}

/// Whether a place shows what a program is to read there.
pub(super) fn shows(slots: &[Slot], slot: u32, kind: u8, bytes: u32) -> bool {
    slot != 0 && slots.get(slot as usize).is_some_and(|s| s.is_there() && s.kind() == kind && s.bytes >= bytes)
}

#[derive(Default)]
pub(super) struct Slots {
    all: Vec<Slot>,
    turns: Vec<u64>,
    heap: usize,
}

/// Records looked at together.
const PAGE: usize = 1024;

impl Slots {
    /// As it is now. `None`: the engine's heap cannot be read.
    pub(super) fn now(&mut self, views: &Views) -> Option<&[Slot]> {
        let heap = hooks::view_heap()?;
        if self.heap != heap {
            self.heap = heap;
            self.all = vec![Slot::default(); TITLE as usize];
            self.turns = vec![0; TITLE as usize];
        }
        let mut page: [Words; PAGE] = [[0; 8]; PAGE];
        let mut turns = [0; PAGE];
        for start in (0..TITLE as usize).step_by(PAGE) {
            let count = PAGE.min(TITLE as usize - start);
            let mut changed = false;
            for (i, turn) in turns[..count].iter_mut().enumerate() {
                *turn = views.turn_of((start + i) as u32);
                changed |= self.turns[start + i] != *turn;
            }
            if !changed {
                continue;
            }
            // (Another thread may write a record of the same page just now. So they are copied by Windows, and each counts only if its turn is still
            // the same afterwards, while nobody else can make a view of it.)
            if !copied(heap + start * size_of::<Words>(), &mut page[..count]) {
                return None;
            }
            for (i, words) in page[..count].iter().enumerate() {
                let at = start + i;
                if self.turns[at] == turns[i] {
                    continue;
                }
                let slot = at as u32;
                let _making = views.making(slot);
                self.all[at] = Slot::default();
                if views.turn_of(slot) != turns[i] {
                    self.turns[at] = u64::MAX;
                    continue;
                }
                self.turns[at] = turns[i];
                if slot != 0 && views.of(slot) == slot {
                    self.all[at] = read(views, slot, words, turns[i] as u16).unwrap_or_default();
                }
            }
        }
        Some(&self.all)
    }
}

fn copied(from: usize, to: &mut [Words]) -> bool {
    use windows_sys::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess};
    // SAFETY: Windows looks at the source, and there is room for as much.
    unsafe { ReadProcessMemory(GetCurrentProcess(), from as _, to.as_mut_ptr().cast(), size_of_val(to), std::ptr::null_mut()) != 0 }
}

/// `None`: nothing a program of ours reads.
fn read(views: &Views, slot: u32, words: &Words, turn: u16) -> Option<Slot> {
    let says = views.said_by(words)?;
    let desc = match &says {
        Says::Shader { desc, .. } => *desc,
        Says::Placed { unordered: false, desc, .. } => desc[..10].try_into().ok(),
        _ => return None,
    };
    if views.shows_texture(slot) {
        let flat = match desc {
            Some(d) => d[1] == TEXTURE_2D,
            None => views.texture_shown(slot).is_some_and(|(words, _)| words[1] == TEXTURE_2D),
        };
        return flat.then(|| Slot::new(TEXTURE, turn, 0, 0));
    }
    let kind = match desc {
        Some(d) if d[1] != decode::BUFFER => return None,
        Some(d) if (d[0] == 39 && d[8] & 1 != 0) || (d[0] == 0 && d[7] != 0) => RAW_BUFFER,
        Some(d) if d[0] == 42 && d[7] == 0 => TYPED_WORDS,
        Some(_) => return None,
        None => RAW_BUFFER,
    };
    let (_, bytes) = views.bytes_of(says)?;
    (views.va(slot) != 0 && bytes != 0).then(|| Slot::new(kind, turn, 4 * views.shift(slot), bytes))
}

//! The hair's tables, copied from title memory when their upload is
//! recorded (`LEONIDA_HAIR_TABLES_NOW`, on by default).
//!
//! The title fills three small textures from buffers every frame, one row a
//! character: two of colours, one of the strands' widths, at rows that move as characters come and go. A
//! texture copy's source is read when its list is submitted
//! (`crate::list` `copy_texture_region`), and at 30 fps the title can have
//! written the next frame's rows over it by then: this frame's row numbers
//! then pick the next frame's colours, and the hair flashes grey, or its
//! strands are as wide as another character's.
//!
//! The descriptor tables of the hair resolve, and of the program that makes
//! the strands' vertices, say which textures they are
//! ([`note_with`]); from then on an upload into either is read as it is
//! recorded ([`read_at_recording`], [`fill`]). Adapted from a GPL-3.0 port
//! (see docs/credits.md).

use std::sync::atomic::{
    AtomicU64, AtomicUsize,
    Ordering::{Acquire, Relaxed, Release},
};
use std::sync::{Mutex, OnceLock};

use crate::descriptor::View;

/// The hair resolve's eight programs, one per variant.
const RESOLVE: [&str; 8] = [
    "1c8165626a581de4",
    "0ccc14877cbec21e",
    "a83a0864ccef9b67",
    "738350c1a01b713a",
    "d240837d597ce9d1",
    "f7fecc64e2b98ed5",
    "0c0380d9ec648626",
    "54bcc8478432ba15",
];

/// The program that makes the strands' vertices, with the table of widths.
const STRANDS: &str = "72f552f4553fb5f9";

/// Where the table at a program's root parameter 0 holds the views of the
/// three textures, in bytes: none of those it does not read.
pub(crate) type ViewsAt = [Option<u64>; 3];

/// Those of the hair resolve: the two colour tables.
const RESOLVE_VIEWS: ViewsAt = [Some(31 * 32), Some(32 * 32), None];

/// Those of [`STRANDS`]: the table of widths.
const STRANDS_VIEWS: ViewsAt = [None, None, Some(30 * 32)];

/// `LEONIDA_HAIR_TABLES_NOW`, read once: on unless it is `0`, `off`, `false`
/// or `no`.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = on_from(std::env::var("LEONIDA_HAIR_TABLES_NOW").ok().as_deref());
        if !on {
            tracing::info!("hair tables: their uploads are read at submission (LEONIDA_HAIR_TABLES_NOW=0)");
        }
        on
    })
}

fn on_from(value: Option<&str>) -> bool {
    !value.map(str::trim).is_some_and(|v| ["0", "off", "false", "no"].iter().any(|w| v.eq_ignore_ascii_case(w)))
}

/// The three textures, as the last program that reads them named them (0: none yet).
/// [`Tables::holds`] takes no lock: every texture upload asks it.
struct Tables {
    slots: [AtomicUsize; 3],
    /// Releases told ([`Tables::forget`]): a resolve that read its views
    /// before one does not name the released texture after it.
    forgets: AtomicU64,
    lock: Mutex<()>,
}

static TABLES: Tables = Tables::new();

impl Tables {
    const fn new() -> Tables {
        Tables { slots: [const { AtomicUsize::new(0) }; 3], forgets: AtomicU64::new(0), lock: Mutex::new(()) }
    }

    /// Notes the textures of the views `read` finds. They are read outside
    /// the lock (`read` takes the descriptors'), and read again if a texture
    /// was released meanwhile; released twice so, the resolve is passed over.
    /// A view that is missing, or not of a texture, leaves the one known.
    /// Naming the textures already known takes no lock.
    fn note_with(&self, mut read: impl FnMut() -> [Option<View>; 3]) {
        for _ in 0..2 {
            let before = self.forgets.load(Acquire);
            let views = read();
            let known = self.slots.iter().zip(&views).all(|(slot, view)| match view {
                Some(View::Shader(resource, _)) => slot.load(Acquire) == *resource,
                _ => true,
            });
            if known && self.forgets.load(Acquire) == before {
                return;
            }
            let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
            if self.forgets.load(Acquire) != before {
                continue;
            }
            for (slot, view) in self.slots.iter().zip(views) {
                if let Some(View::Shader(resource, _)) = view {
                    slot.store(resource, Release);
                }
            }
            return;
        }
    }

    fn holds(&self, resource: usize) -> bool {
        resource != 0 && self.slots.iter().any(|s| s.load(Relaxed) == resource)
    }

    /// The title released `resource`: a new object at its address is no
    /// table until a resolve names it.
    fn forget(&self, resource: usize) {

        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.forgets.fetch_add(1, Release);
        for slot in &self.slots {
            if slot.load(Relaxed) == resource {
                slot.store(0, Release);
            }
        }
    }
}

/// Where the program `hash` has the tables' views, if it reads any (asked once
/// a pipeline: `HostPipeline::hair_views`).
pub(crate) fn views_at(hash: &str) -> Option<ViewsAt> {
    if RESOLVE.iter().any(|h| hash.eq_ignore_ascii_case(h)) {
        Some(RESOLVE_VIEWS)
    } else {
        hash.eq_ignore_ascii_case(STRANDS).then_some(STRANDS_VIEWS)
    }
}

/// A program that reads the tables is dispatched with the views `read` finds
/// where [`views_at`] says.
pub(crate) fn note_with(read: impl FnMut() -> [Option<View>; 3]) {
    if on() {
        TABLES.note_with(read);
    }
}

/// The title's object `resource` is gone (`crate::resource`).
pub(crate) fn forget(resource: usize) {
    if resource != 0 {
        TABLES.forget(resource);
    }
}

/// Whether an upload into `resource` is read as it is recorded: one into a
/// table (`footprint`: the destination is a placed footprint, a buffer).
pub(crate) fn read_at_recording(footprint: bool, resource: usize) -> bool {
    let read = !footprint && TABLES.holds(resource);
    if read {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::info!("hair tables: their uploads are read as they are recorded (LEONIDA_HAIR_TABLES_NOW)");
        });
    }
    read
}

/// Copies `len` bytes of title memory at `src` into the list's upload memory
/// at `dst` now, read as the step at the submission would read them
/// (`HostList::defer_fill`).
pub(crate) fn fill(dst: *mut u8, src: *const u8, len: usize) {
    let src = crate::pieces::readable(src as u64, len as u64, crate::pieces::Reader::Fill) as *const u8;
    let read = crate::safecopy::step();
    crate::host::copy_mapped(dst, src, len, false);
    #[cfg(feature = "diagnostics")]
    crate::safecopy::count_step(crate::host::StepFrom::FillFootprint, read.how(), len);
    drop(read);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shader(resource: usize) -> Option<View> {
        Some(View::Shader(resource, None))
    }

    #[test]
    fn only_the_textures_the_last_resolve_named_are_tables() {
        let tables = Tables::new();
        assert!(!tables.holds(0) && !tables.holds(0x10), "none before the first resolve");
        tables.note_with(|| [shader(0x10), shader(0x20), None]);
        assert!(tables.holds(0x10) && tables.holds(0x20) && !tables.holds(0x30));
        // A view that is missing, or of another kind, leaves the one known.
        tables.note_with(|| [None, Some(View::Constant(0x30, 256)), None]);
        assert!(tables.holds(0x10) && tables.holds(0x20) && !tables.holds(0x30));
        // Made again by the title: the new one, no longer the old.
        tables.note_with(|| [shader(0x40), None, None]);
        assert!(tables.holds(0x40) && !tables.holds(0x10));
    }

    #[test]
    fn a_released_table_is_forgotten_and_only_it() {
        let tables = Tables::new();
        tables.forget(0x10);
        tables.note_with(|| [shader(0x10), shader(0x20), None]);
        tables.forget(0x30);
        assert!(tables.holds(0x10) && tables.holds(0x20));
        tables.forget(0x10);
        assert!(!tables.holds(0x10) && tables.holds(0x20));
        tables.note_with(|| [shader(0x10), None, None]);
        assert!(tables.holds(0x10) && tables.holds(0x20));
    }

    #[test]
    fn a_texture_released_while_a_resolve_reads_its_views_is_not_named() {
        let tables = Tables::new();
        tables.note_with(|| [shader(0x80), None, None]);
        let mut looks = 0;
        tables.note_with(|| {
            looks += 1;
            if looks == 1 {
                tables.forget(0x90);
                [shader(0x90), shader(0xa0), None]
            } else {
                // (Its descriptor names nothing any more.)
                [None, shader(0xa0), None]
            }
        });
        assert_eq!(looks, 2);
        assert!(!tables.holds(0x90) && tables.holds(0xa0));
        // Releases at both looks: the resolve is passed over.
        tables.note_with(|| {
            tables.forget(0xb0);
            [shader(0xb0), None, None]
        });
        assert!(!tables.holds(0xb0));
    }

    #[test]
    fn a_table_s_upload_keeps_the_rows_it_had_when_recorded() {
        for len in [1usize, 31, 256, 4096, 64 * 4 * 150] {
            let mut rows = vec![0x11u8; len];
            let mut upload = vec![0xa5u8; len + 2];
            fill(upload[1..].as_mut_ptr(), rows.as_ptr(), len);
            // The title writes the next frame's rows there before the submission.
            rows.fill(0x22);
            assert!(upload[1..=len].iter().all(|&b| b == 0x11), "{len}: the next frame's rows");
            assert_eq!((upload[0], upload[len + 1]), (0xa5, 0xa5), "{len}: bytes beside it");
        }
    }

    #[test]
    fn only_uploads_into_a_table_are_read_at_recording() {
        TABLES.note_with(|| [shader(0x7a10), shader(0x7a20), None]);
        assert!(read_at_recording(false, 0x7a10) && read_at_recording(false, 0x7a20));
        assert!(!read_at_recording(true, 0x7a10), "a footprint is a buffer");
        assert!(!read_at_recording(false, 0x7a30) && !read_at_recording(false, 0));
        forget(0x7a10);
        forget(0x7a20);
        assert!(!read_at_recording(false, 0x7a10) && !read_at_recording(false, 0x7a20));
    }

    /// The strands' program names the widths alone, the resolve the colours alone.
    #[test]
    fn the_table_of_widths_and_those_of_colours_stand_apart() {
        let tables = Tables::new();
        tables.note_with(|| [shader(0x10), shader(0x20), None]);
        tables.note_with(|| [None, None, shader(0x30)]);
        assert!([0x10, 0x20, 0x30].iter().all(|&t| tables.holds(t)));
        tables.note_with(|| [shader(0x40), shader(0x50), None]);
        assert!([0x40, 0x50, 0x30].iter().all(|&t| tables.holds(t)) && !tables.holds(0x10));
        tables.forget(0x30);
        assert!(!tables.holds(0x30) && tables.holds(0x40) && tables.holds(0x50));
    }

    #[test]
    fn tables_already_known_are_named_again_without_the_lock() {
        let tables = Tables::new();
        tables.note_with(|| [shader(0x10), shader(0x20), None]);
        // (Held here by this very thread: taken again it would never return.)
        let _held = tables.lock.lock().unwrap();
        tables.note_with(|| [shader(0x10), shader(0x20), None]);
        assert!(tables.holds(0x10));
    }

    #[test]
    fn the_programs_are_told_by_their_whole_hash() {
        assert!(RESOLVE.iter().all(|h| views_at(h) == Some(RESOLVE_VIEWS)));
        assert_eq!(views_at(STRANDS), Some(STRANDS_VIEWS));
        assert!(["1c81", "", "9a33a94e28209a2f"].iter().all(|h| views_at(h).is_none()));
    }

    #[test]
    fn the_switch_is_on_unless_turned_off() {
        assert!(on_from(None) && on_from(Some("1")) && on_from(Some("")));
        assert!(["0", "off", "False", " no "].iter().all(|v| !on_from(Some(v))));
    }
}

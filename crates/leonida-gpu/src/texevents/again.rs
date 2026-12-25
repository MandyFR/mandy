//! A placed texture the card had no room for is placed again once there is room (`LEONIDA_TEXTURE_RETRY`, on).
//!
//! The title streams a texture in and writes one view of it; its host texture was made then or never: refused for want of
//! memory, its entry left the registry and what shows it read nothing until the title placed something there again. The
//! title's bytes stay where they are until it releases them, so nothing is lost by coming later.
//!
//! The entry now stays, with the refused texture in it. A slot that waits for a new texture keeps what it shows until that
//! one's copy has run ([`hold`]): it goes on waiting, on the levels it had if it had any. When its turn comes
//! ([`crate::resource::askagain`], the turns the targets have, with a list of their own) the textures' thread makes a
//! **new** texture, puts it in the entry and queues a read of the title's bytes, as if the title had placed it a second
//! time. The refused one is never made: a drain or a slot that has it in hand cannot show a texture nothing was copied
//! into. A slot that was made meanwhile, of this refused texture, reads nothing and is made again ([`Hosted::missed_by`]).
//!
//! Not for the textures of mip handles (`crate::mips`): their bytes come once, from the disk, and a complete texture stays
//! shown in place of one that was refused.

use super::*;
use crate::resource::askagain::{Waits, on};

static PLACED: Waits = Waits::new("placed textures");
/// The textures' thread has a turn to take.
static SENT: AtomicBool = AtomicBool::new(false);

impl Hosted {
    /// The making of the title slot at `handle` had this one, which was refused for want of room: the slot is made again
    /// once another is in its place.
    pub(crate) fn missed_by(&self, handle: u64) {
        if self.kind == MIP_HANDLE || !self.for_room.load(Relaxed) || !on() {
            return;
        }
        {
            let mut missed = self.missed.lock().unwrap_or_else(|e| e.into_inner());
            if !missed.contains(&handle) {
                missed.push(handle);
            }
        }
        // (Another took its place before the slot was noted, and will not ask for it.)
        if self.left.load(Relaxed) {
            over(self);
        }
    }

    /// It is settled as never made, unless one that asked meanwhile made it. Whether it is not made.
    pub(super) fn give_up(&self) -> bool {
        let _making = self.making.lock().unwrap_or_else(|e| e.into_inner());
        self.made.get_or_init(|| None).is_none()
    }
}

/// `refused` has left its entry to another: the slots that were made of it are made again at the next drain.
pub(super) fn over(refused: &Hosted) {
    let missed = std::mem::take(&mut *refused.missed.lock().unwrap_or_else(|e| e.into_inner()));
    if !missed.is_empty() {
        with_queue(|q| q.remakes.extend(missed));
    }
}

/// Whether the texture of `late`, just refused, waits for room, its entry left where it is.
pub(super) fn waits(late: &Late) -> bool {
    if !on() || !late.hosted.for_room.load(Relaxed) {
        return false;
    }
    let its = with_registry(|r| r.entries.get(&late.address).is_some_and(|e| Arc::ptr_eq(&e.hosted, &late.hosted)));
    if its {
        PLACED.refused(late.address as usize);
    }
    true
}

/// At a submission: has the textures' thread take a turn, if one is due. (Not in a frame reset of the title's, which is
/// about to let go of what fills the card.)
#[inline]
pub(super) fn ask() {
    if PLACED.is_due() && !crate::roomfirst::under_way() && !SENT.swap(true, Relaxed) {
        send(Work::Again);
    }
}

/// A turn, on the textures' thread.
pub(super) fn turn() {
    PLACED.due(|address| place(address as u64));
    SENT.store(false, Relaxed);
}

/// Places the texture at `address` again: whether there was room; `None` where the title has released it or placed
/// another there.
fn place(address: u64) -> Option<bool> {
    let (shape, refused) = with_registry(|r| {
        r.entries.get(&address).filter(|e| e.hosted.unmade()).map(|e| (e.shape.clone(), e.hosted.clone()))
    })?;
    let new = Arc::new(Hosted::make(&shape, refused.kind)?);
    // (With no lock held: it can take milliseconds.)
    if new.texture(Maker::Thread).is_none() {
        if new.for_room.load(Relaxed) {
            PLACED.refused(address as usize);
            return Some(false);
        }
        // Refused for another reason now (a lost card): its entry leaves, as it does then.
        let _one = EVENT.lock().unwrap_or_else(|e| e.into_inner());
        with_registry(|r| {
            if r.entries.get(&address).is_some_and(|e| Arc::ptr_eq(&e.hosted, &refused)) {
                r.unplace(address);
                told(address);
            }
        });
        return None;
    }
    let _one = EVENT.lock().unwrap_or_else(|e| e.into_inner());
    with_registry(|r| {
        let e = r.entries.get_mut(&address).filter(|e| Arc::ptr_eq(&e.hosted, &refused))?;
        new.enter();
        e.hosted = new.clone();
        refused.leave();
        told(address);
        queue_read(&new, &shape, address);
        over(&refused);
        Some(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource::askagain::FULL;

    /// A texture the title places while the card is full: it is missing, its entry waits, and once there is room it is
    /// there with the title's bytes, though the title does nothing more for it. The texture refused is never made, and a
    /// slot that was made of it is made again.
    #[test]
    #[ignore = "requires a D3D12 device and its own process"]
    fn a_placed_texture_refused_for_want_of_memory_is_there_once_there_is_room() {
        let host = crate::host::host().expect("a D3D12 device");
        eprintln!("NVIDIA {}", host.is_discrete_nvidia());
        // 64 by 64, four bytes a texel, one level.
        let key = crate::resource::placed_desc_key(&[3, 0, 0, 0, 64, 0, 64, 1 | 1 << 16, 28, 1, 0, 0, 0, 0]);
        let len = shape(&key, 0, false).expect("its levels").len as usize;
        // SAFETY: fresh memory of the process, kept for its life.
        let memory = unsafe {
            use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
            let at = VirtualAlloc(std::ptr::null(), len.next_multiple_of(1 << 16), MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE).cast::<u8>();
            assert!(!at.is_null());
            at.write_bytes(0x5A, len);
            at as u64
        };
        let mut desc = [0u32; 16];
        (desc[0], desc[1], desc[2], desc[5]) = (28, 4, 0x1688, 1);
        (desc[10], desc[11]) = (memory as u32, (memory >> 32) as u32);
        let view = View::Placed(false, key, desc);
        assert!(takes(&view));
        let entry = || with_registry(|r| r.entries.get(&memory).map(|e| e.hosted.clone()));
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let began = std::time::Instant::now();
            while !done() {
                assert!(began.elapsed().as_secs() < 10, "not {what}");
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        FULL.store(true, Relaxed);
        placed(&view);
        until("read", &|| with_queue(|q| q.uploads.iter().all(|p| matches!(*p.late.state(), Bytes::Read(..)))));
        let refused = entry().expect("its entry waits");
        assert!(refused.unmade());
        refused.missed_by(0x77);
        // The drain it was queued for: nothing to copy, and nothing made of the refused one.
        let drained = take().expect("the upload");
        assert!(drained.uploads.iter().all(|u| u.copies().is_none() && u.hosted.texture(Maker::Drain).is_none()));
        assert!(drained.remakes.is_empty(), "nothing to show yet");
        // A turn with the card still full.
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(take().is_none());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(Arc::ptr_eq(&entry().expect("it waits on"), &refused));
        FULL.store(false, Relaxed);
        let (uploads, remakes) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::new(Vec::new()));
        until("placed again", &|| {
            if let Some(drained) = take() {
                uploads.borrow_mut().extend(drained.uploads);
                remakes.borrow_mut().extend(drained.remakes);
            }
            !uploads.borrow().is_empty() && !remakes.borrow().is_empty()
        });
        let new = entry().expect("its entry");
        assert!(!Arc::ptr_eq(&new, &refused) && new.made().is_some());
        assert!(refused.unmade() && refused.left.load(Relaxed), "the refused one is never made");
        let uploads = uploads.into_inner();
        assert_eq!(uploads.len(), 1);
        assert!(Arc::ptr_eq(&uploads[0].hosted, &new) && uploads[0].copies().is_some(), "the title's bytes");
        assert_eq!(remakes.into_inner(), [0x77], "the slot that missed it");
        // One that had the refused one in hand and comes too late for that is made again all the same.
        refused.missed_by(0x78);
        assert_eq!(take().expect("a slot to make").remakes, [0x78]);
        // Released: nothing asks for it any more.
        released(memory as usize, len);
        assert!(entry().is_none());
    }
}

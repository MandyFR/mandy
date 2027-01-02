use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

use super::super::super::testgpu::Gpu;
use super::*;

/// A buffer object of the engine's.
fn object(address: u64, len: u64, stride: u16, bind: u16, flags: u16) -> Box<[u64; 9]> {
    let mut o = Box::new([0u64; 9]);
    o[1] = len / u64::from(stride) | u64::from(stride) << 32 | u64::from(bind) << 48;
    o[2] = u64::from(flags);
    o[3] = address;
    o
}

fn at(o: &[u64; 9]) -> usize {
    o.as_ptr() as usize
}

#[test]
fn only_what_looks_as_it_always_does_is_taken_for_the_notes() {
    const AT: u64 = 0x18_57be_0000;
    // SAFETY: objects of the test's.
    let looks = |o: Box<[u64; 9]>| unsafe { looks_right(at(&o)) };
    for len in SIZES {
        assert_eq!(looks(object(AT, len, STRIDE, BIND, FLAGS)), Some((AT, len)));
    }
    for other in [
        object(AT, 63 << 20, STRIDE, BIND, FLAGS),
        object(AT, 64 << 20, 16, BIND, FLAGS),
        // Programs read it too; the processor sees it.
        object(AT, 64 << 20, STRIDE, BIND | 8, FLAGS),
        object(AT, 64 << 20, STRIDE, BIND, FLAGS | 2),
    ] {
        assert_eq!(looks(other), None);
    }
}

/// Every function of the engine's that is handed the notes' address is one that ours stands in place of: nobody else would write there.
#[test]
fn ours_stand_in_place_of_both_builders() {
    let places: Vec<usize> = super::super::rays::hooks().iter().map(|hook| hook.rva).collect();
    assert!([0x249_0110, 0xFE_4E50].iter().all(|builder| places.contains(builder)), "{places:x?}");
}

#[test]
fn the_notes_have_an_address_without_memory_and_all_others_have_both() {
    let Some(gpu) = Gpu::get() else { return };
    const LEN: u64 = 64 << 20;
    // SAFETY: a reservation of the test's own.
    let memory = unsafe { VirtualAlloc(None, LEN as usize, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    assert!(!memory.is_null());
    let address = memory as u64;
    let space = Arc::new(Space::new(&gpu.device).expect("the space"));
    let buffers = Buffers::new(space.clone(), Box::new(|_| {}), Box::new(|_, _| {}));
    let (it, twin, odd) = (object(address, LEN, STRIDE, BIND, FLAGS), object(address, LEN, STRIDE, BIND, FLAGS), object(address, LEN, STRIDE, BIND | 8, FLAGS));
    let backed = || space.counts.backed.load(Relaxed);

    // SAFETY: objects of the test's, here and below.
    unsafe {
        assert!(take(at(&it), at(&it), &space, &buffers));
        assert_eq!(backed(), 0);
        // Views of it are made as ever: it has a place, with nothing behind it.
        assert!(space.place_of_any(address).is_some() && space.va(address) != 0 && !space.backed(address, 4));

        // One just like it that the engine keeps elsewhere, one that is made before the engine has written down where it is, and one that looks another way.
        assert!(!take(at(&twin), at(&it), &space, &buffers) && !take(at(&twin), 0, &space, &buffers) && !take(at(&odd), at(&odd), &space, &buffers));
        // Whoever else lies there has memory of its own account.
        buffers.created(at(&twin));
        assert!(space.backed(address, LEN) && backed() == LEN);

        // An object that had memory and is made again as this one lets it go.
        buffers.released(at(&twin));
        buffers.created(at(&it));
        assert!(take(at(&it), at(&it), &space, &buffers));
        assert!(buffers.all().is_empty(), "nobody holds memory any more");
    }
    drop((buffers, space));
    // SAFETY: the test's own reservation, which nobody uses any more.
    unsafe { VirtualFree(memory, 0, MEM_RELEASE).expect("given back") };
}

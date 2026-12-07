//! The lists' part in the copy back of written textures (`crate::copyback`): which uses note a texture written
//! (`HostList::wrote`).

use super::host;
use crate::object::This;

/// A title texture in memory of the test's own (64x64 RGBA8, one level, a render target), made as
/// `crate::resource::texture_at` makes one for views the title placed.
fn title_texture() -> This {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
    const RENDER_TARGET_FLAG: u32 = 0x1;
    let desc = [3u32, 0, 0, 0, 64, 0, 64, 0x1_0001, 28, 1, 0, 0x105, RENDER_TARGET_FLAG, 0];
    let whole = crate::resource::placed_bytes(&desc).unwrap() as usize;
    // SAFETY: memory of our own that stays.
    let at = unsafe { VirtualAlloc(std::ptr::null(), whole, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    assert!(!at.is_null());
    crate::resource::texture_at(at as u64, &desc).unwrap()
}

/// The model fills a list's `wrote` where a command of the title's uses a texture in a write state
/// (`HostList::uses`), and nowhere else: not at the layer's own moves (`HostList::transition`, as an upload's copy
/// into the texture takes it to COPY_DEST) and not at the title's barriers (`HostList::transition_queued`, as
/// `crate::list` passes them). One list each.
#[test]
fn only_a_title_command_use_notes_a_texture_written() {
    const RENDER_TARGET: u32 = 0x4;
    const COPY_DEST: u32 = 0x400;
    let Some(host) = host() else { return };
    let texture = title_texture();
    let (own, barrier, title) = (host.new_list().unwrap(), host.new_list().unwrap(), host.new_list().unwrap());
    crate::event_memory::ON_IN_TEST.set(true);
    let _ = own.transition(texture, COPY_DEST);
    let _ = barrier.transition_queued(texture, RENDER_TARGET, Some(&mut Vec::new()));
    // A command of the title's that writes it: a draw's target.
    let _ = title.uses(texture, RENDER_TARGET);
    crate::event_memory::ON_IN_TEST.set(false);
    let noted = [&own, &barrier, &title].map(|list| list.wrote().len());
    for list in [own, barrier, title] {
        list.close();
    }
    assert_eq!(noted, [0, 0, 1], "noted by the layer's own move, the title's barrier, the title's use");
}

/// The model's `if !own`: behind a submission of a list of the layer's own (`own_list`, as `Host::execute_own` sends
/// the present's copy) nothing is copied back (`crate::copyback::behind`), though the list writes a texture the title
/// reads through a readback buffer; behind the same list sent as the title's lists are, its copy is made and runs.
/// Both are waited for here (`Host::execute_own` sends ahead, which the crate's tests do not land): the gate does
/// not depend on it.
#[test]
fn nothing_is_copied_back_behind_an_own_submission() {
    use crate::copyback::buffers::{Case, copies_of, forget, texture_buffer};
    const RENDER_TARGET: u32 = 0x4;
    let Some(host) = host() else { return };
    let texture = title_texture();
    // Its readback buffer, made with its host copy: owed no copy of its own (`buffers::written`'s first ones).
    assert!(crate::resource::host_copy_made(texture).is_none());
    texture_buffer(texture as usize, Case::ReadMap).unwrap();
    let writes = || {
        let list = host.new_list().unwrap();
        crate::event_memory::ON_IN_TEST.set(true);
        let _ = list.uses(texture, RENDER_TARGET);
        crate::event_memory::ON_IN_TEST.set(false);
        list.close();
        list
    };
    let own = writes();
    let _ = host.submit(&[&own], &[], false, true);
    let behind_own = copies_of(texture as usize);
    let title = writes();
    let _ = host.submit(&[&title], &[], false, false);
    let behind_title = copies_of(texture as usize);
    forget(texture as usize);
    drop((own, title));
    assert_eq!(behind_own, Some((0, 0)), "copies in the air and run behind the own submission");
    assert!(behind_title.is_some_and(|(_, ran)| ran > 0), "a copy ran behind the title's: {behind_title:?}");
}

/// Diagnostics: the title's use that writes a texture is a list's write of it (`HostTexture::note_list_write`, read
/// at a lock's close by `crate::texevents`), noted with the write for the copy back as the model does; the layer's
/// own move into a write state is not.
#[cfg(feature = "diagnostics")]
#[test]
fn a_title_command_use_that_writes_is_a_lists_write() {
    const RENDER_TARGET: u32 = 0x4;
    const COPY_DEST: u32 = 0x400;
    let Some(host) = host() else { return };
    let texture = title_texture();
    let (own, title) = (host.new_list().unwrap(), host.new_list().unwrap());
    crate::event_memory::ON_IN_TEST.set(true);
    let _ = own.transition(texture, COPY_DEST);
    let copy = crate::resource::host_copy_made(texture).unwrap();
    let by_move = copy.take_list_write();
    let _ = title.uses(texture, RENDER_TARGET);
    let by_use = copy.take_list_write();
    crate::event_memory::ON_IN_TEST.set(false);
    for list in [own, title] {
        list.close();
    }
    assert_eq!((by_move, by_use), (false, true), "a list's write by the layer's own move, by the title's use");
}

/// Diagnostics: the barriers the copy back takes a texture to the copy source state with are counted (the model's
/// `BRACKETS`), one per texture whose state does not hold the copy's read.
#[cfg(feature = "diagnostics")]
#[test]
fn the_copy_backs_brackets_are_counted() {
    use crate::barriers::{ACCESS_COPY_SOURCE, bracket, stats};
    const RENDER_TARGET: u32 = 0x4;
    if host().is_none() {
        return;
    }
    let texture = title_texture();
    let copy = crate::resource::host_copy(texture).unwrap();
    copy.state.store(RENDER_TARGET, std::sync::atomic::Ordering::Relaxed);
    let before = stats::count(stats::BRACKETS);
    let (there, back) = bracket(&copy, ACCESS_COPY_SOURCE);
    let counted = stats::count(stats::BRACKETS) - before;
    assert_eq!((there.len(), back.len()), (1, 1));
    // (At least: the other tests' copies back count theirs too.)
    assert!(counted >= 1, "counted {counted}");
}

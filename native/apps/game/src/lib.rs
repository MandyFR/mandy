//! The library the game's PC program begins in (`leonida_native_pc::system::program`, docs/PC_SYSTEM.md): Windows starts the program, whose first
//! instruction jumps to [`leonida_native_start`].

/// Memory for our own code: every thread takes it from a store of its own, so the threads that record, read files and make pipelines do not wait for
/// each other. (The engine has its own ways; what it asks the C library for is Windows'.)
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The program's beginning: ours is set up on this thread, then it goes on at the game's own beginning, with the stack as Windows gave it.
///
/// # Safety
/// Only the program's first instruction may go here.
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "system" fn leonida_native_start() {
    core::arch::naked_asm!("sub rsp, 40", "call {begin}", "add rsp, 40", "jmp rax", begin = sym begin)
}

extern "system" fn begin() -> usize {
    use mimalloc::sys::*;
    // Memory given back goes back to Windows after 200 ms, and a page of it only counts once it is used. The rest stays as 3.3.2 had it, with which our
    // figures were taken: no waiting four times as long, large blocks as any other, and no block moved to a place twice its size as it grows.
    // (3.3.2 took a short thread that ended for the main one, where Windows gave it the same address, and freed a store that was still in use.)
    let settings = [
        (mi_option_purge_delay, 200),
        (mi_option_page_commit_on_demand, 1),
        (mi_option_arena_purge_mult, 1),
        (mi_option_arena_purge_immediate_size, std::ffi::c_long::MAX),
        (mi_option_remap_threshold, 0),
    ];
    for (option, value) in settings {
        // SAFETY: an option of the version this is built with, set before anything else is asked of it.
        unsafe { mi_option_set_default(option, value) };
    }
    let entry = leonida_native_pc::start::begin();
    // SAFETY (both): no requirement.
    if leonida_native_pc::start::gives_back_aside(|| unsafe { mi_arenas_purge() }) {
        // (Nothing is due by itself any more: whoever came along did it for all threads, one that records a frame as well as any other.)
        unsafe { mi_option_set(mi_option_purge_delay, std::ffi::c_long::MAX) };
    }
    entry
}

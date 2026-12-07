//! The barriers the layer records of its own on a title texture, at a submission, ahead of or behind the title's
//! lists: each host texture is taken from the state the lists submitted so far leave it in to the state a command of
//! the layer's uses it in, and back ([`bracket`]).
//!
//! The state a host texture is in at a submission is `HostTexture::state`: the lists' prelude plans, made in
//! submission order on the submitting thread, set it to the state each list leaves the texture in
//! (`HostList::prepare_prelude`), so once the runs' plans are made it is the state the runs leave it in. (The model
//! keeps a layout per subresource, applied as each list is submitted; here the title's states are the host's and a
//! texture has one.)

use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_STATES, ID3D12GraphicsCommandList};

use crate::resource::HostTexture;

/// The copy source state.
pub(crate) const ACCESS_COPY_SOURCE: u32 = 0x800;

/// The common state.
const COMMON: u32 = 0;

/// The accesses of the model's table, as host states: a shader's read, a copy's read, a copy's write.
const ACCESSES: [u32; 3] = [0x40 | 0x80, ACCESS_COPY_SOURCE, 0x400];

/// Whether a texture in host state `state` may be used with `access` (one of [`ACCESSES`]) with no change of state,
/// by the model's table of the accesses each layout is compatible with: the common layout holds each of them (on the
/// host a texture in the common state is promoted to it at the use and decays back to it), and so does a state that
/// names it. (The model's host has the title's layouts, in which a shader read layout holds a copy's read too; a host
/// state of shader reads alone does not name it, and is taken to it and back.)
fn holds(state: u32, access: u32) -> bool {
    ACCESSES.contains(&access) && (state == COMMON || state & access != 0)
}

/// The barriers that take host texture `texture`, at a submission (ahead of or behind its lists: the state it has
/// is that of the lists submitted, `HostTexture::state`), to the state in which a list of the layer's may use it
/// with `access` ([`ACCESS_COPY_SOURCE`]), and those that take it back: none where its state holds the access.
pub(crate) fn bracket(texture: &HostTexture, access: u32) -> (Vec<D3D12_RESOURCE_BARRIER>, Vec<D3D12_RESOURCE_BARRIER>) {
    let state = texture.state.load(std::sync::atomic::Ordering::Relaxed);
    if holds(state, access) {
        return (Vec::new(), Vec::new());
    }
    let (state, access) = (D3D12_RESOURCE_STATES(state as i32), D3D12_RESOURCE_STATES(access as i32));
    let there = vec![crate::host::transition(&texture.texture, state, access)];
    #[cfg(feature = "diagnostics")]
    stats::add(stats::BRACKETS, there.len() as u64);
    (there, vec![crate::host::transition(&texture.texture, access, state)])
}

/// One `ResourceBarrier` call of `barriers` into `list`, a list of the layer's own (nothing for none).
pub(crate) fn record_textures(list: &ID3D12GraphicsCommandList, barriers: &[D3D12_RESOURCE_BARRIER]) {
    if barriers.is_empty() {
        return;
    }
    // SAFETY: an open list of the layer's; the barriers name live textures (the work holds them).
    unsafe { list.ResourceBarrier(barriers) };
}

#[cfg(feature = "diagnostics")]
pub(crate) mod stats {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    pub(crate) const BRACKETS: usize = 0;
    const COUNTERS: usize = 1;

    static COUNT: [AtomicU64; COUNTERS] = [const { AtomicU64::new(0) }; COUNTERS];

    pub(crate) fn add(c: usize, n: u64) {
        COUNT[c].fetch_add(n, Relaxed);
    }

    /// The barrier line of the diagnostics report, per frame, with `LEONIDA_EVENT_MEMORY` (nothing is bracketed
    /// without it).
    pub(crate) fn report(frames: f64) {
        if !crate::event_memory::on() {
            return;
        }
        let c: Vec<f64> = COUNT.iter().map(|a| a.swap(0, Relaxed) as f64 / frames).collect();
        tracing::debug!(
            "  the layer's own on title textures per frame: {:.1} textures taken to the copy source state and back at \
             a submission (the copy back)",
            c[BRACKETS],
        );
    }

    /// For a test: counter `c` now.
    #[cfg(test)]
    pub(crate) fn count(c: usize) -> u64 {
        COUNT[c].load(Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_that_names_the_copy_source_holds_it() {
        assert!(holds(0x800, ACCESS_COPY_SOURCE));
        // The read states together hold it when they name it.
        assert!(holds(0x40 | 0x80 | 0x800, ACCESS_COPY_SOURCE));
    }

    #[test]
    fn the_common_state_holds_a_copys_read() {
        // The model's table: the common layout holds COPY_SOURCE, so no barrier goes around the copy.
        assert!(holds(0, ACCESS_COPY_SOURCE));
    }

    #[test]
    fn the_other_states_are_taken_to_it_and_back_explicitly() {
        // Targets, unordered access, depth write, shader reads, copy and resolve destinations.
        for state in [0x4, 0x8, 0x10, 0x40, 0x80, 0xc0, 0x400, 0x1000] {
            assert!(!holds(state, ACCESS_COPY_SOURCE), "{state:#x}");
        }
    }

    #[test]
    fn only_the_tables_accesses_are_held() {
        // The model's table: the common layout holds a shader's read and a copy's read or write; an access outside
        // the table is held by no state.
        const RENDER_TARGET: u32 = 0x4;
        assert!(holds(COMMON, 0x40 | 0x80));
        assert!(holds(COMMON, 0x400));
        assert!(!holds(COMMON, RENDER_TARGET));
        assert!(!holds(RENDER_TARGET, RENDER_TARGET));
    }

    /// Diagnostics builds without `LEONIDA_EVENT_MEMORY` print no brackets line (nothing is bracketed there).
    #[cfg(feature = "diagnostics")]
    #[test]
    fn the_brackets_line_is_left_out_with_the_switch_off() {
        assert!(!crate::event_memory::on(), "run with LEONIDA_EVENT_MEMORY unset");
        let output = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(output.reopen().unwrap())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            stats::report(1.0);
            tracing::debug!("a debug line the capture holds");
        });
        let log = std::fs::read_to_string(output.path()).unwrap();
        assert!(log.contains("a debug line the capture holds"), "{log}");
        assert!(!log.contains("taken to the copy source state"), "{log}");
    }
}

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

/// Whether a texture in host state `state` may be used with `access` with no change of state: the state names it
/// (the model's compatibility table of layouts; a host state has no such table, and the common state is not taken
/// to be promoted: the transition from it is explicit, as the prelude's are).
fn holds(state: u32, access: u32) -> bool {
    state & access != 0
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
    (
        vec![crate::host::transition(&texture.texture, state, access)],
        vec![crate::host::transition(&texture.texture, access, state)],
    )
}

/// One `ResourceBarrier` call of `barriers` into `list`, a list of the layer's own (nothing for none).
pub(crate) fn record_textures(list: &ID3D12GraphicsCommandList, barriers: &[D3D12_RESOURCE_BARRIER]) {
    if barriers.is_empty() {
        return;
    }
    // SAFETY: an open list of the layer's; the barriers name live textures (the work holds them).
    unsafe { list.ResourceBarrier(barriers) };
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
    fn the_other_states_are_taken_to_it_and_back_explicitly() {
        // Targets, unordered access, copy destination, shader reads, and the common state, which is not taken to be
        // promoted.
        for state in [0, 0x4, 0x8, 0x10, 0x40, 0x80, 0xc0, 0x400, 0x1000] {
            assert!(!holds(state, ACCESS_COPY_SOURCE), "{state:#x}");
        }
    }
}

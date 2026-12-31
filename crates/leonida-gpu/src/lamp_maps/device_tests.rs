//! What a shadow map holds with the maps left out, and that others are drawn as ever: on Windows' software card, nobody's
//! own is touched. Each test in a process of its own, for the switches are read once.

use windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList;

use super::*;
use crate::barriers::title_transition;
use crate::draw::State;
use crate::host::host;
use crate::resource::latetwin::device_tests::{Card, DEPTH_WRITE, READ, UNORDERED, clear, copies, held_title_with};
use crate::resource::{HostTexture, host_copy, twin_there};

const SLICES: u16 = 3;
/// What stands in the map before: old memory.
const OLD: f32 = 0.25;

struct Drawn {
    this: usize,
    copy: Arc<HostTexture>,
    list: HostList,
    card: Card,
    /// The slot the title's view of slice 1 is in, and that view's words.
    slot: Box<[u64; 14]>,
    state: State,
    _title: Box<dyn std::any::Any>,
}

impl Drawn {
    /// A square map of 256 and three slices, all of them [`OLD`], slice 1 the target with no colour beside it, and a
    /// pipeline whose pixel program has these `outputs`.
    fn new(switch: &str, outputs: &[&str]) -> Drawn {
        Drawn::of(switch, outputs, true)
    }

    /// [`Drawn::new`], the depth test passed by the nearer pixel or by every one.
    fn of(switch: &str, outputs: &[&str], nearer_wins: bool) -> Drawn {
        Drawn::with((SWITCH, switch), [256, 256], Some(outputs), nearer_wins)
    }

    /// [`Drawn::of`] with the switch of this name, a map of this size, and a pixel program or none.
    fn with((name, switch): (&str, &str), size: [u32; 2], outputs: Option<&[&str]>, nearer_wins: bool) -> Drawn {
        crate::host::ON_SOFTWARE.store(true, Relaxed);
        // SAFETY: a process of its own, ahead of all that reads it.
        unsafe { std::env::set_var(name, switch) };
        assert_eq!(left_out(), switch == "0");
        let (card, (this, held)) = (Card::new(), held_title_with(53, SLICES, size, 6));
        let copy = host_copy(this as This).expect("a host copy").clone();
        let list = host().unwrap().new_list().expect("a list");
        let format = crate::depth16::depth(55) as i32;
        (0..u32::from(SLICES)).for_each(|slice| clear(&list, &copy, format, (0, slice), OLD, None));
        copies();
        let mut slot = Box::new([0u64; 14]);
        let handle = view_of(&mut slot, this, 1);
        let mut state = State::default();
        const KEY: &str = "00000000000000000000000000000001";
        state.set_pipeline(match outputs {
            Some(outputs) => {
                let program = super::tests::container(outputs);
                crate::pipeline::title_pipeline_of_a_pixel_program_for_test(KEY, "a lamp's", program, nearer_wins)
            }
            None => crate::pipeline::title_pipeline_without_a_pixel_program_for_test(KEY, nearer_wins),
        });
        state.set_targets(&list, &[], handle);
        Drawn { this, copy, list, card, slot, state, _title: held }
    }

    /// The first texel of each slice, the list run. (The texture is in a layout that can be copied from.)
    fn slices(&self) -> Vec<f32> {
        self.list.close();
        let sent: windows::Win32::Graphics::Direct3D12::ID3D12CommandList = self.list.list.to_send().expect("a list to send");
        self.card.run(sent);
        let wide = crate::depth16::wide();
        let texel = |t: [u8; 4]| if wide { f32::from_le_bytes(t) } else { f32::from(u16::from_le_bytes([t[0], t[1]])) / 65535.0 };
        self.card.texels(&self.copy.texture, 0, usize::from(SLICES), None).into_iter().map(texel).collect()
    }

    fn moves(&self, before: u32, after: u32) {
        title_transition(&self.list, self.this, u32::MAX, before, after);
    }
}

/// The title's view of a slice of its map, in `slot`: its handle.
fn view_of(slot: &mut [u64; 14], this: usize, slice: u32) -> u64 {
    // D16_UNORM, TEXTURE2DARRAY, no flags; mip 0, the first slice, one of them.
    let view = [55u32, 4, 0, 0, slice, 1];
    let handle = slot.as_mut_ptr() as u64;
    crate::descriptor::create_dsv(std::ptr::null(), this as This, &view, handle);
    handle
}

fn near(slices: &[f32], expected: [f32; 3]) {
    assert!(slices.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4), "{slices:?} for {expected:?}");
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_lamps_map_left_out_is_lit_where_it_would_have_been_drawn() {
    let mut d = Drawn::new("0", &["SV_Depth"]);
    // Each kind of draw call the title has.
    d.state.dispatch_mesh(&d.list, 5);
    d.state.draw(&d.list, 3, 1, 0, 0);
    d.state.draw_indexed(&d.list, 3, 1, 0, 0, 0);
    const MESH: u32 = 10;
    assert!(d.state.execute_indirect(&d.list, (MESH, 12, 1), 0, None), "done: nothing of it is to be recorded");
    assert_eq!((DRAWS.load(Relaxed), COPIES.load(Relaxed)), (4, 0));
    assert!(said().unwrap().contains("4 draws of 1 different"), "{:?}", said());
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD, LIT, OLD]);
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_lamps_map_whose_copy_is_left_out_is_lit_whole_and_has_nothing_of_its_twin() {
    let d = Drawn::new("0", &["SV_Depth"]);
    d.moves(DEPTH_WRITE, UNORDERED);
    // (Not known for a lamp's before the copy: its twin was given what it holds, once.)
    assert_eq!(copies(), [0, 1]);
    assert!(takes_copy(d.this as This));
    d.moves(UNORDERED, READ);
    d.moves(READ, UNORDERED);
    d.moves(UNORDERED, READ);
    assert_eq!(copies(), [0, 0], "neither way from here on");
    assert_eq!(COPIES.load(Relaxed), 1);
    near(&d.slices(), [LIT; 3]);
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_barrier_of_one_slice_lights_that_slice_alone() {
    let d = Drawn::new("0", &["SV_Depth"]);
    assert!(takes_copy(d.this as This));
    title_transition(&d.list, d.this, 2, DEPTH_WRITE, UNORDERED);
    title_transition(&d.list, d.this, 2, UNORDERED, DEPTH_WRITE);
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD, OLD, LIT]);
}

/// One of the sun's: four times as high as wide, and most of what is drawn into it has no pixel program.
#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn with_every_map_left_out_the_suns_is_lit_where_it_would_have_been_drawn() {
    let mut d = Drawn::with((EVERY, "0"), [64, 256], None, true);
    d.state.dispatch_mesh(&d.list, 5);
    d.state.draw(&d.list, 3, 1, 0, 0);
    d.state.draw_indexed(&d.list, 3, 1, 0, 0, 0);
    const MESH: u32 = 10;
    assert!(d.state.execute_indirect(&d.list, (MESH, 12, 1), 0, None), "done: nothing of it is to be recorded");
    assert_eq!((DRAWS.load(Relaxed), DRAWN.load(Relaxed)), (4, 0));
    assert!(said().unwrap().contains("4 draws (4 of 64x256)"), "{:?}", said());
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD, LIT, OLD]);
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn with_every_map_left_out_a_lamps_is_too() {
    let mut d = Drawn::with((EVERY, "0"), [256, 256], Some(&["SV_Depth"]), true);
    d.state.dispatch_mesh(&d.list, 5);
    assert_eq!(DRAWS.load(Relaxed), 1);
    d.moves(DEPTH_WRITE, UNORDERED);
    assert!(takes_copy(d.this as This), "and its copy");
    d.moves(UNORDERED, READ);
    near(&d.slices(), [LIT; 3]);
}

/// The lamps' switch leaves the sun's maps alone.
#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn with_the_lamps_left_out_the_suns_is_drawn() {
    let mut d = Drawn::with((SWITCH, "0"), [64, 256], None, true);
    d.state.dispatch_mesh(&d.list, 5);
    assert_eq!(DRAWS.load(Relaxed), 0);
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD; 3]);
}

/// What keeps the farther pixel of such a map is not left out, and is counted apart; beside a colour target it is not of
/// that kind.
#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn with_every_map_left_out_a_draw_that_keeps_the_farther_pixel_is_drawn_and_counted_apart() {
    let mut d = Drawn::with((EVERY, "0"), [64, 256], None, true);
    d.state.set_pipeline(crate::pipeline::title_pipeline_that_keeps_the_farther_for_test("00000000000000000000000000000002"));
    d.state.dispatch_mesh(&d.list, 5);
    let counts = || [&DRAWS, &FARTHER, &DRAWN].map(|count| count.load(Relaxed));
    assert_eq!(counts(), [0, 1, 0]);
    let farther = || panic!("asked for only with no colour target");
    assert!(!takes_draw(d.this as This, 1, || false, farther, None));
    assert_eq!(counts(), [0, 1, 1]);
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD; 3]);
}

/// A rectangle over all of a 16-bit depth is no shadow's: it is not left out, and is counted as such. (The pipelines here
/// are refused ones: what is not left out draws nothing either, but clears nothing.)
#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn with_every_map_left_out_a_pass_that_takes_every_pixel_is_drawn() {
    let mut d = Drawn::with((EVERY, "0"), [64, 256], Some(&["SV_Depth"]), false);
    d.state.draw(&d.list, 3, 1, 0, 0);
    assert_eq!((DRAWS.load(Relaxed), DRAWN.load(Relaxed)), (0, 1));
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD; 3]);
}

/// Every slice the title sets as its target is cleared, not the first one of a list alone.
#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn each_slice_that_would_have_been_drawn_is_lit() {
    let mut d = Drawn::new("0", &["SV_Depth"]);
    for slice in [0, 2] {
        let handle = view_of(&mut d.slot, d.this, slice);
        d.state.set_targets(&d.list, &[], handle);
        d.state.dispatch_mesh(&d.list, 5);
    }
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [LIT, OLD, LIT]);
}

/// A rectangle over all of a square depth, which writes the depth and takes every pixel (a mask, a copy), is no lamp's.
#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_pass_that_takes_every_pixel_is_not_a_lamps() {
    let mut d = Drawn::of("0", &["SV_Depth"], false);
    d.state.draw(&d.list, 3, 1, 0, 0);
    assert_eq!(DRAWS.load(Relaxed), 0);
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD; 3]);
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn a_square_map_whose_program_writes_no_depth_is_not_a_lamps() {
    let mut d = Drawn::new("0", &["SV_Target"]);
    d.state.dispatch_mesh(&d.list, 5);
    assert_eq!(DRAWS.load(Relaxed), 0);
    d.moves(DEPTH_WRITE, READ);
    near(&d.slices(), [OLD; 3]);
}

#[test]
#[ignore = "requires a D3D12 device and its own process"]
fn without_the_switch_nothing_is_left_out_and_the_twin_is_copied_both_ways() {
    let mut d = Drawn::new("1", &["SV_Depth"]);
    d.state.dispatch_mesh(&d.list, 5);
    assert_eq!((DRAWS.load(Relaxed), said()), (0, None));
    d.moves(DEPTH_WRITE, UNORDERED);
    let twin = twin_there(d.this as This).expect("its twin").clone();
    // SAFETY: an open list and a live texture; a write of the twin that nothing here knows.
    let _: &ID3D12GraphicsCommandList = &d.list.list;
    d.list.list.texture_written(windows::core::Interface::as_raw(&twin.colour.texture) as usize);
    d.moves(UNORDERED, READ);
    assert_eq!(copies(), [1, 1]);
    near(&d.slices(), [OLD; 3]);
    let _ = &d.slot;
}

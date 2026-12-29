use super::*;
use crate::*;

/// The size of the title's image.
const IMAGE: usize = 0xB06_D000;

/// Bytes of ours in place of the title's code: as many, and for the loads of the interface's size a displacement that
/// leads to it, as the title's do.
fn ours(place: Place) -> Option<Vec<u8>> {
    let (at, len) = (place.0, place.1.length());
    let mut code = vec![0x90; len];
    if HUD_SITES.iter().any(|site| site.0 == at) {
        let d = if len == 10 { 5 } else { len - 4 };
        code[d..d + 4]
            .copy_from_slice(&((UI_SIZE as i64 - (at + len) as i64) as i32).to_le_bytes());
    }
    Some(code)
}

fn wide(res: (u32, u32)) -> Options {
    Options::new(res)
}

fn scaled(res: (u32, u32), hud_scale: f64) -> Options {
    Options {
        hud_scale: Some(hud_scale),
        ..Options::new(res)
    }
}

/// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its executable); skipped without. It is only read.
#[test]
fn every_byte_expected_is_the_builds() {
    let Some(file) = leonida_core::title_code::player_copy() else {
        return;
    };
    let read = |rva: usize, len: usize| {
        // The end of the last page of code is not in the file: zeros in memory. As is the page of ours.
        if (0x5F4_0A00..0x5F4_1000).contains(&rva) || rva >= IMAGE {
            return Some(vec![0; len]);
        }
        leonida_core::title_code::in_file(&file, rva, len).map(<[u8]>::to_vec)
    };
    let take = |(rva, code): Place| read(rva, code.length()).filter(|found| code.is(found));
    let page = IMAGE + 0x3000;
    for res in WIDE_SIZES
        .into_iter()
        .chain([(2224, 928), (2560, 1600), (1440, 1080)])
    {
        for hud_scale in [None, Some(0.8), Some(1.0), Some(1.5)] {
            let o = Options {
                fov: Some(1.2),
                plane: true,
                hud_scale,
                ..wide(res)
            };
            let list =
                patch_list(&o, page, &take).unwrap_or_else(|at| panic!("{o:?}: title+{at:#x}"));
            assert_eq!(differing(&list, &read), [], "{o:?}");
            // No two of them on the same bytes, and as many bytes written as compared.
            let mut spans: Vec<(usize, usize)> = list
                .iter()
                .map(|(at, old, _)| (*at, *at + old.len()))
                .collect();
            spans.sort_unstable();
            assert!(spans.windows(2).all(|two| two[0].1 <= two[1].0), "{o:?}");
            assert!(
                list.iter()
                    .all(|(_, old, new)| old.len() == new.len() && old != new),
                "{o:?}"
            );
        }
    }
}

#[test]
fn the_cameras_angle_is_not_scaled_by_the_nearest_shape_the_title_lists() {
    for res in WIDE_SIZES.into_iter().chain([(2560, 1600)]) {
        let list = patch_list(&wide(res), IMAGE + 0x3000, &ours).unwrap();
        let calls: Vec<_> = list.iter().filter(|p| p.0 == 0x416_323B).collect();
        assert_eq!(calls.len(), 1, "{res:?}");
        assert_eq!(calls[0].2, hex("0f1f440000"), "{res:?}: a five-byte nop");
    }
}

#[test]
fn a_size_the_title_lists_is_left_alone() {
    for (w, h) in leonida_game::settings::TITLE_SIZES {
        for (on, centred) in [(true, false), (true, true), (false, false)] {
            assert_eq!(way((w, h), on, centred), Way::Listed, "{w}x{h}");
        }
        assert_eq!(automatic((w, h), None), None, "{w}x{h}");
    }
}

#[test]
fn a_wide_size_takes_one_way_and_never_two() {
    assert_eq!(way((3440, 1440), true, false), Way::Whole);
    assert_eq!(way((3440, 1440), true, true), Way::Centred);
    assert_eq!(way((3440, 1440), false, false), Way::Centred);
    assert_eq!(way((2560, 1080), true, false), Way::Whole);
    assert_eq!(
        way((2560, 1080), true, true),
        Way::Whole,
        "the middle is for two sizes"
    );
    assert_eq!(way((2560, 1080), false, false), Way::No);
    assert_eq!(
        way((7680, 2160), true, false),
        Way::No,
        "too many pixels for the title's pools"
    );
    assert_eq!(way((320, 100), true, false), Way::No);
}

#[test]
fn a_wide_monitor_gets_its_own_size_and_the_others_none_of_ours() {
    for monitor in WIDE_SIZES.into_iter().chain([(2880, 1200), (3840, 1200)]) {
        assert_eq!(automatic(monitor, None), Some(monitor), "{monitor:?}");
    }
    for monitor in [
        (2560, 1600),
        (1920, 1200),
        (1366, 768),
        (4096, 2160),
        (5120, 2880),
        (1080, 1920),
        (0, 0),
    ] {
        assert!(
            !is_wide(monitor) && automatic(monitor, None).is_none(),
            "{monitor:?}"
        );
    }
    // Two 4K screens side by side: the same shape, as many pixels as the pools hold.
    assert_eq!(automatic((7680, 2160), None), Some((5120, 1440)));
    // The small profile keeps 1080p's pixels, at the screen's shape.
    for monitor in [(2560, 1080), (3440, 1440), (5120, 1440), (5120, 2160)] {
        let (w, h) = automatic(monitor, Some(1920 * 1080)).unwrap();
        assert!(
            w * h <= 1920 * 1080 && w * h > 1920 * 1080 * 97 / 100,
            "{monitor:?}: {w}x{h}"
        );
        let shape = f64::from(w) / f64::from(h) * f64::from(monitor.1) / f64::from(monitor.0);
        assert!(
            (shape - 1.0).abs() < 0.01,
            "{monitor:?}: {w}x{h} has no bars"
        );
    }
}

#[test]
fn the_interface_is_only_as_small_as_the_pools_hold() {
    assert_eq!(hud_scale_held((3440, 1440), 0.5), 0.8);
    assert_eq!(hud_scale_held((3440, 1440), 1.25), 1.25);
    let held = hud_scale_held((5120, 1440), 0.8);
    assert!(
        held > 0.95 && held < 1.0 && host_covers(&scaled((5120, 1440), held)),
        "{held}"
    );
}

/// Where Windows put the game when the HUD scale was lost: 176 MB from the end of the address space.
const HIGH_BASE: usize = 0x7fff_f4f8_0000;
/// The end of what a process can allocate.
const USER_END: usize = 0x7fff_ffff_0000;

#[test]
fn memory_near_the_game_is_looked_for_below_it_too() {
    for (base, bytes) in [
        (HIGH_BASE, HUD_MEM),
        (0x1_4000_0000, 0x10_0000),
        (0x2_0000, 0x1000),
    ] {
        let all: Vec<usize> = near_addresses(base, IMAGE, bytes).collect();
        assert!(all[0] >= base + IMAGE, "above the game first");
        assert!(all.iter().all(|a| *a >= 0x10000
            && a % 0x10000 == 0
            && (a + bytes <= base || *a >= base + IMAGE)));
        // rel32 reaches both ways between any byte of the block and any byte of the image.
        let (low, high) = (
            *all.iter().min().unwrap(),
            all.iter().max().unwrap() + bytes,
        );
        assert!(base + IMAGE - low.min(base) < 1 << 31 && high - base < 1 << 31);
    }
    let usable: Vec<usize> = near_addresses(HIGH_BASE, IMAGE, HUD_MEM)
        .filter(|a| a + HUD_MEM <= USER_END)
        .collect();
    assert!(
        !usable.is_empty() && usable.iter().all(|a| *a < HIGH_BASE),
        "nothing fits above: {:#x?}",
        usable.first()
    );
}

#[test]
fn a_game_at_the_top_of_the_address_space_still_gets_its_memory() {
    let at = alloc_near(HIGH_BASE, IMAGE, HUD_MEM).expect("memory near the game");
    assert!(at + HUD_MEM <= HIGH_BASE);
    let byte = at as *mut u8;
    // SAFETY: the block just allocated, and nothing else has it.
    unsafe {
        byte.write_volatile(0xc3);
        assert_eq!(byte.read_volatile(), 0xc3);
    }
}

#[test]
fn the_hud_stubs_reach_the_game_from_below_it() {
    let (w, h, k) = (1920, 1200, 2.0);
    let base = HIGH_BASE;
    let dest = |at: usize, code: &[u8], i: usize| {
        // where the rel32 at code[i] leads
        let next = base.wrapping_add(at) + i + 4;
        next.wrapping_add_signed(i32::from_le_bytes(code[i..i + 4].try_into().unwrap()) as isize)
    };
    for block in [
        base - 0x10000,
        base - 0x4000 * 0x10000,
        base + IMAGE + 0x3000,
    ] {
        let at = block.wrapping_sub(base);
        let (code, sites) = hud_stubs(w, h, k, at, false, &ours).unwrap();
        let mut stubs = 0;
        for (site, old, new) in sites
            .iter()
            .filter(|s| HUD_SITES.iter().any(|h| h.0 == s.0))
        {
            let stub = dest(*site, new, 1);
            assert!(
                (block..block + code.len()).contains(&stub),
                "{site:#x} jumps to {stub:#x}"
            );
            // Each stub ends with the game's own load, then the jump back past it.
            let back = (stub - block..code.len().saturating_sub(4))
                .find(|&i| code[i] == 0xe9 && dest(at, &code, i + 1) == base + site + old.len());
            assert!(back.is_some(), "{site:#x} never returns");
            stubs += 1;
        }
        assert_eq!(stubs, HUD_SITES.len());
    }
}

#[test]
fn the_interface_keeps_4k_proportions_on_every_shape() {
    assert_eq!(hud_k(&wide((7680, 1080))), Some(2.0));
    assert_eq!(
        hud_k(&scaled((7680, 1080), 0.8)),
        Some(16384.0 / 7680.0),
        "UI target capped at 16384 wide"
    );
    assert_eq!(hud_k(&wide((3440, 1440))), Some(1.5));
    assert_eq!(hud_k(&wide((5120, 2160))), Some(1.01));
    assert_eq!(hud_k(&scaled((5120, 2160), 0.8)), Some(1.25));
    assert_eq!(hud_k(&wide((3840, 2160))), None);
    assert_eq!(
        hud_k(&wide((1440, 1080))),
        Some(3840.0 / 1440.0),
        "4:3: 3840 wide, not 2160 high"
    );
    assert_eq!(ui_size(&scaled((3440, 1440), 0.8)), (6450, 2700));
    assert_eq!(ui_size(&wide((2560, 1080))), (5120, 2160));
}

#[test]
fn the_pools_of_this_host_hold_every_size_offered() {
    for res in WIDE_SIZES {
        assert!(host_covers(&wide(res)), "{res:?}");
        assert!(title_lists(res.0, res.1) || way(res, true, false) == Way::Whole);
    }
    assert!(
        host_covers(&scaled((3440, 1440), 0.8)),
        "a 6450x2700 interface ran on the stock pools"
    );
    assert!(
        !host_covers(&scaled((3840, 1080), 0.8)),
        "9600x2700 on 32:9"
    );
    assert!(!host_covers(&wide((7680, 4320))) && !host_covers(&wide((7680, 2160))));
}

#[test]
fn native_scale_outside_16_9_uses_the_pause_map_hooks() {
    let has_map = |o: &Options| {
        interface(o, 0xB10_0000, &ours)
            .unwrap()
            .iter()
            .any(|patch| patch.0 == MAP_CAM.0)
    };
    assert_eq!(ui_size(&wide((5120, 2160))), (5171, 2182));
    assert!(has_map(&wide((5120, 2160))));
    assert_eq!(ui_size(&wide((3840, 2160))), (3840, 2160));
    assert!(!has_map(&wide((3840, 2160))));
}

#[test]
fn the_menu_cave_ends_with_the_code_it_replaced_and_follows_the_huds_factor() {
    let entry = [1u8, 2, 3, 4, 5, 6];
    let c = menu_cave(3440, 1440, 1.5, 0x1122_3344_5566_7788, &entry);
    assert_eq!(c[c.len() - 11..c.len() - 5], entry);
    let has = |c: &[u8], k: f32| c.windows(4).any(|w| w == k.to_le_bytes());
    let (a, b) = (
        menu_cave(3440, 1440, 1.5, 1, &entry),
        menu_cave(3440, 1440, 1.25, 1, &entry),
    );
    assert!(has(&a, 1.5) && !has(&a, 1.25) && has(&b, 1.25) && !has(&b, 1.5));
}

#[test]
fn fit_cave_hooks_the_design_getter() {
    let c = fit_cave();
    // ends in jmp to the getter the replaced call went to
    let end = FIT_CAVE + c.len();
    let leads = i32::from_le_bytes(c[c.len() - 4..].try_into().unwrap()) as i64;
    assert_eq!(leads, DESIGN_GETTER as i64 - end as i64);
    let p = interface(&wide((3440, 1440)), 0xB10_0000, &ours).unwrap();
    assert!(p.iter().any(|(at, old, new)| {
        *at == FIT_HOOK
            && old[..] == leonida_core::title_code::call_bytes(FIT_HOOK, DESIGN_GETTER)
            && new[0] == 0xe8
    }));
}

#[test]
fn loading_art_is_fitted_unless_fill() {
    let (c, _) = showall_cave(&[0; 11], &[0; 6]);
    assert!(SHOWALL_CAVE + c.len() <= MENU_CAVE);
    assert!(FIT_CAVE + fit_cave().len() <= SHOWALL_CAVE);
    let hooked = |fill| {
        let o = Options {
            loading_fill: fill,
            ..wide((3440, 1440))
        };
        interface(&o, 0xB10_0000, &ours)
            .unwrap()
            .iter()
            .any(|x| x.0 == SCALE_MODE_READ.0)
    };
    assert!(hooked(false) && !hooked(true));
}

#[test]
fn only_default_scale_outputs_with_verified_ui_sizes_allow_the_plane() {
    let asked = |res| Options {
        plane: true,
        ..wide(res)
    };
    for res in [(2560, 1080), (3440, 1440)] {
        assert!(plane_supported(&asked(res)));
        assert!(!plane_supported(&Options {
            hud_scale: Some(0.8),
            ..asked(res)
        }));
        assert!(!plane_supported(&wide(res)), "not asked for");
        // The byte the stubs read says so.
        let flag = |o: &Options| {
            let p = interface(o, 0xB10_0000, &ours).unwrap();
            p.iter().find(|p| p.0 == 0xB10_0000).unwrap().2[PLANE_FLAG]
        };
        assert_eq!((flag(&asked(res)), flag(&wide(res))), (1, 0));
    }
    for res in [(1920, 1080), (3840, 2160), (5120, 1440)] {
        assert!(!plane_supported(&asked(res)));
    }
}

#[test]
fn map_and_cursor_ask_the_plane_only_where_it_was_asked_for() {
    let at = 0xB10_0000usize;
    let checks = |code: &[u8], addr: usize, value: u8| {
        code.windows(7)
            .enumerate()
            .filter(|(i, b)| {
                b.starts_with(&[0x80, 0x3d])
                    && b[6] == value
                    && (at + *i + 7).wrapping_add_signed(i32::from_le_bytes(
                        b[2..6].try_into().unwrap(),
                    ) as isize)
                        == addr
            })
            .count()
    };
    for (w, h, k) in [(3440, 1440, 1.5), (2560, 1080, 2.0)] {
        let (stock, old) = hud_stubs(w, h, k, at, false, &ours).unwrap();
        let (plane, sites) = hud_stubs(w, h, k, at, true, &ours).unwrap();
        assert_eq!(sites.len(), old.len());
        assert!(
            sites
                .iter()
                .zip(&old)
                .all(|(a, b)| a.0 == b.0 && a.1 == b.1 && a.2.len() == b.2.len())
        );
        // HUD update, camera, overlays, cursor draw, four reads and map window.
        assert_eq!(checks(&stock, at + PLANE_FLAG, 1), 0);
        assert_eq!(checks(&plane, at + PLANE_FLAG, 1), 9);
        assert_eq!(checks(&stock, SETTINGS_APPLY, 0x41), 9);
        assert_eq!(checks(&plane, SETTINGS_APPLY, 0x41), 9);
    }
}

#[test]
fn the_hud_page_holds_the_scaled_size_and_every_hook_jumps() {
    let at = 0xB10_0000;
    let (c, p) = hud_stubs(3440, 1440, 1.5, at, false, &ours).unwrap();
    assert_eq!(p.len(), 78 + MAP_CAM_SIZE.len() + HUD_DEPTH.len());
    assert_eq!(&c[0x20..0x28], &[0x28, 0x14, 0, 0, 0x70, 0x08, 0, 0]); // 5160 x 2160
    // in-place edits, not hooks
    let edited =
        |a: &usize| MAP_CAM_SIZE.iter().any(|m| m.0.0 == *a) || HUD_DEPTH.iter().any(|d| d.0 == *a);
    assert!(
        p.iter().all(|(a, old, new)| old.len() == new.len()
            && *a < at
            && (edited(a) || new[0] == 0xe9))
    );
    // A load of anything else than the interface's size is not one of them.
    let elsewhere = |place: Place| Some(vec![0x90; place.1.length()]);
    assert_eq!(
        hud_stubs(3440, 1440, 1.5, at, false, &elsewhere).unwrap_err(),
        HUD_SITES[0].0
    );
}

#[test]
fn the_output_is_put_in_the_settings_and_the_setter() {
    let new = output_code(7680, 4320);
    assert_eq!(new.len(), OUTPUT.1.length());
    assert_eq!(&new[1..5], &7680u32.to_le_bytes());
    assert_eq!(&new[12..16], &4320u32.to_le_bytes());
}

#[test]
fn the_titles_pools_are_left_to_the_host() {
    // The heaps' sizes, the page pool's count, the back buffers' block.
    let capacity = |at: usize| {
        at == 0x247_AD45 || at == 0x1D4_88AC || (0x618_6250..0x618_6250 + 0xA0).contains(&at)
    };
    for res in WIDE_SIZES {
        let list = patch_list(&wide(res), 0xB10_0000, &ours).unwrap();
        assert!(!list.iter().any(|p| capacity(p.0)), "{res:?}");
        // The resolution and aspect patches are made.
        assert!(list.iter().any(|p| p.0 == OUTPUT.0) && list.iter().any(|p| p.0 == FALLBACK));
    }
}

#[test]
fn one_place_that_differs_stops_everything() {
    let o = Options {
        fov: Some(1.2),
        plane: true,
        ..wide((3440, 1440))
    };
    let asked = std::cell::RefCell::new(Vec::new());
    let noted = |place: Place| {
        asked.borrow_mut().push(place.0);
        ours(place)
    };
    patch_list(&o, 0xB10_0000, &noted).unwrap();
    let asked = asked.into_inner();
    assert!(asked.len() > 90, "{}", asked.len());
    for at in asked {
        let but_one = |place: Place| (place.0 != at).then(|| ours(place)).flatten();
        assert_eq!(patch_list(&o, 0xB10_0000, &but_one), Err(at));
    }
}

/// The player's own copy laid out in memory as Windows maps it, none of its code run: where, writable. Freed at the
/// process's end.
fn laid_out(file: &[u8]) -> usize {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc,
    };
    let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let half = |at: usize| word(at) & 0xFFFF;
    // SAFETY: a fresh allocation, or null.
    let base = unsafe {
        VirtualAlloc(
            std::ptr::null(),
            IMAGE,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    } as usize;
    assert!(base != 0);
    let pe = word(0x3C);
    let table = pe + 24 + half(pe + 20);
    for at in (0..half(pe + 6)).map(|n| table + n * 40) {
        let (to, size, from) = (word(at + 12), word(at + 16), word(at + 20));
        assert!(to + size <= IMAGE);
        // SAFETY: inside the allocation just made.
        unsafe {
            std::ptr::copy_nonoverlapping(
                file[from..from + size].as_ptr(),
                (base + to) as *mut u8,
                size,
            )
        };
    }
    base
}

/// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. None of its code is run.
#[test]
fn everything_goes_in_at_once_and_a_second_time_nothing_does() {
    let Some(file) = leonida_core::title_code::player_copy() else {
        return;
    };
    let base = laid_out(&file);
    // SAFETY: the allocation, all of it readable, and nothing else has it.
    let image = || unsafe { std::slice::from_raw_parts(base as *const u8, IMAGE) };
    let before = image().to_vec();
    let o = Options {
        fov: Some(1.2),
        ..wide((3440, 1440))
    };
    // The caller's own change is one of them: with other bytes than those there, none goes in.
    let more = |old: u8| vec![(0x1000usize, vec![old; 1], vec![!old; 1])];
    let first = before[0x1000];
    // SAFETY (the three): the build's image laid out, and nothing runs it.
    let refused = unsafe { install(base, IMAGE, &o, more(!first)) };
    assert_eq!(
        refused,
        Err("the game's code differs at title+0x1000".into())
    );
    assert!(image() == &before[..], "nothing changed");
    let changed = unsafe { install(base, IMAGE, &o, more(first)) }.unwrap();
    let there = |(at, code): Place| Some(before[at..][..code.length()].to_vec());
    let list = patch_list(&o, 0xB10_0000, &there).unwrap();
    assert_eq!(changed, list.len() + 1, "all of them, and the caller's");
    let after = image().to_vec();
    assert_eq!(after[0x1000], !first);
    let size = [3440u32.to_le_bytes(), 1440u32.to_le_bytes()].concat();
    assert_eq!(after[PRESETS.0 + 64..PRESETS.0 + 72], size[..]);
    let twice = unsafe { install(base, IMAGE, &o, Vec::new()) };
    assert!(twice.is_err_and(|why| why.starts_with("the game's code differs at title+0x")));
    assert!(image() == &after[..], "nothing changed the second time");
}

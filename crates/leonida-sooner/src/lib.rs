//! Functions of the title's that take much of its processor time, done sooner with the same
//! outcome.
//!
//! Each stands in the place of one of the title's ([`GROUPS`] names them), takes what it takes
//! and leaves behind what it leaves, to the last bit; only what a number that is none looks like
//! inside may differ. Its tests run both over the same input, with the title's from the player's
//! own copy (`LEONIDA_GAME_DIR`), and the measurements beside them say how long each takes:
//!
//! ```text
//! cargo test --release -p leonida-sooner -- --ignored --nocapture --test-threads=1 ns_of
//! ```
//!
//! What is not at least a twentieth faster is not here. Both engines put them in place before the
//! title runs ([`place`]).
#![cfg(target_arch = "x86_64")]

/// An array of what `expr` is for each number. (What `map` and its like are given is a function of
/// its own here, for they are compiled without AVX2: a call for each, by way of memory.)
macro_rules! for_each {
    ($n:ident in [$($number:literal),*] => $expr:expr) => {
        [$({
            let $n: usize = $number;
            $expr
        }),*]
    };
}

mod balls;
mod curves;
mod hidden;
mod keys;
mod marks;
mod seen;
mod slots;
mod stages;
#[cfg(test)]
mod testing;
mod waits;

use std::sync::atomic::{AtomicUsize, Ordering::*};

use leonida_core::title_code::{Code, call_bytes};

/// Where the title is mapped.
static TITLE: AtomicUsize = AtomicUsize::new(0);

fn title() -> usize {
    TITLE.load(Relaxed)
}

/// One of the title's functions (or a stretch of one that is only entered at its beginning), by
/// where it is in the image and all of its code, and ours.
pub struct Function {
    pub rva: usize,
    code: Code,
    ours: fn() -> usize,
}

/// A call of the title's that goes to ours, while its other calls of the same function, and ours
/// where it wants, go on to the title's.
pub struct Call {
    pub rva: usize,
    /// What it calls in the title.
    target: usize,
    ours: fn() -> usize,
}

/// What is written where one of ours is put in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Put<'a> {
    /// A jump to ours, over the five bytes a function begins with.
    Jump(usize),
    /// A call of ours, over a call.
    Call(usize),
    /// Code as long as what is there.
    Code(&'a [u8]),
}

/// Code for some places in the title, by where they are in the image.
type Changes = Result<Vec<(usize, Vec<u8>)>, String>;

/// Functions that are switched together.
pub struct Group {
    /// What a log says of it.
    pub name: &'static str,
    /// Its switch, behind `LEONIDA_` or `LEONIDA_NATIVE_`.
    pub switch: &'static str,
    pub functions: &'static [Function],
    pub calls: &'static [Call],
    /// The title's code that ours count on beside those, and where it is.
    known: &'static [(usize, Code)],
    /// What ours take from the title before it runs, once all that code is found to be there.
    learn: Option<unsafe fn(usize)>,
    /// Code that goes over the title's in the middle of its functions, if that is the one known.
    changes: Option<unsafe fn(usize) -> Changes>,
}

macro_rules! function {
    ($rva:literal, $len:literal, $fnv:literal, $ours:path) => {
        Function {
            rva: $rva,
            code: Code::new($len, $fnv),
            ours: || $ours as *const () as usize,
        }
    };
}

macro_rules! call {
    ($rva:literal => $target:literal, $ours:path) => {
        Call {
            rva: $rva,
            target: $target,
            ours: || $ours as *const () as usize,
        }
    };
}

/// In this order they go in: what one writes is in no code that a later one looks at.
pub static GROUPS: &[Group] = &[
    Group {
        name: "curves",
        switch: "SOONER_CURVES",
        functions: &[
            function!(0x51B_CB40, 374, 0xAD61_8C33_78BE_DEF4, curves::length),
            function!(0x51B_D050, 702, 0xF8CC_54AD_6202_871C, curves::nearest),
            function!(
                0x51B_CD80,
                613,
                0x1146_7DC4_E6D1_FFBB,
                curves::nearest_by_points
            ),
            function!(0x54A_27D0, 647, 0x4885_60AF_C8F3_7553, curves::along),
        ],
        calls: &[],
        known: &[],
        learn: None,
        changes: None,
    },
    Group {
        name: "triangles that hide",
        switch: "SOONER_HIDDEN",
        functions: &[function!(
            0x4DE_9760,
            332,
            0x4EFE_6036_8833_8187,
            hidden::put_in_tiles
        )],
        calls: &[],
        known: &[],
        learn: None,
        changes: None,
    },
    Group {
        name: "jobs that wait",
        switch: "SOONER_WAITS",
        functions: &[function!(
            0x4E5_3AD0,
            330,
            0x4D73_464F_CD4A_537C,
            waits::done
        )],
        calls: &[],
        known: &[],
        learn: None,
        changes: None,
    },
    Group {
        name: "balls that hold a place",
        switch: "SOONER_BALLS",
        functions: &[function!(
            0x54C_03E0,
            327,
            0x245E_5781_0ED9_4C86,
            balls::holding
        )],
        calls: &[],
        known: &[],
        learn: None,
        changes: None,
    },
    Group {
        name: "values from keys",
        switch: "SOONER_KEYS",
        functions: &[function!(
            0x4F3_C8C0,
            825,
            0x83A5_EFDA_CDB1_E344,
            keys::at_time
        )],
        calls: &[],
        known: &[],
        learn: None,
        changes: None,
    },
    Group {
        name: "stages that others wait for",
        switch: "SOONER_STAGES",
        functions: &[
            function!(0x4E7_EEA0, 688, 0x5F20_4BF2_7508_6EFF, stages::done),
            function!(0x4E7_F170, 461, 0x2596_AE9A_6EC1_4AE0, stages::release),
        ],
        calls: &[],
        known: &[],
        learn: None,
        changes: None,
    },
    Group {
        name: "marks of what is used",
        switch: "SOONER_MARKS",
        functions: &[function!(
            0x4D9_EDF0,
            93,
            0x339F_954E_E19A_C876,
            marks::used
        )],
        calls: &[],
        known: &[],
        learn: None,
        changes: None,
    },
    Group {
        name: "boxes behind what stands in front",
        switch: "SOONER_BOXES",
        functions: &[function!(
            0x483_5F10,
            518,
            0xF74F_3001_23AC_3A93,
            seen::box_covered
        )],
        calls: &[
            call!(0x483_6388 => 0x483_4F00, seen::covered),
            call!(0x483_44DF => 0x528_34D0, seen::drawn),
        ],
        known: &[
            (0x483_4F00, Code::new(1703, 0x90A1_CC7F_1E99_2BFC)),
            (0x483_55B0, Code::new(2385, 0x74BF_FB99_27D0_93F2)),
            (0x4E9_4350, Code::new(1884, 0x8EB3_978F_D985_A65D)),
            (0x528_34D0, Code::new(463, 0x3B6A_8015_BBAC_2F4D)),
        ],
        learn: Some(seen::learn),
        changes: None,
    },
    Group {
        name: "what each view sees",
        switch: "SOONER_SEEN",
        functions: &[],
        calls: &[
            call!(0x4F2_C0DF => 0x4F2_EA90, seen::gather),
            call!(0x4F2_C80B => 0x9_6F50, seen::test),
            call!(0x4F2_C86B => 0x4F2_DA60, seen::listed),
            call!(0x4F2_C8AD => 0x4F2_E420, seen::listed),
        ],
        known: &[
            (0x9_6F50, Code::new(93281, 0x791D_FD2D_C9DA_7F29)),
            (0x4F2_DA60, Code::new(2259, 0xEAFD_4300_5CD8_AE60)),
            (0x4F2_E420, Code::new(1560, 0xB16D_0E50_D0EF_CF2C)),
            (0x4F2_EA90, Code::new(14348, 0x5AB7_2EAC_EFF8_72A3)),
        ],
        learn: Some(seen::learn),
        changes: None,
    },
    Group {
        name: "what becomes of what is seen",
        switch: "SOONER_LINES",
        functions: &[function!(
            0x4F2_AB60,
            1405,
            0xB110_0251_E903_2131,
            seen::emitted
        )],
        calls: &[],
        known: &[
            (0x9_67E0, Code::new(1661, 0x5441_C274_39AE_F5A2)),
            (0x4E7_CD20, Code::new(1160, 0x2981_12F4_B3E7_18A2)),
            (0x4F2_B110, Code::new(326, 0x1712_A217_3297_BEC7)),
            (0x4F2_B260, Code::new(27, 0x181C_B6C5_F9D2_95FB)),
            (0x4F2_B280, Code::new(70, 0xF28E_BF2C_949E_95F5)),
            (0x4F2_B2D0, Code::new(101, 0xA4B1_D7E5_E78D_BAA4)),
        ],
        learn: None,
        changes: None,
    },
    Group {
        name: "grids of small things",
        switch: "SOONER_GRIDS",
        functions: &[],
        calls: &[
            call!(0xA_45C3 => 0x4EF_DE00, seen::grid_bounds),
            call!(0xA_52AA => 0x4EF_DE00, seen::grid_bounds),
            call!(0xA_5BE8 => 0x4E9_A620, seen::grid_touched),
            call!(0xA_5C44 => 0x4E9_A620, seen::grid_touched),
            call!(0xA_5CB9 => 0x4E9_A620, seen::grid_touched),
            call!(0xA_5D2E => 0x4E9_A620, seen::grid_touched),
        ],
        known: &[
            // (What is before it is not as in the file: the loader puts calls there.)
            (0x4EF_DE51, Code::new(716, 0x5C35_30AA_E460_3E00)),
            (0x4EF_E190, Code::new(3488, 0xC4CD_1876_1B0D_3D64)),
            (0x4E9_A620, Code::new(163, 0x24D8_8609_5D76_E7C3)),
            (0x4E9_A6D0, Code::new(1982, 0xDD0A_6478_D34D_8FBA)),
        ],
        learn: None,
        changes: None,
    },
    Group {
        name: "slots of locks for things",
        switch: "SOONER_SLOTS",
        functions: &[],
        calls: &[call!(0x52F_4070 => 0x53_7580, slots::updated)],
        known: &[],
        learn: None,
        changes: Some(slots::changes),
    },
];

/// Whether this processor can run them (what the title itself wants: AVX2, FMA, POPCNT, BMI1 and 2).
pub fn usable() -> bool {
    is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma")
        && is_x86_feature_detected!("popcnt")
        && is_x86_feature_detected!("bmi1")
        && is_x86_feature_detected!("bmi2")
}

#[cfg(test)]
impl Group {
    /// Where its code goes over the title's, and how long it is.
    fn places(&self) -> impl Iterator<Item = (usize, usize)> {
        self.changes
            .is_some()
            .then(slots::places)
            .into_iter()
            .flatten()
    }
}

impl Function {
    /// How long the title's is.
    pub fn len(&self) -> usize {
        self.code.length()
    }

    /// How its first five bytes are, which a jump to ours takes the place of, if all of its code
    /// is the one known.
    ///
    /// # Safety
    /// The title is mapped at `base`.
    unsafe fn stands(&self, base: usize) -> Option<[u8; 5]> {
        // SAFETY: by contract.
        let code = unsafe { self.code.read(base + self.rva) }?;
        code.first_chunk().copied()
    }
}

impl Call {
    /// How its five bytes are, if they call what they are known to.
    ///
    /// # Safety
    /// The title is mapped at `base`.
    unsafe fn stands(&self, base: usize) -> Option<[u8; 5]> {
        // SAFETY: by contract.
        let begins = unsafe { *((base + self.rva) as *const [u8; 5]) };
        (begins == call_bytes(self.rva, self.target)).then_some(begins)
    }
}

/// Puts the functions of every group `wanted` in place: `replace` gets what to write, where, and
/// the bytes there now (five, or as many as the code has). What came of each group is said in
/// order; one of which any code is another's is left alone, all of it.
///
/// # Safety
/// The title is mapped at `base` and none of it runs yet. `replace` writes that there.
pub unsafe fn place(
    base: usize,
    wanted: impl Fn(&Group) -> bool,
    mut replace: impl FnMut(Put, usize, &[u8]) -> Result<(), String>,
) -> Vec<(&'static Group, Result<(), String>)> {
    TITLE.store(base, Relaxed);
    let mut group = |group: &Group| {
        let mut stand = Vec::new();
        let another = |rva: usize| format!("the code at +{rva:#x} is another");
        for f in group.functions {
            // SAFETY: by contract.
            let begins = unsafe { f.stands(base) }.ok_or_else(|| another(f.rva))?;
            stand.push((Put::Jump((f.ours)()), f.rva, begins));
        }
        for c in group.calls {
            // SAFETY: by contract.
            let begins = unsafe { c.stands(base) }.ok_or_else(|| another(c.rva))?;
            stand.push((Put::Call((c.ours)()), c.rva, begins));
        }
        for (rva, code) in group.known {
            // SAFETY: by contract.
            unsafe { code.read(base + rva) }.ok_or_else(|| another(*rva))?;
        }
        // SAFETY: by contract.
        let changes = group
            .changes
            .map_or(Ok(Vec::new()), |of| unsafe { of(base) })?;
        if let Some(learn) = group.learn {
            // SAFETY: by contract, and the code is there.
            unsafe { learn(base) };
        }
        let failed = |rva: usize| move |e| format!("+{rva:#x}: {e}; those before it are in place");
        for (rva, code) in &changes {
            // SAFETY: by contract.
            let there =
                unsafe { std::slice::from_raw_parts((base + rva) as *const u8, code.len()) };
            replace(Put::Code(code), base + rva, &there.to_vec()).map_err(failed(*rva))?;
        }
        for (put, rva, begins) in stand {
            replace(put, base + rva, &begins).map_err(failed(rva))?;
        }
        Ok(())
    };
    GROUPS
        .iter()
        .filter(|g| usable() && wanted(g))
        .map(|g| (g, group(g)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_is_the_one_named() {
        let _one = testing::alone();
        let Some(base) = testing::title() else { return };
        let mut others = Vec::new();
        for f in GROUPS.iter().flat_map(|g| g.functions) {
            // SAFETY: the title is mapped there.
            let is = Code::of(unsafe {
                std::slice::from_raw_parts((base + f.rva) as *const u8, f.code.length())
            });
            if is != f.code {
                others.push(format!("{:#x}: {is:x?}", f.rva));
            }
        }
        for c in GROUPS.iter().flat_map(|g| g.calls) {
            // SAFETY: the title is mapped there.
            if unsafe { c.stands(base) }.is_none() {
                others.push(format!("{:#x} does not call {:#x}", c.rva, c.target));
            }
        }
        for (rva, code) in GROUPS.iter().flat_map(|g| g.known) {
            // SAFETY: as above.
            let found =
                unsafe { std::slice::from_raw_parts((base + rva) as *const u8, code.length()) };
            if !code.is(found) {
                others.push(format!("{rva:#x}: {:x?}", Code::of(found)));
            }
            // The loader puts calls where the title asks for its thread's own.
            let own = |b: &[u8]| b[0] == 0x65 && b[2] == 0x8B && b[4..] == [0x25, 0x58, 0, 0, 0];
            if found.windows(9).any(own) {
                others.push(format!(
                    "{rva:#x} is not as in the file when the title runs"
                ));
            }
        }
        assert!(others.is_empty(), "{others:#?}");
    }

    #[test]
    fn no_group_writes_where_a_later_one_looks() {
        for (n, group) in GROUPS.iter().enumerate() {
            let places = group.functions.iter().map(|f| f.rva);
            let places = places.chain(group.calls.iter().map(|c| c.rva));
            for (rva, len) in places.map(|rva| (rva, 5)).chain(group.places()) {
                for later in &GROUPS[n + 1..] {
                    let functions = later.functions.iter().map(|f| (f.rva, f.code));
                    for (at, code) in functions.chain(later.known.iter().copied()) {
                        let apart = rva + len <= at || rva >= at + code.length();
                        assert!(apart, "{} at {rva:#x}, {}", group.name, later.name);
                    }
                }
            }
        }
    }

    #[test]
    fn a_group_goes_in_whole_or_not_at_all() {
        let _one = testing::alone();
        let Some(base) = testing::title() else { return };
        let mut placed = Vec::new();
        // SAFETY: the title is mapped there; nothing is written.
        let said = unsafe {
            place(
                base,
                |_| true,
                |put, at, there| {
                    assert_eq!(
                        std::slice::from_raw_parts(at as *const u8, there.len()),
                        there
                    );
                    match put {
                        Put::Code(code) => assert_eq!(code.len(), there.len()),
                        _ => placed.push(at - base),
                    }
                    Ok(())
                },
            )
        };
        assert!(said.iter().all(|(_, done)| done.is_ok()));
        let all: Vec<_> = GROUPS
            .iter()
            .flat_map(|g| {
                let functions = g.functions.iter().map(|f| f.rva);
                functions.chain(g.calls.iter().map(|c| c.rva))
            })
            .collect();
        assert_eq!(placed, all);
        // Of an image that is another nothing is touched.
        let end = 0x600_0000;
        let empty = vec![0u8; end];
        // SAFETY: memory of ours, longer than the title's code.
        let said = unsafe {
            place(
                empty.as_ptr() as usize,
                |_| true,
                |_, _, _| panic!("nothing is there"),
            )
        };
        assert!(said.iter().all(|(_, done)| done.is_err()));
        // SAFETY: as above.
        assert!(unsafe { place(base, |_| false, |_, _, _| panic!("none is wanted")) }.is_empty());
    }
}

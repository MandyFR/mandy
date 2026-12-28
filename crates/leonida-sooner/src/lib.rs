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
#[cfg(test)]
mod testing;
mod waits;

use std::sync::atomic::{AtomicUsize, Ordering::*};

use leonida_core::title_code::Code;

/// Where the title is mapped.
static TITLE: AtomicUsize = AtomicUsize::new(0);

fn title() -> usize {
    TITLE.load(Relaxed)
}

/// One of the title's functions, by where it is in the image and all of its code, and ours.
pub struct Function {
    pub rva: usize,
    code: Code,
    ours: fn() -> usize,
}

/// Functions that are switched together.
pub struct Group {
    /// What a log says of it.
    pub name: &'static str,
    /// Its switch, behind `LEONIDA_` or `LEONIDA_NATIVE_`.
    pub switch: &'static str,
    pub functions: &'static [Function],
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

impl Function {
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

/// Puts the functions of every group `wanted` in place: `replace` gets where a function is, its
/// first bytes and ours. What came of each group is said in order; one of which any code is
/// another's is left alone, all of it.
///
/// # Safety
/// The title is mapped at `base` and none of it runs yet. `replace` puts a jump there.
pub unsafe fn place(
    base: usize,
    wanted: impl Fn(&Group) -> bool,
    mut replace: impl FnMut(usize, &[u8; 5], usize) -> Result<(), String>,
) -> Vec<(&'static Group, Result<(), String>)> {
    TITLE.store(base, Relaxed);
    let group = |group: &Group| {
        let mut stand = Vec::new();
        for f in group.functions {
            // SAFETY: by contract.
            let begins = unsafe { f.stands(base) };
            stand.push((
                f,
                begins.ok_or(format!("the code at +{:#x} is another", f.rva))?,
            ));
        }
        for (f, begins) in stand {
            replace(base + f.rva, &begins, (f.ours)())
                .map_err(|e| format!("+{:#x}: {e}; those before it are in place", f.rva))?;
        }
        Ok(())
    };
    let mut group = group;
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
        assert!(others.is_empty(), "{others:#?}");
    }

    #[test]
    fn a_group_goes_in_whole_or_not_at_all() {
        let Some(base) = testing::title() else { return };
        let mut placed = Vec::new();
        // SAFETY: the title is mapped there; nothing is written.
        let said = unsafe {
            place(
                base,
                |_| true,
                |at, begins, _| {
                    assert_eq!(*(at as *const [u8; 5]), *begins);
                    placed.push(at - base);
                    Ok(())
                },
            )
        };
        assert!(said.iter().all(|(_, done)| done.is_ok()));
        let all: Vec<_> = GROUPS
            .iter()
            .flat_map(|g| g.functions)
            .map(|f| f.rva)
            .collect();
        assert_eq!(placed, all);
        // Of an image that is another nothing is touched.
        let end = all.iter().max().unwrap() + 0x1_0000;
        let empty = vec![0u8; end];
        // SAFETY: memory of ours, as far as the last function goes.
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

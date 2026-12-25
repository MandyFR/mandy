//! The title's code named without its bytes.
//!
//! What we change in the title's code is compared first, so that another build is refused and
//! not broken. None of the title's bytes are kept in this repository for that: a [`Code`] is the
//! length of the code and its FNV-1a (64-bit), and [`Code::of`] is where one comes from. Whoever
//! needs the bytes themselves (a hook that moves them, a patch that changes one of them) reads
//! them where they are, once they are known to be the ones expected.
//!
//! Code looked for in the image, with bytes in it that may be anything, is a [`Shape`]: where its
//! fixed bytes are and their hash.

/// FNV-1a, 64-bit.
pub const fn fnv1a(bytes: &[u8]) -> u64 {
    fnv1a_on(0xcbf2_9ce4_8422_2325, bytes, 0, bytes.len())
}

/// The FNV-1a that was `hash`, over `len` more bytes: those of `bytes` from `at`.
const fn fnv1a_on(mut hash: u64, bytes: &[u8], at: usize, len: usize) -> u64 {
    let mut i = at;
    while i < at + len {
        hash = (hash ^ bytes[i] as u64).wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    hash
}

/// Code of the title known by its length and its [`fnv1a`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Code {
    len: usize,
    fnv: u64,
}

impl Code {
    pub const fn new(len: usize, fnv: u64) -> Self {
        Self { len, fnv }
    }

    /// The code `bytes` is.
    pub const fn of(bytes: &[u8]) -> Self {
        Self { len: bytes.len(), fnv: fnv1a(bytes) }
    }

    /// How many bytes it is.
    pub const fn length(&self) -> usize {
        self.len
    }

    /// Whether `found` is it.
    pub fn is(&self, found: &[u8]) -> bool {
        found.len() == self.len && fnv1a(found) == self.fnv
    }

    /// Where it first is in `within`, a few bytes read of a function: every place is hashed. For a
    /// whole image, see [`Shape::find`].
    pub fn find(&self, within: &[u8]) -> Option<usize> {
        within.windows(self.len.max(1)).position(|found| self.is(found))
    }

    /// The bytes at `at`, if they are this code.
    ///
    /// # Safety
    /// [`Code::length`] bytes can be read at `at`.
    pub unsafe fn read(&self, at: usize) -> Option<Vec<u8>> {
        // SAFETY: this function's contract.
        unsafe { Expected::read(self, at) }
    }
}

/// Code of the title to look for in its image, known by its shape: some of its bytes are fixed,
/// and those between them may be anything (what another build changes).
///
/// What is kept is where the fixed bytes are and their [`fnv1a`], in order. So that a search does
/// not hash them at every byte of the image, eight of them that follow each other are looked at
/// first, by 16 bits mixed from them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    len: usize,
    fixed: &'static [(usize, usize)],
    fnv: u64,
    lead: usize,
    mixed: u16,
}

impl Shape {
    /// `len` bytes, of which `fixed` (from where in them, and how many; in order) are the ones
    /// whose hash is `fnv`. `lead` is where the eight looked at first are and what
    /// [`Shape::mix`] makes of them. A table that does not hold together does not compile.
    pub const fn new(len: usize, fixed: &'static [(usize, usize)], fnv: u64, lead: (usize, u16)) -> Self {
        let (mut end, mut led, mut i) = (0, false, 0);
        while i < fixed.len() {
            let (at, many) = fixed[i];
            assert!(at >= end && many > 0, "the fixed bytes are in order");
            end = at + many;
            led |= lead.0 >= at && lead.0 + 8 <= end;
            i += 1;
        }
        assert!(end <= len, "the fixed bytes are inside");
        assert!(led, "the eight looked at first are fixed");
        Self { len, fixed, fnv, lead: lead.0, mixed: lead.1 }
    }

    /// The shape of `bytes` whose bytes other than `fixed` may be anything; `lead` is where the
    /// eight looked at first are.
    pub const fn of(bytes: &[u8], fixed: &'static [(usize, usize)], lead: usize) -> Self {
        let mut eight = [0; 8];
        let mut i = 0;
        while i < 8 {
            eight[i] = bytes[lead + i];
            i += 1;
        }
        Self::new(bytes.len(), fixed, Self::hash(fixed, bytes), (lead, Self::mix(eight)))
    }

    /// How many bytes it is, with those that may be anything.
    pub const fn length(&self) -> usize {
        self.len
    }

    /// Where its fixed bytes are: from where in it, and how many.
    pub const fn fixed(&self) -> &'static [(usize, usize)] {
        self.fixed
    }

    /// The hash of the bytes of `code` at `fixed`.
    const fn hash(fixed: &[(usize, usize)], code: &[u8]) -> u64 {
        let mut hash = fnv1a(&[]);
        let mut i = 0;
        while i < fixed.len() {
            hash = fnv1a_on(hash, code, fixed[i].0, fixed[i].1);
            i += 1;
        }
        hash
    }

    /// Sixteen bits of eight bytes: the top of their product with 2^64 over the golden ratio.
    pub const fn mix(eight: [u8; 8]) -> u16 {
        (u64::from_le_bytes(eight).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 48) as u16
    }

    /// Whether `code` begins with it.
    pub fn matches(&self, code: &[u8]) -> bool {
        code.len() >= self.len && Self::hash(self.fixed, code) == self.fnv
    }

    /// Where it is in `code`, in order, `limit` places at most.
    pub fn find(&self, code: &[u8], limit: usize) -> Vec<usize> {
        let Some(last) = code.len().checked_sub(self.len) else {
            return Vec::new();
        };
        code[self.lead..self.lead + last + 8]
            .windows(8)
            .enumerate()
            .filter(|(_, eight)| Self::mix((*eight).try_into().unwrap_or_default()) == self.mixed)
            .map(|(start, _)| start)
            .filter(|&start| self.matches(&code[start..]))
            .take(limit)
            .collect()
    }
}

/// What a hook expects where it is placed: bytes of ours, or [`Code`] of the title's.
pub trait Expected {
    /// How many bytes it is.
    fn length(&self) -> usize;

    /// Whether `found`, as many bytes, is it.
    fn is(&self, found: &[u8]) -> bool;

    /// The bytes at `at`, if they are the ones expected.
    ///
    /// # Safety
    /// [`Expected::length`] bytes can be read at `at`.
    unsafe fn read(&self, at: usize) -> Option<Vec<u8>> {
        // SAFETY: this function's contract.
        let found = unsafe { std::slice::from_raw_parts(at as *const u8, self.length()) };
        self.is(found).then(|| found.to_vec())
    }
}

impl Expected for Code {
    fn length(&self) -> usize {
        self.len
    }

    fn is(&self, found: &[u8]) -> bool {
        Code::is(self, found)
    }
}

impl Expected for [u8] {
    fn length(&self) -> usize {
        self.len()
    }

    fn is(&self, found: &[u8]) -> bool {
        found == self
    }
}

impl<const N: usize> Expected for [u8; N] {
    fn length(&self) -> usize {
        N
    }

    fn is(&self, found: &[u8]) -> bool {
        found == self
    }
}

impl Expected for Vec<u8> {
    fn length(&self) -> usize {
        self.len()
    }

    fn is(&self, found: &[u8]) -> bool {
        found == self.as_slice()
    }
}

/// The five bytes of `call target` at `site` (both offsets in the same image).
pub const fn call_bytes(site: usize, target: usize) -> [u8; 5] {
    let [a, b, c, d] = (target.wrapping_sub(site + 5) as u32).to_le_bytes();
    [0xE8, a, b, c, d]
}

/// For tests that check a table of places against the player's own copy of the title: the
/// executable `LEONIDA_GAME_DIR` names (its folder or the file), read; `None` (and a line that
/// says the test is skipped) without one.
#[doc(hidden)]
pub fn player_copy() -> Option<Vec<u8>> {
    let Some(game) = std::env::var_os("LEONIDA_GAME_DIR").map(std::path::PathBuf::from) else {
        println!("SKIP: LEONIDA_GAME_DIR is not set");
        return None;
    };
    let exe = if game.is_dir() { game.join("game_scarlett_master.exe") } else { game };
    let file = std::fs::read(&exe).ok();
    if file.is_none() {
        println!("SKIP: {} cannot be read", exe.display());
    }
    file
}

/// For the same tests: the `len` bytes at `rva` of the executable `file`, by its section table.
#[doc(hidden)]
pub fn in_file(file: &[u8], rva: usize, len: usize) -> Option<&[u8]> {
    let word = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    let half = |at: usize| word(at).map(|w| w & 0xFFFF);
    let pe = word(0x3C)?;
    let sections = pe + 24 + half(pe + 20)?;
    (0..half(pe + 6)?).find_map(|n| {
        let at = sections + n * 40;
        let (start, size, from) = (word(at + 12)?, word(at + 16)?, word(at + 20)?);
        let inside = rva >= start && rva + len <= start + size;
        inside.then(|| file.get(from + rva - start..from + rva - start + len))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_the_published_one() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn any_other_byte_or_length_is_refused() {
        // Of ours.
        let ours = [0x90u8, 0x48, 0x31, 0xC0, 0xC3, 0xCC];
        let code = Code::of(&ours);
        assert_eq!(code.length(), 6);
        assert!(code.is(&ours));
        assert!(!code.is(&ours[..5]));
        for at in 0..ours.len() {
            for bit in 0..8 {
                let mut other = ours;
                other[at] ^= 1 << bit;
                assert!(!code.is(&other), "byte {at}, bit {bit}");
            }
        }
        // SAFETY (the two): bytes of ours.
        assert_eq!(unsafe { code.read(ours.as_ptr() as usize) }.as_deref(), Some(&ours[..]));
        assert_eq!(unsafe { Code::new(6, 0).read(ours.as_ptr() as usize) }, None);
    }

    #[test]
    fn code_is_found_where_it_first_is() {
        // Of ours.
        let ours = [0x90u8, 0x31, 0xC0, 0xC3, 0x31, 0xC0, 0xC3];
        let code = Code::of(&[0x31, 0xC0, 0xC3]);
        assert_eq!(code.find(&ours), Some(1));
        assert_eq!(code.find(&ours[2..]), Some(2));
        assert_eq!((code.find(&ours[..3]), code.find(&ours[..2]), code.find(&[])), (None, None, None));
    }

    /// Of ours: twenty bytes, of which three stretches are fixed.
    const OURS: [u8; 20] = *b"leonida--of ours--!!";
    const FIXED: &[(usize, usize)] = &[(0, 3), (6, 10), (18, 1)];
    const SHAPE: Shape = Shape::of(&OURS, FIXED, 7);

    #[test]
    fn a_shape_is_its_fixed_bytes_and_no_other() {
        let hash = fnv1a(b"leoa--of ours!");
        assert_eq!(SHAPE, Shape::new(20, FIXED, hash, (7, Shape::mix(*b"--of our"))));
        assert_eq!((SHAPE.length(), SHAPE.fixed()), (20, FIXED));
        assert!(SHAPE.matches(&OURS) && SHAPE.matches(&[&OURS[..], b"more"].concat()));
        assert!(!SHAPE.matches(&OURS[..19]), "a byte that may be anything is there all the same");
        for at in 0..OURS.len() {
            let fixed = FIXED.iter().any(|&(from, many)| (from..from + many).contains(&at));
            for bit in 0..8 {
                let mut other = OURS;
                other[at] ^= 1 << bit;
                assert_eq!(SHAPE.matches(&other), !fixed, "byte {at}, bit {bit}");
                // The search says as the comparison, the eight looked at first among them.
                assert_eq!(SHAPE.find(&other, 2).len(), usize::from(!fixed), "byte {at}, bit {bit}");
            }
        }
    }

    #[test]
    fn a_shape_is_found_everywhere_it_is_in_order() {
        let mut code = vec![0x90u8; 100];
        assert_eq!(SHAPE.find(&code, 9), []);
        // At the start, at the very end, and between; what may be anything differs.
        for (start, any) in [(0usize, b'x'), (41, b'y'), (80, b'z')] {
            code[start..start + 20].copy_from_slice(&OURS);
            (code[start + 4], code[start + 17], code[start + 19]) = (any, any, any);
        }
        assert_eq!(SHAPE.find(&code, 9), [0, 41, 80]);
        assert_eq!(SHAPE.find(&code, 2), [0, 41]);
        assert_eq!(SHAPE.find(&code, 0), []);
        // Cut by the end, it is not there.
        assert_eq!(SHAPE.find(&code[..99], 9), [0, 41]);
        assert_eq!((SHAPE.find(&code[..19], 9), SHAPE.find(&[], 9)), (vec![], vec![]));
    }

    #[test]
    fn bytes_are_compared_as_bytes() {
        let ours = [1u8, 2, 3];
        assert!(ours.is(&[1, 2, 3]) && ours[..].is(&[1, 2, 3]) && ours.to_vec().is(&[1, 2, 3]));
        assert!(!ours.is(&[1, 2]) && !ours[..].is(&[1, 2, 4]) && !ours.to_vec().is(&[]));
    }

    #[test]
    fn a_call_names_its_target_either_way() {
        assert_eq!(call_bytes(0x1000, 0x1005), [0xE8, 0, 0, 0, 0]);
        assert_eq!(call_bytes(0x1000, 0x2000), [0xE8, 0xFB, 0x0F, 0, 0]);
        assert_eq!(call_bytes(0x1100, 0x1000), [0xE8, 0xFB, 0xFE, 0xFF, 0xFF]);
    }
}

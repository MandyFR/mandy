//! What stands in a program of ours, as the compiler that made it says it back (`dxc -dumpbin`). For the tests of [`super`]: no file of the game's is needed.
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// A file for a moment.
pub(super) fn scratch(end: &str) -> std::path::PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!("leonida-listing-{}-{}.{end}", std::process::id(), NEXT.fetch_add(1, Relaxed)))
}

/// All that the compiler says of a finished program.
pub(super) fn dumped(code: &[u8]) -> String {
    let file = scratch("dxil");
    std::fs::write(&file, code).unwrap();
    let said = Command::new(env!("LEONIDA_NATIVE_DXC")).arg("-dumpbin").arg(&file).output();
    std::fs::remove_file(&file).unwrap();
    let said = said.unwrap_or_else(|e| panic!("{}: {e}; name the compiler in DXC", env!("LEONIDA_NATIVE_DXC")));
    assert!(said.status.success(), "{}", String::from_utf8_lossy(&said.stderr));
    String::from_utf8_lossy(&said.stdout).replace('\r', "")
}

/// The lines between the program's braces.
pub(super) struct Listing(String);

impl Listing {
    pub(super) fn of(code: &[u8]) -> Self {
        let text = dumped(code);
        let from = text.find("\ndefine void @").expect("a program begins") + 1;
        let long = text[from..].find("\n}").expect("and ends");
        Self(text[from..from + long].to_owned())
    }

    /// How many words of constants are read at a row that stands in the program, and how many at one that only the card knows. (By words: of one row the
    /// compiler makes one read, and beside the word that may be read so there would be another.)
    pub(super) fn rows(&self) -> [usize; 2] {
        let mut found = [0; 2];
        for line in self.0.lines().filter(|l| l.contains(" @dx.op.cbufferLoadLegacy.")) {
            // (`%7 = call … @dx.op.cbufferLoadLegacy.i32(i32 59, %dx.types.Handle %5, i32 <row>)`, `%8 = extractvalue %dx.types.CBufRet.i32 %7, <word>`)
            let (value, call) = line.trim().split_once(" = ").expect("a read has a value");
            let row = call.split_once(')').and_then(|(call, _)| call.rsplit(' ').next()).expect("a read has a row");
            let of_it = format!(" {value}, ");
            let word = |l: &str| l.split_once(" = extractvalue ")?.1.split_once(&of_it).map(|(_, word)| word.trim().to_owned());
            found[usize::from(row.starts_with('%'))] += self.0.lines().filter_map(word).collect::<HashSet<_>>().len();
        }
        found
    }

    /// How many words are read at a row the driver knows and need not be. One has to be: that with the nought the other rows are made with. Where there is no
    /// other row there is no nought either.
    pub(super) fn known_rows(&self) -> usize {
        let [named, others] = self.rows();
        named - usize::from(named > 0 && others > 0)
    }

    /// Which of the words that are handed in (`b0, space0`) are read, by their number; `None` stands for those at a row that only the card knows. Sorted.
    pub(super) fn handed_in(&self) -> Vec<Option<usize>> {
        let lines: Vec<&str> = self.0.lines().map(|l| l.split("  ;").next().unwrap_or_default().trim()).collect();
        let made_of = |what: &str| lines.iter().filter(|l| l.contains(what)).filter_map(|l| Some(l.split_once(" = ")?.0)).collect::<Vec<_>>();
        let views: Vec<&str> = made_of("@dx.op.createHandleFromBinding(i32 217, %dx.types.ResBind { i32 0, i32 0, i32 0, i8 2 }").iter().flat_map(|view| made_of(&format!("@dx.op.annotateHandle(i32 216, %dx.types.Handle {view}, "))).collect();
        let mut found = Vec::new();
        for view in views {
            for line in lines.iter().filter(|l| l.contains(" @dx.op.cbufferLoadLegacy.") && l.contains(&format!("%dx.types.Handle {view}, "))) {
                let (value, call) = line.split_once(" = ").expect("a read has a value");
                let row = call.trim_end_matches(')').rsplit(' ').next().expect("a read has a row").parse::<usize>().ok();
                let of_it = format!(" {value}, ");
                let words = lines.iter().filter_map(|l| l.split_once(" = extractvalue ")?.1.split_once(&of_it)?.1.parse::<usize>().ok());
                found.extend(words.map(|word| row.map(|row| 4 * row + word)));
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// How many times something that takes all four pixels of a quad stands behind a branch that only some of them may take: a read of a texture that names no
    /// level, a question for the level, and a change across or down the quad, which a read by gradients may be given. On an NVIDIA card there is none there,
    /// and the read takes the finest level (`pack/README.md`, "The level of a texture behind a branch"). A read by gradients there counts too if they are
    /// such a change from above the branch: the card's own compiler may work that out where it is used (`quad_gradients.rs` of the converter, `taken_at`).
    /// By what the program itself read of its neighbours above the branch it is right; behind the branch they need not be there either.
    ///
    /// Another value from pixel to pixel is what a program is handed, whether a pixel is a helper and what a neighbour has; what is made of such a one; and
    /// what joins behind a branch that hangs on one. What a program puts away and reads again (`load`) counts as such too, for what it was is not followed.
    /// (A branch the whole quad takes, for its pixels asked their neighbours first, looks the same here.)
    pub(super) fn split_reads(&self) -> usize {
        let program = Blocks::of(&self.0);
        let behind = program.split();
        const WHOLE: [&str; 6] = [" @dx.op.sample.", " @dx.op.sampleBias.", " @dx.op.sampleCmp.", " @dx.op.sampleCmpBias.", " @dx.op.calculateLOD.", " @dx.op.writeSamplerFeedback"];
        let asks = |line: &str| WHOLE.iter().any(|call| line.contains(call)) || is_a_change(line) || program.is_given_a_change(line, &behind);
        behind.iter().map(|&b| program.lines[b].iter().filter(|line| asks(line)).count()).sum()
    }

    /// How many powers keep an exponent of nought away from their logarithm, which may be endless (`exp2(x == 0 ? 0 : x * log2(y))`), and how many of them by a
    /// `fast` question of numbers: a driver may leave that out. One of whole numbers, of the exponent's bits, it may not, nor one of numbers with no flag. (What
    /// is neither, as two questions joined, counts as one it may.)
    pub(super) fn guarded_powers(&self) -> [usize; 2] {
        let program = Blocks::of(&self.0);
        let made = |value: &str| program.made.get(value).and_then(|line| line.split_once(" = ")).map_or("", |(_, what)| what);
        let of_a_logarithm = |product: &str| made(product).starts_with("fmul ") && values(made(product)).any(|value| made(value).contains(" @dx.op.unary.f32(i32 23, "));
        let asks = program.made.values().filter(|line| line.contains(" @dx.op.unary.f32(i32 21, ")).filter_map(|line| {
            let exponent = made(values(line).nth(1)?);
            let (asks, product) = exponent.strip_prefix("select i1 ")?.split_once(", float 0.000000e+00, float ")?;
            of_a_logarithm(product).then(|| made(asks))
        });
        asks.fold([0, 0], |[all, free], asks| [all + 1, free + usize::from(!["icmp ", "fcmp oeq "].iter().any(|kept| asks.starts_with(kept)))])
    }

    /// How many guards `x == 0 ? 0 : x * r` stand in front of what the program writes with nothing behind them that makes a number of what is none, and how many of
    /// those are free: a driver may take a `fast` question or product for one that never meets a no-number, and leave the guard out. Followed from each value that is
    /// written back through guards, products and powers; a clamp, a least or a greatest ends the way, for a no-number ends there too.
    /// It ends at sums and where branches join as well, though a no-number goes through: what lies behind is not seen.
    pub(super) fn guards_of_outputs(&self) -> [usize; 2] {
        let program = Blocks::of(&self.0);
        let made = |value: &str| program.made.get(value).and_then(|line| line.split_once(" = ")).map_or("", |(_, what)| what);
        let (mut met, mut free, mut seen) = (0, 0, HashSet::new());
        let mut follows: Vec<&str> = program.lines.iter().flatten().filter(|line| line.contains(" @dx.op.storeOutput.f32(")).flat_map(|line| values(line)).collect();
        while let Some(value) = follows.pop() {
            if !seen.insert(value) {
                continue;
            }
            let what = made(value);
            let of_it: Vec<&str> = values(what).collect();
            let is_product = |what: &str| what.starts_with("fmul ") && values(what).count() == 2;
            match of_it[..] {
                [asks, product] if what.starts_with("select i1 ") && what.contains(", float 0.000000e+00, float %") => {
                    let (asks, product) = (made(asks), made(product));
                    let asked = values(asks).next().filter(|_| asks.starts_with("fcmp ") && asks.contains("oeq float ") && asks.ends_with(", 0.000000e+00"));
                    if is_product(product) && asked.is_some_and(|asked| values(product).any(|value| value == asked)) {
                        met += 1;
                        free += usize::from([asks, product].iter().any(|what| what.contains(" fast ")));
                        follows.extend(values(product));
                    }
                }
                _ if is_product(what) || what.contains(" @dx.op.unary.f32(i32 21, ") => follows.extend(of_it),
                _ => {}
            }
        }
        [met, free]
    }

    /// How the whole numbers a vertex keeps in few bits become shares of one on their way into its place (`SV_Position`, output `place`): how many by one product
    /// with 1 / (2^n - 1), and how many in two terms, x * a + x * b. Followed from the place back to what is read.
    fn shares_in(&self, place: u32) -> [usize; 2] {
        let program = Blocks::of(&self.0);
        let made = |value: &str| program.made.get(value).and_then(|line| line.split_once(" = ")).map_or("", |(_, what)| what);
        let ours = format!("(i32 171, i32 {place}, ");
        let lines = || program.lines.iter().flatten();
        let mut left: Vec<&str> = lines().filter(|l| l.contains(" @dx.op.storeVertexOutput.f32(") && l.contains(&ours)).filter_map(|l| values(l).next()).collect();
        assert!(left.len() > 3, "a place has four parts");
        // (What the program puts away for itself is not followed by where: one look there is a look at all of it.)
        let mut put_away: Vec<&str> = lines().filter(|l| l.starts_with("store ")).filter_map(|l| values(l).next()).collect();
        let (mut seen, mut found) = (HashSet::new(), [0; 2]);
        while let Some(value) = left.pop() {
            let what = made(value);
            if !seen.insert(value) || what.starts_with("extractvalue %dx.types.") || what.contains(" @dx.op.rawBufferLoad.") {
                continue;
            }
            if what.starts_with("load ") {
                left.append(&mut put_away);
            }
            found[0] += usize::from(scaled(what).is_some_and(|(_, by)| (2..=16).any(|bits| by == format!("0x{:016X}", f64::from((1.0 / f64::from((1u32 << bits) - 1)) as f32).to_bits()))));
            found[1] += usize::from(is_of_two_terms(what, made));
            left.extend(values(what));
        }
        found
    }

    /// How many `mad`s the program has, and how many of them are marked, which NVIDIA's cards then take in two steps.
    pub(super) fn mads(&self) -> [usize; 2] {
        let all = || self.0.lines().filter(|line| line.contains(" @dx.op.tertiary.f32(i32 46,"));
        [all().count(), all().filter(|line| line.contains("!dx.precise")).count()]
    }
}

/// The operands of a `mad` (`call float @dx.op.tertiary.f32(i32 46, float a, float b, float c)`), or of a sum or a product of two.
fn operands(what: &str) -> Vec<&str> {
    let of_it = what.split_once(" @dx.op.tertiary.f32(i32 46, ").map(|(_, rest)| rest.split(')').next().unwrap_or_default());
    let of_it = of_it.or_else(|| Some(["fmul ", "fadd "].iter().find_map(|begins| what.strip_prefix(begins))?.trim_start_matches("fast ")));
    of_it.map_or_else(Vec::new, |of_it| of_it.split(", ").map(|part| part.trim_start_matches("float ")).collect())
}

/// What a product with a number that stands in the program multiplies, and that number: of `fmul`, and of a `mad` that adds nought.
fn scaled(what: &str) -> Option<(&str, &str)> {
    let [a, b] = match operands(what)[..] {
        [a, b] if what.starts_with("fmul ") => [a, b],
        [a, b, "0.000000e+00"] => [a, b],
        _ => return None,
    };
    match [a, b].map(|part| part.starts_with('%')) {
        [true, false] => Some((a, b)),
        [false, true] => Some((b, a)),
        _ => None,
    }
}

/// Whether it is x * a + x * b for two numbers that stand in the program, in whatever way it is put.
fn is_of_two_terms<'a>(what: &'a str, made: impl Fn(&str) -> &'a str) -> bool {
    let of = |value: &str| scaled(made(value)).map(|(x, _)| x);
    match operands(what)[..] {
        [a, b] if what.starts_with("fadd ") => of(a).is_some_and(|x| of(b) == Some(x)),
        [a, b, c] => [[a, b], [b, a]].iter().any(|[x, by]| x.starts_with('%') && !by.starts_with('%') && of(c) == Some(*x)),
        _ => false,
    }
}

/// [`Listing::shares_in`] of a finished mesh program.
pub(super) fn shares_in_the_place(code: &[u8]) -> [usize; 2] {
    let text = dumped(code);
    // (`!7 = !{i32 0, !"SV_Position", ...`: the number of the output.)
    let number = text.lines().find_map(|l| l.split_once(", !\"SV_Position\", ")?.0.rsplit_once("!{i32 ")?.1.parse().ok()).expect("a program that places points");
    Listing::of(code).shares_in(number)
}

/// Calls of the compiler's whose value is a pixel's own.
const OWN: [&str; 10] = ["loadInput.", "attributeAtVertex.", "barycentrics", "isHelperLane.", "quadOp.", "coverage.", "innerCoverage.", "waveGetLaneIndex.", "sampleIndex.", "eval"];

/// A program by its blocks.
#[derive(Default)]
struct Blocks<'a> {
    names: HashMap<&'a str, usize>,
    lines: Vec<Vec<&'a str>>,
    next: Vec<Vec<usize>>,
    /// The line that makes a value.
    made: HashMap<&'a str, &'a str>,
}

/// Whether a line is a change across or down the quad (`call float @dx.op.unary.f32(i32 83, …)`: 83 to 86, coarse and fine).
fn is_a_change(line: &str) -> bool {
    let code = |line: &str| line.split_once(" @dx.op.unary.")?.1.split_once("(i32 ")?.1.split(',').next()?.parse::<u32>().ok();
    code(line).is_some_and(|code| (83..=86).contains(&code))
}

/// The values a line names, that of its own too.
fn values(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '%' | '_' | '.'))).filter(|word| word.starts_with('%'))
}

impl<'a> Blocks<'a> {
    fn of(program: &'a str) -> Self {
        let mut all = Self { names: [("0", 0)].into(), lines: vec![Vec::new()], ..Self::default() };
        for line in program.lines().skip(1) {
            let numbered = line.strip_prefix("; <label>:").map(|rest| &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())]);
            let named = || line.split_once(':').map(|(name, _)| name).filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.')));
            if let Some(name) = numbered.or_else(named) {
                all.names.insert(name, all.lines.len());
                all.lines.push(Vec::new());
                continue;
            }
            // (Without the compiler's notes behind it.)
            let line = line.split("  ;").next().unwrap_or_default().split(", !").next().unwrap_or_default().trim();
            if let Some((value, _)) = line.split_once(" = ").filter(|(value, _)| value.starts_with('%')) {
                all.made.insert(value, line);
            }
            all.lines.last_mut().expect("the first is there").push(line);
        }
        let to = |line: &&'a str| line.match_indices("label %").map(|(at, found)| values(&line[at + found.len() - 1..]).next().expect("a label has a name")).collect::<Vec<_>>();
        all.next = all.lines.iter().map(|lines| lines.iter().flat_map(to).map(|name| all.names[&name[1..]]).collect::<HashSet<_>>().into_iter().collect()).collect();
        all
    }

    /// The value a block goes by where it has more than one to follow.
    fn asked(&self, block: usize) -> Option<&'a str> {
        let last = self.lines[block].iter().find(|line| line.starts_with("br i1 ") || line.starts_with("switch "))?;
        values(last).next().filter(|_| self.next[block].len() > 1)
    }

    /// For each block those that every way from it to the end comes through, itself among them.
    fn always_after(&self) -> Vec<Vec<bool>> {
        let count = self.lines.len();
        let mut after: Vec<Vec<bool>> = (0..count).map(|b| (0..count).map(|x| x == b || !self.next[b].is_empty()).collect()).collect();
        loop {
            let before = after.clone();
            for b in (0..count).rev().filter(|&b| !self.next[b].is_empty()) {
                after[b] = (0..count).map(|x| x == b || self.next[b].iter().all(|&n| after[n][x])).collect();
            }
            if after == before {
                return after;
            }
        }
    }

    /// The blocks that maybe not all pixels of a quad come to together.
    fn split(&self) -> HashSet<usize> {
        let (count, after) = (self.lines.len(), self.always_after());
        let asked: Vec<(usize, &str)> = (0..count).filter_map(|b| Some((b, self.asked(b)?))).collect();
        // (A block hangs on a branch if one way out of that always leads to it, and the branch itself does not.)
        let hangs = |x: usize, b: usize| self.next[b].iter().any(|&n| after[n][x]) && (x == b || !after[b][x]);
        let (mut behind, mut joined) = (HashSet::new(), HashSet::new());
        loop {
            let split: HashSet<usize> = asked.iter().filter(|(_, by)| self.is_a_pixels_own(by, &joined)).map(|a| a.0).collect();
            let mut now: HashSet<usize> = HashSet::new();
            loop {
                let more: Vec<usize> = (0..count).filter(|x| !now.contains(x) && asked.iter().any(|&(b, _)| (split.contains(&b) || now.contains(&b)) && hangs(*x, b))).collect();
                if more.is_empty() {
                    break;
                }
                now.extend(more);
            }
            // (`phi i32 [ 0, %12 ], [ 1, %15 ]`: a value for each block it may come from.)
            let comes_from = |line: &str| line.split('[').skip(1).filter_map(|part| part.split(']').next()?.rsplit('%').next()).any(|name| self.names.get(name.trim()).is_some_and(|b| now.contains(b) || split.contains(b)));
            let joins: HashSet<&str> = self.made.iter().filter(|(_, line)| line.contains(" = phi ") && comes_from(line)).map(|(value, _)| *value).collect();
            if (&now, &joins) == (&behind, &joined) {
                return behind;
            }
            (behind, joined) = (now, joins);
        }
    }

    /// Whether a line is a read by gradients, and those are made of a change ([`is_a_change`]), or of what was read of the neighbours in one of the blocks
    /// `behind`, not above them.
    fn is_given_a_change(&self, line: &'a str, behind: &HashSet<usize>) -> bool {
        if ![" @dx.op.sampleGrad.", " @dx.op.sampleCmpGrad."].iter().any(|call| line.contains(call)) {
            return false;
        }
        // (The last seven it is handed: three across, three down, and the finest level it may take.)
        let handed: Vec<&str> = line.rsplit(", ").take(7).skip(1).flat_map(values).collect();
        let (mut seen, mut left) = (HashSet::new(), handed);
        while let Some(value) = left.pop() {
            let Some(line) = self.made.get(value).filter(|_| seen.insert(value)) else { continue };
            if is_a_change(line) || line.contains(" = load ") {
                return true;
            }
            if !line.contains(" @dx.op.quadReadLaneAt.") {
                left.extend(values(line).skip(1));
            } else if behind.iter().any(|&b| self.lines[b].contains(&line)) {
                return true;
            }
        }
        false
    }

    fn is_a_pixels_own(&self, value: &'a str, joined: &HashSet<&str>) -> bool {
        let (mut seen, mut left) = (HashSet::new(), vec![value]);
        while let Some(value) = left.pop() {
            let Some(line) = self.made.get(value).filter(|_| seen.insert(value)) else { continue };
            let call = line.split_once(" @dx.op.").map(|(_, call)| call);
            if joined.contains(value) || line.contains(" = load ") || call.is_some_and(|call| OWN.iter().any(|own| call.starts_with(own))) {
                return true;
            }
            // (One pixel's value, told to all four, is the same for them.)
            if call.is_none_or(|call| !call.starts_with("quadReadLaneAt.")) {
                left.extend(values(line).skip(1));
            }
        }
        false
    }
}

/// What is told of a place, by small mesh programs of which it is known.
#[test]
fn it_tells_what_a_place_is_made_of() {
    let shares = |before: &str, place: &str, colour: &str| {
        let source = format!(
            "ByteAddressBuffer b : register(t0); struct V {{ float4 c : COLOR; precise float4 p : SV_Position; }}; {before}\n\
             [numthreads(3, 1, 1)] [outputtopology(\"triangle\")] void main(uint i : SV_GroupIndex, out vertices V v[3], out indices uint3 t[1]) {{\n\
             SetMeshOutputCounts(3, 1); if (i == 0) t[0] = uint3(0, 1, 2); uint w = b.Load(i * 4); float f = w & 255; v[i].p = {place}; v[i].c = {colour}; }}\n"
        );
        let (from, to) = (scratch("hlsl"), scratch("made"));
        std::fs::write(&from, source).unwrap();
        let said = Command::new(env!("LEONIDA_NATIVE_DXC")).args(["-nologo", "-T", "ms_6_6", "-E", "main", "-Fo"]).arg(&to).arg(&from).output().unwrap();
        assert!(said.status.success(), "{}", String::from_utf8_lossy(&said.stderr));
        let code = std::fs::read(&to).unwrap();
        [from, to].iter().for_each(|f| std::fs::remove_file(f).unwrap());
        shares_in_the_place(&code)
    };
    let (one, two) = ("f * asfloat(0x3b808081u)", "(f * 0.00390625 + f * 1.53186284e-05)");
    assert_eq!(shares("", &format!("float4({one}, 0, 0, 1)"), "0"), [1, 0]);
    assert_eq!(shares("", &format!("float4({two}, 0, 0, 1)"), "0"), [0, 1]);
    // Put as `mad`s, behind a choice, behind a product with something that is read, and another split of it (two bits: 85 / 256 and a rest).
    assert_eq!(shares("", "float4(mad(f, 0.00390625, mad(f, 1.53186284e-05, 0)), 0, 0, 1)", "0"), [0, 1]);
    assert_eq!(shares("", &format!("float4((w & 255) == 255 ? 1 : {two}, 0, 0, 1)"), "0"), [0, 1]);
    assert_eq!(shares("", &format!("float4(asfloat(b.Load(64)) * {two} + 3, 0, 0, 1)"), "0"), [0, 1]);
    assert_eq!(shares("", "float4((float)(w >> 30) * 0.33203125 + (float)(w >> 30) * 0.00130208337, 0, 0, 1)", "0"), [0, 1]);
    // What goes elsewhere does not count, nor what only says where to read.
    assert_eq!(shares("", "float4(asfloat(b.Load(96)), 0, 0, 1)", two), [0, 0]);
    assert_eq!(shares("", &format!("float4(asfloat(b.Load(4 * (uint)(255 * {two}))), 0, 0, 1)"), "0"), [0, 0]);
    // A sum of two things is none, nor one of a thing that is scaled by what was read.
    assert_eq!(shares("", "float4(f * 0.00390625 + (float)(w >> 8) * 1.53186284e-05, f * asfloat(b.Load(64)) + f * asfloat(b.Load(68)), 0, 1)", "0"), [0, 0]);
    // Through what the program puts away for itself.
    assert_eq!(shares("groupshared float g[3];", &format!("(g[i] = {two}, GroupMemoryBarrierWithGroupSync(), float4(g[(i + 1) % 3], 0, 0, 1))"), "0"), [0, 1]);
}

/// What is told of a program, by small ones of which it is known.
#[test]
fn it_tells_what_stands_behind_a_branch() {
    let listing = |body: &str| {
        let source = format!(
            "cbuffer C : register(b0) {{ uint4 c[8]; }} Texture2D<float4> t : register(t0); SamplerState s : register(s0);\n\
             float4 main(float4 at : SV_Position, float2 uv : TEXCOORD0) : SV_Target {{ float4 o = 0; {body} return o; }}\n"
        );
        let (from, to) = (scratch("hlsl"), scratch("made"));
        std::fs::write(&from, source).unwrap();
        let said = Command::new(env!("LEONIDA_NATIVE_DXC")).args(["-nologo", "-T", "ps_6_6", "-E", "main", "-HV", "2021", "-O3", "-Fo"]).arg(&to).arg(&from).output().unwrap();
        assert!(said.status.success(), "{}", String::from_utf8_lossy(&said.stderr));
        let code = std::fs::read(&to).unwrap();
        [from, to].iter().for_each(|f| std::fs::remove_file(f).unwrap());
        Listing::of(&code)
    };
    let reads = |body: &str| listing(body).split_reads();
    // By a constant, by a pixel's place, and by what another read says.
    assert_eq!(reads("[branch] if (c[1].x != 0) o = t.Sample(s, uv);"), 0);
    assert_eq!(reads("[branch] if (uv.x > 0.5) o = t.Sample(s, uv);"), 1);
    assert_eq!(reads("o = t.Sample(s, uv); [branch] if (o.w != 0) { o += t.SampleBias(s, uv * 2, 1); o += t.Sample(s, uv * 3); }"), 2);
    // By gradients that the program made of its neighbours above the branch, and there beside a branch of nobody's own.
    let made = "float2 a = QuadReadLaneAt(uv, 0), x = QuadReadLaneAt(uv, 1) - a, y = QuadReadLaneAt(uv, 2) - a;";
    assert_eq!(reads(&format!("{made} [branch] if (uv.x > 0.5) o = t.SampleGrad(s, uv, x, y);")), 0);
    assert_eq!(reads("float2 x = ddx(uv), y = ddy(uv); [branch] if (c[1].x != 0) o = t.SampleGrad(s, uv, x, y);"), 0);
    // Made of them behind it.
    assert_eq!(reads(&format!("[branch] if (uv.x > 0.5) {{ {made} o = t.SampleGrad(s, uv, x, y); }}")), 1);
    // By a change from above it: one that the read alone uses the compiler moves down into it (four, and the read); one that is used above too it leaves there.
    assert_eq!(reads("float2 x = ddx(uv), y = ddy(uv); [branch] if (uv.x > 0.5) o = t.SampleGrad(s, uv, x, y);"), 5);
    assert_eq!(reads("float2 x = ddx(uv), y = ddy(uv); o = t.SampleGrad(s, uv, x, y); [branch] if (uv.x > 0.5) o += t.SampleGrad(s, uv * 2, x * 2, y * 2);"), 1);
    // Changes taken behind the branch are none either, whoever gets them: nor is the level that is asked for there.
    assert_eq!(reads("[branch] if (uv.x > 0.5) o = t.SampleGrad(s, uv, ddx(uv), ddy(uv));"), 5);
    assert_eq!(reads("[branch] if (uv.x > 0.5) o = t.SampleGrad(s, uv, ddx_fine(uv), ddy_fine(uv));"), 5);
    assert_eq!(reads("[branch] if (uv.x > 0.5) o = t.CalculateLevelOfDetail(s, uv);"), 1);
    // By what joins behind such a branch, and one inside of another that is none.
    assert_eq!(reads("uint n = 0; [branch] if (uv.x > 0.5) { [loop] for (uint i = 0; i < c[2].y; ++i) if (t.Load(int3(i, 0, 0)).x > 1) { n = 1; break; } } [branch] if (n != 0) o = t.Sample(s, uv);"), 1);
    assert_eq!(reads("[branch] if (uv.x > 0.5) { o = 1; [branch] if (c[1].x != 0) o = t.Sample(s, uv); }"), 1);
    // By what the program put away for itself, whatever that was.
    assert_eq!(reads("float a[4]; for (uint i = 0; i < 4; ++i) a[i] = uv.x * i; [branch] if (a[c[1].x & 3] > 1) o = t.Sample(s, uv);"), 1);
    // What the first pixel of the quad says is the same for all; whether any of them wants it is too, but that is not seen.
    assert_eq!(reads("[branch] if (QuadReadLaneAt(uv.x, 0) > 0.5) o = t.Sample(s, uv);"), 0);
    assert_eq!(reads("uint w = uv.x > 0.5; w |= QuadReadAcrossX(w); w |= QuadReadAcrossY(w); [branch] if (w != 0) o = t.Sample(s, uv);"), 1);
    // Words of constants at rows that are named, and not; the second of the last is beside the one that has to be.
    assert_eq!(listing("o = asfloat(c[2].x + c[3].y);").rows(), [2, 0]);
    assert_eq!(listing("uint z = c[4].y; o = asfloat(c[z + 2].x + c[z + 3].y);").rows(), [1, 2]);
    assert_eq!(listing("uint z = c[4].y; o = asfloat(c[z + 2].x + c[4].z);").rows(), [2, 1]);
    // Which words of the first constants those are.
    assert_eq!(listing("uint z = c[4].y; o = asfloat(c[z + 2].x + c[3].w + c[0].z + c[3].w);").handed_in(), [None, Some(2), Some(15), Some(17)]);
    assert!(listing("o = uv.x;").handed_in().is_empty());
    let known = ["o = uv.x;", "o = asfloat(c[2].x);", "uint z = c[4].y; o = asfloat(c[z + 2].x + c[z + 3].y);", "uint z = c[4].y; o = asfloat(c[z + 2].x + c[4].z);"];
    assert_eq!(known.map(|body| listing(body).known_rows()), [0, 1, 0, 1]);
    // Powers whose exponent may be nought: asked as a number, strictly so, and by its bits. And one that nobody keeps from anything.
    let asked = |how: &str| listing(&format!("float x = asfloat(c[1].x); o = exp2(select({how}, 0.0, x * log2(uv.y)));")).guarded_powers();
    assert_eq!([asked("x == 0.0"), asked("(asuint(x) & 0x7f800000u) == 0u"), asked("or(x == 0.0, uv.y == 0.0)")], [[1, 1], [1, 0], [1, 1]]);
    assert_eq!(listing("float x = asfloat(c[1].x); precise float y = exp2(select(x == 0.0, 0.0, x * log2(uv.y))); o = y;").guarded_powers(), [1, 0]);
    assert_eq!(listing("o = exp2(asfloat(c[1].x) * log2(uv.y));").guarded_powers(), [0, 0]);
}

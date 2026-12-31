//! What stands in a program of ours, as the compiler that made it says it back (`dxc -dumpbin`). For the tests of [`super`]: no file of the game's is needed.
use std::collections::HashSet;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// A file for a moment.
fn scratch(end: &str) -> std::path::PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!("leonida-listing-{}-{}.{end}", std::process::id(), NEXT.fetch_add(1, Relaxed)))
}

/// The lines between the program's braces.
pub(super) struct Listing(String);

impl Listing {
    pub(super) fn of(code: &[u8]) -> Self {
        let file = scratch("dxil");
        std::fs::write(&file, code).unwrap();
        let said = Command::new(env!("LEONIDA_NATIVE_DXC")).arg("-dumpbin").arg(&file).output();
        std::fs::remove_file(&file).unwrap();
        let said = said.unwrap_or_else(|e| panic!("{}: {e}; name the compiler in DXC", env!("LEONIDA_NATIVE_DXC")));
        assert!(said.status.success(), "{}", String::from_utf8_lossy(&said.stderr));
        let text = String::from_utf8_lossy(&said.stdout).replace('\r', "");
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
}

/// What is told of a program, by small ones of which it is known.
#[test]
fn it_tells_how_constants_are_read() {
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
    // Words of constants at rows that are named, and not; the second of the last is beside the one that has to be.
    assert_eq!(listing("o = asfloat(c[2].x + c[3].y);").rows(), [2, 0]);
    assert_eq!(listing("uint z = c[4].y; o = asfloat(c[z + 2].x + c[z + 3].y);").rows(), [1, 2]);
    assert_eq!(listing("uint z = c[4].y; o = asfloat(c[z + 2].x + c[4].z);").rows(), [2, 1]);
    let known = ["o = uv.x;", "o = asfloat(c[2].x);", "uint z = c[4].y; o = asfloat(c[z + 2].x + c[z + 3].y);", "uint z = c[4].y; o = asfloat(c[z + 2].x + c[4].z);"];
    assert_eq!(known.map(|body| listing(body).known_rows()), [0, 1, 0, 1]);
}

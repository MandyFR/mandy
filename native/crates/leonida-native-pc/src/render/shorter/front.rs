//! A first stage in front of a pixel program that is looked at by itself ([`super::alike`]), for whatever list of values the program takes (`front own` in a
//! recipe). It is written by that list and compiled when the test runs, so there is one for each of the game's programs, and none of them has to be in here.
//!
//! The picture is sixteen strips, as with the others (`shaders/alike.hlsl`). A value is another one at each corner of each strip, and goes evenly between them; one
//! that is read flat has one for a strip. What it may be, a recipe says by name, number and, if need be, component:
//!
//! ```text
//! hand TEXCOORD4 f -1 1         anything between (what nothing is said of is this, or any word if it is a whole number)
//! hand COLOR3.0 u 0 15          a whole number; `one v...`: one of these
//! hand TEXCOORD0 along 2        coordinates that go over their pictures from slowly to fast and aslant, as far as that says
//! hand TEXCOORD5 = 1 0 0 1      always this
//! ```
use std::fmt::Write;
use std::path::Path;
use std::process::Command;

use super::{assembled, listing, signature};

/// What the meaning of a value in a signature is (`D3D_NAME_...`): none but its name; the place; how far it is inside of a plane.
const NO_MEANING: u32 = 0;
const POSITION: u32 = 1;
const CLIP: u32 = 2;
const WHOLE: u32 = 1;
const REAL: u32 = 3;

/// A value as the program's list has it.
struct Value {
    name: String,
    number: u32,
    meaning: u32,
    whole: bool,
    register: u32,
    first: u32,
    many: u32,
}

/// The values `code` takes from the stage before it, in the order of their registers.
fn taken(code: &[u8]) -> Vec<Value> {
    let all = signature(code, b"ISG1").unwrap();
    let mut values: Vec<Value> = all.into_iter().filter(|(.., f)| [NO_MEANING, POSITION, CLIP].contains(&f[1])).map(|(_, name, [number, meaning, kind, register, mask, _])| {
        assert!([WHOLE, REAL].contains(&kind), "values of kind {kind}");
        Value { name: String::from_utf8(name).unwrap(), number, meaning, whole: kind == WHOLE, register, first: mask.trailing_zeros(), many: mask.count_ones() }
    }).collect();
    values.sort_by_key(|v| (v.register, v.first));
    values
}

/// What `hands` say of component `c` of a value.
fn said(hands: &[Vec<String>], v: &Value, c: u32) -> String {
    let what = format!("{}{}", v.name, v.number);
    let one = format!("{what}.{c}");
    let Some(w) = hands.iter().rfind(|w| w[1].eq_ignore_ascii_case(&what) || w[1].eq_ignore_ascii_case(&one)) else {
        return if v.whole { "0 1".to_owned() } else { "-1 1".to_owned() };
    };
    w[2..].join(" ")
}

fn source(values: &[Value], hands: &[Vec<String>]) -> String {
    let mut text = String::from("struct Own {\n");
    for (n, v) in values.iter().enumerate() {
        // (A register is read in one way: beside a whole number all of it is flat.)
        let flat = values.iter().any(|o| o.register == v.register && o.whole);
        let kind = if v.whole { "uint" } else { "float" };
        writeln!(text, "    {}{kind}{} v{n} : {}{};", if flat { "nointerpolation " } else { "" }, v.many, v.name, v.number).unwrap();
    }
    text += "};
uint dice(uint a) { a ^= a >> 16; a *= 0x7feb352d; a ^= a >> 15; a *= 0x846ca68b; return a ^ a >> 16; }
uint rolled(uint who, uint at) { return dice(dice(who + 1) + at * 0x9e3779b9); }
float between(uint who, uint at, float a, float b) { return a + (b - a) * ((rolled(who, at) >> 8) / 16777215.0); }
Own main(uint id : SV_VertexID, uint strip : SV_InstanceID) {
    const float2 at = float2(id & 1, id >> 1);
    const float fast = 0.4 * exp2(strip % 8 * 0.75), turned = 0.2 + 0.35 * strip;
    const float2 along = float2(at.x * cos(turned) - at.y * sin(turned) / 16, at.x * sin(turned) + at.y * cos(turned) / 16) * fast + 0.37 * strip;
    Own o;
";
    for (n, v) in values.iter().enumerate() {
        if v.meaning == POSITION {
            writeln!(text, "    o.v{n} = float4(at.x * 2 - 1, 1 - 2 * (strip + at.y) / 16, 0.5, 1);").unwrap();
            continue;
        }
        let flat = values.iter().any(|o| o.register == v.register && o.whole);
        let who = if flat { "strip * 4" } else { "strip * 4 + id" };
        for c in 0..v.many {
            let at = v.register * 4 + v.first + c;
            let bits = |w: &str| format!("0x{:08x}u", super::alike::number(w));
            let real = |w: &str| format!("asfloat(0x{:08x}u)", super::alike::real_number(w).to_bits());
            let said = said(hands, v, c);
            let w: Vec<&str> = said.split_whitespace().collect();
            let word = match w[..] {
                _ if v.meaning == CLIP && !hands.iter().any(|h| h[1].starts_with(&v.name)) => "asuint(1.0)".to_owned(),
                ["0", "1"] => format!("rolled({who}, {at})"),
                ["-1", "1"] => format!("asuint(between({who}, {at}, -1, 1))"),
                ["f", a, b] => format!("asuint(between({who}, {at}, {}, {}))", real(a), real(b)),
                ["u", a, b] => format!("{} + rolled({who}, {at}) % ({} - {} + 1)", bits(a), bits(b), bits(a)),
                ["one", ref some @ ..] => {
                    let mut picked = bits(some[0]);
                    for (n, word) in some.iter().enumerate().skip(1) {
                        picked = format!("(rolled({who}, {at}) % {} == {n} ? {} : {picked})", some.len(), bits(word));
                    }
                    picked
                }
                ["=", ref all @ ..] => bits(all[c as usize % all.len()]),
                ["along", far] => format!("asuint(along[{}] * {} * {})", (c ^ c >> 1) & 1, ["1.0", "1.0", "1.3", "-0.8"][c as usize % 4], real(far)),
                _ => panic!("{}{}: {said}?", v.name, v.number),
            };
            let of = if v.many == 1 { String::new() } else { format!("[{c}]") };
            writeln!(text, "    o.v{n}{of} = {};", if v.whole { word } else { format!("asfloat({word})") }).unwrap();
        }
    }
    text + "    return o;\n}\n"
}

/// The listing with each value in the register the pixel program has it in: the compiler leaves no gaps, and the game's has some.
fn placed(text: &str, values: &[Value]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut places = values.iter();
    for line in text.lines() {
        let mut of_it: Vec<&str> = line.split(", ").collect();
        let is_one = line.starts_with('!') && of_it.len() > 9 && of_it[1].starts_with("!\"") && of_it[2].starts_with("i8 ") && of_it[8].starts_with("i32 ") && of_it[9].starts_with("i8 ");
        if is_one && !["!\"SV_VertexID\"", "!\"SV_InstanceID\""].contains(&of_it[1]) {
            let v = places.next().expect("as many values as were written");
            let (register, first) = (format!("i32 {}", v.register), format!("i8 {}", v.first));
            (of_it[8], of_it[9]) = (&register, &first);
            out += &of_it.join(", ");
        } else {
            out += line;
        }
        out.push('\n');
    }
    assert!(places.next().is_none(), "values without a place");
    out
}

/// The first stage for pixel program `code`, whose values are what `hands` say.
pub(super) fn before(code: &[u8], hands: &[Vec<String>]) -> Vec<u8> {
    let dxc = Path::new(env!("LEONIDA_NATIVE_DXC_ITSELF"));
    let values = taken(code);
    let text = source(&values, hands);
    let (from, to) = (listing::scratch("hlsl"), listing::scratch("dxil"));
    std::fs::write(&from, &text).unwrap();
    let said = Command::new(dxc).args(["-nologo", "-T", "vs_6_6", "-E", "main", "-HV", "2021", "-Fo"]).arg(&to).arg(&from).output().unwrap();
    std::fs::remove_file(&from).unwrap();
    assert!(said.status.success(), "{}\n{text}", String::from_utf8_lossy(&said.stderr));
    let made = std::fs::read(&to).unwrap();
    std::fs::remove_file(&to).unwrap();
    let made = assembled::assembled(dxc, &placed(&listing::dumped(&made), &values)).unwrap();
    let handed: Vec<_> = signature(&made, b"OSG1").unwrap().into_iter().map(|(_, name, f)| (name, f[0], f[3])).collect();
    for v in &values {
        assert!(handed.iter().any(|(name, number, register)| name == v.name.as_bytes() && (*number, *register) == (v.number, v.register)), "{}{} is not where it is taken", v.name, v.number);
    }
    made
}

/// The gaps and the whole numbers beside others, as the game's lists have them.
#[test]
fn a_first_stage_hands_on_what_a_pixel_program_takes() {
    let text = "struct I { float4 p : SV_Position; float2 a : TEXCOORD1; float2 b : TEXCOORD7; nointerpolation uint c : COLOR3; float3 d : TEXCOORD2; bool f : SV_IsFrontFace; };
float4 main(I i) : SV_Target { return float4(i.a + i.b, i.d.xy) + i.c + i.p + i.f; }";
    let (from, to) = (listing::scratch("hlsl"), listing::scratch("dxil"));
    std::fs::write(&from, text).unwrap();
    let said = Command::new(env!("LEONIDA_NATIVE_DXC_ITSELF")).args(["-nologo", "-T", "ps_6_6", "-E", "main", "-Fo"]).arg(&to).arg(&from).output().unwrap();
    assert!(said.status.success(), "{}", String::from_utf8_lossy(&said.stderr));
    let pixel = std::fs::read(&to).unwrap();
    [from, to].iter().for_each(|f| std::fs::remove_file(f).unwrap());
    let hands = ["hand TEXCOORD1 along 2", "hand COLOR3 one 1 5 9", "hand TEXCOORD2.1 = 0.5"].map(|l| l.split_whitespace().map(str::to_owned).collect());
    let places = |code: &[u8], name| signature(code, name).unwrap().into_iter().filter(|(.., f)| f[1] < 3).map(|(_, name, f)| (name, f[0], f[3], f[4])).collect::<Vec<_>>();
    assert_eq!(places(&before(&pixel, &hands), b"OSG1"), places(&pixel, b"ISG1"));
}

//! A finished mesh program that also writes down what it hands on, made of the program itself: behind each output stands a store of the same value. So what
//! is compared (`alike/mesh.rs`) is what runs, ours and the pack's alike, whoever compiled it. For the tests alone; it wants the Windows SDK's compiler, which
//! takes a program apart and puts it together again.
use std::fmt::Write;
use std::path::Path;

use super::assembled::assembled;

/// Where the buffer's view stands in the heap.
pub(super) const SLOT: u32 = super::super::views::SYSTEM + 999;
/// How much a group has of it: 1 KiB for each vertex, a register every 16 bytes; from [`TRIANGLES`] on 16 bytes for each triangle; from [`COUNTS`] on the two
/// counts as each of the group's threads says them.
pub(super) const EACH: u32 = 256 << 10;
pub(super) const VERTEX: u32 = 1 << 10;
pub(super) const TRIANGLES: u32 = 128 << 10;
pub(super) const COUNTS: u32 = 132 << 10;

/// What a program asks of the card for it: raw buffers, views out of the heap.
const FLAGS: u64 = 1 << 4 | 1 << 30;

const DECLARED: [(&str, &str); 5] = [
    ("dx.op.createHandleFromHeap", "declare %dx.types.Handle @dx.op.createHandleFromHeap(i32, i32, i1, i1)"),
    ("dx.op.annotateHandle", "declare %dx.types.Handle @dx.op.annotateHandle(i32, %dx.types.Handle, %dx.types.ResourceProperties)"),
    ("dx.op.groupId.i32", "declare i32 @dx.op.groupId.i32(i32, i32)"),
    ("dx.op.flattenedThreadIdInGroup.i32", "declare i32 @dx.op.flattenedThreadIdInGroup.i32(i32)"),
    ("dx.op.rawBufferStore.i32", "declare void @dx.op.rawBufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8, i32)"),
];

/// The parts of `!<number> = !{...}`.
fn node<'a>(text: &'a str, number: &str) -> Vec<&'a str> {
    let begins = format!("\n{number} = !{{");
    let from = text.find(&begins).unwrap_or_else(|| panic!("no {number}")) + begins.len();
    let long = text[from..].find("}\n").expect("it ends");
    text[from..from + long].split(", ").collect()
}

/// The last word of a value with its type.
fn value(typed: &str) -> &str {
    typed.rsplit(' ').next().unwrap()
}

/// The program `text` with the stores.
fn telling(text: &str) -> String {
    let text = text.replace('\r', "");
    let entry = node(&text, node(&text, "!dx.entryPoints")[0]);
    let (signatures, says) = (node(&text, entry[2]), entry[4]);
    // (Number of an output, its register and its first component there.)
    let places: Vec<[u32; 2]> = node(&text, signatures[1]).iter().map(|element| {
        let element = node(&text, element);
        [8, 9].map(|n| value(element[n]).parse().unwrap())
    }).collect();
    let (mut out, mut n, mut begins) = (String::with_capacity(text.len() * 2), 0, false);
    for line in text.lines() {
        if line.starts_with(&format!("{says} = !{{")) {
            let mut parts: Vec<String> = node(&text, says).iter().map(|p| (*p).to_owned()).collect();
            match parts.iter().step_by(2).position(|tag| tag == "i32 0") {
                Some(at) => parts[2 * at + 1] = format!("i64 {}", value(&parts[2 * at + 1]).parse::<u64>().unwrap() | FLAGS),
                None => parts.splice(0..0, ["i32 0".to_owned(), format!("i64 {FLAGS}")]).for_each(drop),
            }
            writeln!(out, "{says} = !{{{}}}", parts.join(", ")).unwrap();
            continue;
        }
        writeln!(out, "{line}").unwrap();
        if line.starts_with("define void @") {
            begins = true;
            continue;
        }
        if std::mem::take(&mut begins) {
            // (The listing names no entry block, so this line is its first instruction.)
            let _ = writeln!(
                out,
                "  %told.view = call %dx.types.Handle @dx.op.createHandleFromHeap(i32 218, i32 {SLOT}, i1 false, i1 false)\n  \
                 %told.to = call %dx.types.Handle @dx.op.annotateHandle(i32 216, %dx.types.Handle %told.view, %dx.types.ResourceProperties {{ i32 4107, i32 0 }})\n  \
                 %told.group = call i32 @dx.op.groupId.i32(i32 94, i32 0)\n  %told.own = mul i32 %told.group, {EACH}\n  \
                 %told.thread = call i32 @dx.op.flattenedThreadIdInGroup.i32(i32 96)"
            );
        }
        let Some((_, call)) = line.split_once("call void @dx.op.") else { continue };
        let Some((name, rest)) = call.split_once('(') else { continue };
        // (Behind the call the listing says it in words.)
        let args: Vec<&str> = rest[..rest.find(')').unwrap()].split(", ").collect();
        // (Whose, how much each has, where among its own, the values.)
        let (whose, by, at, values): (&str, u32, u32, Vec<String>) = match name {
            _ if name.starts_with("storeVertexOutput.") => {
                let [output, row, column] = [1, 2, 3].map(|n| value(args[n]).parse::<u32>().expect("an output that stands in the code"));
                let (kind, v) = args[4].split_once(' ').unwrap();
                let v = match kind {
                    "float" => { writeln!(out, "  %told.v{n} = bitcast float {v} to i32").unwrap(); format!("%told.v{n}") }
                    "i32" => v.to_owned(),
                    _ => panic!("an output of {kind}"),
                };
                let [register, first] = places[output as usize];
                (value(args[5]), VERTEX, 16 * (register + row) + 4 * (first + column), vec![v])
            }
            "emitIndices" => (value(args[1]), 16, TRIANGLES, args[2..5].iter().map(|a| value(a).to_owned()).collect()),
            "setMeshOutputCounts" => ("%told.thread", 8, COUNTS, args[1..3].iter().map(|a| value(a).to_owned()).collect()),
            _ => continue,
        };
        let v = |i: usize| values.get(i).map_or("undef", String::as_str);
        writeln!(out, "  %told.a{n} = mul i32 {whose}, {by}\n  %told.b{n} = add i32 %told.a{n}, {at}\n  %told.c{n} = add i32 %told.b{n}, %told.own").unwrap();
        writeln!(out, "  call void @dx.op.rawBufferStore.i32(i32 140, %dx.types.Handle %told.to, i32 %told.c{n}, i32 undef, i32 {}, i32 {}, i32 {}, i32 {}, i8 {}, i32 4)", v(0), v(1), v(2), v(3), (1 << values.len()) - 1).unwrap();
        n += 1;
    }
    // (Before the first of the program's own.)
    let is_declared = |name: &str| text.lines().any(|l| l.starts_with("declare ") && l.contains(&format!(" @{name}(")));
    let more: String = DECLARED.iter().filter(|(name, _)| !is_declared(name)).map(|(_, line)| format!("{line}\n\n")).collect();
    let at = out.find("\ndefine void @").expect("a program") + 1;
    out.insert_str(at, &more);
    out
}

/// `code` with the stores.
pub(super) fn told(code: &[u8]) -> Vec<u8> {
    assembled(Path::new(env!("LEONIDA_NATIVE_DXC_ITSELF")), &telling(&super::listing::dumped(code))).unwrap_or_else(|e| panic!("{}", &e[..e.len().min(4000)]))
}

#[test]
fn what_a_program_hands_on_is_written_down_too() {
    for s in super::ALL.iter().filter(|s| s.stage == super::Stage::Mesh) {
        let now = told(s.code);
        assert_eq!(super::signature(&now, b"OSG1"), super::signature(s.code, b"OSG1"), "{:016x}", s.hash);
        let count = |code: &[u8], what: &str| super::listing::dumped(code).matches(what).count();
        let outputs = ["storeVertexOutput.", "emitIndices", "setMeshOutputCounts"].map(|name| count(s.code, &format!("call void @dx.op.{name}"))).iter().sum::<usize>();
        assert!(outputs > 4 && count(&now, "call void @dx.op.rawBufferStore.i32") == outputs, "{:016x}", s.hash);
    }
}

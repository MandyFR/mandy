//! What a program of ours reads in the memory its group shares was waited for: a barrier of that memory (`GroupMemoryBarrier*`, `AllMemoryBarrier*`;
//! `DeviceMemoryBarrier*` is of another) stands between the first write of an array and the last read of it. The lanes of a PC's wave promise no order
//! without one, and a lane reads a place before the lane that fills it. In the text's order: enough to see that the wait was forgotten, not that it stands
//! where it must.
use std::path::{Path, PathBuf};

/// Their waits, or what they share, are in functions of their own: the text's order says nothing.
const IN_FUNCTIONS: [&str; 3] = ["6871d6e4b3ac9a10", "6f225b641c5b0708", "a10179ab7eda0dc3"];

/// A source with its includes in it and no comments.
fn code(path: &Path, seen: &mut Vec<PathBuf>) -> String {
    let path = path.canonicalize().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    if seen.contains(&path) {
        return String::new();
    }
    seen.push(path.clone());
    let mut out = String::new();
    for line in std::fs::read_to_string(&path).unwrap().lines() {
        let line = line.split("//").next().unwrap_or_default();
        match line.trim().strip_prefix("#include \"").and_then(|rest| rest.strip_suffix('"')) {
            Some(name) => out.push_str(&code(&path.parent().unwrap().join(name), seen)),
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

/// The uses of the array `name`: where, and whether each writes and reads it.
fn uses(code: &str, name: &str) -> Vec<(usize, bool, bool)> {
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    for (at, _) in code.match_indices(name) {
        let (before, mut after) = (&code[..at], &code[at + name.len()..]);
        let declared = before.rsplit([';', '{', '}']).next().is_some_and(|s| s.contains("groupshared"));
        if before.ends_with(in_word) || after.starts_with(in_word) || declared {
            continue;
        }
        // Past its index and its member, to what is done with it.
        while let Some(index) = after.trim_start().strip_prefix('[') {
            let mut depth = 1;
            let end = index.find(|c: char| {
                depth += i32::from(c == '[') - i32::from(c == ']');
                depth == 0
            });
            after = &index[end.expect("a closed index") + 1..];
        }
        after = after.trim_start();
        if let Some(member) = after.strip_prefix('.') {
            after = member.trim_start_matches(in_word).trim_start();
        }
        let set = after.starts_with('=') && !after.starts_with("==");
        let both = ["+=", "-=", "|=", "&=", "^=", "*="].iter().any(|joined| after.starts_with(joined));
        let call = before.trim_end().strip_suffix('(').and_then(|b| b.rsplit(|c: char| !in_word(c)).next());
        let joins = both || call.is_some_and(|f| f.starts_with("Interlocked"));
        found.push((at, set || joins, !set || joins));
    }
    found
}

/// The arrays a group shares in `code` that are written and read, and whether each was waited for; `anywhere`: a wait at any place will do.
fn shared(code: &str, anywhere: bool) -> Vec<(String, bool)> {
    let waits: Vec<usize> = ["GroupMemoryBarrier", "AllMemoryBarrier"].iter().flat_map(|name| code.match_indices(name)).map(|(at, _)| at).collect();
    let mut found = Vec::new();
    for declared in code.split("groupshared ").skip(1) {
        let name = declared.split(['[', ';']).next().and_then(|d| d.split_whitespace().last()).unwrap();
        let uses = uses(code, name);
        let first = uses.iter().filter(|u| u.1).map(|u| u.0).min();
        let last = uses.iter().filter(|u| u.2).map(|u| u.0).max();
        if let (Some(first), Some(last)) = (first, last) {
            let anywhere = anywhere || first > last;
            found.push((name.to_owned(), waits.iter().any(|&at| anywhere || first < at && at < last)));
        }
    }
    found
}

#[test]
fn what_a_group_shares_is_waited_for_before_it_is_read() {
    let (mut programs, mut bare) = (0, Vec::new());
    for path in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace")).unwrap().map(|e| e.unwrap().path()) {
        if path.extension().is_none_or(|e| e != "hlsl") {
            continue;
        }
        let file = path.file_name().unwrap().to_str().unwrap();
        let found = shared(&code(&path, &mut Vec::new()), IN_FUNCTIONS.iter().any(|hash| file.starts_with(hash)));
        programs += usize::from(!found.is_empty());
        bare.extend(found.into_iter().filter(|f| !f.1).map(|f| format!("{file}: {}", f.0)));
    }
    assert!(programs > 20, "the sources that share are found: {programs}");
    assert!(bare.is_empty(), "read with no wait: {bare:?}");
}

/// The test above tells a wait that is missing, or of another memory, from one that is there.
#[test]
fn a_forgotten_wait_is_seen() {
    let body = |wait: &str| format!("groupshared uint held[4];\nvoid main() {{ uint had; InterlockedAdd(held[at[1]], 1u, had);\n{wait}\nuint n = held[0].x; }}");
    for (wait, there) in [("", false), ("DeviceMemoryBarrierWithGroupSync();", false), ("GroupMemoryBarrierWithGroupSync();", true), ("AllMemoryBarrier();", true)] {
        assert_eq!(shared(&body(wait), false), [("held".to_owned(), there)], "{wait}");
    }
    // One that comes too late.
    assert_eq!(shared(&(body("") + "\nGroupMemoryBarrierWithGroupSync();"), false), [("held".to_owned(), false)]);
}

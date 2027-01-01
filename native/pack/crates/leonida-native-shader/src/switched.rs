//! What a thread keeps for the program it is at: how it is to be translated, asked for around a call (`with_…`) and put back behind it.
//!
//! The maker of the pack catches a panic and goes on with the next program on the same thread. A switch that is put back by a line behind the call stays as
//! it was inside then, and every later program of that thread is translated with it. So all that were go through [`with`], which puts back in any case;
//! `emit/handed.rs` has the same guard for a value that is read in its place, and nine others have had one of their own all along.
use std::cell::Cell;
use std::thread::LocalKey;

/// Runs `f` with `cell` at `to` on this thread. It is as before behind it, whether `f` comes back or panics.
pub(crate) fn with<T: 'static, R>(cell: &'static LocalKey<Cell<T>>, to: T, f: impl FnOnce() -> R) -> R {
    struct Before<T: 'static>(&'static LocalKey<Cell<T>>, Option<T>);
    impl<T: 'static> Drop for Before<T> {
        fn drop(&mut self) {
            if let Some(was) = self.1.take() {
                self.0.set(was);
            }
        }
    }
    let _before = Before(cell, Some(cell.replace(to)));
    f()
}

/// That `run`, a call of one of them, has `cell` otherwise inside, and as it was behind a panic there.
#[cfg(test)]
pub(crate) fn assert_comes_back<T: Copy + PartialEq + std::fmt::Debug>(what: &str, cell: &'static LocalKey<Cell<T>>, run: impl FnOnce(&dyn Fn())) {
    let was = cell.get();
    let inside = Cell::new(was);
    let here = || {
        inside.set(cell.get());
        panic!("on purpose");
    };
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&here))).is_err(), "{what}");
    assert_ne!(inside.get(), was, "{what}: it is otherwise inside");
    assert_eq!(cell.get(), was, "{what}: and as it was behind a panic");
}

#[cfg(test)]
mod tests {
    /// The lines of `text` that put a switch back by hand: `CELL.set(name);` behind a `let name = CELL.…` of the same function.
    fn by_hand(text: &str) -> Vec<String> {
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let back = |n: usize| {
            let (cell, name) = lines[n].strip_suffix(");")?.split_once(".set(")?;
            let taken = format!("let {name} = {cell}.");
            let is_name = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            let its_own = lines[..n].iter().rev().take_while(|line| !line.contains("fn ")).any(|line| line.starts_with(&taken));
            (is_name && its_own).then(|| lines[n].to_owned())
        };
        (0..lines.len()).filter_map(back).collect()
    }

    /// None is put back by a line of its own any more, and the next one that is written is not either, whatever it calls what was there.
    #[test]
    fn every_switch_goes_through_here() {
        fn look(folder: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    look(&path, found);
                } else if name.ends_with(".rs") && !name.ends_with("tests.rs") && name != "switched.rs" {
                    let text = std::fs::read_to_string(&path).unwrap();
                    found.extend(by_hand(&text).into_iter().map(|line| format!("{name}: {line}")));
                }
            }
        }
        let old_way = "fn with_it() {\n    let old = ON.replace(true);\n    let r = f();\n    ON.set(old);\n    r\n}\n";
        assert_eq!(by_hand(old_way), ["ON.set(old);"]);
        assert!(by_hand("fn note() {\n    ON.set(true);\n}\n").is_empty());
        let mut found = Vec::new();
        look(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        assert!(found.is_empty(), "{found:?}");
    }
}

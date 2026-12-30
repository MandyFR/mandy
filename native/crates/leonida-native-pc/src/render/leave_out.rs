//! Programs somebody has left out, to find which of them does something (`LEONIDA_NATIVE_RENDER_LEAVE_OUT=<hash>[,...]`, `docs/PC_RENDER.md`, "Looking at it"):
//! the classic renderer's `LEONIDA_LEAVE_OUT`, with a value of the same form.
//!
//! No pipeline with one of them is made, and what the engine draws or dispatches with it is not recorded. What it writes stays as it was.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The programs, and how many draws and dispatches went without each.
#[derive(Default)]
pub(super) struct LeaveOut(Vec<(u64, AtomicU64)>);

/// The hashes in `said`, sixteen digits each (`0x` before them or not), and what is none.
fn read(said: &str) -> (Vec<u64>, Vec<&str>) {
    let (mut hashes, mut others) = (Vec::new(), Vec::new());
    for word in said.split(',').map(str::trim).filter(|word| !word.is_empty()) {
        let digits = word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")).unwrap_or(word);
        // (A sign before the digits would be read, too.)
        match u64::from_str_radix(digits, 16).ok().filter(|_| digits.len() == 16 && !digits.starts_with('+')) {
            Some(hash) if !hashes.contains(&hash) => hashes.push(hash),
            Some(_) => {}
            None => others.push(word),
        }
    }
    (hashes, others)
}

/// What this run leaves out.
pub(super) fn asked() -> &'static LeaveOut {
    static ASKED: OnceLock<LeaveOut> = OnceLock::new();
    ASKED.get_or_init(|| {
        let said = std::env::var("LEONIDA_NATIVE_RENDER_LEAVE_OUT").unwrap_or_default();
        let (hashes, others) = read(&said);
        if !others.is_empty() {
            tracing::warn!("PC renderer: LEONIDA_NATIVE_RENDER_LEAVE_OUT: these are no hashes of programs: {}", others.join(", "));
        }
        if !hashes.is_empty() {
            let names: Vec<String> = hashes.iter().map(|hash| format!("{hash:016x}")).collect();
            tracing::info!("PC renderer: nothing is drawn or dispatched with these programs (LEONIDA_NATIVE_RENDER_LEAVE_OUT): {}", names.join(", "));
        }
        LeaveOut::of(hashes)
    })
}

impl LeaveOut {
    pub(super) fn of(hashes: Vec<u64>) -> LeaveOut {
        LeaveOut(hashes.into_iter().map(|hash| (hash, AtomicU64::new(0))).collect())
    }

    /// Whether one of `programs` is left out.
    pub(super) fn has(&self, programs: &[Option<u64>]) -> bool {
        self.0.iter().any(|(hash, _)| programs.contains(&Some(*hash)))
    }

    /// A draw or dispatch with `programs` was not recorded.
    pub(super) fn count(&self, programs: &[Option<u64>]) {
        for (_, times) in self.0.iter().filter(|(hash, _)| programs.contains(&Some(*hash))) {
            times.fetch_add(1, Relaxed);
        }
    }

    /// For the log's regular line. Nothing if nothing is left out.
    pub(super) fn line(&self) -> String {
        let each: Vec<String> = self.0.iter().map(|(hash, times)| format!("{hash:016x} {} times", times.load(Relaxed))).collect();
        if each.is_empty() { String::new() } else { format!("; not drawn or dispatched as asked: {}", each.join(", ")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_named_are_left_out_and_counted() {
        let (hashes, others) = read(" 0x0123456789abcdef, FEDCBA9876543210,,fedcba9876543210, 12, +123456789abcdef, glass");
        assert_eq!(hashes, [0x0123_4567_89ab_cdef, 0xfedc_ba98_7654_3210]);
        assert_eq!(others, ["12", "+123456789abcdef", "glass"]);
        let list = LeaveOut::of(hashes);
        let (drawn, other) = ([None, Some(1), None, Some(0xfedc_ba98_7654_3210)], [Some(1), None, None, None]);
        assert!(list.has(&drawn) && !list.has(&other) && !list.has(&[None; 4]));
        list.count(&drawn);
        list.count(&drawn);
        assert_eq!(list.line(), "; not drawn or dispatched as asked: 0123456789abcdef 0 times, fedcba9876543210 2 times");
    }

    #[test]
    fn nothing_changes_without_it() {
        let none = LeaveOut::of(read("").0);
        assert!(!none.has(&[Some(1), None, None, None]) && none.line().is_empty());
    }
}

//! Diagnostics, off unless `LEONIDA_TITLE_SLOTS_PAST_END=1`: what the stages read of the
//! title's view slots at or past the end of the host's (`descriptor::host::title_end`,
//! `leonida_shader::emit::view_title_limit`). A host that caps its view heap (NVIDIA at
//! 1,000,000 views) keeps fewer title slots than the title declares; an index a program
//! computes into the heap (root type `ResourceHeap`) at or past that end reads the null
//! slot there.
//!
//! A table's entries are read through the stage's lists, whose words a bind makes from
//! the title's records (`crate::draw`), not through the host's copy of the title slot:
//! counted here are the entries a stage reads whose title slot lies past the end, and
//! of them those whose word is the null slot; and the read entries whose word is the
//! null slot wherever they lie. An index a program computes is known on the card only:
//! counted are the binds of programs that may compute one (a used resource of root type
//! `ResourceHeap`), not the indices.
//!
//! Binds are counted in one presented frame of [`SAMPLE`]. One line a minute names the
//! programs with the most entries past the end, then the most null entries read.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// One presented frame in this many is counted.
const SAMPLE: u64 = 16;

/// How often the counts are said.
const EVERY: Duration = Duration::from_secs(60);

/// The programs a line names, at most.
const NAMED: usize = 12;

/// Whether `LEONIDA_TITLE_SLOTS_PAST_END` asks for the counts.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switch(std::env::var("LEONIDA_TITLE_SLOTS_PAST_END").ok().as_deref()))
}

fn switch(text: Option<&str>) -> bool {
    matches!(text.map(str::trim), Some("1" | "on" | "true" | "yes"))
}

/// Whether a bind now is counted: asked for, in a sampled frame.
pub(crate) fn sampled() -> bool {
    enabled() && crate::queue::presented().is_multiple_of(SAMPLE)
}

/// The counts of one program.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    /// Binds of its stage counted.
    pub binds: u64,
    /// Entries it reads whose title slot lies at or past the end.
    pub past: u64,
    /// The largest such title slot.
    pub largest: u32,
    /// Of `past`, those whose word is the null slot.
    pub past_null: u64,
    /// Entries it reads whose word is the null slot, wherever they lie.
    pub null: u64,
    /// Entries it reads.
    pub read: u64,
    /// Binds of a program that may compute an index into the heap.
    pub heap_binds: u64,
}

impl Counts {
    fn add(&mut self, other: &Counts) {
        self.binds += other.binds;
        self.past += other.past;
        self.largest = self.largest.max(other.largest);
        self.past_null += other.past_null;
        self.null += other.null;
        self.read += other.read;
        self.heap_binds += other.heap_binds;
    }
}

/// The counts of a table's list: the entries `0..reach` a stage reads (`reads`), the
/// first at title slot `first`, `words` the list's words (an entry past them reads
/// `null`), the title's slots ending at `end`.
pub(crate) fn table_counts(
    first: u32,
    reach: u32,
    words: &[u32],
    null: u32,
    end: u32,
    reads: impl Fn(u32) -> bool,
) -> Counts {
    let mut c = Counts::default();
    for k in (0..reach).filter(|&k| reads(k)) {
        let word = words.get(k as usize).copied().unwrap_or(null);
        let slot = first.saturating_add(k);
        c.read += 1;
        let is_null = word == null;
        c.null += u64::from(is_null);
        if end != 0 && slot >= end {
            c.past += 1;
            c.past_null += u64::from(is_null);
            c.largest = c.largest.max(slot);
        }
    }
    c
}

#[derive(Default)]
struct State {
    programs: HashMap<String, Counts>,
    since: Option<Instant>,
}

static STATE: std::sync::LazyLock<Mutex<State>> = std::sync::LazyLock::new(Mutex::default);

/// Adds `counts` to program `hash`'s, and says them all when a minute has gone by.
pub(crate) fn note(hash: &str, counts: &Counts) {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    match state.programs.get_mut(hash) {
        Some(c) => c.add(counts),
        None => {
            state.programs.insert(hash.to_owned(), *counts);
        }
    }
    let now = Instant::now();
    let since = *state.since.get_or_insert(now);
    if now.duration_since(since) < EVERY {
        return;
    }
    state.since = Some(now);
    let programs = std::mem::take(&mut state.programs);
    drop(state);
    let end = leonida_shader::emit::view_title_limit();
    tracing::info!("{}", line(&programs, end));
}

/// The line said for `programs`: the totals, then the programs with the most entries
/// past `end`, then those with the most null entries read, then those that may compute
/// heap indices.
fn line(programs: &HashMap<String, Counts>, end: u32) -> String {
    use std::fmt::Write as _;
    let mut total = Counts::default();
    for c in programs.values() {
        total.add(c);
    }
    let mut text = format!(
        "title slots past the end ({end}), sampled binds of the last minute: {} programs, {} binds, {} entries read, \
         {} past the end (largest {}), {} of them null, {} null entries read; {} binds of programs that may compute \
         heap indices (clamped on the card, not seen here)",
        programs.len(),
        total.binds,
        total.read,
        total.past,
        total.largest,
        total.past_null,
        total.null,
        total.heap_binds,
    );
    let mut sorted: Vec<(&String, &Counts)> = programs.iter().collect();
    let mut part = |title: &str, key: fn(&Counts) -> u64, text: &mut String| {
        sorted.sort_by(|a, b| key(b.1).cmp(&key(a.1)).then_with(|| a.0.cmp(b.0)));
        let named: Vec<_> = sorted.iter().filter(|(_, c)| key(c) > 0).take(NAMED).collect();
        if named.is_empty() {
            return;
        }
        let _ = write!(text, "; {title}:");
        for (hash, c) in named {
            let _ = write!(
                text,
                " {hash} past {} largest {} null {}/{} heap {} of {} binds,",
                c.past, c.largest, c.null, c.read, c.heap_binds, c.binds
            );
        }
        text.pop();
    };
    part("most past the end", |c| c.past, &mut text);
    part("most null entries read", |c| c.null, &mut text);
    part("may compute heap indices", |c| c.heap_binds, &mut text);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_off_unless_asked() {
        assert!(!switch(None));
        assert!(!switch(Some("0")));
        assert!(!switch(Some("")));
        assert!(switch(Some("1")));
        assert!(switch(Some(" on ")));
    }

    /// Entries read past the end are counted with the largest slot; null words are
    /// counted wherever they lie; entries past the list's words read the null slot.
    #[test]
    fn a_tables_entries_are_counted_against_the_end() {
        let null = 999;
        let words = [5, null, 7, null];
        // Table at title slot 98, the end at 100: entries 2.. lie past it.
        let c = table_counts(98, 6, &words, null, 100, |k| k != 2);
        assert_eq!(c.read, 5);
        // Entries 1, 3, 4 and 5 read null (4 and 5 past the words).
        assert_eq!(c.null, 4);
        // Entries 3, 4 and 5 lie past the end (entry 2 is not read), all null.
        assert_eq!((c.past, c.past_null, c.largest), (3, 3, 103));
        // No end: nothing past it.
        let c = table_counts(98, 6, &words, null, 0, |_| true);
        assert_eq!((c.past, c.read), (0, 6));
    }

    #[test]
    fn the_line_names_the_programs_with_the_most() {
        let mut programs = HashMap::new();
        programs.insert(
            "abd7a22106898c66".to_owned(),
            Counts { binds: 4, past: 8, largest: 700_000, past_null: 8, null: 9, read: 40, heap_binds: 0 },
        );
        programs.insert("00000000000000aa".to_owned(), Counts { binds: 2, heap_binds: 2, read: 3, ..Default::default() });
        let text = line(&programs, 606_782);
        assert!(text.contains("2 programs, 6 binds, 43 entries read, 8 past the end (largest 700000), 8 of them null"), "{text}");
        assert!(text.contains("most past the end: abd7a22106898c66 past 8 largest 700000 null 9/40 heap 0 of 4 binds;"), "{text}");
        assert!(text.contains("may compute heap indices: 00000000000000aa past 0"), "{text}");
        assert!(!text.ends_with(','), "{text}");
    }
}

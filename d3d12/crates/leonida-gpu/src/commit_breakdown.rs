//! Where the process's commit goes (`LEONIDA_COMMIT_BREAKDOWN=1`, off by default).
//!
//! Windows' "Commit left" (`ullAvailPageFile`) shrinks during play and nothing said which owner grows. With the
//! switch on, a line is written every 10 s that splits the process's private commit (`PagefileUsage`) by owner,
//! each read from an atomic counter its owner already keeps (or one added where it allocates), then says what
//! no owner claims. Nothing runs when the switch is off: the thread is not started and no counter is read.
//!
//! The owners are of three classes ([`Class`]):
//! - `Commit`: memory of the PC the owner holds; these are summed and compared with the process's commit;
//! - `Card`: memory on the card (textures, card sides of buffers). It is not in the first sum: whether the
//!   driver charges it to the process's commit is the question the line helps to answer, so the line also
//!   gives the unclaimed rest as if it were;
//! - `Detail`: a part of a post above (or a count), shown, never summed.
//!
//! The crates that sit above this one (`leonida-hle` owns the title's memory) add their owners with
//! [`register`]. The line is read on a thread of its own: no lock is held across a reading and no list is
//! walked.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How an owner's bytes are counted ([module comment](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Memory of the PC; summed.
    Commit,
    /// Memory on the card; summed only into the second rest.
    Card,
    /// A part of another owner or a count; shown only.
    Detail,
}

/// One owner and its bytes (or its count, for a `Detail` named so).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Post {
    pub name: &'static str,
    pub bytes: u64,
    pub class: Class,
}

/// What the owners add up to against the process's commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The `Commit` posts together.
    pub claimed: u64,
    /// The `Card` posts together.
    pub card: u64,
    /// The process's commit less `claimed` (negative: the owners count more than the process holds, a post
    /// overlaps another or is not committed).
    pub rest: i64,
    /// The same, with the `Card` posts counted as commit.
    pub rest_with_card: i64,
}

/// Adds the posts up against `private`, the process's commit in bytes.
#[must_use]
pub fn summarize(posts: &[Post], private: u64) -> Summary {
    let sum = |class: Class| {
        posts
            .iter()
            .filter(|p| p.class == class)
            .fold(0u64, |a, p| a.saturating_add(p.bytes))
    };
    let (claimed, card) = (sum(Class::Commit), sum(Class::Card));
    let signed = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    Summary {
        claimed,
        card,
        rest: signed(private).saturating_sub(signed(claimed)),
        rest_with_card: signed(private).saturating_sub(signed(claimed.saturating_add(card))),
    }
}

/// The line: every post in MB (`name=mb`, details in brackets, counts as they are), then the sums.
/// `commit_left` is the system's `ullAvailPageFile`, in bytes.
#[must_use]
pub fn format_line(posts: &[Post], private: u64, commit_left: u64) -> String {
    const MB: u64 = 1 << 20;
    let s = summarize(posts, private);
    let mut text = String::new();
    for class in [Class::Commit, Class::Card, Class::Detail] {
        for p in posts.iter().filter(|p| p.class == class) {
            let value = if p.name.ends_with("_count") {
                p.bytes
            } else {
                p.bytes / MB
            };
            let sep = if text.is_empty() { "" } else { " " };
            match class {
                Class::Commit => text.push_str(&format!("{sep}{}={value}", p.name)),
                Class::Card => text.push_str(&format!("{sep}card:{}={value}", p.name)),
                Class::Detail => text.push_str(&format!("{sep}[{}={value}]", p.name)),
            }
        }
    }
    format!(
        "commit breakdown (MB): process commit {} = claimed {} + unclaimed {}; card side {} (unclaimed with it {}); \
         system commit left {}; {text}",
        private / MB,
        s.claimed / MB,
        s.rest / MB as i64,
        s.card / MB,
        s.rest_with_card / MB as i64,
        commit_left / MB,
    )
}

/// `LEONIDA_COMMIT_BREAKDOWN=1`: the line every 10 s. Off unless set and not `0`; read once.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("LEONIDA_COMMIT_BREAKDOWN"))
}

type Reader = (&'static str, Class, fn() -> u64);

static READERS: Mutex<Vec<Reader>> = Mutex::new(Vec::new());

/// Adds an owner outside this crate: `read` is called every 10 s on the line's thread, so it must take no long
/// lock. Does nothing with the switch off.
pub fn register(name: &'static str, class: Class, read: fn() -> u64) {
    if enabled() {
        READERS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((name, class, read));
    }
}

/// Starts the line's thread, once; does nothing with the switch off.
pub(crate) fn start() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !enabled() || STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let made = std::thread::Builder::new()
        .name("leonida-commit-breakdown".into())
        .spawn(|| {
            loop {
                std::thread::sleep(Duration::from_secs(10));
                say();
            }
        });
    match made {
        Ok(_) => tracing::info!(
            "LEONIDA_COMMIT_BREAKDOWN: a line of the process's commit by owner every 10 s"
        ),
        Err(e) => tracing::warn!(error = %e, "LEONIDA_COMMIT_BREAKDOWN: no thread for the line"),
    }
}

fn say() {
    let mut posts = own_posts();
    let readers: Vec<Reader> = READERS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    posts.extend(readers.into_iter().map(|(name, class, read)| Post {
        name,
        bytes: read(),
        class,
    }));
    let (private, left) = process_and_system();
    tracing::info!("{}", format_line(&posts, private, left));
}

/// The process's commit (`PagefileUsage`) and the system's commit left (`ullAvailPageFile`), in bytes.
#[cfg(windows)]
fn process_and_system() -> (u64, u64) {
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: our own process and a sized structure.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: a sized structure.
    let left = if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        m.ullAvailPageFile
    } else {
        0
    };
    (c.PagefileUsage as u64, left)
}

#[cfg(not(windows))]
fn process_and_system() -> (u64, u64) {
    (0, 0)
}

/// The post of the view slots the host let go of: a count, so its name ends in `_count` (`format_line` does not
/// divide such a post by a mebibyte).
const VIEW_SLOTS_RETURNED: &str = "view_slots_returned_count";

/// The owners in this crate, each from a counter it keeps.
#[cfg(windows)]
fn own_posts() -> Vec<Post> {
    use Class::{Card, Commit, Detail};
    use std::sync::atomic::Ordering::Relaxed;
    let post = |name, bytes, class| Post { name, bytes, class };
    let [texture_blocks, staging_blocks] = crate::pool::block_bytes();
    let kept = crate::pipeline::kept();
    let alive = &crate::host::ALIVE;
    let shared = crate::host::host()
        .and_then(|h| h.video_memory())
        .map_or(0, |m| m[3]);
    let finals = crate::finals::stats();
    let mut posts = vec![
        // The title's buffers as host copies (kept snapshots are part of them).
        post(
            "buffer_host_copies",
            crate::shadow::host_copy_bytes(),
            Commit,
        ),
        // The slots and tickets of the fetch inside flights (`LEONIDA_CARD_FETCH=1`; 0 with it off).
        post(
            "card_fetch_slots",
            crate::host::card_fetch_reserve(),
            Commit,
        ),
        // Upload blocks the texture staging pieces are cut from.
        post("upload_pool", staging_blocks, Commit),
        // The lists' scratch chunks and their other upload buffers.
        post(
            "list_scratch",
            alive[2].load(Relaxed) + alive[7].load(Relaxed),
            Commit,
        ),
        // Translated shaders and containers the pipeline table keeps for the run.
        post("shader_tables", kept[1] + kept[3], Commit),
        // Textures on the card (the host copies of the title's textures) and the card sides of buffers.
        post(
            "texture_copies",
            crate::resource::HOST_TEXTURES[1].load(Relaxed),
            Card,
        ),
        post("buffer_card_sides", crate::shadow::live_span_bytes(), Card),
        post("texture_blocks", texture_blocks, Detail),
        post(
            "texture_filled",
            crate::resource::KINDS[1].load(Relaxed),
            Detail,
        ),
        post(
            "texture_staging_live",
            crate::texture::live_staging_bytes(),
            Detail,
        ),
        post(
            "snapshots_kept",
            crate::shadow::kept_snapshot_bytes(),
            Detail,
        ),
        post("pipeline_library_file", kept[4], Detail),
        post(
            "pipelines_kept_count",
            crate::pipeline::kept_graphics_count(),
            Detail,
        ),
        post("lists_count", alive[0].load(Relaxed), Detail),
        // View slots the title freed whose host slot let go of what it showed (`LEONIDA_VIEW_SLOT_RETURN`; a count).
        post(VIEW_SLOTS_RETURNED, crate::view_slot_return::released(), Detail),
        // What the system gives the card from the PC's memory.
        post("pc_memory_shared_with_card", shared, Detail),
    ];
    // `LEONIDA_STREAMED_FINALS` (`crate::finals`), only once a range was made: the memory the switch adds (its
    // tables of ranges and of what each copy holds, an estimate) and what it gives back (host copies of windows
    // let go early because they lay in final ranges, since the start), with the work it saves.
    if finals.ranges != 0 || finals.taken != 0 || finals.let_go != 0 {
        posts.extend([
            post("streamed_final_tables", finals.own_bytes, Commit),
            post("streamed_final_let_go_early", finals.let_go, Detail),
            post("streamed_final_ranges", finals.range_bytes, Detail),
            post("streamed_final_held_by_copies", finals.held, Detail),
            post("streamed_final_taken_once", finals.taken, Detail),
            // (Not the bytes of refresh asks passed over: a sum over every refresh, the same held bytes again at each,
            // is work saved and not memory; posted here it read as millions of MB. `crate::finals::line` says it.)
        ]);
        if let Some(line) = crate::finals::line() {
            tracing::info!("{line}");
        }
    }
    posts
}

#[cfg(not(windows))]
fn own_posts() -> Vec<Post> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn post(name: &'static str, mb: u64, class: Class) -> Post {
        Post {
            name,
            bytes: mb * MB,
            class,
        }
    }

    #[test]
    fn rests_are_the_process_less_what_is_claimed() {
        let posts = [
            post("a", 100, Class::Commit),
            post("b", 50, Class::Commit),
            post("c", 30, Class::Card),
            post("d", 999, Class::Detail),
        ];
        let s = summarize(&posts, 400 * MB);
        assert_eq!(s.claimed, 150 * MB);
        assert_eq!(s.card, 30 * MB);
        assert_eq!(s.rest, 250 * MB as i64);
        assert_eq!(s.rest_with_card, 220 * MB as i64);
    }

    #[test]
    fn owners_that_count_more_than_the_process_give_a_negative_rest() {
        let s = summarize(&[post("a", 500, Class::Commit)], 400 * MB);
        assert_eq!(s.rest, -(100 * MB as i64));
    }

    #[test]
    fn no_posts_leave_all_of_it_unclaimed() {
        let s = summarize(&[], 7 * MB);
        assert_eq!(
            (s.claimed, s.card, s.rest, s.rest_with_card),
            (0, 0, 7 * MB as i64, 7 * MB as i64)
        );
    }

    #[test]
    fn the_line_names_every_post_and_the_system_figure() {
        let posts = [
            post("title_commit", 300, Class::Commit),
            post("texture_copies", 64, Class::Card),
            Post {
                name: "lists_count",
                bytes: 631,
                class: Class::Detail,
            },
            post("snapshots_kept", 5, Class::Detail),
        ];
        let line = format_line(&posts, 400 * MB, 12 * MB);
        for part in [
            "process commit 400 = claimed 300 + unclaimed 100",
            "card side 64 (unclaimed with it 36)",
            "system commit left 12",
            "title_commit=300",
            "card:texture_copies=64",
            "[lists_count=631]",
            "[snapshots_kept=5]",
        ] {
            assert!(line.contains(part), "{part} not in {line}");
        }
    }

    #[test]
    fn the_count_of_returned_view_slots_is_not_divided_into_megabytes() {
        let posts = [Post { name: VIEW_SLOTS_RETURNED, bytes: 1234, class: Class::Detail }];
        let line = format_line(&posts, 10 * MB, MB);
        assert!(line.contains("[view_slots_returned_count=1234]"), "{line}");
    }

    #[test]
    fn an_owner_added_from_above_is_read_when_the_line_is_made() {
        // `register` is a no-op with the switch off, so the registry is filled directly.
        READERS
            .lock()
            .unwrap()
            .push(("from_above", Class::Commit, || 3 * MB));
        let readers: Vec<Reader> = READERS.lock().unwrap().clone();
        let posts: Vec<Post> = readers
            .into_iter()
            .map(|(name, class, read)| Post {
                name,
                bytes: read(),
                class,
            })
            .collect();
        assert_eq!(summarize(&posts, 10 * MB).claimed, 3 * MB);
        READERS.lock().unwrap().clear();
    }
}

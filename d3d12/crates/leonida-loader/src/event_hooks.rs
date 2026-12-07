//! What `LEONIDA_EVENT_MEMORY` placed, said once at the start in one line at the info level.
//!
//! Four groups of detours are placed for the switch: the graphics heap's announcements (`crate::heap_events`),
//! the buffer objects' creations, locks and releases (`crate::wcheap_events`), the root view setters
//! (`crate::rootsize_events`) and the title's CPU views of the textures the card writes (`crate::event_copyback`, all
//! or none). Each tells here how many it placed and which it could not; the runtime's xmem module, once the GPU
//! layer's entries are given to all four, asks for the line with whether the fed heap is taken over.
//! Only descriptive names and counts: nothing of the title's addresses.

use std::sync::Mutex;

/// The four groups, in the order of the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Heap = 0,
    BufferObjects = 1,
    RootSizes = 2,
    CopyBack = 3,
}

/// The groups' names and how many detours each places.
/// The buffer objects: their seven functions (`wcheap_events::TABLE`) and the four creations of taken rings
/// (`wcheap_events::TAKEN_RINGS`), which `wcheap_events::place` counts in the same group.
const GROUPS: [(&str, usize); 4] = [("heap", 17), ("buffer objects", 7 + 4), ("root sizes", 2), ("copies back", 8)];

/// Per group: detours placed and the names of those that were not (`None`: the group's placement did not run, as
/// for a build that is not the expected one).
type Placed = Option<(usize, Vec<&'static str>)>;

static PLACED: Mutex<[Placed; 4]> = Mutex::new([None, None, None, None]);

/// A group's placement ran: `placed` detours are in, `missing` are the names of those that are not.
pub(crate) fn record(group: Group, placed: usize, missing: Vec<&'static str>) {
    PLACED.lock().unwrap_or_else(|e| e.into_inner())[group as usize] = Some((placed, missing));
}

/// What a group's placement told (tests of the groups' placements).
#[cfg(test)]
pub(crate) fn recorded(group: Group) -> Placed {
    PLACED.lock().unwrap_or_else(|e| e.into_inner())[group as usize].clone()
}

/// The line, from what the groups told, and whether the fed heap is taken over. `why_not` says why when every
/// detour is in and it is not.
fn line(placed: &[Placed; 4], taken: bool, why_not: &str) -> String {
    let total: usize = GROUPS.iter().map(|g| g.1).sum();
    let mut in_all = 0;
    let mut missing: Vec<String> = Vec::new();
    for (group, (name, n)) in placed.iter().zip(GROUPS) {
        match group {
            Some((p, names)) => {
                in_all += p;
                missing.extend(names.iter().map(|m| (*m).to_string()));
                // A group that stopped early has more missing than named: the ones after the first are not tried.
                let unnamed = n.saturating_sub(*p).saturating_sub(names.len());
                if unnamed > 0 {
                    missing.push(format!("{unnamed} more of the {name} hooks, not tried after it"));
                }
            }
            None => missing.push(format!("every {name} hook (the group was not placed: another build of the title?)")),
        }
    }
    let mut out = format!("event memory: {in_all}/{total} hooks placed");
    if !missing.is_empty() {
        out.push_str(&format!(", missing: {}", missing.join(", ")));
    } else if taken {
        out.push_str(" (heap, buffer objects, root sizes, copies back)");
    }
    out.push_str(if taken { ", heap taken over" } else { ", heap NOT taken over" });
    if !taken && missing.is_empty() {
        out.push_str(&format!(" ({why_not})"));
    }
    out
}

/// Says the line once (info), when `LEONIDA_EVENT_MEMORY` asks. `taken` is whether the GPU layer's fed heap takes
/// the title's graphics heap over; `why_not` says why not when all the detours are in.
pub fn say(taken: bool, why_not: &str) {
    static SAID: std::sync::Once = std::sync::Once::new();
    if !crate::heap_events::asked() {
        return;
    }
    SAID.call_once(|| {
        let placed = PLACED.lock().unwrap_or_else(|e| e.into_inner());
        tracing::info!("{}", line(&placed, taken, why_not));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> [Placed; 4] {
        [Some((17, vec![])), Some((11, vec![])), Some((2, vec![])), Some((8, vec![]))]
    }

    #[test]
    fn all_in_and_taken_is_one_plain_line() {
        assert_eq!(
            line(&all(), true, ""),
            "event memory: 38/38 hooks placed (heap, buffer objects, root sizes, copies back), heap taken over"
        );
    }

    #[test]
    fn a_missing_hook_is_named_and_the_heap_is_not_taken() {
        let mut p = all();
        p[2] = Some((1, vec!["the compute root view setter"]));
        assert_eq!(
            line(&p, false, ""),
            "event memory: 37/38 hooks placed, missing: the compute root view setter, heap NOT taken over"
        );
    }

    #[test]
    fn a_group_that_stopped_early_counts_the_hooks_after_it() {
        let mut p = all();
        p[0] = Some((3, vec!["the frame heaps' flip"]));
        let l = line(&p, false, "");
        assert!(l.starts_with("event memory: 24/38 hooks placed, missing: the frame heaps' flip, 13 more of the heap hooks"), "{l}");
    }

    #[test]
    fn a_group_not_placed_is_named() {
        let mut p = all();
        p[1] = None;
        let l = line(&p, false, "");
        assert!(l.contains("27/38 hooks placed, missing: every buffer objects hook"), "{l}");
    }

    /// The copies back are placed all or none: a differing entry places none, and the line names it and counts the
    /// group's other seven as not tried.
    #[test]
    fn the_copies_back_placed_none_name_the_entry_that_differs() {
        let mut p = all();
        p[Group::CopyBack as usize] = Some((0, vec!["the item's copy into its destination"]));
        let l = line(&p, true, "");
        assert_eq!(
            l,
            "event memory: 30/38 hooks placed, missing: the item's copy into its destination, 7 more of the copies \
             back hooks, not tried after it, heap taken over"
        );
    }

    #[test]
    fn all_in_but_not_taken_says_why() {
        assert_eq!(
            line(&all(), false, "LEONIDA_HEAP_TWIN keeps it"),
            "event memory: 38/38 hooks placed, heap NOT taken over (LEONIDA_HEAP_TWIN keeps it)"
        );
    }
}

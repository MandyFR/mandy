// The host's cars, people and aircraft on the way they truly took: the session's side of `leonida-mp`'s `path.rs`, included
// into `coop.rs`. Written for Leonida.
//
// Each word of the host's is heard here as it comes, with the time its places were read. Until now the last one alone was
// kept of those that came between two pictures of this game, all with the time of the last packet; and what was shown was
// that one carried on. `LEONIDA_ONLINE_PATH=0`: so again.

use menyoo_mp_proto::path::{Place, Seen, TruePath};

/// What is not heard of for this long is forgotten: what stands far off is said every twenty seconds.
const PATH_FORGOTTEN_MS: u32 = 45_000;
const PATHS_MOST: usize = 2_048;

struct StreetPath {
    path: TruePath,
    model: u64,
    /// Where the title had its body, by the time of its way that was to be shown; and up to which of its places that was held
    /// against them.
    drawn: DrawnWay,
    judged_ms: u32,
    heard_ms: u32,
    /// Somebody is about to touch it: it is shown where it is now.
    now: bool,
    looked_ms: u32,
}

type StreetPaths = std::collections::BTreeMap<(bool, u32), StreetPath>;
static STREET_PATHS: Mutex<StreetPaths> = Mutex::new(StreetPaths::new());

fn street_paths() -> std::sync::MutexGuard<'static, StreetPaths> {
    STREET_PATHS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn leonida_true_paths() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let off = std::env::var("LEONIDA_ONLINE_PATH").is_ok_and(|v| v.trim() == "0");
        if off {
            tracing::info!("online: the host's streets are carried on from the last word of them (LEONIDA_ONLINE_PATH=0)");
        }
        !off
    })
}

/// The host's things were at these places at `at_ms` of this PC's session clock.
fn hear_street_places(all: &[WorldSyncEntity], at_ms: u32) {
    if !leonida_true_paths() {
        return;
    }
    let now_ms = coop_now_ms() as u32;
    let mut paths = street_paths();
    if paths.len() + all.len() > PATHS_MOST {
        paths.retain(|_, p| now_ms.wrapping_sub(p.heard_ms) < PATH_FORGOTTEN_MS);
    }
    for one in all {
        let key = (one.is_veh, one.net_id);
        if paths.len() >= PATHS_MOST && !paths.contains_key(&key) {
            continue;
        }
        let new = || StreetPath {
            path: TruePath::new(),
            model: one.model_hash,
            drawn: DrawnWay::default(),
            judged_ms: at_ms,
            heard_ms: now_ms,
            now: false,
            looked_ms: now_ms,
        };
        let street = paths.entry(key).or_insert_with(new);
        // (The number of one that is gone, given to another; or the same after a long while.)
        if street.model != one.model_hash || now_ms.wrapping_sub(street.heard_ms) > PATH_FORGOTTEN_MS {
            *street = new();
        }
        street.heard_ms = now_ms;
        street.path.hear(Place { stamp_ms: at_ms, pos: one.pos, vel: one.vel, yaw_deg: one.heading_deg }, now_ms);
    }
}

/// Where the host's vehicle or person `net_id` is to be drawn now. `touched`, of where it is, how it goes, and whether it was
/// so until now: somebody is about to touch it.
pub(crate) fn leonida_street_seen(
    is_veh: bool,
    net_id: u32,
    touched: impl FnOnce([f32; 3], [f32; 3], bool) -> bool,
) -> Option<Seen> {
    let now_ms = coop_now_ms() as u32;
    let mut paths = street_paths();
    let street = paths.get_mut(&(is_veh, net_id))?;
    let last = street.path.newest()?;
    street.now = touched(last.pos, last.vel, street.now);
    street.looked_ms = now_ms;
    street.path.look(now_ms, street.now)
}

/// The moment the places are of that this update reads, by the session's clock (`leonida_moment.rs`): what an update finds is
/// what the picture before made. Now, where that is not known.
pub(crate) fn leonida_read_at_ms() -> u32 {
    let now_ms = coop_now_ms() as u32;
    let said = COOP_RUNTIME.try_lock().ok().and_then(|rt| rt.moments.said).filter(|_| says_its_moment());
    said.filter(|said| (0..250).contains(&(now_ms.wrapping_sub(*said) as i32))).unwrap_or(now_ms)
}

/// The title has the body of the host's vehicle `net_id` at `at`: how far that is from its true way, where it should have been
/// by then, for the log (`meter.rs`). `read_ms`: [`leonida_read_at_ms`]. Held against where it should be at the update itself, a
/// picture later, every car that goes was half a metre off at 24 pictures a second, and jolted whenever one took longer.
pub(crate) fn leonida_street_body_is(net_id: u32, at: [f32; 3], read_ms: u32, which: crate::meter::StreetCar) {
    let mut paths = street_paths();
    let Some(street) = paths.get_mut(&(true, net_id)) else { return };
    let shown_ms = read_ms.wrapping_sub(street.path.late_ms() as u32);
    street.drawn.is_at(shown_ms, at, true);
    let judged = street.judged_ms;
    for (at_ms, place) in street.path.places().filter(|p| (p.0.wrapping_sub(judged) as i32) > 0 && (shown_ms.wrapping_sub(p.0) as i32) >= 0) {
        street.drawn.truly(at_ms, place.pos, place.vel, true);
        street.judged_ms = at_ms;
    }
    let (truths, jolts) = street.drawn.take();
    let late_ms = if street.now { 0.0 } else { street.path.late_ms() };
    drop(paths);
    if !truths.is_empty() || jolts > 0 {
        crate::meter::street(which, &truths, jolts, late_ms);
    }
}

/// How late the host's things are drawn, in ms: the middle one of those that go, and are not shown where they are now.
pub(crate) fn leonida_streets_drawn_late_ms() -> u32 {
    let now_ms = coop_now_ms() as u32;
    let goes = |p: &&StreetPath| !p.now && now_ms.wrapping_sub(p.looked_ms) < 500 && p.path.newest().is_some_and(|l| dist3(l.vel, [0.0; 3]) > 0.5);
    let mut late: Vec<f32> = street_paths().values().filter(goes).map(|p| p.path.late_ms()).collect();
    if late.is_empty() {
        return 0;
    }
    late.sort_by(f32::total_cmp);
    late[late.len() / 2] as u32
}

fn forget_street_paths() {
    street_paths().clear();
}

#[cfg(test)]
mod leonida_path_tests {
    use super::*;

    /// A car at 20 m/s whose body the title has 40 cm beside its way: the log says so, and not how late it is shown. (In a
    /// process of its own, with a clock set by hand: another test begins a session meanwhile, and the counts with it anew.)
    #[test]
    fn what_the_log_says_of_the_hosts_cars_is_how_far_they_are_from_their_way() {
        let run = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", "--ignored", "coop::leonida_path_tests::alone_how_far_a_car_is_from_its_way"])
            .output()
            .expect("run");
        let (said, why) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    #[test]
    #[ignore = "run by the test above, alone in its process"]
    fn alone_how_far_a_car_is_from_its_way() {
        let car = |at_ms: u32| WorldSyncEntity {
            net_id: 0x51A1_F00D,
            is_veh: true,
            model_hash: 0xCA2,
            pos: [100.0, 0.02 * (at_ms % 100_000) as f32, 20.0],
            heading_deg: 0.0,
            vel: [0.0, 20.0, 0.0],
            flags: 0,
        };
        let which = crate::meter::StreetCar { flies: true, near: true, in_the_physics: false };
        for i in 0..60 {
            crate::clock::by_hand::set(1_000 + 15 * i);
            let read_ms = (coop_now_ms() as u32).wrapping_sub(15);
            hear_street_places(&[car(read_ms)], read_ms);
            let is = leonida_street_seen(true, 0x51A1_F00D, |_, _, _| false).unwrap();
            // (Read an update later, as the title's are: it is of the moment it was put there.)
            crate::clock::by_hand::set(1_000 + 15 * i + 9);
            leonida_street_body_is(0x51A1_F00D, [is.pos[0] + 0.4, is.pos[1], is.pos[2]], leonida_read_at_ms() - 9, which);
        }
        let (mut off, beside, late) = crate::meter::street_for_tests(true);
        off.sort_by(f32::total_cmp);
        assert!(off.len() > 20 && beside.len() == off.len(), "{} words", off.len());
        assert!((off[off.len() / 2] - 0.4).abs() < 0.15, "{} m from its way", off[off.len() / 2]);
        assert!(beside.iter().all(|b| (b - 0.4).abs() < 0.05), "{beside:?}");
        assert!(late.iter().all(|l| (30.0..400.0).contains(l)), "{late:?}");
    }
}

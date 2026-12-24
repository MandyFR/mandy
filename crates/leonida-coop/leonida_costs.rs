// What a session's step costs the game, for the log: included into `hook.rs`. Written for Leonida.
//
// All the session does at an update is done on the title's thread, and a picture waits for it. A guest beside a host in a
// full street has hundreds of cars and people made, seated and moved there, and how long that takes was not known: every ten
// seconds the log says it, on average and at the worst, and which part of it is what. Two readings of the clock for each
// part; that the title makes characters itself, later in its update, is not in it.

/// The parts that are told apart; what is none of them is the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The host's cars and people that are not here yet are asked for and dressed.
    Makes,
    /// Who sits in its cars.
    Drivers,
    /// All that is here is brought to where it is by now.
    Moves,
}

const COSTS_SAID_MS: u64 = 10_000;
const PARTS: [&str; 4] = ["making the host's cars and people", "who sits in the cars", "moving them", "the rest"];

/// In milliseconds, of the updates since the last line. The last of each is the rest.
#[derive(Clone, Debug, Default, PartialEq)]
struct Costs {
    /// Of this update so far.
    now: [f32; 3],
    sum: [f64; 4],
    worst: [f32; 4],
    /// The update that took longest, all parts together.
    longest: f32,
    updates: u32,
    since_ms: u64,
}

static COSTS: Mutex<Costs> = Mutex::new(Costs { now: [0.0; 3], sum: [0.0; 4], worst: [0.0; 4], longest: 0.0, updates: 0, since_ms: 0 });

fn costs() -> std::sync::MutexGuard<'static, Costs> {
    COSTS.lock().unwrap_or_else(|e| e.into_inner())
}

impl Costs {
    /// An update is over that took `all_ms`. What there is to say, every ten seconds.
    fn update_over(&mut self, all_ms: f32, now_ms: u64) -> Option<String> {
        let now = std::mem::take(&mut self.now);
        let rest = (all_ms - now.iter().sum::<f32>()).max(0.0);
        for (i, ms) in now.into_iter().chain([rest]).enumerate() {
            self.sum[i] += f64::from(ms);
            self.worst[i] = self.worst[i].max(ms);
        }
        (self.longest, self.updates) = (self.longest.max(all_ms), self.updates + 1);
        if self.since_ms == 0 || now_ms.saturating_sub(self.since_ms) > 3 * COSTS_SAID_MS {
            // (The first since a while: what came before is of no session, or of another.)
            *self = Self { since_ms: now_ms.max(1), ..Self::default() };
            return None;
        }
        if now_ms.saturating_sub(self.since_ms) < COSTS_SAID_MS {
            return None;
        }
        let over = std::mem::replace(self, Self { since_ms: now_ms, ..Self::default() });
        let each = |i: usize| over.sum[i] / f64::from(over.updates);
        let parts: Vec<String> = (0..4).map(|i| format!("{} {:.2} ({:.1})", PARTS[i], each(i), over.worst[i])).collect();
        Some(format!(
            "online: the session's step takes {:.2} ms of an update, {:.1} ms at the worst, over the last {}: {} (on average, and at the worst)",
            (0..4).map(each).sum::<f64>(),
            over.longest,
            over.updates,
            parts.join(", "),
        ))
    }
}

/// One of those parts, from here to the end of the scope.
struct Costing(Part, Instant);

fn cost_of(part: Part) -> Costing {
    Costing(part, Instant::now())
}

impl Drop for Costing {
    fn drop(&mut self) {
        costs().now[self.0 as usize] += self.1.elapsed().as_secs_f32() * 1_000.0;
    }
}

/// The step that began then is over.
fn step_costs(began: Instant) {
    if !crate::coop::somebody_is_there() {
        return;
    }
    let all_ms = began.elapsed().as_secs_f32() * 1_000.0;
    let said = costs().update_over(all_ms, hook_monotonic_ms());
    if let Some(line) = said {
        tracing::info!(target: "leonida_coop::meter", "{line}");
    }
}

#[cfg(test)]
mod leonida_costs_tests {
    use super::*;

    #[test]
    fn each_part_is_told_and_what_is_left_is_the_rest() {
        let mut costs = Costs::default();
        assert_eq!(costs.update_over(50.0, 1_000), None, "the one that was loading is in no average");
        let mut said = None;
        for i in 1..=100u32 {
            costs.now = [0.5, 0.25, if i == 60 { 8.0 } else { 1.0 }];
            said = said.or(costs.update_over(if i == 60 { 9.5 } else { 2.5 }, 1_000 + 100 * u64::from(i)));
        }
        let said = said.expect("after ten seconds");
        for part in ["takes 2.57 ms", "9.5 ms at the worst", "the last 100", "people 0.50 (0.5)", "cars 0.25 (0.2)", "them 1.07 (8.0)", "rest 0.75 (0.8)"] {
            assert!(said.contains(part), "{part} in: {said}");
        }
        assert_eq!((costs.updates, costs.longest), (0, 0.0));
    }

    #[test]
    fn a_part_lasts_until_the_end_of_its_scope() {
        let _alone = crate::TEST_INPUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        costs().now = [0.0; 3];
        {
            let _part = cost_of(Part::Drivers);
            std::thread::sleep(Duration::from_millis(3));
        }
        let now = std::mem::take(&mut costs().now);
        assert!(now[1] >= 2.5 && now[0] == 0.0, "{now:?}");
    }
}

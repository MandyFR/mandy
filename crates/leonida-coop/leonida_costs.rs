// What a session's step costs the game, for the log: included into `hook.rs`. Written for Leonida.
//
// All the session does at an update is done on the title's thread, and a picture waits for it. A guest beside a host in a
// full street has hundreds of cars and people made, seated and moved there, and how long that takes was not known: every ten
// seconds the log says it, on average and at the worst, and which part of it is what. Each moment of the step belongs to one
// part, the innermost that was begun ([`cost_from`], [`cost_of`]): one reading of the clock where one ends and the next
// begins. That the title makes characters itself, later in its update, is not in it.
//
// A step that waits takes as long as one that works, and what is to be done about it is not the same. So the line also says
// how much of it this thread had the processor for, how long it asked the system which memory it may read or write, and how
// long it waited for the session. And a step that is long by itself gets a line of its own, for the average hides it.

/// The parts that are told apart; what is none of them is the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The host's cars and people that are not here yet are asked for and dressed.
    Makes,
    /// Who sits in its cars.
    Drivers,
    /// All that is here is brought to where it is by now.
    Moves,
    /// What this player does and looks like.
    Player,
    /// What the others sent is read, and this player is told of.
    Packets,
    /// The other players' characters and vehicles, and what they ask of this game.
    Others,
    /// Hits, rounds, fires and explosions, everybody's.
    Fights,
    /// A host reads its streets for the guests; a guest looks through what it was told of them.
    Streets,
    /// What a host's cars and people look like, wear and do.
    Looks,
    /// The doors, what the players made appear, what is lent and given back.
    Things,
    Rest,
}

const PARTS: [&str; 11] = [
    "making the host's cars and people",
    "who sits in the cars",
    "moving them",
    "this player",
    "the packets",
    "the other players",
    "hits, rounds and fires",
    "the streets",
    "what they look like",
    "doors and things",
    "the rest",
];
const COSTS_SAID_MS: u64 = 10_000;
/// A step longer than this gets a line, one in [`COSTS_SAID_MS`] at the most.
const LONG_STEP_MS: f32 = 20.0;

/// What this thread did in a step beside its work.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Beside {
    /// How often the system was asked what memory may be read, and what may be written, and how long it took to say.
    asked: trainer::Asked,
    /// For the session, while another thread had it.
    waited_ms: f32,
}

/// One step that is over.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Took {
    all_ms: f32,
    /// So much of it the thread had the processor.
    ran_ms: f32,
    beside: Beside,
}

/// In milliseconds, of the updates since the last line.
#[derive(Clone, Debug, PartialEq)]
struct Costs {
    /// The part this step is in and since when; none while no step is on.
    is_in: Option<(Part, Instant)>,
    /// Of this step so far.
    now: [f32; PARTS.len()],
    sum: [f64; PARTS.len()],
    worst: [f32; PARTS.len()],
    /// The step that took longest, all parts together.
    longest: f32,
    ran: f64,
    asked: trainer::Asked,
    asked_worst_ms: f32,
    away_worst_ms: f32,
    waited: f64,
    waited_worst: f32,
    updates: u32,
    since_ms: u64,
    /// When a long step was last said, and how many were not since.
    long_said_ms: u64,
    long_unsaid: u32,
}

impl Costs {
    const fn new() -> Self {
        Self {
            is_in: None,
            now: [0.0; PARTS.len()],
            sum: [0.0; PARTS.len()],
            worst: [0.0; PARTS.len()],
            longest: 0.0,
            ran: 0.0,
            asked: trainer::Asked::NOTHING,
            asked_worst_ms: 0.0,
            away_worst_ms: 0.0,
            waited: 0.0,
            waited_worst: 0.0,
            updates: 0,
            since_ms: 0,
            long_said_ms: 0,
            long_unsaid: 0,
        }
    }
}

static COSTS: Mutex<Costs> = Mutex::new(Costs::new());

fn costs() -> std::sync::MutexGuard<'static, Costs> {
    COSTS.lock().unwrap_or_else(|e| e.into_inner())
}

impl Costs {
    /// The step goes over to `part`. The one it was in, if a step is on.
    fn turns_to(&mut self, part: Part, at: Instant) -> Option<Part> {
        let (was, since) = self.is_in?;
        self.now[was as usize] += at.saturating_duration_since(since).as_secs_f32() * 1_000.0;
        self.is_in = Some((part, at));
        Some(was)
    }

    /// A step is over that took this. What there is to say: of this one, if it was long, and every ten seconds of them all.
    fn update_over(&mut self, took: Took, now_ms: u64) -> [Option<String>; 2] {
        let mut now = std::mem::take(&mut self.now);
        now[Part::Rest as usize] = 0.0;
        now[Part::Rest as usize] = (took.all_ms - now.iter().sum::<f32>()).max(0.0);
        if self.since_ms == 0 || now_ms.saturating_sub(self.since_ms) > 3 * COSTS_SAID_MS {
            // (The first since a while: what came before is of no session, or of another.)
            *self = Self { since_ms: now_ms.max(1), ..Self::new() };
            return [None, None];
        }
        let long = self.long_step(&took, &now, now_ms);
        for (i, ms) in now.into_iter().enumerate() {
            self.sum[i] += f64::from(ms);
            self.worst[i] = self.worst[i].max(ms);
        }
        (self.longest, self.updates) = (self.longest.max(took.all_ms), self.updates + 1);
        self.ran += f64::from(took.ran_ms);
        let asked = took.beside.asked;
        self.asked = self.asked.and(asked);
        self.asked_worst_ms = self.asked_worst_ms.max(asked.us / 1_000.0);
        self.away_worst_ms = self.away_worst_ms.max(asked.away_us / 1_000.0);
        self.waited += f64::from(took.beside.waited_ms);
        self.waited_worst = self.waited_worst.max(took.beside.waited_ms);
        if now_ms.saturating_sub(self.since_ms) < COSTS_SAID_MS {
            return [long, None];
        }
        let (long_said_ms, long_unsaid) = (self.long_said_ms, self.long_unsaid);
        let over = std::mem::replace(self, Self { since_ms: now_ms, long_said_ms, long_unsaid, ..Self::new() });
        [long, Some(over.line())]
    }

    fn line(&self) -> String {
        let each = |sum: f64| sum / f64::from(self.updates.max(1));
        // (A part that never took the twentieth of a millisecond is not named.)
        let parts: Vec<String> = (0..PARTS.len())
            .filter(|i| self.worst[*i] >= 0.05 || *i == Part::Rest as usize)
            .map(|i| format!("{} {:.2} ({:.1})", PARTS[i], each(self.sum[i]), self.worst[i]))
            .collect();
        format!(
            "online: the session's step takes {:.2} ms of an update, {:.1} ms at the worst, over the last {}: {} (on average, and at \
             the worst); {:.2} ms of it on the processor; the system was asked {:.1} times what memory may be read and {:.1} times \
             what may be written, {:.2} ms ({:.1}), {:.1} ms for the longest answer; {:.1} reads found \
             nothing, {:.1} of them by a fault, {:.1} what was away, {:.2} ms to know \
             ({:.1}), more than 2 ms for {} of all; the session was waited for {:.2} ms ({:.1})",
            each(self.sum.iter().sum()),
            self.longest,
            self.updates,
            parts.join(", "),
            each(self.ran),
            each(f64::from(self.asked.to_read)),
            each(f64::from(self.asked.to_write)),
            each(f64::from(self.asked.us) / 1_000.0),
            self.asked_worst_ms,
            self.asked.longest_us / 1_000.0,
            each(f64::from(self.asked.missed)),
            each(f64::from(self.asked.faults)),
            each(f64::from(self.asked.away)),
            each(f64::from(self.asked.away_us) / 1_000.0),
            self.away_worst_ms,
            self.asked.away_long,
            each(self.waited),
            self.waited_worst,
        )
    }

    /// What there is to say of one that was long: the parts that took the most of it, and what it did beside its work.
    fn long_step(&mut self, took: &Took, now: &[f32; PARTS.len()], now_ms: u64) -> Option<String> {
        if took.all_ms < LONG_STEP_MS {
            return None;
        }
        if self.long_said_ms != 0 && now_ms.saturating_sub(self.long_said_ms) < COSTS_SAID_MS {
            self.long_unsaid += 1;
            return None;
        }
        self.long_said_ms = now_ms.max(1);
        let mut parts: Vec<usize> = (0..PARTS.len()).filter(|i| now[*i] >= 0.5).collect();
        parts.sort_by(|a, b| now[*b].total_cmp(&now[*a]));
        let parts: Vec<String> = parts.into_iter().take(4).map(|i| format!("{} {:.1}", PARTS[i], now[i])).collect();
        let asked = took.beside.asked;
        let unsaid = std::mem::take(&mut self.long_unsaid);
        Some(format!(
            "online: one step of the session took {:.1} ms, {:.1} of them on the processor: {}; the system was asked {} times what \
             memory may be read and {} times what may be written, {:.1} ms, {:.1} for the longest answer; {} reads found nothing, {} of them by a fault, {} what was away, {:.1} ms to know; \
             the session was waited for {:.1} ms; {unsaid} other steps \
             of more than {LONG_STEP_MS:.0} ms since the last such line",
            took.all_ms,
            took.ran_ms,
            parts.join(", "),
            asked.to_read,
            asked.to_write,
            asked.us / 1_000.0,
            asked.longest_us / 1_000.0,
            asked.missed,
            asked.faults,
            asked.away,
            asked.away_us / 1_000.0,
            took.beside.waited_ms,
        ))
    }
}

/// What the step does from here on is of that part, until the next one or the end of the step.
fn cost_from(part: Part) {
    costs().turns_to(part, Instant::now());
}

/// That part, from here to the end of the scope; what was going on before goes on after it.
struct Costing(Option<Part>);

fn cost_of(part: Part) -> Costing {
    Costing(costs().turns_to(part, Instant::now()))
}

impl Drop for Costing {
    fn drop(&mut self) {
        if let Some(before) = self.0 {
            cost_from(before);
        }
    }
}

/// How long this thread has had the processor and the time now, both in the processor's own count.
fn processor_counts() -> (u64, u64) {
    let mut ran = 0;
    // SAFETY: of this very thread, into a number of ours.
    unsafe {
        windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime(
            windows_sys::Win32::System::Threading::GetCurrentThread(),
            &mut ran,
        );
        (ran, core::arch::x86_64::_rdtsc())
    }
}

/// A step begins.
struct StepBegan {
    at: Instant,
    counts: (u64, u64),
}

fn a_step_begins() -> StepBegan {
    // (What this thread asked and waited for before is not the step's.)
    _ = (trainer::take_asked(), crate::lock::this_thread_waited());
    crate::reads::a_step_begins();
    let began = StepBegan { at: Instant::now(), counts: processor_counts() };
    let mut costs = costs();
    (costs.is_in, costs.now) = (Some((Part::Rest, began.at)), [0.0; PARTS.len()]);
    began
}

/// The step that began then is over.
fn step_costs(began: &StepBegan) {
    let at = Instant::now();
    {
        let mut costs = costs();
        costs.turns_to(Part::Rest, at);
        costs.is_in = None;
    }
    if !crate::coop::somebody_is_there() {
        return;
    }
    let all_ms = at.saturating_duration_since(began.at).as_secs_f32() * 1_000.0;
    let (ran, count) = processor_counts();
    let (ran, count) = (ran.wrapping_sub(began.counts.0), count.wrapping_sub(began.counts.1));
    let took = Took {
        all_ms,
        ran_ms: all_ms * (ran as f32 / count.max(1) as f32).min(1.0),
        beside: Beside {
            asked: trainer::take_asked(),
            waited_ms: crate::lock::this_thread_waited().as_secs_f32() * 1_000.0,
        },
    };
    let said = costs().update_over(took, hook_monotonic_ms());
    for line in said.into_iter().flatten() {
        tracing::info!(target: "leonida_coop::meter", "{line}");
    }
}

#[cfg(test)]
mod leonida_costs_tests {
    use super::*;

    fn step_of(all_ms: f32) -> Took {
        Took { all_ms, ran_ms: all_ms, ..Took::default() }
    }

    #[test]
    fn each_part_is_told_and_what_is_left_is_the_rest() {
        let mut costs = Costs::new();
        assert_eq!(costs.update_over(step_of(50.0), 1_000), [None, None], "the one that was loading is in no average");
        let mut said = None;
        for i in 1..=100u32 {
            costs.now[..3].copy_from_slice(&[0.5, 0.25, if i == 60 { 8.0 } else { 1.0 }]);
            let all_ms = if i == 60 { 9.5 } else { 2.5 };
            let asked = trainer::Asked { to_read: 3, to_write: 1, us: if i == 60 { 5_000.0 } else { 0.0 }, longest_us: 4_000.0, missed: 2, faults: 1, away: 3, away_long: 2, away_us: 400.0 };
            let beside = Beside { asked, waited_ms: 0.0 };
            let [long, line] = costs.update_over(Took { all_ms, ran_ms: 1.0, beside }, 1_000 + 100 * u64::from(i));
            assert_eq!(long, None);
            said = said.or(line);
        }
        let said = said.expect("after ten seconds");
        for part in [
            "takes 2.57 ms", "9.5 ms at the worst", "the last 100", "people 0.50 (0.5)", "cars 0.25 (0.2)", "them 1.07 (8.0)",
            "rest 0.75 (0.8)", "1.00 ms of it on the processor", "asked 3.0 times", "and 1.0 times", "0.05 ms (5.0), 4.0 ms for the longest answer; 2.0 reads found nothing, 1.0 of them by a fault, 3.0 what was away, 0.40 ms to know (0.4), more than 2 ms for 200 of all;",
            "waited for 0.00 ms (0.0)",
        ] {
            assert!(said.contains(part), "{part} in: {said}");
        }
        assert!(!said.contains("the packets"), "nothing was done there: {said}");
        assert_eq!((costs.updates, costs.longest), (0, 0.0));
    }

    #[test]
    fn a_long_step_is_said_once_in_ten_seconds_with_what_took_it() {
        let mut costs = Costs::new();
        costs.update_over(step_of(1.0), 1_000);
        let asked = trainer::Asked { to_read: 12, to_write: 0, us: 80_000.0, longest_us: 21_300.0, missed: 7, faults: 6, away: 1, away_long: 1, away_us: 2_100.0 };
        let long = Took { all_ms: 89.0, ran_ms: 84.0, beside: Beside { asked, waited_ms: 1.5 } };
        let mut said = Vec::new();
        for at_ms in [1_100, 1_200, 1_300, 11_050, 11_200] {
            costs.now[Part::Looks as usize] = 85.0;
            costs.now[Part::Player as usize] = 3.0;
            said.push(costs.update_over(long, at_ms)[0].clone());
            assert_eq!(costs.update_over(step_of(19.0), at_ms + 1)[0], None);
        }
        let [Some(first), None, None, None, Some(second)] = &said[..] else { panic!("{said:?}") };
        for part in [
            "took 89.0 ms, 84.0 of them on the processor: what they look like 85.0, this player 3.0, the rest 1.0;",
            "asked 12 times what memory may be read and 0 times", "80.0 ms, 21.3 for the longest answer; 7 reads found nothing, 6 of them by a fault, 1 what was away, 2.1 ms to know;", "waited for 1.5 ms", "; 0 other steps",
        ] {
            assert!(first.contains(part), "{part} in: {first}");
        }
        assert!(second.contains("; 3 other steps of more than 20 ms"), "{second}");
    }

    /// A part inside another is taken out of it, and what comes after is the outer one's again: no moment counts twice.
    #[test]
    fn a_part_lasts_until_the_end_of_its_scope() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut costs = Costs::new();
        assert_eq!(costs.turns_to(Part::Player, at(0)), None, "no step is on");
        costs.is_in = Some((Part::Rest, at(0)));
        assert_eq!(costs.turns_to(Part::Streets, at(1)), Some(Part::Rest));
        assert_eq!(costs.turns_to(Part::Moves, at(4)), Some(Part::Streets));
        assert_eq!(costs.turns_to(Part::Streets, at(9)), Some(Part::Moves));
        assert_eq!(costs.turns_to(Part::Rest, at(11)), Some(Part::Streets));
        let of = |part: Part| (costs.now[part as usize] * 10.0).round() / 10.0;
        assert_eq!([of(Part::Rest), of(Part::Streets), of(Part::Moves), of(Part::Player)], [1.0, 5.0, 5.0, 0.0]);
    }

    /// The thread that sleeps has no processor; the one that works has it.
    #[test]
    fn who_waits_is_told_from_who_works() {
        let share = |does: &dyn Fn()| {
            let before = processor_counts();
            does();
            let after = processor_counts();
            (after.0 - before.0) as f32 / (after.1 - before.1) as f32
        };
        let sleeps = share(&|| std::thread::sleep(Duration::from_millis(60)));
        assert!(sleeps < 0.3, "{sleeps}");
        // (The best of several: other tests want the processor too.)
        let works = (0..20).map(|_| {
            share(&|| {
                let began = Instant::now();
                while began.elapsed() < Duration::from_millis(5) {
                    std::hint::spin_loop();
                }
            })
        });
        let works = works.fold(0.0, f32::max);
        assert!(works > 0.8, "{works}");
    }
}

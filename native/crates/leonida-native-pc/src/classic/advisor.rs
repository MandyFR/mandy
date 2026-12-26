// The end of the module that has the usual engine's advisor (`classic/modules.rs`, made by `build.rs`): when it speaks, what of a second it is told, and
// what it says. Who tells it and shows that is `render/advisor.rs`.

/// What a second was like. Whatever is not known is left out.
#[derive(Clone, Copy, Default)]
pub struct Seen {
    /// The engine's frames, and the most there are to be.
    pub fps: Option<f32>,
    pub cap: Option<u32>,
    /// How busy the card is, in percent.
    pub busy: Option<f32>,
    /// What there is room for, and what is used: of the card's memory, and of the PC's that it reads.
    pub card: Option<[u64; 2]>,
    pub beside: Option<[u64; 2]>,
    /// What Windows can still promise.
    pub commit_left: Option<u64>,
    pub compiling: u64,
    pub in_the_world: bool,
    pub rays: bool,
    pub generated: bool,
    pub upscaled: bool,
}

pub struct Advisor {
    alerts: Alerts,
    cap: Option<u32>,
    said: Option<Notice>,
}

impl Advisor {
    pub const fn new() -> Advisor {
        Advisor { alerts: Alerts::new(), cap: None, said: None }
    }

    /// A second has passed. What there is to say, if that is another thing than before; an empty text: nothing any more.
    pub fn second(&mut self, seen: &Seen, now: Instant) -> Option<Vec<String>> {
        let sample = AdvisorSample {
            fps: seen.fps,
            gpu_busy: seen.busy,
            vram: seen.card.and_then(Usage::from_group),
            shared: seen.beside.and_then(Usage::from_group),
            commit_left: seen.commit_left,
            commit_told: false,
            compiling: seen.compiling,
            startup: !seen.in_the_world,
            cap: seen.cap,
            neural_rendering: false,
            ray_reconstruction: seen.rays,
            frame_generation: seen.generated,
            upscaling: seen.upscaled,
        };
        let mode = mode();
        let diagnosis = live_diagnosis(&sample, &mut self.cap);
        self.alerts.step_sample(now, &sample, mode);
        let say = self.alerts.banner(mode, &diagnosis).filter(|_| seen.in_the_world);
        // (The numbers in a sentence go up and down: it is the same one.)
        let kind = |notice: &Option<Notice>| match notice {
            Some(Notice::Warning([_, advice, _])) => Some((true, advice.clone())),
            Some(Notice::Limiter([head, _])) => Some((false, head.clone())),
            None => None,
        };
        let changed = kind(&say) != kind(&self.said);
        self.said = say;
        changed.then(|| match &self.said {
            // (Its keys are the usual engine's.)
            Some(Notice::Warning([head, advice, _])) => vec![head.clone(), advice.clone()],
            Some(Notice::Limiter(lines)) => lines.to_vec(),
            None => Vec::new(),
        })
    }

    /// Nobody looked for a while.
    pub fn pause(&mut self) {
        self.cap = None;
        self.alerts.pause();
    }
}

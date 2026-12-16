//! What else the driver was making while one creation took long: a line for each that takes [`LONG`] or more.
//! On an RTX 5090 (2026-12-16) a draw stood 1.73 s for a pipeline made from its blob, where they take 100 ms at most:
//! was the driver busy with another one?
//!
//! Off unless [`SWITCH`] is set to an on word. Off, [`Watch::told`] runs the driver's call and nothing else: no
//! lock, no clock, nothing kept. On, each creation takes the lock twice and reads the clock twice, and every one
//! that takes long is told: nothing limits the lines. A diagnostic, to be taken out once the cause of the long
//! creations from blobs is known.
//!
//! Taking it out: `library.rs` is one of the sources the first start's id is made of
//! (`super::precompile`'s `NAMING_SOURCES`), tests included, and this file is not. A change to the calls
//! `library.rs` makes here sends every player's first start over the list once more. So the tests of those calls
//! are here, and the diagnostic is taken out by making this file run the call and no more, the calls in
//! `library.rs` left as they are, unless that pass is accepted.
//!
//! Only the creations `super::library::pipeline` makes in this process are seen: the title's graphics and compute
//! pipelines. The layer's own pipelines (the overlay, sharpening, DLSS and frame generation, the ray tracing state
//! objects and the others it makes straight on the device) and those other processes make (the precompile's)
//! are not counted, neither as the one that took long nor among the others under way.
//!
//! The line: `ms` (the driver's call), `from_blob`, `others_at_the_start` (creations under way when it began),
//! `of_them_compiled` (those without a blob), `oldest_of_them_ms`, `begun_meanwhile`, `still_under_way`, `thread`
//! (its id, `crate::host::thread_id`: asking std for its name would make std's handle of a title thread, with
//! what std then runs at that thread's end, and the title's threads are kept clear of that, see
//! `super::library`'s `LABEL`), `since_last_end_ms` (how long before it began the last creation had ended: none
//! before the first end; with `others_at_the_start` = 0, a long one says no counted creation had run for that
//! long), `pso` (the title pipeline it was made for,
//! printed bare as the `pso` of the line `pipeline: a draw or dispatch waited for its pipeline in play`: none
//! outside one) and `name` (the name of its compiled file, `super::library::name`, bare too).

use std::ffi::OsStr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The switch: `1` tells the long creations.
pub(super) const SWITCH: &str = "LEONIDA_PIPELINE_SLOW_LOG";

/// A creation this long in the driver is told.
pub(super) const LONG: Duration = Duration::from_millis(250);

/// Whether a value of [`SWITCH`] asks for the line: the switch words of `leonida_core::switch`, off when unset.
pub(super) fn asked(value: Option<&OsStr>) -> bool {
    leonida_core::switch::value_on(SWITCH, value)
}

/// Whether [`SWITCH`] asks for the line, read once.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = asked(std::env::var_os(SWITCH).as_deref());
        if on {
            tracing::info!(
                "pipelines: driver creations of {} ms or more are told ({SWITCH})",
                LONG.as_millis()
            );
        }
        on
    })
}

/// The creations under way, the number begun since the start, and when the last one ended.
#[derive(Default)]
pub(super) struct Running {
    pub(super) now: Vec<(u64, Instant, bool)>,
    pub(super) begun: u64,
    pub(super) last_end: Option<Instant>,
}

/// What a creation finds as it begins ([`Running::begin`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Begun {
    /// Its number.
    pub(super) number: u64,
    /// The others under way.
    pub(super) others: usize,
    /// Those of them without a blob.
    pub(super) compiling: usize,
    /// How long the oldest of them had run.
    pub(super) oldest: Duration,
    /// How long ago the last creation ended; none before the first end.
    pub(super) since_last_end: Option<Duration>,
}

static RUNNING: Mutex<Running> = Mutex::new(Running {
    now: Vec::new(),
    begun: 0,
    last_end: None,
});

impl Running {
    /// One begins at `at`.
    pub(super) fn begin(&mut self, at: Instant, from_blob: bool) -> Begun {
        let compiling = self.now.iter().filter(|(_, _, blob)| !blob).count();
        let oldest = self
            .now
            .iter()
            .map(|(_, began, _)| at.duration_since(*began))
            .max()
            .unwrap_or_default();
        let others = self.now.len();
        self.begun += 1;
        self.now.push((self.begun, at, from_blob));
        let since_last_end = self.last_end.map(|end| at.saturating_duration_since(end));
        Begun {
            number: self.begun,
            others,
            compiling,
            oldest,
            since_last_end,
        }
    }

    /// The one of that number ended at `at`: the others begun since, and those still under way.
    pub(super) fn end(&mut self, number: u64, at: Instant) -> (u64, usize) {
        self.last_end = Some(self.last_end.map_or(at, |end| end.max(at)));
        self.now.retain(|(n, _, _)| *n != number);
        (self.begun - number, self.now.len())
    }
}

/// The length of a title pipeline's key (`super::make::key_of`), in bytes.
pub(super) const KEY: usize = 32;

thread_local! {
    /// The key of the title pipeline this thread makes a host pipeline for ([`making`]), and its length. Plain
    /// data, no destructor (as `super::library`'s `LABEL`).
    static TITLE: std::cell::Cell<([u8; KEY], usize)> = const { std::cell::Cell::new(([0; KEY], 0)) };
}

/// With `on`, this thread makes the host pipeline of the title pipeline `key` until [`made`].
pub(super) fn making(on: bool, key: &str) {
    if on {
        let len = key.len().min(KEY);
        let mut bytes = [0; KEY];
        bytes[..len].copy_from_slice(&key.as_bytes()[..len]);
        TITLE.with(|t| t.set((bytes, len)));
    }
}

/// With `on`, this thread makes no title pipeline's host pipeline any more.
pub(super) fn made(on: bool) {
    if on {
        TITLE.with(|t| t.set(([0; KEY], 0)));
    }
}

/// The key [`making`] last gave on this thread, none after [`made`].
pub(super) fn title() -> Option<String> {
    let (bytes, len) = TITLE.with(std::cell::Cell::get);
    (len > 0).then(|| String::from_utf8_lossy(&bytes[..len]).into_owned())
}

/// Ends the creation of that number if `create` unwinds.
struct Ending<'a>(&'a Mutex<Running>, u64);
impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .end(self.1, Instant::now());
    }
}

/// Whether the creations are told, from how long, and where those under way are kept.
pub(super) struct Watch<'a> {
    pub(super) on: bool,
    pub(super) long: Duration,
    pub(super) running: &'a Mutex<Running>,
}

impl Watch<'static> {
    /// The process's: told if [`SWITCH`] asks.
    pub(super) fn here() -> Self {
        Watch {
            on: on(),
            long: LONG,
            running: &RUNNING,
        }
    }
}

impl Watch<'_> {
    /// Runs `create`, the driver's call alone, for the pipeline named `name`.
    pub(super) fn told<T>(
        &self,
        name: Option<&str>,
        from_blob: bool,
        create: impl FnOnce() -> T,
    ) -> T {
        if !self.on {
            return create();
        }
        let began = Instant::now();
        let begun = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .begin(began, from_blob);
        let ending = Ending(self.running, begun.number);
        let made = create();
        let ended = Instant::now();
        std::mem::forget(ending);
        let (since, still) = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .end(begun.number, ended);
        let took = ended.duration_since(began);
        if took >= self.long {
            let pso = title();
            tracing::info!(
                ms = took.as_millis() as u64,
                from_blob,
                others_at_the_start = begun.others,
                of_them_compiled = begun.compiling,
                oldest_of_them_ms = begun.oldest.as_millis() as u64,
                begun_meanwhile = since,
                still_under_way = still,
                thread = crate::host::thread_id(),
                since_last_end_ms = begun.since_last_end.map(|since| since.as_millis() as u64),
                pso = pso.as_deref().map(tracing::field::display),
                name = name.map(tracing::field::display),
                "pipeline: one creation took long in the driver"
            );
        }
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(running: &Mutex<Running>) -> (usize, u64, bool) {
        let running = running.lock().unwrap();
        (running.now.len(), running.begun, running.last_end.is_some())
    }

    #[test]
    fn a_creation_knows_the_others_around_it() {
        let mut running = Running::default();
        let start = Instant::now();
        let first = running.begin(start, false);
        assert_eq!(first.others, 0);
        let second = running.begin(start + Duration::from_millis(30), true);
        assert_eq!(
            (second.others, second.compiling, second.oldest),
            (1, 1, Duration::from_millis(30))
        );
        assert_eq!(
            running.end(first.number, start + Duration::from_millis(40)),
            (1, 1)
        );
        assert_eq!(
            running.end(second.number, start + Duration::from_millis(50)),
            (0, 0)
        );
    }

    /// Off when unset, empty or an off word; on for an on word, and for any other value (the switches' rule).
    #[test]
    fn the_line_is_asked_for_by_an_on_word_only() {
        assert!(!asked(None), "unset");
        for off in ["", "0", "off", "false", "no", " 0 ", "OFF"] {
            assert!(!asked(Some(OsStr::new(off))), "{off:?}");
        }
        for on in ["1", "on", "true", "yes", " 1 ", "ON", "2"] {
            assert!(asked(Some(OsStr::new(on))), "{on:?}");
        }
    }

    /// Off, the call is run and nothing is kept, not even while it runs; on, it is kept while it runs.
    #[test]
    fn a_creation_is_kept_only_when_told() {
        let running = Mutex::new(Running::default());
        let off = Watch {
            on: false,
            long: LONG,
            running: &running,
        };
        assert_eq!(
            off.told(None, true, || kept(&running)),
            (0, 0, false),
            "off, while it runs"
        );
        assert_eq!(kept(&running), (0, 0, false), "off, after");
        let on = Watch {
            on: true,
            long: LONG,
            running: &running,
        };
        assert_eq!(
            on.told(None, true, || kept(&running)),
            (1, 1, false),
            "on, while it runs"
        );
        assert_eq!(kept(&running), (0, 1, true), "on, after");
    }

    /// A call that unwinds is not left among those under way.
    #[test]
    fn a_creation_that_unwinds_is_ended() {
        let running = Mutex::new(Running::default());
        let on = Watch {
            on: true,
            long: LONG,
            running: &running,
        };
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            on.told(None, false, || panic!("unwinds"))
        }));
        assert!(unwound.is_err());
        assert_eq!(kept(&running), (0, 1, true));
    }

    /// The time since the last end: none before any creation ended, then from the latest end to this beginning,
    /// and nothing for an end the clock puts after this beginning.
    #[test]
    fn a_creation_knows_how_long_ago_the_last_one_ended() {
        let ms = Duration::from_millis;
        let mut running = Running::default();
        let start = Instant::now();
        let first = running.begin(start, false);
        assert_eq!(first.since_last_end, None, "the first");
        let second = running.begin(start + ms(10), true);
        assert_eq!(second.since_last_end, None, "none has ended yet");
        running.end(second.number, start + ms(50));
        assert_eq!(
            running.begin(start + ms(80), true).since_last_end,
            Some(ms(30))
        );
        // The latest end counts, in whatever order the ends are noted.
        running.end(first.number, start + ms(300));
        running.end(3, start + ms(250));
        assert_eq!(
            running.begin(start + ms(1300), true).since_last_end,
            Some(ms(1000))
        );
        // A thread that read its clock before another's end and took the lock after it.
        assert_eq!(
            running.begin(start + ms(290), true).since_last_end,
            Some(ms(0))
        );
    }

    /// The key of the title pipeline is given back whole, and only when told and until made.
    #[test]
    fn the_title_pipeline_of_this_thread_is_kept_only_when_told() {
        let key = "0123456789abcdef0123456789abcdef";
        assert_eq!(key.len(), KEY);
        making(false, key);
        assert_eq!(title(), None, "off");
        making(true, key);
        assert_eq!(title().as_deref(), Some(key));
        made(false);
        assert_eq!(title().as_deref(), Some(key), "off, nothing is touched");
        made(true);
        assert_eq!(title(), None, "made");
    }

    /// The fields of every line logged, in their order, each as the log's text gives it: `tracing_subscriber`'s
    /// `fmt` layer prints a text field with `{:?}`, in quotes, and one given with `%` bare.
    struct Lines(std::sync::Arc<Mutex<Vec<Vec<(&'static str, String)>>>>);

    impl tracing::Subscriber for Lines {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            struct Fields(Vec<(&'static str, String)>);
            impl tracing::field::Visit for Fields {
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    self.0.push((field.name(), format!("{value:?}")));
                }
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    self.0.push((field.name(), format!("{value:?}")));
                }
            }
            let mut fields = Fields(Vec::new());
            event.record(&mut fields);
            self.0.lock().unwrap().push(fields.0);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    type Line = [(&'static str, String)];

    fn names(line: &Line) -> Vec<&'static str> {
        line.iter().map(|(name, _)| *name).collect()
    }

    fn value(line: &Line, field: &str) -> Option<String> {
        line.iter()
            .find(|(name, _)| *name == field)
            .map(|(_, value)| value.clone())
    }

    fn number(line: &Line, field: &str) -> u64 {
        value(line, field)
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("{field} is no number in {line:?}"))
    }

    /// The fields of the line as posted, in their order.
    const POSTED: [&str; 8] = [
        "ms",
        "from_blob",
        "others_at_the_start",
        "of_them_compiled",
        "oldest_of_them_ms",
        "begun_meanwhile",
        "still_under_way",
        "thread",
    ];

    /// The line of a creation that took [`Watch::long`]: the fields it had as posted, in their order and with
    /// their values (three creations one inside the other, the middle one alone without a blob), then the time
    /// since the last end (none before one ended), the title pipeline of this thread under `pso`, bare as the
    /// wait's line prints it, and the name of the compiled file, bare too. A shorter one says nothing.
    #[test]
    fn the_line_of_a_long_creation() {
        let key = "0123456789abcdef0123456789abcdef";
        let file = "fedcba9876543210fedcba9876543210";
        let lines = std::sync::Arc::new(Mutex::new(Vec::new()));
        tracing::subscriber::with_default(Lines(lines.clone()), || {
            let running = Mutex::new(Running::default());
            let watch = Watch {
                on: true,
                long: Duration::ZERO,
                running: &running,
            };
            watch.told(None, true, || {
                std::thread::sleep(Duration::from_millis(30));
                watch.told(None, false, || {
                    making(true, key);
                    watch.told(Some(file), true, || ());
                    made(true);
                });
            });
            making(true, key);
            watch.told(Some(file), true, || ());
            made(true);
            Watch {
                on: true,
                long: Duration::from_secs(3600),
                running: &running,
            }
            .told(None, true, || ());
        });
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 4, "{lines:?}");
        let counts = |line: &Line| {
            [
                "others_at_the_start",
                "of_them_compiled",
                "begun_meanwhile",
                "still_under_way",
            ]
            .map(|field| number(line, field))
        };
        // The innermost ends first: two under way when it began, one of them without a blob.
        let inner = &lines[0];
        assert_eq!(
            names(inner),
            [&["message"][..], &POSTED[..], &["pso", "name"][..]].concat(),
            "none has ended yet"
        );
        assert_eq!(
            value(inner, "message").as_deref(),
            Some("pipeline: one creation took long in the driver")
        );
        assert_eq!(value(inner, "from_blob").as_deref(), Some("true"));
        assert_eq!(counts(inner), [2, 1, 0, 2]);
        assert!(number(inner, "oldest_of_them_ms") >= 30, "{inner:?}");
        assert_eq!(value(inner, "pso").as_deref(), Some(key), "bare");
        assert_eq!(value(inner, "name").as_deref(), Some(file), "bare");
        assert_eq!(
            number(inner, "thread"),
            u64::from(crate::host::thread_id()),
            "this thread's id"
        );
        let middle = &lines[1];
        assert_eq!(
            names(middle),
            [&["message"][..], &POSTED[..]].concat(),
            "outside a title pipeline, without a name"
        );
        assert_eq!(value(middle, "from_blob").as_deref(), Some("false"));
        assert_eq!(counts(middle), [1, 0, 1, 1]);
        let outer = &lines[2];
        assert_eq!(names(outer), [&["message"][..], &POSTED[..]].concat());
        assert_eq!(counts(outer), [0, 0, 2, 0]);
        assert_eq!(number(outer, "oldest_of_them_ms"), 0);
        assert!(number(outer, "ms") >= 30, "{outer:?}");
        let after = &lines[3];
        assert_eq!(
            names(after),
            [
                &["message"][..],
                &POSTED[..],
                &["since_last_end_ms", "pso", "name"][..]
            ]
            .concat()
        );
        assert_eq!(counts(after), [0, 0, 0, 0]);
        number(after, "since_last_end_ms");
    }

    /// The process's own watch, the title pipeline's key and the creations `super::library` makes follow the
    /// switch, read once (it says so once, however often it is asked): in processes of their own, one with the
    /// switch unset and one with it set. On a card, `super::library::pipeline` itself too.
    #[test]
    fn the_switch_tells_the_creations_of_its_process() {
        const CHILD: &str = "SLOW_TEST_CHILD";
        let key = "0123456789abcdef0123456789abcdef";
        if std::env::var_os(CHILD).is_some() {
            let lines = std::sync::Arc::new(Mutex::new(Vec::new()));
            let said = tracing::subscriber::with_default(Lines(lines.clone()), || {
                let here = Watch::here();
                let ours = std::ptr::eq(here.running, &RUNNING) && here.long == LONG;
                let titled = super::super::library::making_title(key, title);
                let under_way = std::cell::Cell::new(usize::MAX);
                let create = |_: Option<&[u8]>| {
                    under_way.set(RUNNING.lock().unwrap().now.len());
                    Err(windows::core::Error::empty())
                };
                let refused = super::super::library::pipeline_on(None, || Ok(()), create);
                assert!(refused.is_err());
                let on_no_device = under_way.replace(usize::MAX);
                let on_a_device = match crate::host::host() {
                    Some(host) => {
                        let refused = super::super::library::pipeline(&host.device, None, create);
                        assert!(refused.is_err());
                        under_way.get().to_string()
                    }
                    None => "none".to_owned(),
                };
                format!(
                    "on={} here={} ours={ours} title={titled:?} under_way={on_no_device} device={on_a_device}",
                    on(),
                    here.on
                )
            });
            let told = lines
                .lock()
                .unwrap()
                .iter()
                .filter(|line| value(line, "message").is_some_and(|m| m.contains(SWITCH)))
                .count();
            println!("slow child: {said} said={told} end");
            return;
        }
        let child = |value: Option<&str>| {
            let mut child =
                std::process::Command::new(std::env::current_exe().expect("this test binary"));
            child
                .args([
                    "--exact",
                    "pipeline::slow::tests::the_switch_tells_the_creations_of_its_process",
                    "--nocapture",
                ])
                .env(CHILD, "1");
            match value {
                Some(value) => child.env(SWITCH, value),
                None => child.env_remove(SWITCH),
            };
            let out = child.output().expect("the test binary started again");
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(out.status.success(), "{said}");
            said
        };
        // `device`: the creations under way inside a call `library::pipeline` made on the card, if there is one.
        let says = |said: &str, most: &str, device: &str, told: &str| {
            let with = |device: &str| format!("slow child: {most} device={device} said={told} end");
            if said.contains(&with("none")) {
                eprintln!("no host GPU here; `library::pipeline` itself was not called");
                return true;
            }
            said.contains(&with(device))
        };
        let unset = child(None);
        assert!(
            says(
                &unset,
                "on=false here=false ours=true title=None under_way=0",
                "0",
                "0"
            ),
            "{unset}"
        );
        let set = child(Some("1"));
        assert!(
            says(
                &set,
                &format!("on=true here=true ours=true title=Some({key:?}) under_way=1"),
                "1",
                "1"
            ),
            "{set}"
        );
    }

    /// The driver's call is run by the watch it is given: told, the creation is among those under way while
    /// the call runs, counted, and ended when the driver refuses.
    #[test]
    fn a_creation_is_run_by_its_watch() {
        let running = Mutex::new(Running::default());
        let watch = Watch {
            on: true,
            long: LONG,
            running: &running,
        };
        let under_way = std::cell::Cell::new(usize::MAX);
        let result = super::super::library::pipeline_told(
            &watch,
            None,
            || None,
            || Ok(()),
            |_| {
                under_way.set(kept(&running).0);
                Err(windows::core::Error::empty())
            },
        );
        assert!(result.is_err());
        assert_eq!(under_way.get(), 1, "under way while the driver's call runs");
        assert_eq!(
            kept(&running),
            (0, 1, true),
            "ended, the driver having refused"
        );
    }

    /// Each call of the driver is a creation of its own, told with the name of the compiled file and whether
    /// that call was handed the blob: a pipeline whose blob the driver refuses is made again without it, and
    /// what comes before the driver's call (finding the blob) is not in it.
    #[test]
    fn a_creation_is_told_with_its_name_and_whether_it_was_handed_its_blob() {
        let file = "fedcba9876543210fedcba9876543210";
        let store = super::super::blobs::Store::new(None);
        store.keep(file, std::sync::Arc::from(&b"blob"[..]), false, None);
        let running = Mutex::new(Running::default());
        let calls = std::cell::RefCell::new(Vec::new());
        let lines = std::sync::Arc::new(Mutex::new(Vec::new()));
        tracing::subscriber::with_default(Lines(lines.clone()), || {
            let watch = Watch {
                on: true,
                long: Duration::ZERO,
                running: &running,
            };
            let refused = super::super::library::pipeline_told(
                &watch,
                Some(file),
                || Some(&store),
                || Ok(()),
                |blob| {
                    let under_way = running.lock().unwrap().now.iter().map(|c| c.2).collect();
                    calls
                        .borrow_mut()
                        .push((blob.map(<[u8]>::to_vec), under_way));
                    Err(windows::Win32::Foundation::E_FAIL.into())
                },
            );
            assert!(refused.is_err());
        });
        // Handed the blob, then not: each time the one creation under way, from its blob or not.
        assert_eq!(
            calls.into_inner(),
            [
                (Some(b"blob".to_vec()), vec![true]),
                (None::<Vec<u8>>, vec![false])
            ]
        );
        assert_eq!(kept(&running), (0, 2, true));
        let lines = lines.lock().unwrap();
        let ours: Vec<_> = lines
            .iter()
            .filter(|line| {
                value(line, "message").as_deref()
                    == Some("pipeline: one creation took long in the driver")
            })
            .map(|line| (value(line, "from_blob"), value(line, "name")))
            .collect();
        assert_eq!(
            ours,
            [
                (Some("true".to_owned()), Some(file.to_owned())),
                (Some("false".to_owned()), Some(file.to_owned()))
            ]
        );
    }

    /// The long creation's line names the title pipeline by its key: told, the key `super::library` is given
    /// is this thread's while the host pipeline is made, a quad mask variant's too, and not after. Told or
    /// not, the title pipeline the misses are counted for is set meanwhile and none after, as before.
    #[test]
    fn the_title_pipeline_s_key_is_this_thread_s_while_its_host_pipeline_is_made() {
        use super::super::{library, make};
        let key = make::key_of_described([("vertex", "aa"), ("pixel", "bb")].into_iter(), "state");
        let meanwhile = || (title(), library::title_kind());
        for key in [make::quad_key(&key), key] {
            for (told, named) in [(true, Some(key.clone())), (false, None)] {
                let (title_meanwhile, kind) = library::making_title_told(told, &key, meanwhile);
                assert_eq!(title_meanwhile, named, "told: {told}");
                assert_ne!(kind, 0, "the misses' title pipeline, told: {told}");
                assert_eq!(meanwhile(), (None, 0), "after the making, told: {told}");
            }
        }
    }

    /// The other side of the join, by its text (it needs a device to run): `Pending::make` hands the title
    /// pipeline's key to `super::library::making_title`, and the wait's line prints that key bare as `pso`.
    #[test]
    fn the_wait_s_line_gives_the_key_the_making_is_handed() {
        let make = include_str!("make.rs").replace("\r\n", "\n");
        assert_eq!(
            make.matches("super::library::making_title(&self.key, ")
                .count(),
            1
        );
        assert_eq!(make.matches("pso = %p.key(),").count(), 1);
        assert!(make.contains("pub(crate) fn key(&self) -> &str {\n        &self.key\n    }"));
    }

    /// A title pipeline's key, and a quad mask variant's, are [`KEY`] bytes: [`making`] keeps them whole.
    #[test]
    fn the_keys_of_title_pipelines_fit() {
        let key = super::super::make::key_of_described(
            [("vertex", "aa"), ("pixel", "bb")].into_iter(),
            "state",
        );
        assert_eq!(key.len(), KEY);
        assert_eq!(super::super::make::quad_key(&key).len(), KEY);
    }
}

//! Replacement programs (`crate::shader_replace`) the host refused a pipeline for. Such a pipeline is made once more
//! with the programs' own translations, as a replacement refused before (when its folder is read, or at the program's
//! first use) already runs as translated; without it the pipeline had none, and everything it draws was missing.
//!
//! Everything the pipeline is made from follows the programs it runs: the root signature (a replacement can declare
//! views of its own), the stages' forms, the quad mask variant and the name its blob is kept under. So the retry is the
//! whole creation again with other programs ([`super::Shader::own`]), and the blob kept is the translation's, under
//! the translation's name.
//!
//! What was refused is known for this run alone: a new run asks the driver again, which another driver or another
//! folder may answer otherwise.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::Error;

use super::Shader;

/// The replaced programs of one refused pipeline, each with the program that runs its translation. A set, not each
/// alone: of a pipeline with two of them the driver does not say which it refused.
pub(super) type Set = Vec<Arc<Shader>>;

/// The sets refused in this run, as the programs that take their places.
static REFUSED: Mutex<Vec<Set>> = Mutex::new(Vec::new());
/// Whether [`REFUSED`] holds any: nothing is locked or looked up before.
static ANY: AtomicBool = AtomicBool::new(false);

std::thread_local! {
    /// Whether the last pipeline this thread made runs a translation where the driver refused a replacement. Plain
    /// data, no destructor.
    static OWN: Cell<bool> = const { Cell::new(false) };
    /// Whether the host refused the last pipeline this thread asked for ([`with_translations`]) as it is described.
    /// Plain data, no destructor.
    static DESCRIBED: Cell<bool> = const { Cell::new(false) };
    /// Whether the last pipeline this thread asked for was not made for want of memory. Plain data, no destructor.
    static SHORT: Cell<bool> = const { Cell::new(false) };
}

/// Whether the host refused the last pipeline this thread asked for ([`with_translations`]) for what it is
/// (`E_INVALIDARG`, the device still there), which goes back to false: asked again, this host refuses it again. Any other
/// error (memory, the device gone, a fault of the driver's compiler) says nothing of the pipeline, and is not told here.
pub(super) fn take_described() -> bool {
    DESCRIBED.with(|described| described.replace(false))
}

/// Whether the host had no memory for the last pipeline this thread asked for (`E_OUTOFMEMORY`), which goes back to
/// false: that says nothing of the pipeline (`super::unanswered`).
pub(super) fn take_short() -> bool {
    SHORT.with(|short| short.replace(false))
}

/// Notes for [`take_described`] and [`take_short`] the error of a pipeline that was not made.
fn note_described(error: &Error) {
    DESCRIBED.with(|described| described.set(error.code() == windows::Win32::Foundation::E_INVALIDARG));
    SHORT.with(|short| short.set(error.code() == windows::Win32::Foundation::E_OUTOFMEMORY));
}

/// Nothing is noted ([`note_described`]).
fn forget_noted() {
    DESCRIBED.with(|described| described.set(false));
    SHORT.with(|short| short.set(false));
}

/// Whether the last pipeline this thread made ([`with_translations`]) runs a translation in place of a refused
/// replacement, which goes back to false: the name such a pipeline was listed under is the replacement's.
pub(crate) fn take_own() -> bool {
    OWN.with(|own| own.replace(false))
}

/// The pipeline of `shaders` by `make`, which gives the driver's error where the driver refused it. Refused with a
/// replacement among its programs, it is made once more with their translations; if that one is made (or passed over
/// for its blob, `passed_over`: `super::library::naming`), the replacements are not tried again in this run. Not
/// after the device is gone or a fault of the driver's compiler: neither says anything of the program.
pub(super) fn with_translations<T>(
    shaders: &[Arc<Shader>],
    make: impl FnMut(&[Arc<Shader>], &mut Option<Error>) -> Option<T>,
    passed_over: impl Fn() -> bool,
) -> Option<T> {
    with_translations_in(&REFUSED, &ANY, shaders, make, passed_over)
}

/// [`with_translations`] with the sets of `refused` (a test's own).
fn with_translations_in<T>(
    refused: &Mutex<Vec<Set>>,
    any: &AtomicBool,
    shaders: &[Arc<Shader>],
    mut make: impl FnMut(&[Arc<Shader>], &mut Option<Error>) -> Option<T>,
    passed_over: impl Fn() -> bool,
) -> Option<T> {
    OWN.with(|own| own.set(false));
    forget_noted();
    let known = if any.load(Ordering::Acquire) { in_place(shaders, &lock(refused)) } else { None };
    let first = known.as_deref().unwrap_or(shaders);
    let mut error = None;
    let made = make(first, &mut error);
    let Some(error) = error else {
        OWN.with(|own| own.set(known.is_some()));
        return made;
    };
    if super::blobs::device_lost(error.code()) || super::compiler_guard::faulted(error.code()) {
        return made;
    }
    note_described(&error);
    // Nothing of its own to run (no replacement, or a program that does not translate): refused as it was.
    let Some(set) = replaced(first).map(Shader::own).collect::<Option<Set>>().filter(|set| !set.is_empty()) else {
        return made;
    };
    let Some(translated) = in_place(first, std::slice::from_ref(&set)) else { return made };
    let mut again = None;
    let made = make(&translated, &mut again);
    match &again {
        Some(again) => note_described(again),
        // Made, passed over for its blob, or none for another reason: not refused.
        None => forget_noted(),
    }
    if again.is_some() || (made.is_none() && !passed_over()) {
        // Refused all the same: the pipeline's own trouble, not its replacements'.
        return made;
    }
    OWN.with(|own| own.set(true));
    let mut sets = lock(refused);
    if !sets.iter().any(|s| s.len() == set.len() && s.iter().all(|a| set.iter().any(|b| same(a, b)))) {
        tracing::warn!(
            error = format_args!("{:#010x}", error.code().0),
            "shader replacement refused by the driver: {set:?}; the translation is used for the rest of this run"
        );
        sets.push(set);
        any.store(true, Ordering::Release);
    }
    made
}

/// `shaders` with every replaced program run as translated, and the programs that take the replacements' places (none
/// when none is replaced); `None` where one has no translation of its own.
pub(super) fn as_translated(shaders: &[Arc<Shader>]) -> Option<(Vec<Arc<Shader>>, Set)> {
    let set = replaced(shaders).map(Shader::own).collect::<Option<Set>>()?;
    let translated = in_place(shaders, std::slice::from_ref(&set)).unwrap_or_else(|| shaders.to_vec());
    Some((translated, set))
}

fn lock(sets: &Mutex<Vec<Set>>) -> std::sync::MutexGuard<'_, Vec<Set>> {
    sets.lock().unwrap_or_else(|e| e.into_inner())
}

fn same(a: &Shader, b: &Shader) -> bool {
    a.stage == b.stage && a.hash == b.hash
}

/// The programs of `shaders` whose code is a replacement's.
fn replaced(shaders: &[Arc<Shader>]) -> impl Iterator<Item = &Shader> {
    shaders.iter().map(|s| &**s).filter(|s| s.translated().is_some_and(|t| t.replaced))
}

/// `shaders` with the programs of every set of `sets` that is whole among them in their places; `None` when none is.
fn in_place(shaders: &[Arc<Shader>], sets: &[Set]) -> Option<Vec<Arc<Shader>>> {
    let mut out: Option<Vec<Arc<Shader>>> = None;
    for set in sets.iter().filter(|set| set.iter().all(|own| shaders.iter().any(|s| same(s, own)))) {
        let out = out.get_or_insert_with(|| shaders.to_vec());
        for own in set {
            out.iter_mut().filter(|s| same(s, own)).for_each(|s| *s = own.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use windows::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;
    use windows::core::HRESULT;

    use super::super::known::base_tests::compute_container;
    use super::super::{Form, NO_PROBE, translate};
    use super::*;

    /// A program made by hand (`wave` tells one from another), its code marked a replacement's or its translation's.
    fn program(stage: &'static str, hash: &str, is_replaced: bool) -> Arc<Shader> {
        NO_PROBE.set(true);
        let container = compute_container(&[0xBF81_0000], 4, 4 << 1, [1, 1, 1]); // s_endpgm
        let mut translated = translate(&container, Form::Plain).expect("a program that ends at once translates");
        translated.replaced = is_replaced;
        Arc::new(Shader::with_translation(stage, hash.to_owned(), container, translated))
    }

    /// What each creation was given: the programs' names, and whether each ran a replacement.
    type Asked = RefCell<Vec<Vec<(String, bool)>>>;

    fn asked_of(shaders: &[Arc<Shader>]) -> Vec<(String, bool)> {
        shaders.iter().map(|s| (format!("{s:?}"), s.translated().unwrap().replaced)).collect()
    }

    /// A driver that refuses with `code` every pipeline for which `refuses` says so.
    fn driver<'a>(
        asked: &'a Asked,
        code: HRESULT,
        refuses: impl Fn(&[Arc<Shader>]) -> bool + 'a,
    ) -> impl FnMut(&[Arc<Shader>], &mut Option<Error>) -> Option<usize> + 'a {
        move |shaders, refused| {
            asked.borrow_mut().push(asked_of(shaders));
            if refuses(shaders) {
                *refused = Some(code.into());
                return None;
            }
            Some(asked.borrow().len())
        }
    }

    fn any_replaced(shaders: &[Arc<Shader>]) -> bool {
        replaced(shaders).next().is_some()
    }

    #[test]
    fn a_refused_replacement_is_made_once_more_as_translated_and_not_tried_again() {
        let (sets, any, asked) = (Mutex::new(Vec::new()), AtomicBool::new(false), Asked::default());
        let shaders = [program("compute", "aa", true)];
        for code in [E_INVALIDARG, E_OUTOFMEMORY] {
            lock(&sets).clear();
            any.store(false, Ordering::Relaxed);
            asked.borrow_mut().clear();
            let mut make = driver(&asked, code, any_replaced);
            assert_eq!(with_translations_in(&sets, &any, &shaders, &mut make, || false), Some(2), "the second creation");
            assert!(take_own() && !take_own(), "told once");
            assert_eq!(with_translations_in(&sets, &any, &shaders, &mut make, || false), Some(3), "made at once");
            assert!(take_own());
            drop(make);
            let run = |is_replaced| vec![("compute aa".to_owned(), is_replaced)];
            assert_eq!(*asked.borrow(), [run(true), run(false), run(false)], "one retry, then the translation alone");
            assert_eq!(lock(&sets).len(), 1);
        }
    }

    #[test]
    fn nothing_changes_for_a_pipeline_the_driver_takes_or_that_runs_no_replacement() {
        let (sets, any, asked) = (Mutex::new(Vec::new()), AtomicBool::new(false), Asked::default());
        // Taken with its replacement.
        let made = with_translations_in(
            &sets,
            &any,
            &[program("compute", "aa", true)],
            driver(&asked, E_INVALIDARG, |_| false),
            || false,
        );
        assert_eq!((made, take_own()), (Some(1), false));
        // Refused, and nothing of it is a replacement's.
        let made = with_translations_in(
            &sets,
            &any,
            &[program("vertex", "bb", false), program("pixel", "cc", false)],
            driver(&asked, E_INVALIDARG, |_| true),
            || false,
        );
        assert_eq!((made, take_own()), (None, false));
        // None without the driver's refusal (a program that does not translate, one named only).
        let made = with_translations_in(&sets, &any, &[program("compute", "aa", true)], |_, _| None::<()>, || true);
        assert_eq!((made, take_own()), (None, false));
        assert_eq!(asked.borrow().len(), 2, "each asked once");
        assert!(lock(&sets).is_empty() && !any.load(Ordering::Relaxed));
    }

    #[test]
    fn no_retry_once_the_device_is_gone_and_nothing_kept_of_a_pipeline_refused_both_ways() {
        let (sets, any, asked) = (Mutex::new(Vec::new()), AtomicBool::new(false), Asked::default());
        let shaders = [program("compute", "aa", true)];
        let made = with_translations_in(&sets, &any, &shaders, driver(&asked, DXGI_ERROR_DEVICE_REMOVED, |_| true), || false);
        assert_eq!((made, asked.borrow().len()), (None, 1));
        asked.borrow_mut().clear();
        let made = with_translations_in(&sets, &any, &shaders, driver(&asked, E_INVALIDARG, |_| true), || false);
        assert_eq!((made, asked.borrow().len(), take_own()), (None, 2, false));
        assert!(lock(&sets).is_empty(), "the replacement stays in use for its other pipelines");
    }

    /// Only a pipeline refused for what it is, both ways where it has a replacement, is told as one the host refuses.
    #[test]
    fn a_pipeline_is_told_refused_only_for_what_it_is() {
        let (sets, any) = (Mutex::new(Vec::new()), AtomicBool::new(false));
        let ask = |replaced: bool, code: HRESULT, refuses: fn(&[Arc<Shader>]) -> bool| {
            lock(&sets).clear();
            any.store(false, Ordering::Relaxed);
            let asked = Asked::default();
            let _ = with_translations_in(&sets, &any, &[program("pixel", "aa", replaced)], driver(&asked, code, refuses), || false);
            take_described()
        };
        assert!(ask(false, E_INVALIDARG, |_| true));
        assert!(!take_described(), "told once");
        assert!(ask(true, E_INVALIDARG, |_| true), "refused both ways");
        assert!(!ask(true, E_INVALIDARG, any_replaced), "made as translated");
        assert!(!ask(false, E_INVALIDARG, |_| false), "made");
        assert!(!ask(false, E_OUTOFMEMORY, |_| true), "a shortage passes");
        assert!(!ask(false, DXGI_ERROR_DEVICE_REMOVED, |_| true), "the device is gone");
        // The one before does not speak for the next.
        let asked = Asked::default();
        let _ = with_translations_in(&sets, &any, &[program("pixel", "aa", false)], driver(&asked, E_INVALIDARG, |_| true), || false);
        let _ = with_translations_in(&sets, &any, &[program("pixel", "bb", false)], driver(&asked, E_INVALIDARG, |_| false), || false);
        assert!(!take_described());
    }

    /// A shortage of memory is told as that, and only where nothing was made in the end.
    #[test]
    fn a_pipeline_not_made_for_want_of_memory_is_told_so() {
        let (sets, any) = (Mutex::new(Vec::new()), AtomicBool::new(false));
        let ask = |replaced: bool, code: HRESULT, refuses: fn(&[Arc<Shader>]) -> bool| {
            lock(&sets).clear();
            any.store(false, Ordering::Relaxed);
            let asked = Asked::default();
            let _ = with_translations_in(&sets, &any, &[program("pixel", "aa", replaced)], driver(&asked, code, refuses), || false);
            take_short()
        };
        assert!(ask(false, E_OUTOFMEMORY, |_| true));
        assert!(!take_short(), "told once");
        assert!(ask(true, E_OUTOFMEMORY, |_| true), "as translated too");
        assert!(!ask(true, E_OUTOFMEMORY, any_replaced), "made as translated");
        assert!(!ask(false, E_INVALIDARG, |_| true), "refused for what it is");
        assert!(!ask(false, E_OUTOFMEMORY, |_| false), "made");
        // The one before does not speak for the next.
        let asked = Asked::default();
        let _ = with_translations_in(&sets, &any, &[program("pixel", "aa", false)], driver(&asked, E_OUTOFMEMORY, |_| true), || false);
        let _ = with_translations_in(&sets, &any, &[program("pixel", "bb", false)], driver(&asked, E_OUTOFMEMORY, |_| false), || false);
        assert!(!take_short());
    }

    /// The translation's blob is kept from an earlier run: its creation is passed over, and that is no refusal.
    #[test]
    fn a_translation_passed_over_for_its_blob_counts_as_made() {
        let (sets, any, passed) = (Mutex::new(Vec::new()), AtomicBool::new(false), Cell::new(false));
        let made = with_translations_in(
            &sets,
            &any,
            &[program("compute", "aa", true)],
            |shaders, refused| {
                if any_replaced(shaders) {
                    *refused = Some(E_INVALIDARG.into());
                } else {
                    passed.set(true);
                }
                None::<()>
            },
            || passed.get(),
        );
        assert_eq!((made, take_own(), lock(&sets).len()), (None, true, 1));
    }

    /// Of a pipeline with two replacements refused, neither is known to be at fault: each stays in use without the
    /// other.
    #[test]
    fn two_replacements_refused_together_stay_in_use_apart() {
        let (sets, any, asked) = (Mutex::new(Vec::new()), AtomicBool::new(false), Asked::default());
        let (vertex, pixel) = (program("vertex", "aa", true), program("pixel", "bb", true));
        let mut make = driver(&asked, E_INVALIDARG, |shaders| replaced(shaders).count() == 2);
        assert_eq!(with_translations_in(&sets, &any, &[vertex.clone(), pixel.clone()], &mut make, || false), Some(2));
        let other = program("pixel", "cc", false);
        assert_eq!(with_translations_in(&sets, &any, &[vertex.clone(), other], &mut make, || false), Some(3));
        assert!(!take_own());
        assert_eq!(with_translations_in(&sets, &any, &[vertex, pixel], &mut make, || false), Some(4));
        drop(make);
        let replaced: Vec<Vec<bool>> = asked.borrow().iter().map(|a| a.iter().map(|p| p.1).collect()).collect();
        assert_eq!(replaced, [vec![true, true], vec![false, false], vec![true, false], vec![false, false]]);
    }
}

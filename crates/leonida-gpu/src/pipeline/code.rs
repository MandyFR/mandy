//! The host code of the translated programs, let go once their pipelines are made (`LEONIDA_FREE_SHADER_CODE`, on; `0`:
//! kept for the whole run, as before).
//!
//! A translation's code is needed to make a pipeline, and to name its blob; nothing reads it after. The programs the
//! game makes at its start have some hundreds of megabytes of it, and it stayed in memory for the rest of the run. Once
//! no pipeline has been waiting to be made for a while ([`Rest`]) it is let go: the shader cache holds it on disk, and a
//! pipeline that comes later has it read from there again, for as long as it is being made. What the bindings, the draws
//! and the counts read of a translation stays.
//!
//! What comes back must be what went: it is told by its hash. (A replacement's code is not in the cache, and stays.)
//!
//! Adapted: see docs/credits.md.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{Form, KEPT, SHADERS, Shader, Translated};

/// A translation's code, in memory or in the shader cache alone.
pub(crate) struct Code(Mutex<Held>);

enum Held {
    Here(Arc<Vec<u8>>),
    /// Its hash.
    Away([u8; 32]),
}

impl Default for Code {
    fn default() -> Self {
        Self::of(Vec::new())
    }
}

impl Code {
    pub(super) fn of(code: Vec<u8>) -> Self {
        Self(Mutex::new(Held::Here(Arc::new(code))))
    }

    /// The code: the one held, else what `read` gives where it is the code let go. What was read is not held again.
    fn get(&self, read: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Arc<Vec<u8>>, String> {
        let hash = match &*self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            Held::Here(code) => return Ok(code.clone()),
            Held::Away(hash) => *hash,
        };
        // (Not under the lock: other pipelines of the program read it too.)
        let code = read()?;
        if blake3::hash(&code) != hash {
            return Err("its translation is not the one its bindings were made from".to_owned());
        }
        Ok(Arc::new(code))
    }

    /// Lets the code go: its bytes, none where it is away already.
    fn let_go(&self) -> Option<u64> {
        let mut held = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let Held::Here(code) = &*held else { return None };
        let (bytes, hash) = (code.len() as u64, *blake3::hash(code).as_bytes());
        *held = Held::Away(hash);
        Some(bytes)
    }
}

/// The codes read from the cache again since the start.
static READ_AGAIN: AtomicU64 = AtomicU64::new(0);

impl Shader {
    /// The code of its program's translation in the form `form`, for as long as it is held here.
    pub(crate) fn code(&self, form: Form) -> Option<Arc<Vec<u8>>> {
        let read = || {
            READ_AGAIN.fetch_add(1, Relaxed);
            crate::shader_cache::host_shader_as(form, &self.container).map(|host| host.dxil)
        };
        match self.translation(form)?.code.get(read) {
            Ok(code) => Some(code),
            Err(e) => {
                tracing::warn!(
                    stage = self.stage,
                    hash = %self.hash,
                    error = %e,
                    "shader: its code could not be read again, this pipeline's draws are dropped (LEONIDA_FREE_SHADER_CODE=0 keeps it)"
                );
                None
            }
        }
    }

    /// Lets go of what the cache gives back: how many codes, and their bytes.
    pub(super) fn let_code_go(&self) -> (u64, u64) {
        let mut gone = (0, 0);
        if self.container.is_empty() {
            return gone;
        }
        for form in [Form::Plain, Form::QuadMasked, Form::Unpacked, Form::QuadMaskedUnpacked] {
            let Some(Some(t)) = self.cell(form).get() else { continue };
            if t.replaced {
                continue;
            }
            if let Some(bytes) = t.code.let_go() {
                gone = (gone.0 + 1, gone.1 + bytes);
                if form == Form::Plain {
                    KEPT[3].fetch_sub(bytes, Relaxed);
                }
            }
        }
        gone
    }
}

impl Translated {
    /// Its code in a place of its own, from which it may go.
    pub(super) fn apart(mut self) -> Self {
        self.code = Code::of(std::mem::take(&mut self.host.dxil));
        self
    }
}

/// How long no pipeline must have been waiting to be made, before the code goes.
const QUIET: Duration = Duration::from_secs(20);
/// And how long after that the programs met since are looked at.
const AGAIN: Duration = Duration::from_secs(300);

/// When the code may go: asked now and then by the thread that watches the pipelines' queue.
#[derive(Default)]
pub(super) struct Rest {
    quiet_since: Option<Instant>,
    last: Option<Instant>,
}

impl Rest {
    /// Whether the code goes at `now`, with `waiting` pipelines not made yet.
    fn due(&mut self, now: Instant, waiting: bool) -> bool {
        if waiting {
            self.quiet_since = None;
            return false;
        }
        let quiet = now - *self.quiet_since.get_or_insert(now) >= QUIET;
        let due = quiet && self.last.is_none_or(|last| now - last >= AGAIN);
        if due {
            self.last = Some(now);
        }
        due
    }

    pub(super) fn look(&mut self, waiting: bool) {
        if wanted() && self.due(Instant::now(), waiting) {
            let_go();
        }
    }
}

/// Whether the code goes at all: it is asked for, and the cache on disk kept every translation (it is off, or the disk is
/// full, and each would have to be made again).
fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_FREE_SHADER_CODE") && crate::shader_cache::kept() > 0)
        && crate::disk::refused().is_none()
}

fn let_go() {
    let shaders: Vec<Arc<Shader>> = {
        let shaders = SHADERS.lock().unwrap_or_else(|e| e.into_inner());
        shaders.iter().flat_map(|of| of.values().cloned()).collect()
    };
    let began = Instant::now();
    let (codes, bytes) = shaders.iter().map(|s| s.let_code_go()).fold((0, 0), |all, of| (all.0 + of.0, all.1 + of.1));
    if codes > 0 {
        tracing::info!(
            codes,
            mb = format_args!("{:.1}", bytes as f64 / 1e6),
            ms = began.elapsed().as_millis() as u64,
            read_again_so_far = READ_AGAIN.load(Relaxed),
            "shaders: the translated code whose pipelines are made is let go; a pipeline that comes later reads it from the \
             shader cache (LEONIDA_FREE_SHADER_CODE=0 keeps it in memory)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_let_go_comes_back_as_it_was_or_not_at_all() {
        let code = Code::of(vec![7; 100]);
        let unread = || panic!("read while it is here");
        assert_eq!(*code.get(unread).unwrap(), [7; 100]);
        // One a pipeline is being made with outlives the letting go.
        let in_use = code.get(unread).unwrap();
        assert_eq!((code.let_go(), code.let_go()), (Some(100), None));
        assert_eq!(*in_use, [7; 100]);
        for _ in 0..2 {
            assert_eq!(*code.get(|| Ok(vec![7; 100])).unwrap(), [7; 100]);
        }
        assert!(code.get(|| Ok(vec![8; 100])).unwrap_err().contains("not the one"));
        assert_eq!(code.get(|| Err("no such file".to_owned())).unwrap_err(), "no such file");
        assert_eq!(code.let_go(), None);
    }

    #[test]
    fn code_goes_when_no_pipeline_waits_for_a_while() {
        let (mut rest, start) = (Rest::default(), Instant::now());
        let at = |s| start + Duration::from_secs(s);
        assert!(!rest.due(at(0), true) && !rest.due(at(1), false) && !rest.due(at(20), false));
        assert!(rest.due(at(21), false));
        assert!(!rest.due(at(22), false) && !rest.due(at(320), false));
        // Others came: what they brought goes once they are made.
        assert!(!rest.due(at(400), true) && !rest.due(at(401), false));
        assert!(rest.due(at(421), false) && !rest.due(at(422), false));
    }
}

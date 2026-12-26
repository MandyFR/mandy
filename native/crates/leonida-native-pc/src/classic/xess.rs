// The end of the module that has the usual engine's way with Intel's library (`classic/modules.rs`, made by `build.rs`): a context as
// `render/xess.rs` uses it.

/// Contexts of the library's made and gone since the start.
static CREATED: AtomicU64 = AtomicU64::new(0);
static DESTROYED: AtomicU64 = AtomicU64::new(0);

/// A context of the library's for pictures of one size. Whoever records with it keeps it until the card is through with that.
#[derive(Clone)]
pub struct Upscaler(Arc<Runtime>);

impl Upscaler {
    /// `flags`: what the engine says of its pictures (`ffx_upscale.h`), `render` and `output` the sizes. The library makes its programs meanwhile.
    pub fn new(flags: u32, render: [u32; 2], output: [u32; 2]) -> Result<Upscaler, String> {
        let api = API.get().filter(|_| ready()).ok_or("the library is not loaded")?;
        let host = crate::classic::host::host().ok_or("there is no card")?;
        Runtime::make(api, host.device.as_raw(), flags, render, output).map(|made| Upscaler(Arc::new(made)))
    }

    /// Whether it takes pictures of these sizes.
    pub fn takes(&self, given: &Given) -> bool {
        self.0.takes(given)
    }

    /// Records one. `textures`: the picture, how it moved, its depth, and where it goes, each as the library reads and writes them.
    pub fn record(&self, list: *mut c_void, textures: [*mut c_void; 4], given: &Given) -> Result<(), String> {
        self.0.record(list, textures, given, Instant::now()).map(|_| ())
    }
}

use super::*;
use std::sync::atomic::AtomicI32;

/// What the library of the tests was called with, and what it answers.
static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static EXECUTES: AtomicI32 = AtomicI32::new(SUCCESS);
static INITIALISES: AtomicI32 = AtomicI32::new(SUCCESS);

fn called(what: String) -> i32 {
    CALLS.lock().unwrap_or_else(|e| e.into_inner()).push(what);
    SUCCESS
}

fn calls_since() -> Vec<String> {
    std::mem::take(&mut *CALLS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// One test with the library of the tests at a time.
fn fake() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    EXECUTES.store(SUCCESS, Relaxed);
    INITIALISES.store(SUCCESS, Relaxed);
    calls_since();
    one
}

unsafe extern "C" fn create_fake(_: *mut c_void, out: *mut Handle) -> i32 {
    // SAFETY: the caller's room for the answer.
    unsafe { out.write(8 as Handle) };
    called("create".into())
}
unsafe extern "C" fn destroy_fake(_: Handle) -> i32 {
    called("destroy".into())
}
unsafe extern "C" fn init_fake(_: Handle, params: *const InitParams) -> i32 {
    // SAFETY: the caller's parameters.
    let p = unsafe { &*params };
    called(format!("init {} {:#x} {:?}", p.quality, p.flags, p.output));
    INITIALISES.load(Relaxed)
}
unsafe extern "C" fn execute_fake(_: Handle, list: *mut c_void, params: *const ExecuteParams) -> i32 {
    // SAFETY: the caller's parameters.
    let p = unsafe { &*params };
    let textures = [p.colour, p.vectors, p.depth, p.output].map(|t| t as usize);
    called(format!("execute {} {textures:?} {:?} {:?} reset {}", list as usize, p.jitter, p.input, p.reset_history));
    EXECUTES.load(Relaxed)
}
/// Intel's ranges, as its guide has them: from the ratio of the setting to the whole output; the native one its size.
unsafe extern "C" fn sizes_fake(
    _: Handle,
    output: *const [u32; 2],
    quality: i32,
    best: *mut [u32; 2],
    least: *mut [u32; 2],
    most: *mut [u32; 2],
) -> i32 {
    let ratio = match quality {
        106 => 1.0,
        105 => 1.3,
        104 => 1.5,
        103 => 1.7,
        102 => 2.0,
        101 => 2.3,
        _ => 3.0,
    };
    // SAFETY: the caller's sizes.
    unsafe {
        let size = (*output).map(|side| (f64::from(side) / ratio).round() as u32);
        best.write(size);
        least.write(size);
        most.write(*output);
    }
    SUCCESS
}
unsafe extern "C" fn scale_fake(_: Handle, x: f32, y: f32) -> i32 {
    called(format!("scale {x} {y}"))
}
unsafe extern "C" fn exposure_fake(_: Handle, by: f32) -> i32 {
    called(format!("exposure {by}"))
}
unsafe extern "C" fn logging_fake(_: Handle, _: i32, _: LogFn) -> i32 {
    SUCCESS
}
unsafe extern "C" fn driver_fake(_: Handle) -> i32 {
    SUCCESS
}

static FAKE: Api = Api {
    create: create_fake,
    destroy: destroy_fake,
    init: init_fake,
    execute: execute_fake,
    sizes: sizes_fake,
    set_scale: scale_fake,
    set_exposure: exposure_fake,
    set_logging: logging_fake,
    driver: driver_fake,
};

/// The title's create flags: HDR, inverted depth, automatic exposure.
const TITLE: u32 = 0x29;

fn given(render: [u32; 2], upscale: [u32; 2]) -> Given {
    Given { jitter: [0.25, -0.125], vectors_scale: [1.0, 1.0], render, upscale, pre_exposure: 1.0, reset: false }
}

fn made(flags: u32, render: [u32; 2], output: [u32; 2]) -> Result<Runtime, String> {
    Runtime::make(&FAKE, null_mut(), flags, render, output)
}

#[test]
fn a_context_is_made_with_the_setting_whose_sizes_hold_the_titles() {
    let _one = fake();
    let quality = |render, output| {
        drop(made(TITLE, render, output).unwrap());
        calls_since().iter().find_map(|c| c.strip_prefix("init ").map(|c| c.split(' ').next().unwrap().to_owned())).unwrap()
    };
    // The menu's modes at 2560 x 1440, each side to the title's 16.
    let shown = [2560, 1440];
    for (render, setting) in [
        ([2560, 1440], "106"),
        ([1968, 1104], "104"),
        ([1712, 960], "104"),
        ([1488, 832], "102"),
        ([1280, 720], "102"),
        ([864, 480], "100"),
    ] {
        assert_eq!(quality(render, shown), setting, "{render:?}");
    }
    // Native at 1080 lines is 1072 of them: not the output's size, which the native setting asks.
    assert_eq!(quality([1920, 1072], [1920, 1080]), "105");
    // Smaller than all it takes: said, and nothing of it is left.
    let none = made(TITLE, [320, 176], shown).err().unwrap();
    assert!(none.contains("320x176"), "{none}");
    assert_eq!(calls_since(), ["create", "destroy"]);
}

#[test]
fn a_context_not_initialised_is_destroyed_and_says_why() {
    let _one = fake();
    INITIALISES.store(-5, Relaxed);
    let why = made(TITLE, [1280, 720], [2560, 1440]).err().unwrap();
    assert!(why.contains("not enough memory"), "{why}");
    assert_eq!(calls_since(), ["create", "init 102 0x102 [2560, 1440]", "destroy"]);
    // A warning is not a failure.
    INITIALISES.store(OLD_DRIVER, Relaxed);
    assert!(made(TITLE, [1280, 720], [2560, 1440]).is_ok());
}

#[test]
fn the_titles_flags_become_intels() {
    assert_eq!(init_flags(TITLE), INVERTED_DEPTH | ENABLE_AUTOEXPOSURE);
    // An LDR colour has no exposure to find.
    assert_eq!(init_flags(crate::fsr::DEPTH_INVERTED | 1 << 5), INVERTED_DEPTH | LDR_INPUT_COLOR);
    assert_eq!(
        init_flags(FFX_HDR | crate::fsr::DISPLAY_RESOLUTION_MV | crate::fsr::MV_JITTERED),
        HIGH_RES_MV | JITTERED_MV | ENABLE_AUTOEXPOSURE
    );
}

#[test]
fn a_frame_is_recorded_with_what_the_title_gives() {
    let _one = fake();
    let runtime = made(TITLE, [1712, 960], [2560, 1440]).unwrap();
    calls_since();
    let now = Instant::now();
    let mut frame = given([1712, 960], [2560, 1440]);
    frame.pre_exposure = 0.5;
    let textures = [1, 2, 3, 4].map(|t| t as *mut c_void);
    let step = |frame: &Given, at: Duration| {
        let reset = runtime.record(9 as *mut c_void, textures, frame, now + at);
        (reset, calls_since())
    };
    let ms = Duration::from_millis;
    // The first: all is said, and the history starts.
    assert_eq!(
        step(&frame, ms(0)),
        (
            Ok(true),
            vec![
                "scale 1 1".to_owned(),
                "exposure 2".to_owned(),
                "execute 9 [1, 2, 3, 4] [0.25, -0.125] [1712, 960] reset 1".to_owned(),
            ]
        )
    );
    // The next: only what changed.
    let (reset, calls) = step(&frame, ms(16));
    assert_eq!((reset, calls.len()), (Ok(false), 1));
    frame.vectors_scale = [-1.0, 0.5];
    assert_eq!(step(&frame, ms(32)).1[0], "scale -1 0.5");
    // The title's reset, and a history over a second old.
    frame.reset = true;
    assert_eq!(step(&frame, ms(48)).0, Ok(true));
    frame.reset = false;
    assert_eq!(step(&frame, ms(64)).0, Ok(false));
    assert_eq!(step(&frame, ms(1100)).0, Ok(true));
    // A frame that failed leaves no history to go on from.
    EXECUTES.store(-4, Relaxed);
    let (failed, _) = step(&frame, ms(1116));
    assert!(failed.unwrap_err().contains("an argument it does not take"));
    EXECUTES.store(SUCCESS, Relaxed);
    assert_eq!(step(&frame, ms(1132)).0, Ok(true));
}

#[test]
fn the_jitter_stays_within_half_a_pixel_and_keeps_its_sign() {
    assert_eq!(bounded_jitter([-0.25, 0.375]), [-0.25, 0.375]);
    assert_eq!(bounded_jitter([0.5, -0.5]), [0.5, -0.5]);
    assert_eq!(bounded_jitter([-0.75, 30.0]), [-0.5, 0.5]);
    assert_eq!(bounded_jitter([f32::NAN, f32::INFINITY]), [0.0; 2]);
    // As the library gets it.
    let _one = fake();
    let runtime = made(TITLE, [1712, 960], [2560, 1440]).unwrap();
    calls_since();
    let mut frame = given([1712, 960], [2560, 1440]);
    frame.jitter = [2.0, -0.125];
    runtime.record(null_mut(), [null_mut(); 4], &frame, Instant::now()).unwrap();
    assert!(calls_since().iter().any(|c| c.contains("[0.5, -0.125]")));
}

#[test]
fn an_output_takes_a_picture_no_larger_than_itself() {
    let output = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 2560,
        Height: 1440,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    assert!(covers(&output, [2560, 1440]) && covers(&output, [1920, 1080]));
    assert!(!covers(&output, [2561, 1440]) && !covers(&output, [2560, 1441]) && !covers(&output, [0, 1440]));
    assert!(!covers(&D3D12_RESOURCE_DESC { Flags: Default::default(), ..output }, [2560, 1440]));
}

fn context(runtime: Runtime, render: [u32; 2], output: [u32; 2]) -> Context {
    let title = Described { flags: TITLE, max_render: render, max_upscale: output, version: None };
    Context { title, runtime: Mutex::new(Some(Arc::new(runtime))) }
}

#[test]
fn a_context_is_made_again_only_for_sizes_the_one_there_does_not_take() {
    let _one = fake();
    let (render, output) = ([1712, 960], [2560, 1440]);
    let ctx = context(made(TITLE, render, output).unwrap(), render, output);
    calls_since();
    let never = |_, _, _| -> Result<Runtime, String> { panic!("one is there") };
    // Down to its least, and up: the title's own dynamic resolution.
    for render in [render, [2000, 1125], [1707, 960]] {
        assert!(ctx.runtime_for(&given(render, output), never).is_ok(), "{render:?}");
    }
    // Under it: another, while a list still holds the first.
    let held = ctx.runtime_for(&given(render, output), never).unwrap();
    let wider = ctx.runtime_for(&given([1280, 720], output), made).unwrap();
    assert_eq!(calls_since(), ["create", "init 102 0x102 [2560, 1440]"]);
    drop(held);
    assert_eq!(calls_since(), ["destroy"]);
    // And it takes the sizes of the first.
    assert!(Arc::ptr_eq(&wider, &ctx.runtime_for(&given(render, output), never).unwrap()));
    // Given up: the lists' share is the last.
    ctx.leave();
    assert_eq!(calls_since(), [""; 0]);
    drop(wider);
    assert_eq!(calls_since(), ["destroy"]);
    assert!(ctx.runtime_for(&given(render, output), never).is_err());
}

#[test]
fn a_dispatch_that_recorded_nothing_starts_the_history_anew() {
    let _one = fake();
    let (render, output) = ([1280, 720], [2560, 1440]);
    let ctx = context(made(TITLE, render, output).unwrap(), render, output);
    let frame = given(render, output);
    let runtime = ctx.runtime_for(&frame, made).unwrap();
    let now = Instant::now();
    let step = || runtime.record(null_mut(), [null_mut(); 4], &frame, now).unwrap();
    assert!(step());
    assert!(!step());
    ctx.missed();
    assert!(step());
}

#[test]
fn the_library_is_looked_for_where_it_is_asked_for_then_beside_the_game() {
    let dir = tempfile_dir("places");
    let (asked, exe) = (dir.join("asked"), dir.join("bin"));
    let folders = || places(Some(asked.clone()), Some(exe.clone()));
    assert_eq!(folders(), [asked.clone(), exe.join("xess"), exe.clone()]);
    assert_eq!(places(None, Some(exe.clone())), [exe.join("xess"), exe.clone()]);
    std::fs::create_dir_all(&asked).unwrap();
    std::fs::create_dir_all(exe.join("xess")).unwrap();
    assert_eq!(found_in(&folders()), None);
    std::fs::write(exe.join(LIBRARY), b"").unwrap();
    assert_eq!(found_in(&folders()), Some(exe.join(LIBRARY)));
    // The folder asked for has the frame generation's files alone: the next one counts.
    std::fs::write(asked.join("libxess_fg.dll"), b"").unwrap();
    std::fs::write(exe.join("xess").join(LIBRARY), b"").unwrap();
    assert_eq!(found_in(&folders()), Some(exe.join("xess").join(LIBRARY)));
    std::fs::write(asked.join(LIBRARY), b"").unwrap();
    assert_eq!(found_in(&folders()), Some(asked.join(LIBRARY)));
    std::fs::remove_dir_all(&dir).unwrap();
}

fn tempfile_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("leonida-xess-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_library_is_loaded_once_and_looked_for_again_only_where_its_file_lacked() {
    let mut stand = Stand::NotAsked;
    assert!(begins(&mut stand, || panic!("not looked for ahead")));
    assert_eq!(stand, Stand::Loading);
    assert!(!begins(&mut stand, || true), "one load at a time");
    let mut stand = Stand::NoFile;
    assert!(!begins(&mut stand, || false));
    assert_eq!(stand, Stand::NoFile);
    assert!(begins(&mut stand, || true), "installed since");
    for mut stand in [Stand::Ready, Stand::Refused("no".into())] {
        assert!(!begins(&mut stand, || true));
    }
}

#[test]
fn a_file_that_is_no_library_of_intels_is_refused_with_its_name() {
    let dir = tempfile_dir("refused");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(LIBRARY);
    std::fs::write(&file, b"not a library").unwrap();
    assert!(crate::slfg::authenticode(&file).is_err(), "no signature");
    let why = calls(&file).err().expect("not loaded");
    assert!(why.contains(LIBRARY) && why.contains("did not load"), "{why}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_menu_says_why_xess_does_not_answer() {
    assert_eq!(said_of(&Stand::Ready), None);
    let said = said_of(&Stand::NoFile).unwrap();
    assert!(said.contains(LIBRARY), "{said}");
    let said = said_of(&Stand::Refused("this card is not supported".into())).unwrap();
    assert!(said.contains("this card is not supported"), "{said}");
    assert_ne!(said_of(&Stand::Loading), said_of(&Stand::NoFile));
}

mod on_cards;

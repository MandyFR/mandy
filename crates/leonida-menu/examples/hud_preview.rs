//! Paints what F3 shows, the pill and the panel (`leonida_menu::hud`), with made-up numbers and saves each as a PNG with
//! its see-through ground, to look at it without the game:
//! `cargo run -p leonida-menu --example hud_preview -- <folder> [height] [language]`.

use leonida_menu::embedded::Embedded;
use leonida_menu::hud::{self, Fg, FgOff, FgRun, Kinds, Limit, Making, PanelData, PillData, Ram, Tech, Up};
use leonida_menu::style::{Canvas, Type};

/// The picture as a PNG, its colours no longer multiplied by their alpha.
fn save(c: &Canvas, path: &std::path::Path) {
    let straight = |p: &[u8]| {
        let a = u32::from(p[3]);
        let un = |v: u8| ((u32::from(v) * 255 + a / 2) / a.max(1)).min(255) as u8;
        [un(p[0]), un(p[1]), un(p[2]), p[3]]
    };
    let px: Vec<u8> = c.px.chunks_exact(4).flat_map(straight).collect();
    let png = leonida_menu::png::encode(c.w as u32, c.h as u32, 4, c.w as usize * 4, &px);
    std::fs::write(path, png).expect("written");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let height: u32 = args.next().and_then(|h| h.parse().ok()).unwrap_or(1080);
    let lang = args.next().unwrap_or_else(|| "fr".into());
    leonida_core::i18n::set_language(Some(&lang));
    let say = leonida_core::i18n::text;
    let mut fonts = Type::new(Box::new(Embedded::new(leonida_menu::gdi::GdiSmooth)));

    let dlss = || Tech { family: "DLSS", version: Some([310, 9, 16, 0]) };
    let making = |running: FgRun, off: Option<FgOff>| Making {
        up: Up::Dlss(dlss(), false),
        mode: Some("menu.choice.quality"),
        neural: None,
        reconstruction: None,
        fg: Fg { running, off },
    };
    let two = || making(FgRun::Dlss(2, dlss()), None);
    let own = Making { up: Up::Own, mode: None, neural: None, reconstruction: None, fg: Fg { running: FgRun::Off, off: None } };
    // Frame times around 29 ms, with the small unevenness of a game and one hitch.
    let times = |ms: f32, hitch: f32| -> Vec<f32> {
        (0..700)
            .map(|i| {
                let t = i as f32;
                let uneven = (t * 0.9).sin() * 1.1 + (t * 2.3).sin() * 0.9 + (t * 0.13).sin() * 1.4;
                if i == 618 { hitch } else { ms * (1.0 + uneven * 0.03) }
            })
            .collect()
    };
    for (name, data) in [
        ("pastille", PillData { fps: 34.0, per: 2, making: two(), shaders_left: 0 }),
        ("pastille-simple", PillData { fps: 62.0, per: 1, making: own.clone(), shaders_left: 0 }),
        (
            "pastille-lente",
            PillData {
                fps: 24.0,
                per: 1,
                making: making(FgRun::Off, Some(FgOff::NoFocus)),
                shaders_left: 120,
            },
        ),
    ] {
        let c = hud::paint_pill(&data, height, say, &mut fonts);
        println!("{name} {}x{}", c.w, c.h);
        save(&c, &folder.join(format!("{name}.png")));
    }
    let usual = PanelData {
        engine: "f3.engine.native",
        fps: 34.0,
        per: 2,
        limit: Some(Limit::Card),
        processor: Some(0.46),
        card: Some(0.97),
        shaders_left: 0,
        times: times(29.4, 41.0),
        latency: Some(41.6),
        vram: Some((6_560, 7_170)),
        kinds: Some(Kinds { textures: 2_900, drawn: 1_350, buffers: 1_100, rays: 420 }),
        ram: Some(Ram { game: 13_700, free: 9_500, total: 32_400 }),
        longest: Some(76.4),
        pipelines: Some(3_916),
        preset: "Series X",
        render: Some([1706, 960]),
        output: [2560, 1440],
        making: two(),
        ray_tracing: true,
    };
    let plain = PanelData {
        engine: "f3.engine.stable",
        fps: 62.0,
        per: 1,
        limit: Some(Limit::Processor),
        processor: Some(0.71),
        card: Some(0.64),
        times: times(16.1, 17.0),
        latency: None,
        vram: Some((9_300, 14_900)),
        kinds: Some(Kinds { textures: 4_800, drawn: 1_700, buffers: 1_500, rays: 400 }),
        longest: Some(22.0),
        pipelines: Some(12_480),
        preset: "Series S",
        render: None,
        making: own,
        ..usual.clone()
    };
    let worst = PanelData {
        fps: 18.0,
        per: 1,
        shaders_left: 120,
        times: times(55.0, 170.0),
        latency: Some(41.6),
        vram: Some((7_300, 7_170)),
        // (No rays are traced here, and the longest frame of the minute was longer than those of the curve.)
        kinds: Some(Kinds { textures: 3_700, drawn: 1_500, buffers: 1_200, rays: 0 }),
        longest: Some(240.0),
        pipelines: Some(1_204),
        making: Making { neural: Some(false), ..making(FgRun::Off, Some(FgOff::NeedsUpscaler)) },
        ram: Some(Ram { game: 11_300, free: 1_430, total: 16_200 }),
        render: Some([2560, 1440]),
        output: [3840, 2160],
        ray_tracing: false,
        ..usual.clone()
    };
    for (name, data) in [("panneau", usual), ("panneau-simple", plain), ("panneau-pire", worst)] {
        let started = std::time::Instant::now();
        let c = hud::paint_panel(&data, height, say, &mut fonts);
        println!("{name} {}x{} painted in {:?}", c.w, c.h, started.elapsed());
        save(&c, &folder.join(format!("{name}.png")));
    }
    println!("at {:?}", hud::corner((height * 16 / 9, height)));
}

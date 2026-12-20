//! Paints the F3 pill and panel (`leonida_menu::hud`) over a made-up
//! backdrop with made-up numbers and saves a PNG, to look at the layout
//! without the game: `cargo run -p leonida-menu --example hud_preview -- <out.png> [height]`.

use leonida_menu::hud::{self, Chip, Graph, Line, PanelData, PillData, Section, Tile};
use leonida_menu::settings::{
    ButtonKind, Detail, Device, Entry, Impact, Mark, MenuView, Setting, Tone,
};
use leonida_menu::style::{Canvas, Type, colour};

fn backdrop(width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let t = y as f32 / height as f32;
            let u = x as f32 / width as f32;
            let c = if t < 0.55 {
                [
                    (90.0 + 80.0 * t) as u8,
                    (110.0 + 60.0 * t) as u8,
                    (130.0 - 30.0 * u) as u8,
                ]
            } else {
                [(90.0 + 40.0 * u) as u8, (95.0 + 20.0 * t) as u8, 70]
            };
            rgb.extend(c);
        }
    }
    rgb
}

fn lay(rgb: &mut [u8], width: u32, c: &Canvas, (left, top): (i32, i32)) {
    for y in 0..c.h {
        for x in 0..c.w {
            let p = c.at(x, y);
            let at = (((top + y) as u32 * width + (left + x) as u32) * 3) as usize;
            if at + 3 > rgb.len() {
                continue;
            }
            for i in 0..3 {
                let under = u32::from(rgb[at + i]);
                rgb[at + i] =
                    (u32::from(p[i]) + under * (255 - u32::from(p[3])) / 255).min(255) as u8;
            }
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "hud-preview.png".into());
    let height: u32 = args.next().and_then(|h| h.parse().ok()).unwrap_or(1080);
    let width = height * 16 / 9;
    let mut fonts = Type::new(Box::new(leonida_menu::gdi::GdiSmooth));
    // `LEONIDA_LANGUAGE` as in the game.
    let lang = leonida_menu::i18n::current();
    let t = |s: &str| leonida_menu::i18n::tr(s).to_owned();
    let mut rgb = backdrop(width, height);
    let pill = PillData {
        fps: 32.0,
        per: 2,
        badges: vec![("DLSS 4 \u{b7} FG 2x".into(), Chip::Fg)],
        shaders_left: 0,
        lang,
    };
    let p = hud::paint_pill(&pill, height, &mut fonts);
    lay(&mut rgb, width, &p, hud::pill_origin(height));
    let warn = PillData {
        fps: 28.0,
        per: 1,
        badges: vec![("FSR 4".into(), Chip::Plain), ("FSR FG 4".into(), Chip::Fg)],
        shaders_left: 120,
        lang,
    };
    let p = hud::paint_pill(&warn, height, &mut fonts);
    lay(
        &mut rgb,
        width,
        &p,
        (
            hud::pill_origin(height).0,
            hud::pill_origin(height).1 + p.h + 10,
        ),
    );
    let row = |l: &str, v: &str, c| Line::Row(t(l), vec![(t(v), c)]);
    let data = PanelData {
        title: "Mandy".into(),
        build: "F3 \u{b7} main 30c6830".into(),
        tiles: vec![
            Tile {
                value: "32.4".into(),
                unit: "fps".into(),
                label: "30.8 ms \u{b7} worst 49 ms".into(),
                colour: colour::OK,
            },
            Tile {
                value: "30.6".into(),
                unit: "ms".into(),
                label: t("GPU busy"),
                colour: colour::TEXT,
            },
            Tile {
                value: "0.0".into(),
                unit: "ms".into(),
                label: t("waits for GPU"),
                colour: colour::TEXT,
            },
        ],
        sections: vec![
            Section {
                title: t("Picture"),
                lines: vec![
                    row("Console", "Series S", colour::TEXT),
                    row(
                        "Scene \u{2192} output",
                        "1280\u{d7}720 \u{2192} 1920\u{d7}1080",
                        colour::TEXT,
                    ),
                    row(
                        "Upscaler",
                        "DLSS 4 \u{b7} Quality \u{b7} preset K",
                        colour::PINK,
                    ),
                    row(
                        "Frame gen \u{b7} ray tracing",
                        "off \u{b7} off",
                        colour::TEXT,
                    ),
                    row("Draws \u{b7} dropped", "7,732 \u{b7} 0", colour::TEXT),
                ],
            },
            Section {
                title: t("Memory"),
                lines: vec![
                    row("VRAM", "11.1 / 13.1 GB", colour::WARN),
                    Line::Bar(0.85, colour::WARN),
                    row("Game RAM", "21.4 GB", colour::TEXT),
                    row("Free RAM", "4.3 / 31 GB", colour::TEXT),
                    row("RAM + page file left", "16.2 GB", colour::TEXT),
                ],
            },
            Section {
                title: t("CPU and shaders"),
                lines: vec![
                    row("CPU game \u{b7} PC", "76% \u{b7} 93%", colour::TEXT),
                    row("Shaders", "ready", colour::OK),
                ],
            },
        ],
        graphs: ["FPS", "CPU", "RAM", "VRAM"]
            .iter()
            .enumerate()
            .map(|(i, l)| Graph {
                label: (*l).into(),
                values: (0..60)
                    .map(|x| 30.0 + ((x as f32 * 0.3 + i as f32).sin() * 4.0))
                    .collect(),
                colour: if i == 0 { colour::OK } else { colour::GRAPH },
                range: None,
            })
            .collect(),
        hardware: vec![
            "AMD Ryzen 7 9800X3D \u{b7} 16 threads".into(),
            "31 GB \u{b7} NVIDIA GeForce RTX 4070 Laptop GPU".into(),
        ],
        details: [
            "SUBMIT BUSY",
            "WAITS FOR GPU",
            "IDLE BEHIND US",
            "RECORDING",
            "P50",
            "P95",
            "P99",
            "PIPES PENDING",
            "COMMIT LEFT",
            "THIS PANEL",
        ]
        .iter()
        .map(|k| ((*k).into(), "1.2".into()))
        .collect(),
        lang,
    };
    let started = std::time::Instant::now();
    let c = hud::paint_panel(&data, height, &mut fonts);
    eprintln!("panel {}x{} painted in {:?}", c.w, c.h, started.elapsed());
    let m = (hud::panel::MARGIN * hud::scale(height)) as i32;
    lay(&mut rgb, width, &c, (width as i32 - c.w - m, m));
    std::fs::write(
        &out,
        leonida_menu::png::encode(width, height, 3, width as usize * 3, &rgb),
    )
    .expect("written");
    // The F1 menu, in a second picture.
    let mut rgb2 = backdrop(width, height);
    // The Quick page as `host/menu.rs` shows it on an RTX 4070 (12 GB) with a 2560x1440 screen: the preset (picked),
    // the rows it sets with their fps impact and their default's dot, the summary strip and the line over the buttons.
    let card = |label: &str,
                help: &str,
                values: &[&str],
                chosen: usize,
                default: usize,
                impact: Option<Impact>,
                disabled: &[usize]| {
        Entry::Setting(Setting {
            label: t(label),
            help: t(help),
            values: values.iter().map(|v| t(v)).collect(),
            chosen: Some(chosen),
            shown: t(values[chosen]),
            mark: Mark::Restart,
            changed: false,
            disabled: (0..values.len()).map(|k| disabled.contains(&k)).collect(),
            impact,
            default: Some(default),
        })
    };
    let pad = std::env::args().nth(3).is_some_and(|a| a == "pad");
    let presets = ["Auto", "Performance", "Balanced", "Quality", "Custom"];
    let high = Some(Impact::High);
    let mut preset = card(
        "Preset",
        "One choice sets the rows below for this card.",
        &presets,
        0,
        0,
        high,
        &[4],
    );
    if let Entry::Setting(p) = &mut preset {
        p.default = None;
    }
    // What `host/menu.rs`'s `describe` writes for each preset on that PC.
    let what = |p: &str, output: &str, rays: &str| {
        let fg = leonida_menu::i18n::trf("frame generation: {choice}", &[("choice", "DLSS 2x")]);
        let rt = leonida_menu::i18n::trf("ray tracing: {choice}", &[("choice", &t(rays))]);
        let w = format!("Series S, DLSS {}, {fg}, {output}, {rt}", t("Performance"));
        leonida_menu::i18n::trf("{preset}: {what}", &[("preset", &t(p)), ("what", &w)])
    };
    let view = MenuView {
        pages: ["Quick", "Picture", "Interface", "Advanced"]
            .iter()
            .map(|p| t(p))
            .collect(),
        page: 0,
        lead: t("The preset sets the rows below. Change one by hand and it becomes Custom."),
        note: None,
        entries: vec![
            preset,
            card(
                "Console profile",
                "Series S: lighter, for 8 GB cards. Series X: sharper, more memory.",
                &["Series S", "Series X"],
                0,
                0,
                high,
                &[],
            ),
            card(
                "Upscaling",
                "Who enlarges the picture. Greyed choices do not run on this card. FSR 3.1 is slow on Series S.",
                &[
                    "DLSS",
                    "FSR 4 (AMD)",
                    "FSR 3.1 (game's own)",
                    "Simple resize",
                ],
                0,
                0,
                high,
                &[1],
            ),
            card(
                "Render resolution",
                "Share of the screen's lines the game draws; lower is faster.",
                &[
                    "Game's choice",
                    "Quality (67 %)",
                    "Balanced (60 %)",
                    "Performance (50 %)",
                    "Ultra performance (33 %)",
                    "75 %",
                    "DLAA, native (100 %, Series X)",
                ],
                0,
                0,
                high,
                &[],
            ),
            card(
                "Frame generation",
                "One at a time, NVIDIA's or AMD's. Greyed choices do not run on this card.",
                &[
                    "Off",
                    "NVIDIA \u{b7} DLSS 2x",
                    "NVIDIA \u{b7} DLSS 3x",
                    "NVIDIA \u{b7} DLSS 4x",
                    "NVIDIA \u{b7} DLSS 5x",
                    "NVIDIA \u{b7} DLSS 6x",
                    "NVIDIA \u{b7} Smooth Motion",
                    "AMD \u{b7} FSR 3",
                    "AMD \u{b7} FSR 4",
                    "AMD \u{b7} FSR auto",
                ],
                1,
                0,
                high,
                &[2, 3, 4, 5, 8],
            ),
            card(
                "Output resolution",
                "The size of the picture the game makes for the screen. Auto: your screen's size. Native: the console's own. The render resolution is a part of it. Applies at the next start: the game makes its window once.",
                &[
                    "Auto (your screen: 2560x1440)",
                    "Native (console)",
                    "3840x2160",
                    "3440x1440",
                    "2560x1440",
                    "1920x1080",
                    "1664x936",
                    "1280x720",
                ],
                0,
                0,
                high,
                &[],
            ),
            card(
                "Ray tracing",
                "The game's rays on the card's ray-tracing cores. The one to use.",
                &["Off", "On"],
                0,
                0,
                high,
                &[],
            ),
        ],
        selected: Some(0),
        buttons: vec![
            (t("Reset"), ButtonKind::Warn),
            (t("Save for next start"), ButtonKind::Ghost),
            (t("Save and restart now"), ButtonKind::Primary),
        ],
        button: None,
        device: if pad { Device::Pad } else { Device::Keyboard },
        lang,
        detail: Some(Detail {
            title: t("Preset"),
            text: t(
                "One choice sets the console, upscaling, frame generation, output and ray tracing for this card. Greyed choices are never picked.",
            ),
            choices: presets.iter().map(|v| t(v)).collect(),
            chosen: Some(0),
            disabled: vec![false, false, false, false, true],
            default: None,
            status: vec![
                (
                    format!("\u{203a} {}", what("Auto", "2560x1440", "Off")),
                    Tone::Ok,
                ),
                (what("Performance", "1920x1080", "Off"), Tone::Info),
                (what("Balanced", "2560x1440", "Off"), Tone::Info),
                (what("Quality", "2560x1440", "On"), Tone::Info),
                (t("Applied at the next start"), Tone::Warn),
            ],
        }),
        hover: None,
        first: None,
        summary: vec![
            (
                leonida_menu::i18n::trf(
                    "Render {render} \u{2192} output {output}",
                    &[("render", "1280\u{d7}720"), ("output", "2560\u{d7}1440")],
                ),
                Tone::Info,
            ),
            (format!("DLSS {}", t("Performance")), Tone::Info),
            (
                leonida_menu::i18n::trf("FG {choice}", &[("choice", "DLSS 2x")]),
                Tone::Info,
            ),
            (
                leonida_menu::i18n::trf(
                    "VRAM est. {used} / {card} GB",
                    &[("used", "5.8"), ("card", "12")],
                ),
                Tone::Info,
            ),
        ],
        pending: Some((
            leonida_menu::i18n::trf(
                "{n} changes, {k} at the next start",
                &[("n", "3"), ("k", "3")],
            ),
            true,
        )),
        reset_keys: None,
        live: None,
        opacity: None,
    };
    let started = std::time::Instant::now();
    let s = leonida_menu::settings::scale_for(width, height);
    let (m, _, _) = leonida_menu::settings::paint_scaled(&view, s, &mut fonts);
    eprintln!("menu {}x{} painted in {:?}", m.w, m.h, started.elapsed());
    let at = leonida_menu::settings::origin(width, height, (m.w as u32, m.h as u32));
    lay(&mut rgb2, width, &m, at);
    let out2 = out.replace(".png", "-f1.png");
    std::fs::write(
        &out2,
        leonida_menu::png::encode(width, height, 3, width as usize * 3, &rgb2),
    )
    .expect("written");
}

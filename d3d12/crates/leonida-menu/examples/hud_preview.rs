//! Paints the F3 pill and panel (`leonida_menu::hud`) over a made-up
//! backdrop with made-up numbers and saves a PNG, to look at the layout
//! without the game: `cargo run -p leonida-menu --example hud_preview -- <out.png> [height]`.

use leonida_menu::hud::{self, Chip, Graph, Line, PanelData, PillData, Section, Tile};
use leonida_menu::settings::{ButtonKind, Detail, Device, Entry, Mark, MenuView, Setting, Tone};
use leonida_menu::style::{Canvas, Type, colour};

fn backdrop(width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let t = y as f32 / height as f32;
            let u = x as f32 / width as f32;
            let c = if t < 0.55 {
                [(90.0 + 80.0 * t) as u8, (110.0 + 60.0 * t) as u8, (130.0 - 30.0 * u) as u8]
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
                rgb[at + i] = (u32::from(p[i]) + under * (255 - u32::from(p[3])) / 255).min(255) as u8;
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
    let pill = PillData { fps: 32.0, per: 2, badges: vec![("DLSS 4 \u{b7} FG 2x".into(), Chip::Fg)], shaders_left: 0, lang };
    let p = hud::paint_pill(&pill, height, &mut fonts);
    lay(&mut rgb, width, &p, hud::pill_origin(height));
    let warn = PillData { fps: 28.0, per: 1, badges: vec![("FSR 4".into(), Chip::Plain), ("FSR FG 4".into(), Chip::Fg)], shaders_left: 120, lang };
    let p = hud::paint_pill(&warn, height, &mut fonts);
    lay(&mut rgb, width, &p, (hud::pill_origin(height).0, hud::pill_origin(height).1 + p.h + 10));
    let row = |l: &str, v: &str, c| Line::Row(t(l), vec![(t(v), c)]);
    let data = PanelData {
        title: "Mandy".into(),
        build: "F3 \u{b7} main 30c6830".into(),
        tiles: vec![
            Tile { value: "32.4".into(), unit: "fps".into(), label: "30.8 ms \u{b7} worst 49 ms".into(), colour: colour::OK },
            Tile { value: "30.6".into(), unit: "ms".into(), label: t("GPU busy"), colour: colour::TEXT },
            Tile { value: "0.0".into(), unit: "ms".into(), label: t("waits for GPU"), colour: colour::TEXT },
        ],
        sections: vec![
            Section {
                title: t("Picture"),
                lines: vec![
                    row("Console", "Series S", colour::TEXT),
                    row("Scene \u{2192} output", "1280\u{d7}720 \u{2192} 1920\u{d7}1080", colour::TEXT),
                    row("Upscaler", "DLSS 4 \u{b7} Quality \u{b7} preset K", colour::PINK),
                    row("Frame gen \u{b7} ray tracing", "off \u{b7} off", colour::TEXT),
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
                lines: vec![row("CPU game \u{b7} PC", "76% \u{b7} 93%", colour::TEXT), row("Shaders", "ready", colour::OK)],
            },
        ],
        graphs: ["FPS", "CPU", "RAM", "VRAM"]
            .iter()
            .enumerate()
            .map(|(i, l)| Graph {
                label: (*l).into(),
                values: (0..60).map(|x| 30.0 + ((x as f32 * 0.3 + i as f32).sin() * 4.0)).collect(),
                colour: if i == 0 { colour::OK } else { colour::GRAPH },
                range: None,
            })
            .collect(),
        hardware: vec!["AMD Ryzen 7 9800X3D \u{b7} 16 threads".into(), "31 GB \u{b7} NVIDIA GeForce RTX 4070 Laptop GPU".into()],
        details: ["SUBMIT BUSY", "WAITS FOR GPU", "IDLE BEHIND US", "RECORDING", "P50", "P95", "P99", "PIPES PENDING", "COMMIT LEFT", "THIS PANEL"]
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
    std::fs::write(&out, leonida_menu::png::encode(width, height, 3, width as usize * 3, &rgb)).expect("written");
    // The F1 menu, in a second picture.
    let mut rgb2 = backdrop(width, height);
    let card = |label: &str, help: &str, values: &[&str], chosen: usize, mark| {
        Entry::Setting(Setting {
            label: t(label),
            help: t(help),
            values: values.iter().map(|v| t(v)).collect(),
            chosen: Some(chosen),
            shown: t(values[chosen]),
            mark,
            changed: false,
            disabled: Vec::new(),
        })
    };
    let pad = std::env::args().nth(3).is_some_and(|a| a == "pad");
    let view = MenuView {
        pages: ["Picture", "Lighting", "Memory", "Frame generation", "Display", "Stats panel", "Controls", "Tools", "Advanced"]
            .iter()
            .map(|p| t(p))
            .collect(),
        page: 4,
        lead: format!("{} \u{b7} {}", t("Rows marked Live change the picture now. The others apply at the next start."), t("1 change waiting")),
        note: None,
        entries: vec![
            Entry::Group(t("Window")),
            card("Window shape", "The game draws 16:9; wider windows get bars or a stretch", &["16:9", "21:9", "32:9", "Screen"], 0, Mark::Restart),
            card("Picture in another shape", "How the 16:9 picture fills a wider window", &["Auto", "Bars", "Stretch"], 1, Mark::Live),
            card("Fullscreen (no border)", "Alt+Enter switches while the game runs", &["Off", "On"], 0, Mark::Restart),
            Entry::Group(t("Frame rate")),
            card("Frame rate cap", "The game's own pace is 60", &["Game", "30", "60", "120", "None"], 0, Mark::Live),
            card("DLSS version", "Which DLSS model draws the picture. 4.5 is sharper and costs a little more.", &["4.0 (K, default)", "4.0 (K)", "4.5 (M)", "4.5 (L)", "J (older)"], 0, Mark::Restart),
        ],
        selected: Some(2),
        buttons: vec![
            (t("Reset"), ButtonKind::Warn),
            (t("Save for next start"), ButtonKind::Ghost),
            (t("Save and restart now"), ButtonKind::Primary),
        ],
        button: None,
        device: if pad { Device::Pad } else { Device::Keyboard },
        lang,
        detail: Some(Detail {
            title: t("Fill the window"),
            text: t("How a 16:9 picture fills a wider window."),
            choices: ["Auto", "Black bars", "Stretch to fill"].iter().map(|v| t(v)).collect(),
            chosen: Some(1),
            disabled: Vec::new(),
            status: vec![(t("Changes the picture now"), Tone::Ok)],
        }),
        hover: None,
        first: None,
    };
    let started = std::time::Instant::now();
    let s = leonida_menu::settings::scale_for(width, height);
    let (m, _, _) = leonida_menu::settings::paint_scaled(&view, s, &mut fonts);
    eprintln!("menu {}x{} painted in {:?}", m.w, m.h, started.elapsed());
    let at = leonida_menu::settings::origin(width, height, (m.w as u32, m.h as u32));
    lay(&mut rgb2, width, &m, at);
    let out2 = out.replace(".png", "-f1.png");
    std::fs::write(&out2, leonida_menu::png::encode(width, height, 3, width as usize * 3, &rgb2)).expect("written");
}

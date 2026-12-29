//! Paints the menu, what F3 shows and the trainer as they lie over the game, over a made-up backdrop, and saves PNGs, to look at them without the game:
//! `cargo run -p leonida-native-menu --example pictures -- <folder> [width] [height] [language]`.
use std::path::{Path, PathBuf};

use leonida_native_menu::does::Pad;
use leonida_native_menu::hud::{Fg, FgRun, Kinds, Limit, Making, PanelData, PillData, Ram, Tech, Up};
use leonida_native_menu::shown::Live;
use leonida_native_menu::{Act, Engine, Functions, Menu, Painted, Painter, shade, trainer, trainer_picture};

/// An engine as one on a card of 8 GB answers.
struct Card;

impl Engine for Card {
    fn give(&self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn own(&self, key: &str) -> Option<f64> {
        // (The console's own levels.)
        Some(match key {
            "taa" | "motion_blur" | "motion_blur_scale" | "grass_lod" | "object_detail_distance" => 1.0,
            "motion_blur_limit" => 16.0,
            "gamma" => 15.0,
            key if key.ends_with("_quality") => 1.0,
            _ => return None,
        })
    }
    fn fixed(&self, _: &str) -> Option<(String, &'static str)> {
        None
    }
    fn row(&self, _: &str, _: &str) -> bool {
        true
    }
    fn pad(&self, _: Pad, _: &str) -> bool {
        true
    }
    fn controls(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn prompts(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn functions(&self, _: Functions) {}
    fn trainer(&self, _: bool) {}
    fn runs(&self, _: &str) -> Option<String> {
        None
    }
    fn restart(&self, _: bool) {}
    fn before(&self, _: bool) {}
    fn size(&self, _: f32) {}
    fn large_card(&self) -> bool {
        false
    }
    fn screen(&self) -> Option<(u32, u32)> {
        Some((2560, 1440))
    }
    fn has_dlss(&self) -> bool {
        true
    }
    fn on_mac(&self) -> bool {
        false
    }
    fn small_console(&self) -> bool {
        false
    }
}

/// A picture the size of the game's: sky over ground, and what lies over it as the renderer blends it.
struct Picture {
    size: [u32; 2],
    rgb: Vec<u8>,
}

impl Picture {
    fn new([w, h]: [u32; 2]) -> Picture {
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let (t, u) = (y as f32 / h as f32, x as f32 / w as f32);
                rgb.extend(if t < 0.55 { [(90.0 + 80.0 * t) as u8, (150.0 + 60.0 * t) as u8, (220.0 - 30.0 * u) as u8] } else { [(70.0 + 40.0 * u) as u8, (90.0 + 20.0 * t) as u8, 60] });
            }
        }
        Picture { size: [w, h], rgb }
    }

    fn blend(&mut self, at: usize, texel: u32) {
        let under = 255 - (texel >> 24);
        for (c, shift) in [16, 8, 0].into_iter().enumerate() {
            let to = &mut self.rgb[at * 3 + c];
            *to = ((texel >> shift & 255) + u32::from(*to) * under / 255).min(255) as u8;
        }
    }

    fn shade(&mut self, texel: u32) {
        (0..self.rgb.len() / 3).for_each(|at| self.blend(at, texel));
    }

    fn lay(&mut self, of: &Painted) {
        for y in 0..of.size[1] {
            for x in 0..of.size[0] {
                self.blend(((of.at[1] + y) * self.size[0] + of.at[0] + x) as usize, of.texels[(y * of.size[0] + x) as usize]);
            }
        }
    }

    fn save(&self, folder: &Path, name: &str) {
        let [w, h] = self.size;
        let path = folder.join(format!("{name}.png"));
        std::fs::write(&path, trainer::png::encode(w, h, 3, w as usize * 3, &self.rgb)).expect("written");
        println!("{}", path.display());
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().unwrap_or_else(|| ".".into()));
    let mut number = |usual: u32| args.next().and_then(|n| n.parse().ok()).unwrap_or(usual);
    let size = [number(2560), number(1440)];
    let language = args.next().unwrap_or_else(|| "fr".into());
    std::fs::create_dir_all(&out).expect("a folder");

    // The player's files, in a folder of this run's own.
    let files = std::env::temp_dir().join(format!("leonida-native-pictures-{}", std::process::id()));
    std::fs::create_dir_all(&files).expect("a folder");
    std::fs::write(files.join("settings.ini"), format!("language = {language}\ntrainer = on\nupscaler_mode = quality\nno_vignette = on\ncolor_cine = 0.25\n")).expect("written");
    let mut menu = Menu::new(&files, files.join("controls.ini"), Box::new(Card));
    let mut painter = Painter::default();

    let making = || Making {
        up: Up::Dlss(Tech { family: "DLSS", version: Some([310, 9, 16, 0]) }, false),
        mode: Some("menu.choice.quality"),
        neural: None,
        reconstruction: None,
        fg: Fg { running: FgRun::Off, off: None },
    };
    let pill = PillData { fps: 47.0, per: 1, making: making(), shaders_left: 0 };
    let panel = PanelData {
        engine: "f3.engine.native",
        fps: 47.0,
        per: 1,
        limit: Some(Limit::Card),
        processor: Some(0.46),
        card: Some(0.97),
        shaders_left: 0,
        times: (0..700).map(|i| if i == 618 { 41.0 } else { 21.2 + (i as f32 * 0.9).sin() * 0.6 }).collect(),
        latency: Some(41.6),
        vram: Some((6_560, 7_170)),
        kinds: Some(Kinds { textures: 2_900, drawn: 1_350, buffers: 1_100, rays: 420 }),
        longest: Some(76.4),
        pipelines: Some(3_916),
        ram: Some(Ram { game: 13_700, free: 9_500, total: 32_400 }),
        preset: "PS5 Pro",
        render: Some([1706, 960]),
        output: [2560, 1440],
        making: making(),
        ray_tracing: true,
    };
    for (name, painted) in [("f3-1-ligne", painter.pill(&pill, size)), ("f3-2-panneau", painter.panel(&panel, size))] {
        let mut picture = Picture::new(size);
        picture.lay(&painted);
        picture.save(&out, name);
    }

    menu.open();
    let live = Live { fps: Some(47.0), vram: Some((6_560, 7_170)) };
    let pages = menu.view(live, None).pages.len();
    for page in 0..pages {
        // (Some rows down: the card on the right tells of one.)
        (0..[1, 6, 4, 7, 2, 1, 0, 3][page.min(7)]).for_each(|_| menu.act(Act::Down));
        let view = menu.view(live, Some(Limit::Card));
        let mut picture = Picture::new(size);
        picture.shade(shade(menu.seen_through()));
        picture.lay(&painter.pill(&pill, size));
        picture.lay(&painter.menu(&view, size, 1.0).expect("room for it"));
        picture.save(&out, &format!("f1-{}", page + 1));
        menu.act(Act::NextPage);
    }

    // What suits this PC: the first row of the first page, over the one the cursor is on.
    menu.act(Act::Up);
    menu.act(Act::Confirm);
    let mut picture = Picture::new(size);
    picture.shade(shade(menu.seen_through()));
    picture.lay(&painter.menu(&menu.view(live, None), size, 1.0).expect("room for it"));
    picture.save(&out, "f1-recommande");

    use trainer::model::Input;
    let layers = trainer::preview(&[Input::Down, Input::Down], trainer::scale_for(size[1]));
    let mut picture = Picture::new(size);
    picture.lay(&trainer_picture(&layers, size).expect("room for it"));
    picture.save(&out, "f4");
    let _ = std::fs::remove_dir_all(&files);
}

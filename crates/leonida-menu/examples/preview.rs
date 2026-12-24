//! Paints the menu on the CPU over a made-up backdrop, against its right side as in the game, and saves a PNG:
//! `cargo run -p leonida-menu --example preview -- <out.png> [height] [page]`
//! (`page`: `main`, `player`, `appearance`, `npcs`, `vehicles`, `spawn`, `category`, `teleport`, `world`, `weather`,
//! `misc`, `search`; on the last, the text of `LEONIDA_PREVIEW_TYPED` is typed), in the language of
//! `LEONIDA_LANGUAGE`. With `LEONIDA_PREVIEW_ALONE=1` the menu alone, see-through, to lay it over a picture of the game.

use leonida_menu::model::Input;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "menu-preview.png".into());
    let height: u32 = args.next().and_then(|h| h.parse().ok()).unwrap_or(1080);
    let page = args.next().unwrap_or_else(|| "main".into());
    // As the host gives its language: any of the launcher's.
    leonida_menu::i18n::set_host_language(|| {
        static TAG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        TAG.get_or_init(|| std::env::var("LEONIDA_LANGUAGE").unwrap_or_else(|_| "en".into()))
    });
    // The item of the main menu that opens each page, the items to open from there, and how far down the cursor goes.
    let (item, then, down): (_, &[usize], _) = match page.as_str() {
        "player" => ("go.player", &[], 19),
        "appearance" => ("go.skin", &[], 1),
        "npcs" => ("go.peds", &[], 2),
        "vehicles" => ("go.vehicle", &[], 12),
        "spawn" => ("go.vehicle", &[0], 3),
        "category" => ("go.vehicle", &[0, 3], 4),
        "teleport" => ("go.teleport", &[], 2),
        "search" => ("go.search", &[], 0),
        "world" => ("go.world", &[], 1),
        "weather" => ("go.weather", &[], 0),
        "misc" => ("go.misc", &[], 2),
        _ => ("", &[], 1),
    };
    let mut inputs = Vec::new();
    let mut open = |at: usize| {
        inputs.extend(vec![Input::Down; at]);
        inputs.push(Input::Select);
    };
    if let Some(at) = leonida_menu::tree::pages()[0].items.iter().position(|i| i.id == item) {
        open(at);
        then.iter().for_each(|&at| open(at));
    }
    inputs.extend(vec![Input::Down; down]);
    // As in the game: every item can be done.
    leonida_menu::knobs::provide_game(leonida_menu::knobs::GameHook {
        available: |_| Some(Ok(())),
        value: |_| None,
        apply: |_, _| Some(Ok(None)),
    });
    let typed = std::env::var("LEONIDA_PREVIEW_TYPED").unwrap_or_default();
    let layers = leonida_menu::preview_typed(&inputs, &typed, leonida_menu::scale_for(height));
    let (wide, high) = (layers.width, layers.height);
    let band = layers.band_top()..layers.band_top() + layers.row_height;
    // The selected layer on the cursor's row, the other elsewhere; premultiplied.
    let menu = |x: u32, y: u32| {
        let layer = u32::from(band.contains(&y) && layers.rows > 0);
        let at = ((y * 2 * wide + layer * wide + x) * 4) as usize;
        [0, 1, 2, 3].map(|c| u32::from(layers.pixels[at + c]))
    };
    println!("{page}: {wide}x{high}");
    if std::env::var_os("LEONIDA_PREVIEW_ALONE").is_some() {
        let mut rgba = Vec::with_capacity((wide * high * 4) as usize);
        for y in 0..high {
            for x in 0..wide {
                let [r, g, b, a] = menu(x, y);
                rgba.extend([r, g, b].map(|c| ((c * 255 + a / 2) / a.max(1)).min(255) as u8));
                rgba.push(a as u8);
            }
        }
        let png = leonida_menu::png::encode(wide, high, 4, wide as usize * 4, &rgba);
        std::fs::write(&out, png).expect("written");
        return;
    }
    let width = height * 16 / 9;
    let (left, top) = (
        width - wide - (leonida_menu::paint::LEFT * layers.scale).round() as u32,
        (leonida_menu::paint::TOP * layers.scale).round() as u32,
    );
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let t = y as f32 / height as f32;
            let u = x as f32 / width as f32;
            // A sky-to-ground backdrop.
            let under = if t < 0.55 {
                [(90.0 + 80.0 * t) as u8, (150.0 + 60.0 * t) as u8, (220.0 - 30.0 * u) as u8]
            } else {
                [(70.0 + 40.0 * u) as u8, (90.0 + 20.0 * t) as u8, 60]
            };
            let inside = (left..left + wide).contains(&x) && (top..top + high).contains(&y);
            let over = if inside { menu(x - left, y - top) } else { [0; 4] };
            rgb.extend([0, 1, 2].map(|c| (over[c] + u32::from(under[c]) * (255 - over[3]) / 255).min(255) as u8));
        }
    }
    let png = leonida_menu::png::encode(width, height, 3, width as usize * 3, &rgb);
    std::fs::write(&out, png).expect("written");
}

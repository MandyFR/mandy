//! Which of the textures the title takes into use with a discard need zeros
//! (`LEONIDA_DISCARD_ZERO=need`): those its shaders read before they write.
//!
//! Giving every one zeros cost 3 to 4 % of the frame rate: some 300 a frame,
//! each a trip through another layout. Nearly all are written whole before they
//! are read, so zeros in them are never seen. `kinds.txt` lists the kinds, by
//! format, size, mips and the layout the discard leaves them in, with whether
//! any texel of one showed when all were filled with a loud colour. Zeros go to
//! the kinds that showed, to a kind the list does not have, and to any texture
//! discarded straight into a layout shaders only read: what they read there
//! nothing wrote (the Series S profile's focus view reads two such, and the
//! tours behind the list did not open it).
//!
//! The list is of tours at other settings than most play with. With
//! `LEONIDA_DISCARD_ZERO=look` the kinds left without zeros are filled with a
//! loud colour instead: where the picture stays right, the list is right. A line
//! a minute says which kinds were given zeros and what they came to.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

/// A kind of texture: what it has in common from frame to frame and from run to
/// run, and the layout the title's discard leaves it in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Kind {
    format: u32,
    width: u32,
    height: u32,
    depth: u32,
    mips: u32,
    layers: u32,
    layout: u32,
}

impl Kind {
    pub(super) fn of(desc: &D3D12_RESOURCE_DESC, layout: u32) -> Self {
        let volume = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        let deep = u32::from(desc.DepthOrArraySize);
        Self {
            format: desc.Format.0 as u32,
            width: desc.Width as u32,
            height: desc.Height,
            depth: if volume { deep } else { 1 },
            mips: u32::from(desc.MipLevels),
            layers: if volume { 1 } else { deep },
            layout: any_queue(layout),
        }
    }

    fn text(&self) -> String {
        let deep = match (self.depth, self.layers) {
            (1, 1) => String::new(),
            (d, 1) => format!(" deep {d}"),
            (_, l) => format!(" x{l}"),
        };
        format!("{}x{}{deep} f{} {} mips to layout {}", self.width, self.height, self.format, self.mips, self.layout)
    }
}

/// The layout that is `layout` whatever the queue.
fn any_queue(layout: u32) -> u32 {
    match layout {
        18..=23 | 24..=29 => [0, 1, 3, 6, 7, 8][((layout - 18) % 6) as usize],
        layout => layout,
    }
}

/// Whether shaders, copies and resolves only read a texture in `layout`
/// ([`any_queue`]'s).
fn only_read(layout: u32) -> bool {
    matches!(layout, 1 | 5 | 6 | 7 | 9 | 11)
}

/// What a discarded texture's zeros are for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Why {
    /// Listed as read before it is written.
    Read,
    /// Discarded into a layout that is only read.
    OnlyRead,
    /// Not in the list.
    Unknown,
}

/// The sizes of the title's pictures: what its upscaler renders now, the most
/// it was made for, its output.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) struct Pictures {
    render: [u32; 2],
    most: [u32; 2],
    output: [u32; 2],
}

/// The sizes last told ([`pictures`]), 16 bits a side.
static PICTURES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The title's upscaler renders at `render`, up to `most`, for an `output`.
pub(crate) fn pictures(render: [u32; 2], most: [u32; 2], output: [u32; 2]) {
    let pack = |a: [u32; 2], b: [u32; 2]| {
        [a[0], a[1], b[0], b[1]].iter().fold(0u64, |all, &side| all << 16 | u64::from(side.min(0xffff)))
    };
    let now = [pack(render, most), pack(output, [0; 2])];
    for (kept, now) in PICTURES.iter().zip(now) {
        if kept.load(Relaxed) != now {
            kept.store(now, Relaxed);
        }
    }
}

fn told() -> Pictures {
    let [a, b] = [0, 1].map(|i| PICTURES[i].load(Relaxed));
    let side = |v: u64, at: u32| (v >> at) as u32 & 0xffff;
    Pictures {
        render: [side(a, 48), side(a, 32)],
        most: [side(a, 16), side(a, 0)],
        output: [side(b, 48), side(b, 32)],
    }
}

/// One side of a listed size.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Exactly(u32),
    /// Of the render size, over a number.
    Render(u32),
    Output(u32),
    /// Of the render size on 32.
    Aligned(u32),
    /// Of three eighths of the render size, on 4.
    ThreeEighths(u32),
}

impl Side {
    fn parse(text: &str) -> Option<Self> {
        let (of, over) = text.split_once('/').unwrap_or((text, "1"));
        let over = over.parse().ok().filter(|&n| n > 0)?;
        Some(match of {
            "r" => Self::Render(over),
            "o" => Self::Output(over),
            "a" => Self::Aligned(over),
            "t" => Self::ThreeEighths(over),
            _ => Self::Exactly(text.parse().ok()?),
        })
    }

    /// The lengths it has with a render side of `render` and an output side of
    /// `output`, rounded down and up; none where that size is not known.
    fn lengths(self, render: u32, output: u32) -> Option<[u32; 2]> {
        let (of, over) = match self {
            Self::Exactly(n) => (n, 1),
            Self::Render(n) => (render, n),
            Self::Output(n) => (output, n),
            Self::Aligned(n) => (render.next_multiple_of(32), n),
            Self::ThreeEighths(n) => (((render * 3 + 4) / 8).next_multiple_of(4), n),
        };
        (of != 0).then(|| [of / over, of.div_ceil(over)])
    }
}

struct Row {
    read: bool,
    /// Taken only where the output is twice the render size.
    halved: bool,
    sides: [Side; 2],
    /// Its format, depth, mips, layers and layout (the sizes: none).
    like: Kind,
}

fn rows() -> &'static [Row] {
    static ROWS: OnceLock<Vec<Row>> = OnceLock::new();
    ROWS.get_or_init(|| include_str!("kinds.txt").lines().filter(|l| !l.starts_with('#')).filter_map(row).collect())
}

fn row(line: &str) -> Option<Row> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let &[read, tour, format, size, depth, mips, layers, layout] = words.as_slice() else { return None };
    let (width, height) = size.split_once(',').unwrap_or((size, size));
    let n = |text: &str| text.parse::<u32>().ok();
    Some(Row {
        read: match read {
            "read" => true,
            "written" => false,
            _ => return None,
        },
        halved: tour == "p",
        sides: [Side::parse(width)?, Side::parse(height)?],
        like: Kind {
            format: n(format)?,
            width: 0,
            height: 0,
            depth: n(depth)?,
            mips: n(mips)?,
            layers: n(layers)?,
            layout: n(layout)?,
        },
    })
}

/// The listed kinds at `pictures`, with whether each is read before it is
/// written: so if any row that comes to it says so.
fn listed(pictures: Pictures) -> HashMap<Kind, bool> {
    let mut kinds = HashMap::new();
    let [[w, h], [out_w, out_h]] = [pictures.render, pictures.output];
    let halved = w != 0 && [2 * w, 2 * h] == [out_w, out_h];
    for row in rows().iter().filter(|r| halved || !r.halved) {
        for render in [pictures.render, pictures.most] {
            let lengths = |i: usize| row.sides[i].lengths(render[i], pictures.output[i]);
            let (Some(widths), Some(heights)) = (lengths(0), lengths(1)) else { continue };
            for (width, height) in widths.into_iter().flat_map(|w| heights.map(|h| (w, h))) {
                *kinds.entry(Kind { width, height, ..row.like }).or_insert(false) |= row.read;
            }
        }
    }
    kinds
}

/// The listed kinds at the sizes told, made again when those change.
fn now() -> Arc<HashMap<Kind, bool>> {
    static KEPT: Mutex<Option<(Pictures, Arc<HashMap<Kind, bool>>)>> = Mutex::new(None);
    let pictures = told();
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((of, kinds)) = kept.as_ref()
        && *of == pictures
    {
        return kinds.clone();
    }
    let kinds = Arc::new(listed(pictures));
    tracing::info!(?pictures, kinds = kinds.len(), "alias pool: the kinds of textures that need no zeros at a discard, by these sizes");
    *kept = Some((pictures, kinds.clone()));
    kinds
}

/// Why a texture of `kind` is given zeros, by the list `kinds`; `None`: it is
/// written before it is read.
fn why(kind: Kind, kinds: &HashMap<Kind, bool>) -> Option<Why> {
    if only_read(kind.layout) {
        return Some(Why::OnlyRead);
    }
    // A host copy made typeless (sRGB that shaders write): by what the format
    // is a view of, where the list has any.
    let read = kinds.get(&kind).copied().or_else(|| {
        super::typeless(kind.format).then(|| {
            let alike = |k: &Kind| crate::resource::family(k.format) == kind.format && Kind { format: kind.format, ..*k } == kind;
            kinds.iter().filter(|(k, _)| alike(k)).map(|(_, &read)| read).reduce(|a, b| a || b)
        })?
    });
    match read {
        Some(false) => None,
        Some(true) => Some(Why::Read),
        None => Some(Why::Unknown),
    }
}

/// Why a discarded texture of `kind` is given zeros ([`why`]), counted.
pub(super) fn needs(kind: Kind) -> Option<Why> {
    let why = why(kind, &now());
    tally(kind, why);
    why
}

/// The discards since the last line: those left, and by kind the ones given
/// zeros.
#[derive(Default)]
struct Tally {
    since: Option<(Instant, u64)>,
    left: u64,
    given: HashMap<(Kind, Why), u64>,
}

/// The kinds a line names.
const NAMED: usize = 16;

fn tally(kind: Kind, why: Option<Why>) {
    static TALLY: Mutex<Option<Tally>> = Mutex::new(None);
    let mut t = TALLY.lock().unwrap_or_else(|e| e.into_inner());
    let t = t.get_or_insert_with(Tally::default);
    match why {
        Some(why) => *t.given.entry((kind, why)).or_default() += 1,
        None => t.left += 1,
    }
    let frame = crate::frame::current();
    let (at, from) = *t.since.get_or_insert_with(|| (Instant::now(), frame));
    if frame < from + 60 || at.elapsed() < Duration::from_secs(60) {
        return;
    }
    tracing::info!("{}", crate::hostmem::continued(&text(t, frame - from)));
    *t = Tally { since: Some((Instant::now(), frame)), ..Tally::default() };
}

fn text(t: &Tally, frames: u64) -> String {
    let a_frame = |n: u64| n as f64 / frames.max(1) as f64;
    let mut given: Vec<_> = t.given.iter().map(|(&(kind, why), &n)| (n, kind, why)).collect();
    given.sort_by_key(|&(n, kind, _)| std::cmp::Reverse((n * u64::from(kind.width) * u64::from(kind.height) * u64::from(kind.depth), n, kind.width, kind.format)));
    let sum = |of: Why| a_frame(given.iter().filter(|g| g.2 == of).map(|g| g.0).sum());
    let named = given.iter().take(NAMED).map(|&(n, kind, why)| {
        let why = match why {
            Why::Read => "",
            Why::OnlyRead => " (only read there)",
            Why::Unknown => " (not in the list)",
        };
        format!("{:.1} of {}{why}", a_frame(n), kind.text())
    });
    format!(
        "alias pool: textures the title discards, a frame over {frames} (LEONIDA_DISCARD_ZERO): {:.1} written before they \
         are read; given zeros: {:.1} listed as read, {:.1} into a layout that is only read, {:.1} of {} kinds not in the \
         list; the largest: {}",
        a_frame(t.left),
        sum(Why::Read),
        sum(Why::OnlyRead),
        sum(Why::Unknown),
        given.iter().filter(|g| g.2 == Why::Unknown).count(),
        named.collect::<Vec<_>>().join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

    /// 1440p, DLSS Quality.
    const QUALITY: Pictures = Pictures { render: [1707, 960], most: [1712, 960], output: [2560, 1440] };

    fn kind(format: u32, [width, height]: [u32; 2], mips: u32, layout: u32) -> Kind {
        Kind { format, width, height, depth: 1, mips, layers: 1, layout }
    }

    #[test]
    fn every_line_of_the_list_reads_and_four_are_of_textures_read_first() {
        let lines = include_str!("kinds.txt").lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).count();
        assert_eq!((rows().len(), lines), (lines, 234));
        assert_eq!(rows().iter().filter(|r| r.read).count(), 4);
        for wrong in ["", "read - 26 r 1 1 1", "maybe - 26 r 1 1 1 3", "read - 26 z/2 1 1 1 3", "read - 26 r/0 1 1 1 3"] {
            assert!(row(wrong).is_none(), "{wrong:?}");
        }
    }

    #[test]
    fn what_shaders_read_first_what_is_only_read_and_what_is_not_listed_get_zeros() {
        let kinds = listed(QUALITY);
        let why = |k| why(k, &kinds);
        // Light traced at half the size, a chain at half, the two channels drawn.
        assert_eq!(why(kind(26, [856, 480], 1, 3)), Some(Why::Read));
        assert_eq!(why(kind(10, [856, 480], 4, 3)), Some(Why::Read));
        assert_eq!(why(kind(10, [864, 480], 4, 3)), Some(Why::Read), "half the size on 32");
        assert_eq!(why(kind(49, [1712, 960], 1, 2)), Some(Why::Read));
        // The scene's light, written whole.
        assert_eq!(why(kind(26, [1712, 960], 1, 3)), None);
        assert_eq!(why(kind(26, [1280, 720], 1, 3)), None, "half the output");
        // The same discarded to be read, though the list has it as written.
        assert_eq!(why(kind(41, [856, 480], 1, 6)), Some(Why::OnlyRead));
        // Another size, another number of mips.
        assert_eq!(why(kind(26, [1000, 480], 1, 3)), Some(Why::Unknown));
        assert_eq!(why(kind(26, [1712, 960], 2, 3)), Some(Why::Unknown));
        // Three eighths of the size, on 4, and a volume over 16 of that.
        assert_eq!(why(kind(10, [644, 360], 1, 3)), Some(Why::Unknown));
        assert_eq!(why(kind(41, [644, 360], 1, 3)), None);
        assert_eq!(why(Kind { depth: 512, ..kind(54, [41, 23], 1, 3) }), None);
    }

    #[test]
    fn a_size_of_the_second_tour_holds_only_where_the_output_is_twice_the_render_size() {
        // Drawn light at the render size: known at 1920x1080 for 3840x2160 alone.
        let performance = Pictures { render: [1920, 1080], most: [1920, 1080], output: [3840, 2160] };
        assert_eq!(why(kind(26, [1920, 1080], 1, 2), &listed(performance)), None);
        assert_eq!(why(kind(26, [1712, 960], 1, 2), &listed(QUALITY)), Some(Why::Unknown));
        // Nothing told yet: the sizes that hang on the pictures are not known.
        let none = listed(Pictures::default());
        assert_eq!(why(kind(26, [1712, 960], 1, 3), &none), Some(Why::Unknown));
        assert_eq!(why(kind(62, [4096, 2832], 1, 3), &none), None);
    }

    #[test]
    fn a_typeless_copy_goes_by_its_family_and_a_read_one_wins() {
        let mut kinds = listed(QUALITY);
        let typeless = kind(27, [1712, 960], 1, 3);
        assert_eq!(why(typeless, &kinds), None, "28 is listed as written");
        kinds.insert(Kind { format: 29, ..typeless }, true);
        assert_eq!(why(typeless, &kinds), Some(Why::Read));
        assert_eq!(why(Kind { mips: 7, ..typeless }, &kinds), Some(Why::Unknown));
    }

    #[test]
    fn a_kind_is_of_the_description_and_of_the_layout_on_any_queue() {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            Width: 108,
            Height: 60,
            DepthOrArraySize: 68,
            MipLevels: 1,
            Format: DXGI_FORMAT(26),
            ..Default::default()
        };
        for layout in [3, 20, 26] {
            let of = Kind::of(&desc, layout);
            assert_eq!(of, Kind { depth: 68, ..kind(26, [108, 60], 1, 3) });
            assert_eq!(why(of, &listed(QUALITY)), None);
        }
        let flat = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, DepthOrArraySize: 6, ..desc };
        assert_eq!((Kind::of(&flat, 27).depth, Kind::of(&flat, 27).layers, Kind::of(&flat, 27).layout), (1, 6, 6));
    }

    #[test]
    fn the_line_says_what_was_given_zeros_and_why() {
        let given = HashMap::from([
            ((kind(26, [856, 480], 1, 3), Why::Read), 300),
            ((kind(62, [4096, 3072], 1, 3), Why::Unknown), 60),
            ((kind(28, [1320, 1320], 1, 6), Why::OnlyRead), 90),
        ]);
        let said = text(&Tally { since: None, left: 15_000, given }, 60);
        assert!(said.contains("a frame over 60 (LEONIDA_DISCARD_ZERO): 250.0 written before"), "{said}");
        assert!(said.contains("given zeros: 5.0 listed as read, 1.5 into a layout that is only read, 1.0 of 1 kinds not in the list"), "{said}");
        assert!(said.ends_with(
            "the largest: 1.0 of 4096x3072 f62 1 mips to layout 3 (not in the list), 1.5 of 1320x1320 f28 1 mips to \
             layout 6 (only read there), 5.0 of 856x480 f26 1 mips to layout 3"
        ), "{said}");
    }

    #[test]
    fn the_sizes_told_come_back() {
        pictures([1707, 960], [1712, 960], [2560, 1440]);
        assert_eq!(told(), QUALITY);
    }
}

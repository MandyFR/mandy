//! What the graphics card can do, in one line for the log: said at the start and before a card is
//! refused, so that the log of a player whose card is not enough tells all it lacks and not only
//! what it was refused for. Nothing is refused or switched by it: who needs an answer asks for
//! itself.
//!
//! "It lacks" is what the driver says. One from before a question answers no to it, as it hides
//! what the card can do: so the driver's version stands in front. "Not answered" is another thing:
//! this Windows' Direct3D does not know the question.
//!
//! The native engine has this file too (`native/crates/leonida-native-pc/src/render/mod.rs`): one
//! search finds the line in the logs of both.

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32G32_UINT;

/// The line for `device`, without its engine's and its card's name in front. `driver`: its version,
/// as the card's adapter gives it.
pub(crate) fn line_of(device: &ID3D12Device, driver: Option<u64>) -> String {
    format!(
        "{}; {}",
        version(driver),
        Answers::of(device).abilities().line()
    )
}

fn version(driver: Option<u64>) -> String {
    let part = |v: u64, i: u32| v >> (16 * i) & 0xFFFF;
    driver.map_or("driver version not known".to_owned(), |v| {
        format!(
            "driver {}.{}.{}.{}",
            part(v, 3),
            part(v, 2),
            part(v, 1),
            part(v, 0)
        )
    })
}

/// What a device says it can do. `None`: it does not answer that question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Abilities {
    /// As D3D12 writes it, 0x66 for 6.6: asked up to [`MODEL`].
    shader_model: Option<i32>,
    /// How many views a program may have at once: 3 for a million.
    binding: Option<i32>,
    /// Memory filled in piece by piece: 0 without.
    tiles: Option<i32>,
    /// The narrowest and the widest wave.
    wave_lanes: Option<(u32, u32)>,
    /// As D3D12 writes it: 0 without, 11 for 1.1.
    ray_tracing: Option<i32>,
    enhanced_barriers: Option<bool>,
    mesh_shaders: Option<bool>,
    barycentrics: Option<bool>,
    native_16bit: Option<bool>,
    int64: Option<bool>,
    /// 64-bit atomics on a typed view of an image: the nearest see-through surface wins by them.
    atomic64_typed: Option<bool>,
    /// And on a view taken straight from the heap: a program that uses the one here asks for both.
    atomic64_heap: Option<bool>,
    /// The pixels of one draw call that fall on one place may take turns at a written image, in the order they are drawn
    /// (nothing is promised between two calls): with [`Self::pair_loads`] another way to let the nearest win.
    ordered_views: Option<bool>,
    /// Such an image, two 32-bit numbers a pixel, may be read through the view it is written by. Direct3D says first whether
    /// it reads more formats so than the oldest three, and then which.
    pair_loads: Option<bool>,
    doubles: Option<bool>,
}

/// The shader model of the game's programs.
const MODEL: D3D_SHADER_MODEL = D3D_SHADER_MODEL_6_6;

impl Abilities {
    fn line(&self) -> String {
        // What it is called where there is no figure for it, and what is known of it: a text says
        // it is there, `None` that it is not.
        let figures = [
            ("shader model", self.shader_model.map(|m| Some(model(m)))),
            (
                "resource binding tier",
                self.binding
                    .map(|t| Some(format!("resource binding tier {t}"))),
            ),
            (
                "tiled resources",
                self.tiles
                    .map(|t| (t > 0).then(|| format!("tiled resources tier {t}"))),
            ),
            (
                "wave lanes",
                self.wave_lanes
                    .map(|(least, most)| Some(lanes(least, most))),
            ),
            (
                "ray tracing",
                self.ray_tracing
                    .map(|t| (t > 0).then(|| format!("ray tracing tier {}.{}", t / 10, t % 10))),
            ),
        ];
        let plain = [
            ("enhanced barriers", self.enhanced_barriers),
            ("mesh shaders", self.mesh_shaders),
            ("SV_Barycentrics", self.barycentrics),
            ("native 16-bit operations", self.native_16bit),
            ("64-bit integers", self.int64),
            ("64-bit atomics on typed images", self.atomic64_typed),
            ("64-bit atomics on views from the heap", self.atomic64_heap),
            ("rasterizer ordered views", self.ordered_views),
            ("typed loads of R32G32_UINT", self.pair_loads),
            ("doubles", self.doubles),
        ]
        .map(|(name, said)| (name, said.map(|there| there.then(|| name.to_owned()))));
        let (mut has, mut lacks, mut open) = (Vec::new(), Vec::new(), Vec::new());
        for (name, said) in figures.into_iter().chain(plain) {
            match said {
                Some(Some(text)) => has.push(text),
                Some(None) => lacks.push(name),
                None => open.push(name),
            }
        }
        let mut line = match (has.is_empty(), lacks.is_empty()) {
            (true, true) => "the card does not say what it has".to_owned(),
            (true, false) => format!(
                "the card has nothing asked here; it lacks {}",
                lacks.join(", ")
            ),
            (false, true) => format!("the card has {}; it lacks nothing of these", has.join(", ")),
            (false, false) => format!(
                "the card has {}; it lacks {}",
                has.join(", "),
                lacks.join(", ")
            ),
        };
        if !open.is_empty() {
            line += "; not answered: ";
            line += &open.join(", ");
        }
        line
    }
}

fn model(m: i32) -> String {
    let named = |m: i32| format!("{}.{}", m >> 4, m & 0xF);
    let short = if m < MODEL.0 {
        format!(" (the game's programs need {})", named(MODEL.0))
    } else {
        String::new()
    };
    format!("shader model {}{short}", named(m))
}

fn lanes(least: u32, most: u32) -> String {
    if least == most {
        format!("waves of {most} lanes")
    } else {
        format!("waves of {least} to {most} lanes")
    }
}

/// A group of answers: the structure they are given in names the number they are asked by.
trait Group: Copy {
    const NUMBER: D3D12_FEATURE;
}

macro_rules! groups {
    ($($structure:ident $number:ident)*) => { $(impl Group for $structure { const NUMBER: D3D12_FEATURE = $number; })* };
}

groups! {
    D3D12_FEATURE_DATA_SHADER_MODEL D3D12_FEATURE_SHADER_MODEL
    D3D12_FEATURE_DATA_D3D12_OPTIONS D3D12_FEATURE_D3D12_OPTIONS
    D3D12_FEATURE_DATA_FORMAT_SUPPORT D3D12_FEATURE_FORMAT_SUPPORT
    D3D12_FEATURE_DATA_D3D12_OPTIONS1 D3D12_FEATURE_D3D12_OPTIONS1
    D3D12_FEATURE_DATA_D3D12_OPTIONS3 D3D12_FEATURE_D3D12_OPTIONS3
    D3D12_FEATURE_DATA_D3D12_OPTIONS4 D3D12_FEATURE_D3D12_OPTIONS4
    D3D12_FEATURE_DATA_D3D12_OPTIONS5 D3D12_FEATURE_D3D12_OPTIONS5
    D3D12_FEATURE_DATA_D3D12_OPTIONS7 D3D12_FEATURE_D3D12_OPTIONS7
    D3D12_FEATURE_DATA_D3D12_OPTIONS9 D3D12_FEATURE_D3D12_OPTIONS9
    D3D12_FEATURE_DATA_D3D12_OPTIONS11 D3D12_FEATURE_D3D12_OPTIONS11
    D3D12_FEATURE_DATA_D3D12_OPTIONS12 D3D12_FEATURE_D3D12_OPTIONS12
}

/// The groups the line is made of; `None`: this Windows' Direct3D does not know the group.
#[derive(Clone, Copy, Default)]
struct Answers {
    model: Option<D3D12_FEATURE_DATA_SHADER_MODEL>,
    plain: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS>,
    waves: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS1>,
    weights: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS3>,
    halves: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS4>,
    rays: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS5>,
    mesh: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS7>,
    atomics: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS9>,
    heap_atomics: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS11>,
    barriers: Option<D3D12_FEATURE_DATA_D3D12_OPTIONS12>,
    pairs: Option<D3D12_FEATURE_DATA_FORMAT_SUPPORT>,
}

impl Answers {
    fn of(device: &ID3D12Device) -> Answers {
        Answers {
            // (This one says how much of what it is asked for there is.)
            model: answer(
                device,
                D3D12_FEATURE_DATA_SHADER_MODEL {
                    HighestShaderModel: MODEL,
                },
            ),
            plain: answer(device, Default::default()),
            waves: answer(device, Default::default()),
            weights: answer(device, Default::default()),
            halves: answer(device, Default::default()),
            rays: answer(device, Default::default()),
            mesh: answer(device, Default::default()),
            atomics: answer(device, Default::default()),
            heap_atomics: answer(device, Default::default()),
            barriers: answer(device, Default::default()),
            pairs: answer(device, about_pairs()),
        }
    }

    fn abilities(&self) -> Abilities {
        Abilities {
            shader_model: self.model.map(|o| o.HighestShaderModel.0),
            binding: self.plain.map(|o| o.ResourceBindingTier.0),
            tiles: self.plain.map(|o| o.TiledResourcesTier.0),
            wave_lanes: self.waves.map(|o| (o.WaveLaneCountMin, o.WaveLaneCountMax)),
            ray_tracing: self.rays.map(|o| o.RaytracingTier.0),
            enhanced_barriers: self.barriers.map(|o| o.EnhancedBarriersSupported.as_bool()),
            mesh_shaders: self
                .mesh
                .map(|o| o.MeshShaderTier != D3D12_MESH_SHADER_TIER_NOT_SUPPORTED),
            barycentrics: self.weights.map(|o| o.BarycentricsSupported.as_bool()),
            native_16bit: self
                .halves
                .map(|o| o.Native16BitShaderOpsSupported.as_bool()),
            int64: self.waves.map(|o| o.Int64ShaderOps.as_bool()),
            atomic64_typed: self
                .atomics
                .map(|o| o.AtomicInt64OnTypedResourceSupported.as_bool()),
            atomic64_heap: self
                .heap_atomics
                .map(|o| o.AtomicInt64OnDescriptorHeapResourceSupported.as_bool()),
            ordered_views: self.plain.map(|o| o.ROVsSupported.as_bool()),
            pair_loads: self.plain.zip(self.pairs).map(|(o, p)| {
                o.TypedUAVLoadAdditionalFormats.as_bool()
                    && p.Support2.contains(D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD)
            }),
            doubles: self
                .plain
                .map(|o| o.DoublePrecisionFloatShaderOps.as_bool()),
        }
    }
}

/// This one is asked about a format.
fn about_pairs() -> D3D12_FEATURE_DATA_FORMAT_SUPPORT {
    D3D12_FEATURE_DATA_FORMAT_SUPPORT {
        Format: DXGI_FORMAT_R32G32_UINT,
        ..Default::default()
    }
}

/// What the device says to `question`.
fn answer<T: Group>(device: &ID3D12Device, mut question: T) -> Option<T> {
    // SAFETY: a structure of the size the query writes, which its number names ([`Group`]).
    let asked = unsafe {
        device.CheckFeatureSupport(T::NUMBER, (&raw mut question).cast(), size_of::<T>() as u32)
    };
    given(asked, question)
}

/// The answer in `said`, if the question was `asked` with success: else what stands there is no answer, and no "no".
fn given<T>(asked: windows::core::Result<()>, said: T) -> Option<T> {
    asked.is_ok().then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Abilities = Abilities {
        shader_model: Some(0x66),
        binding: Some(3),
        tiles: Some(2),
        wave_lanes: Some((32, 32)),
        ray_tracing: Some(11),
        enhanced_barriers: Some(true),
        mesh_shaders: Some(true),
        barycentrics: Some(true),
        native_16bit: Some(true),
        int64: Some(true),
        atomic64_typed: Some(true),
        atomic64_heap: Some(true),
        ordered_views: Some(true),
        pair_loads: Some(true),
        doubles: Some(true),
    };

    #[test]
    fn a_card_that_lacks_nothing_is_said_to() {
        assert_eq!(
            ALL.line(),
            "the card has shader model 6.6, resource binding tier 3, tiled resources tier 2, waves of 32 lanes, \
             ray tracing tier 1.1, enhanced barriers, mesh shaders, SV_Barycentrics, native 16-bit operations, \
             64-bit integers, 64-bit atomics on typed images, 64-bit atomics on views from the heap, \
             rasterizer ordered views, typed loads of R32G32_UINT, doubles; \
             it lacks nothing of these"
        );
    }

    /// A made-up card: refused for its barycentrics, and the line tells what else is not there.
    #[test]
    fn what_a_card_lacks_stands_together_behind_what_it_has() {
        let card = Abilities {
            wave_lanes: Some((8, 32)),
            barycentrics: Some(false),
            atomic64_typed: Some(false),
            pair_loads: Some(false),
            doubles: Some(false),
            ..ALL
        };
        let line = card.line();
        let (has, lacks) = line.split_once("; it lacks ").expect("both halves");
        assert_eq!(
            lacks,
            "SV_Barycentrics, 64-bit atomics on typed images, typed loads of R32G32_UINT, doubles"
        );
        assert!(has.contains("rasterizer ordered views"), "{has}");
        assert!(has.contains("waves of 8 to 32 lanes"), "{has}");
        assert!(has.contains("atomics on views from the heap"), "{has}");
        for gone in ["SV_Barycentrics", "typed images", "typed loads", "doubles"] {
            assert!(!has.contains(gone), "{gone} in {has}");
        }
    }

    /// No answer is neither yes nor no: an old Windows does not know the newer questions.
    #[test]
    fn what_is_not_answered_is_said_apart() {
        let card = Abilities {
            atomic64_typed: None,
            atomic64_heap: None,
            ordered_views: None,
            wave_lanes: None,
            ..ALL
        };
        let line = card.line();
        let (known, open) = line.split_once("; not answered: ").expect("said apart");
        assert_eq!(
            open,
            "wave lanes, 64-bit atomics on typed images, 64-bit atomics on views from the heap, \
             rasterizer ordered views"
        );
        assert!(known.ends_with("it lacks nothing of these"), "{known}");
        assert!(
            !known.contains("atomics") && !known.contains("waves of"),
            "{known}"
        );
        assert!(!ALL.line().contains("not answered"));
    }

    #[test]
    fn a_question_that_failed_has_no_answer_whatever_stands_in_its_structure() {
        use windows::Win32::Foundation::E_INVALIDARG;
        let noughts = D3D12_FEATURE_DATA_D3D12_OPTIONS9::default();
        assert!(given(Err(E_INVALIDARG.into()), noughts).is_none());
        assert!(given(Ok(()), noughts).is_some());
    }

    /// The numbers as Microsoft's d3d12.h has them. (Three of the structures are of one size: with a wrong number
    /// Direct3D would answer another question.)
    #[test]
    fn each_group_is_asked_by_its_own_number() {
        fn number<T: Group>(_: Option<T>) -> i32 {
            T::NUMBER.0
        }
        let a = Answers::default();
        let of = [
            number(a.model),
            number(a.plain),
            number(a.waves),
            number(a.weights),
            number(a.halves),
            number(a.rays),
            number(a.mesh),
            number(a.atomics),
            number(a.heap_atomics),
            number(a.barriers),
            number(a.pairs),
        ];
        assert_eq!(of, [7, 0, 8, 21, 23, 27, 32, 37, 40, 41, 3]);
        assert_eq!(MODEL.0, 0x66);
        // (Two 32-bit whole numbers without a sign. One such number alone is 42, and every card reads that.)
        assert_eq!(about_pairs().Format.0, 17);
    }

    #[test]
    fn a_card_without_rays_lacks_them_and_an_older_shader_model_is_named() {
        let line = Abilities {
            ray_tracing: Some(0),
            tiles: Some(0),
            shader_model: Some(0x65),
            ..ALL
        }
        .line();
        assert!(
            line.starts_with("the card has shader model 6.5 (the game's programs need 6.6), "),
            "{line}"
        );
        assert!(
            line.ends_with("; it lacks tiled resources, ray tracing"),
            "{line}"
        );
        assert!(
            Abilities {
                ray_tracing: Some(10),
                ..ALL
            }
            .line()
            .contains("ray tracing tier 1.0")
        );
        assert!(
            Abilities {
                binding: Some(2),
                ..ALL
            }
            .line()
            .contains("resource binding tier 2,")
        );
    }

    #[test]
    fn a_device_that_answers_nothing_has_nothing_said_for_it() {
        let line = Abilities::default().line();
        assert!(
            line.starts_with("the card does not say what it has; not answered: "),
            "{line}"
        );
        assert!(!line.contains("lacks"), "{line}");
    }

    #[test]
    fn the_drivers_version_is_written_as_windows_has_it() {
        assert_eq!(
            version(Some(32 << 48 | 101 << 16 | 9261)),
            "driver 32.0.101.9261"
        );
        assert_eq!(version(None), "driver version not known");
    }

    /// Each answer goes to its own ability: with one of them yes and all others no, one is there.
    #[test]
    fn each_answer_is_the_ability_it_is_about() {
        let no = Answers {
            model: Some(D3D12_FEATURE_DATA_SHADER_MODEL {
                HighestShaderModel: D3D_SHADER_MODEL_6_5,
            }),
            plain: Some(Default::default()),
            waves: Some(D3D12_FEATURE_DATA_D3D12_OPTIONS1 {
                WaveLaneCountMin: 8,
                WaveLaneCountMax: 32,
                ..Default::default()
            }),
            weights: Some(Default::default()),
            halves: Some(Default::default()),
            rays: Some(Default::default()),
            mesh: Some(Default::default()),
            atomics: Some(Default::default()),
            heap_atomics: Some(Default::default()),
            barriers: Some(Default::default()),
            pairs: Some(Default::default()),
        };
        let none = Abilities {
            shader_model: Some(0x65),
            binding: Some(0),
            tiles: Some(0),
            wave_lanes: Some((8, 32)),
            ray_tracing: Some(0),
            enhanced_barriers: Some(false),
            mesh_shaders: Some(false),
            barycentrics: Some(false),
            native_16bit: Some(false),
            int64: Some(false),
            atomic64_typed: Some(false),
            atomic64_heap: Some(false),
            ordered_views: Some(false),
            pair_loads: Some(false),
            doubles: Some(false),
        };
        assert_eq!(no.abilities(), none);
        let yes = true.into();
        let with = |change: &dyn Fn(&mut Answers)| {
            let mut answers = no;
            change(&mut answers);
            answers.abilities()
        };
        let (typed, heap, doubles, int64) = (
            with(&|a| {
                a.atomics
                    .as_mut()
                    .unwrap()
                    .AtomicInt64OnTypedResourceSupported = yes
            }),
            with(&|a| {
                a.heap_atomics
                    .as_mut()
                    .unwrap()
                    .AtomicInt64OnDescriptorHeapResourceSupported = yes
            }),
            with(&|a| a.plain.as_mut().unwrap().DoublePrecisionFloatShaderOps = yes),
            with(&|a| a.waves.as_mut().unwrap().Int64ShaderOps = yes),
        );
        assert_eq!(
            typed,
            Abilities {
                atomic64_typed: Some(true),
                ..none
            }
        );
        assert_eq!(
            heap,
            Abilities {
                atomic64_heap: Some(true),
                ..none
            }
        );
        assert_eq!(
            doubles,
            Abilities {
                doubles: Some(true),
                ..none
            }
        );
        assert_eq!(
            int64,
            Abilities {
                int64: Some(true),
                ..none
            }
        );
        let (weights, halves, mesh, rays, barriers) = (
            with(&|a| a.weights.as_mut().unwrap().BarycentricsSupported = yes),
            with(&|a| a.halves.as_mut().unwrap().Native16BitShaderOpsSupported = yes),
            with(&|a| a.mesh.as_mut().unwrap().MeshShaderTier = D3D12_MESH_SHADER_TIER_1),
            with(&|a| a.rays.as_mut().unwrap().RaytracingTier = D3D12_RAYTRACING_TIER_1_1),
            with(&|a| a.barriers.as_mut().unwrap().EnhancedBarriersSupported = yes),
        );
        assert_eq!(
            weights,
            Abilities {
                barycentrics: Some(true),
                ..none
            }
        );
        assert_eq!(
            halves,
            Abilities {
                native_16bit: Some(true),
                ..none
            }
        );
        assert_eq!(
            mesh,
            Abilities {
                mesh_shaders: Some(true),
                ..none
            }
        );
        assert_eq!(
            rays,
            Abilities {
                ray_tracing: Some(11),
                ..none
            }
        );
        assert_eq!(
            barriers,
            Abilities {
                enhanced_barriers: Some(true),
                ..none
            }
        );
        let (ordered, loads, flag, format, others) = (
            with(&|a| a.plain.as_mut().unwrap().ROVsSupported = yes),
            with(&|a| {
                a.plain.as_mut().unwrap().TypedUAVLoadAdditionalFormats = yes;
                a.pairs.as_mut().unwrap().Support2 = D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD;
            }),
            with(&|a| a.plain.as_mut().unwrap().TypedUAVLoadAdditionalFormats = yes),
            with(&|a| a.pairs.as_mut().unwrap().Support2 = D3D12_FORMAT_SUPPORT2_UAV_TYPED_LOAD),
            with(&|a| {
                a.plain.as_mut().unwrap().TypedUAVLoadAdditionalFormats = yes;
                let pairs = a.pairs.as_mut().unwrap();
                pairs.Support1 = D3D12_FORMAT_SUPPORT1_SHADER_LOAD;
                pairs.Support2 = D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE;
            }),
        );
        assert_eq!(
            ordered,
            Abilities {
                ordered_views: Some(true),
                ..none
            }
        );
        assert_eq!(
            loads,
            Abilities {
                pair_loads: Some(true),
                ..none
            }
        );
        assert_eq!(
            [flag, format, others],
            [none; 3],
            "the flag without the format, the format without the flag, and all else the format can do"
        );
        let tier = |t: i32| {
            with(&move |a| {
                a.plain.as_mut().unwrap().ResourceBindingTier = D3D12_RESOURCE_BINDING_TIER(t)
            })
        };
        assert_eq!(
            tier(3),
            Abilities {
                binding: Some(3),
                ..none
            }
        );
        let tiles =
            with(&|a| a.plain.as_mut().unwrap().TiledResourcesTier = D3D12_TILED_RESOURCES_TIER_2);
        assert_eq!(
            tiles,
            Abilities {
                tiles: Some(2),
                ..none
            }
        );
        // A group nobody knows is no "no".
        assert_eq!(
            with(&|a| a.atomics = None),
            Abilities {
                atomic64_typed: None,
                ..none
            }
        );
        assert_eq!(
            with(&|a| a.pairs = None),
            Abilities {
                pair_loads: None,
                ..none
            }
        );
        assert_eq!(Answers::default().abilities(), Abilities::default());
    }

    /// The questions as they are asked: Windows' software card has both.
    #[test]
    fn the_software_card_says_it_can_order_and_read_pairs() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: plain calls; the device ends with its variable.
        let made = unsafe {
            CreateDXGIFactory1::<IDXGIFactory4>()
                .and_then(|factory| factory.EnumWarpAdapter::<IDXGIAdapter>())
                .and_then(|card| D3D12CreateDevice(&card, D3D_FEATURE_LEVEL_12_0, &mut device))
        };
        let Some(device) = device.filter(|_| made.is_ok()) else {
            return eprintln!("no software device: not tried");
        };
        let said = Answers::of(&device).abilities();
        assert_eq!(
            (said.ordered_views, said.pair_loads),
            (Some(true), Some(true))
        );
    }

    /// Every card of this PC, by name: what the start would say of it.
    #[test]
    #[ignore = "GPU: needs a D3D12 device; run only when no game is running"]
    fn the_line_of_each_card_of_this_pc() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1};
        // SAFETY: plain calls.
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.unwrap();
        let mut said = 0;
        // SAFETY: plain calls; a device ends with its variable.
        while let Ok(card) = unsafe { factory.EnumAdapters1(said) } {
            let desc = unsafe { card.GetDesc1() }.unwrap();
            // SAFETY: a plain query.
            let driver = unsafe {
                card.CheckInterfaceSupport(&<IDXGIDevice as windows::core::Interface>::IID)
            }
            .ok()
            .map(|v| v as u64);
            let mut device: Option<ID3D12Device> = None;
            let made = unsafe { D3D12CreateDevice(&card, D3D_FEATURE_LEVEL_12_0, &mut device) };
            let line = device
                .filter(|_| made.is_ok())
                .map_or("no device".to_owned(), |device| line_of(&device, driver));
            let name = String::from_utf16_lossy(&desc.Description);
            println!(
                "{} (vendor {:#06x}): {line}",
                name.trim_end_matches('\0'),
                desc.VendorId
            );
            assert!(!line.contains("does not say what it has"), "{line}");
            said += 1;
        }
        assert!(said > 0, "no card at all");
    }
}

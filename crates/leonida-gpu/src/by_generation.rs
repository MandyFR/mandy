//! What is off by itself on the cards of one NVIDIA generation. Written for Leonida.
//!
//! A form of the translations, or a way of the layer's, can be right on the cards it was measured on and wrong on the
//! driver of another generation. Such a switch goes into [`OFF`] with the generation: once the host's card is known,
//! before anything is translated for it, the variable gets the value there, unless it was set by hand. What reads the
//! switch does so as if the player had set it, and so does the translations' key (`crate::shader_cache`): the cards of
//! that generation have translations of their own, and every other card keeps its key, its translations and its pipelines,
//! byte for byte. A name in the key's own sources would have cost every player theirs, so there is none.
//!
//! The game, the first start and `leonida warm` and `shaders` all have it from the host device ([`device_made`]);
//! `leonida translate`, which has none, from `LEONIDA_HOST_GENERATION` ([`as_on`]).

use std::ffi::OsString;

use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIDevice, IDXGIFactory4};
use windows::core::Interface;

/// A generation of NVIDIA's cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    /// RTX 20, GTX 16.
    Turing,
    /// RTX 30, and the RTX 2050.
    Ampere,
    /// RTX 40.
    Ada,
    /// RTX 50.
    Blackwell,
}

/// The switches one generation has another value of, and that value.
type Off = (Generation, &'static [(&'static str, &'static str)]);

/// What goes in was seen to go wrong on a card of that generation, and to be right there with the value.
///
/// A name that is in here must be one of [`READ_LATER`].
const OFF: &[Off] = &[(Generation::Ampere, OLDER_TABLES), (Generation::Turing, OLDER_TABLES)];

/// The tables read as they were before they went through the root. With the root, an RTX 3090 has the ground in the shade
/// lighter by two thirds (165/157/189 where it is 96/91/109) and a ghost behind all that moves; without, what it had
/// before (97/92/110). For every program, be there replacements for some or none.
///
/// Seen on one card alone, an RTX 3090 of 24 GB, in one scene. An RTX 4070 of 8 GB has the same light in both: whether it
/// is the generation, or the memory of the card, is not known. No Turing card was looked at: it has it off with Ampere.
const OLDER_TABLES: &[(&str, &str)] = &[("LEONIDA_ROOT_TABLES", "0"), ("LEONIDA_PACKED_SHIFTS", "0")];

/// The switches known to be read once the host's card is, never before: the others would be read as they were. Each is
/// held to it by the tests here: the key that comes of it is the one of the switch set by hand.
const READ_LATER: &[&str] = &[
    "LEONIDA_ROOT_TABLES",
    "LEONIDA_ROOT_TABLES_DRAWS",
    "LEONIDA_PACKED_SHIFTS",
    "LEONIDA_NAMED_CONSTANTS",
    "LEONIDA_CONSTANTS_CBV",
    "LEONIDA_FAST_MATH",
    "LEONIDA_HALF_PAIRS",
    "LEONIDA_WAVE_SCANS",
    "LEONIDA_WORK_GATES",
    // (These two are in the key of the programs they change alone.)
    "LEONIDA_ROOT_TABLES_PIXEL",
    "LEONIDA_CUBE_ARRAYS",
];

const NVIDIA: u32 = 0x10DE;

impl Generation {
    /// The word `LEONIDA_HOST_GENERATION` has for each.
    const WORDS: [(&'static str, Generation); 4] = [
        ("turing", Generation::Turing),
        ("ampere", Generation::Ampere),
        ("ada", Generation::Ada),
        ("blackwell", Generation::Blackwell),
    ];

    /// The one of the card with these PCI numbers and this name: by the number, for a name is what the maker, or a tool,
    /// has given it (an RTX 2050 is an Ampere); by the name for a number that is new.
    pub fn of(vendor: u32, device: u32, name: &str) -> Option<Self> {
        (vendor == NVIDIA).then(|| Self::by_number(device).or_else(|| Self::by_name(name))).flatten()
    }

    /// By the ranges the public list of PCI numbers gives each chip.
    fn by_number(device: u32) -> Option<Self> {
        match device {
            // TU102, TU104, TU106, TU117; TU116.
            0x1E00..=0x1FFF | 0x2180..=0x21FF => Some(Self::Turing),
            // GA100; GA102; GA103, GA104, GA106, GA107.
            0x20B0..=0x20FF | 0x2200..=0x227F | 0x2400..=0x25FF => Some(Self::Ampere),
            // AD102 to AD107.
            0x2680..=0x28FF => Some(Self::Ada),
            // GB202, GB203, GB206, GB207; GB205.
            0x2B80..=0x2DFF | 0x2F00..=0x2F7F => Some(Self::Blackwell),
            _ => None,
        }
    }

    fn by_name(name: &str) -> Option<Self> {
        let name = name.to_ascii_uppercase();
        let has = |part: &str| name.contains(part);
        let word = |word: &str| name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == word);
        // (The workstation cards' numbers say nothing: a Quadro RTX 4000, an RTX 4000 Ada.)
        if word("BLACKWELL") {
            Some(Self::Blackwell)
        } else if word("ADA") {
            Some(Self::Ada)
        } else if has("QUADRO RTX") || has("TITAN RTX") {
            Some(Self::Turing)
        } else if has("RTX 50") {
            Some(Self::Blackwell)
        } else if has("RTX 40") {
            Some(Self::Ada)
        } else if has("RTX 30") || has("RTX A") {
            Some(Self::Ampere)
        } else if has("RTX 20") || has("GTX 16") {
            Some(Self::Turing)
        } else {
            None
        }
    }
}

/// `LEONIDA_HOST_GENERATION`: the generation to do as on, whatever the card is.
fn asked() -> Option<Generation> {
    let word = leonida_core::switch::word("LEONIDA_HOST_GENERATION", &Generation::WORDS.map(|w| w.0))?;
    Generation::WORDS.iter().find(|w| w.0 == word).map(|w| w.1)
}

static BLACKWELL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The host's card is an RTX 50. Known once the device is made ([`device_made`]).
pub(crate) fn is_blackwell() -> bool {
    BLACKWELL.load(std::sync::atomic::Ordering::Relaxed)
}

/// The host device was made: what its card's generation has off is off from now on. Called once, before anything asks the
/// translator what it does on this host.
pub(crate) fn device_made(device: &ID3D12Device) {
    // SAFETY: plain queries of a live device and of its adapter.
    let (desc, driver) = unsafe {
        let adapter = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
            .and_then(|factory| factory.EnumAdapterByLuid::<IDXGIAdapter1>(device.GetAdapterLuid()))
            .ok();
        let driver = adapter.as_ref().and_then(|adapter| adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok());
        (adapter.and_then(|adapter| adapter.GetDesc1().ok()), driver)
    };
    // (Not as a frame generation tool may have it.)
    let desc = desc.map(crate::real_card::of);
    let card = desc.as_ref().and_then(|d| {
        let end = d.Description.iter().position(|&c| c == 0).unwrap_or(d.Description.len());
        Generation::of(d.VendorId, d.DeviceId, &String::from_utf16_lossy(&d.Description[..end]))
    });
    let asked = asked();
    let is_nvidia = desc.is_some_and(|d| d.VendorId == NVIDIA);
    if asked.is_some() || is_nvidia {
        tracing::info!(card = ?card, as_on = ?asked, "host device: NVIDIA generation");
    }
    BLACKWELL.store(card == Some(Generation::Blackwell), std::sync::atomic::Ordering::Relaxed);
    crate::shells::card_is(card == Some(Generation::Blackwell), driver);
    apply(asked.or(card));
    // Always, and as the translator has them, not as the variables say: a process started by another has the variables of
    // that one, and sets nothing.
    let (tables, shifts) = (leonida_shader::emit::root_tables(), leonida_shader::emit::packed_shifts());
    println!("{}", tables_line(asked.or(card), tables, shifts));
    // (A switch read before now is read for good.)
    for (name, on) in [("LEONIDA_ROOT_TABLES", tables), ("LEONIDA_PACKED_SHIFTS", shifts)] {
        if std::env::var_os(name).is_some_and(|v| v == "0") && on {
            tracing::error!("{name} was read before the card was known: it is on though it is off for this card");
        }
    }
}

/// The log's `tables` line: how programs read the title's tables in this process.
fn tables_line(generation: Option<Generation>, root_tables: bool, packed_shifts: bool) -> String {
    let said = |on: bool| if on { "on" } else { "off" };
    let card = generation.map_or_else(|| "a card of no generation known here".to_owned(), |g| format!("{g:?}"));
    format!("tables         {card}: through the root {}, shifts in their words {}", said(root_tables), said(packed_shifts))
}

/// For `leonida translate`, which makes no device: does as on a card of the generation `LEONIDA_HOST_GENERATION` names;
/// whether it names one.
pub fn as_on() -> bool {
    let generation = asked();
    crate::shells::card_is(generation == Some(Generation::Blackwell), None);
    apply(generation);
    generation.is_some()
}

/// Sets what `generation` has another value of, and says so.
fn apply(generation: Option<Generation>) {
    // `LEONIDA_BY_GENERATION=0`: every generation as the others.
    if !leonida_core::switch::on_by_default("LEONIDA_BY_GENERATION") {
        return;
    }
    let set = to_set(table(), generation, |name| std::env::var_os(name));
    for (name, value) in &set {
        // SAFETY: on Windows, the one system this runs on, the environment may be changed at any time.
        unsafe { std::env::set_var(name, value) };
    }
    if let Some(generation) = generation.filter(|_| !set.is_empty()) {
        let all: Vec<String> = set.iter().map(|(name, value)| format!("{name}={value}")).collect();
        println!("by generation  {generation:?}: {} (LEONIDA_BY_GENERATION=0: as on other cards)", all.join(" "));
    }
}

/// Of `off`, what is to be set for `generation`: not what was set by hand, as `var` reads it (an empty one is not set).
fn to_set(off: &[Off], generation: Option<Generation>, var: impl Fn(&str) -> Option<OsString>) -> Vec<(&'static str, &'static str)> {
    let of = off.iter().filter(|o| Some(o.0) == generation).flat_map(|o| o.1.iter().copied());
    of.filter(|(name, _)| var(name).is_none_or(|v| v.is_empty())).collect()
}

fn table() -> &'static [Off] {
    #[cfg(test)]
    if let Some(trial) = tests::TRIAL.get() {
        return trial;
    }
    OFF
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::sync::OnceLock;

    use super::*;

    /// In a test's own process: the table there instead of [`OFF`].
    pub(super) static TRIAL: OnceLock<&'static [Off]> = OnceLock::new();

    /// A table with something in it, for the tests of what it does.
    const SOME: &[Off] = &[
        (Generation::Ampere, &[("LEONIDA_ROOT_TABLES", "0"), ("LEONIDA_PACKED_SHIFTS", "0"), ("LEONIDA_NAMED_CONSTANTS", "0")]),
        (Generation::Turing, &[("LEONIDA_ROOT_TABLES", "0")]),
    ];

    #[test]
    fn a_card_is_of_the_generation_of_its_chip() {
        let of = |device, name| Generation::of(NVIDIA, device, name);
        for (device, name, is) in [
            (0x1E07, "NVIDIA GeForce RTX 2080 Ti", Generation::Turing),
            (0x1F08, "NVIDIA GeForce RTX 2060", Generation::Turing),
            (0x2184, "NVIDIA GeForce GTX 1660", Generation::Turing),
            (0x2204, "NVIDIA GeForce RTX 3090", Generation::Ampere),
            (0x2489, "a name of a tool's", Generation::Ampere),
            (0x25A7, "NVIDIA GeForce RTX 2050", Generation::Ampere),
            (0x2684, "NVIDIA GeForce RTX 4090", Generation::Ada),
            (0x2820, "NVIDIA GeForce RTX 4070 Laptop GPU", Generation::Ada),
            (0x2B85, "NVIDIA GeForce RTX 5090", Generation::Blackwell),
            (0x2F04, "NVIDIA GeForce RTX 5070", Generation::Blackwell),
        ] {
            assert_eq!(of(device, name), Some(is), "{device:#06x} {name}");
        }
        // A number of a chip that is not on the list.
        for (name, is) in [
            ("NVIDIA GeForce RTX 3060", Some(Generation::Ampere)),
            ("NVIDIA RTX A5000", Some(Generation::Ampere)),
            ("Quadro RTX 5000", Some(Generation::Turing)),
            ("Quadro RTX 4000", Some(Generation::Turing)),
            ("NVIDIA RTX 5000 Ada Generation", Some(Generation::Ada)),
            ("NVIDIA RTX PRO 6000 Blackwell Workstation Edition", Some(Generation::Blackwell)),
            ("NVIDIA GeForce GTX 1080", None),
        ] {
            assert_eq!(of(0x9999, name), is, "{name}");
        }
        assert_eq!(Generation::of(0x1002, 0x2204, "AMD Radeon RX 6800"), None, "not NVIDIA's");
    }

    #[test]
    fn the_tables_line_says_what_is_on_whoever_set_it() {
        assert_eq!(
            tables_line(Some(Generation::Ampere), false, false),
            "tables         Ampere: through the root off, shifts in their words off"
        );
        assert_eq!(
            tables_line(None, true, false),
            "tables         a card of no generation known here: through the root on, shifts in their words off"
        );
    }

    #[test]
    fn only_the_generations_own_are_set_and_none_over_the_players() {
        let of = |generation, hand: &[(&str, &str)]| {
            let var = |name: &str| hand.iter().find(|h| h.0 == name).map(|h| OsString::from(h.1));
            to_set(SOME, generation, var)
        };
        for other in [None, Some(Generation::Ada), Some(Generation::Blackwell)] {
            assert_eq!(of(other, &[]), [], "{other:?}");
        }
        assert_eq!(of(Some(Generation::Turing), &[]), [("LEONIDA_ROOT_TABLES", "0")]);
        assert_eq!(of(Some(Generation::Ampere), &[]).len(), 3);
        let by_hand = [("LEONIDA_ROOT_TABLES", "1"), ("LEONIDA_PACKED_SHIFTS", "")];
        assert_eq!(of(Some(Generation::Ampere), &by_hand), [("LEONIDA_PACKED_SHIFTS", "0"), ("LEONIDA_NAMED_CONSTANTS", "0")]);
    }

    /// The game's own way: where the device is made the card is told of before anything is set or asked, and once.
    #[test]
    fn the_shells_are_settled_where_the_device_is_made() {
        let text = include_str!("by_generation.rs").replace("\r\n", "\n");
        let body = text.split_once("pub(crate) fn device_made(").expect("the function").1.split_once("\n}\n").expect("its end").0;
        let at = |what: &str| body.find(what).unwrap_or_else(|| panic!("`{what}`"));
        let told = "crate::shells::card_is(card == Some(Generation::Blackwell), driver);";
        assert_eq!(body.matches("shells::card_is(").count(), 1);
        assert!(at("BLACKWELL.store(") < at(told) && at(told) < at("apply(") && at(told) < at("leonida_shader::"));
    }

    /// What is in the table is read late enough, and the generations most players have keep their translations.
    #[test]
    fn the_table_names_what_it_may() {
        for (generation, off) in OFF {
            assert!(!matches!(generation, Generation::Ada | Generation::Blackwell), "{generation:?}");
            assert!(off.iter().all(|(name, _)| READ_LATER.contains(name)), "{off:?}");
        }
    }

    const CHILD: &str = "LEONIDA_TEST_BY_GENERATION";

    /// The key the translations of a process have that begins with these variables: `path` says which way it comes to it,
    /// `table` which table it has (one entry: `switch` alone off for Ampere). `None`: there is no card here.
    fn key(path: &str, table: &str, vars: &[(&str, &str)]) -> Option<String> {
        let mut program = Command::new(std::env::current_exe().unwrap());
        program.args(["--exact", "by_generation::tests::a_process_of_its_own", "--nocapture"]);
        for (name, _) in std::env::vars_os() {
            if READ_LATER.iter().any(|n| name == *n) || name == "LEONIDA_HOST_GENERATION" || name == "LEONIDA_BY_GENERATION" {
                program.env_remove(name);
            }
        }
        let out = program.env(CHILD, format!("{path} {table}")).envs(vars.iter().copied()).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{said}{}", String::from_utf8_lossy(&out.stderr));
        said.lines().find_map(|l| l.split_once("the key is ")).map(|l| l.1.trim().to_owned())
    }

    /// The process [`key`] begins; alone it does nothing.
    #[test]
    fn a_process_of_its_own() {
        let Ok(asked) = std::env::var(CHILD) else { return };
        let (path, table) = asked.split_once(' ').unwrap();
        match table {
            "ours" => {}
            "some" => TRIAL.set(SOME).unwrap(),
            switch => {
                let name = READ_LATER.iter().find(|n| **n == switch).unwrap();
                TRIAL.set(Vec::leak(vec![(Generation::Ampere, &*Vec::leak(vec![(*name, "0")]))])).unwrap();
            }
        }
        match path {
            // As the game does: the device, then the first translation.
            "game" => drop(crate::host::host()),
            // As a preparing process may: the first that asks for the device is the key itself.
            "warm" => {}
            _ => unreachable!(),
        }
        let key = blake3::Hash::from(crate::shader_cache::translation());
        if crate::host::host().is_some() {
            println!("the key is {key}");
        }
    }

    /// The generations the table does not name have the key they had, and one it names has the key it would have with the
    /// switches set by hand, whichever way it is come to.
    #[test]
    fn the_key_changes_for_the_generation_that_has_something_off_and_for_no_other() {
        // (As on a card the table does not name, whatever the one here is.)
        let Some(plain) = key("game", "ours", &[("LEONIDA_BY_GENERATION", "0")]) else {
            println!("SKIP: no D3D12 device");
            return;
        };
        let on = |generation: &'static str| ("LEONIDA_HOST_GENERATION", generation);
        std::thread::scope(|s| {
            let same = [
                ("ours", "ada"),
                ("ours", "blackwell"),
                ("some", "ada"),
                ("some", "blackwell"),
            ];
            for path in ["game", "warm"] {
                let plain = &plain;
                s.spawn(move || {
                    for (table, generation) in same {
                        assert_eq!(key(path, table, &[on(generation)]).as_ref(), Some(plain), "{path} {table} {generation}");
                    }
                });
            }
            s.spawn(|| {
                let older = key("game", "ours", &[("LEONIDA_ROOT_TABLES", "0"), ("LEONIDA_PACKED_SHIFTS", "0")]);
                assert_ne!(older.as_ref(), Some(&plain));
                for (path, generation) in [("game", "ampere"), ("warm", "ampere"), ("game", "turing"), ("warm", "turing")] {
                    assert_eq!(key(path, "ours", &[on(generation)]), older, "{path} {generation}");
                }
            });
            s.spawn(|| {
                let all = [("LEONIDA_ROOT_TABLES", "0"), ("LEONIDA_PACKED_SHIFTS", "0"), ("LEONIDA_NAMED_CONSTANTS", "0")];
                let by_hand = key("game", "ours", &all);
                assert_ne!(by_hand.as_ref(), Some(&plain));
                for path in ["game", "warm"] {
                    assert_eq!(key(path, "some", &[on("ampere")]), by_hand, "{path}");
                }
                assert_eq!(key("game", "some", &[on("ampere"), ("LEONIDA_BY_GENERATION", "0")]).as_ref(), Some(&plain));
                let on_by_hand = [on("ampere"), ("LEONIDA_ROOT_TABLES", "1"), ("LEONIDA_PACKED_SHIFTS", "1"), ("LEONIDA_NAMED_CONSTANTS", "1")];
                let named = key("game", "ours", &[on("ada"), ("LEONIDA_NAMED_CONSTANTS", "1")]);
                assert_eq!(key("game", "some", &on_by_hand), named, "the player's word stands");
            });
        });
    }

    /// None of them is read before the card is known: off for a generation, each gives the key it gives set by hand.
    #[test]
    fn each_switch_is_read_once_the_card_is_known() {
        let Some(plain) = key("game", "ours", &[("LEONIDA_HOST_GENERATION", "ada")]) else {
            println!("SKIP: no D3D12 device");
            return;
        };
        let nvidia = crate::host::host().and_then(|h| h.adapter_vendor_id()) == Some(NVIDIA);
        let pairs_on = nvidia && !crate::host::on_wine();
        std::thread::scope(|s| {
            for half in READ_LATER.chunks(READ_LATER.len().div_ceil(3)) {
                let plain = &plain;
                s.spawn(move || {
                    for switch in half {
                        let by_hand = key("game", "ours", &[(switch, "0"), ("LEONIDA_HOST_GENERATION", "ada")]);
                        let programs_own = matches!(*switch, "LEONIDA_ROOT_TABLES_PIXEL" | "LEONIDA_CUBE_ARRAYS");
                        // (Off already on another card or under Wine: there, held against the key it gives on.)
                        let on = (*switch == "LEONIDA_HALF_PAIRS" && !pairs_on)
                            .then(|| key("game", "ours", &[(switch, "1"), ("LEONIDA_HOST_GENERATION", "ada")]).unwrap());
                        assert_eq!(by_hand.as_ref() == Some(on.as_ref().unwrap_or(plain)), programs_own, "{switch}");
                        for path in ["game", "warm"] {
                            assert_eq!(key(path, switch, &[("LEONIDA_HOST_GENERATION", "ampere")]), by_hand, "{path} {switch}");
                        }
                    }
                });
            }
        });
    }
}

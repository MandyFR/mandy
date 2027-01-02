//! What the settings menu and the launcher say of a setting that waits for the next start against what it does
//! (`leonida_game::settings::When`): the words "at the next start" stay with a setting for as long as it waits, in every
//! language, and go with the change that has it taken in play.

use std::path::Path;

use leonida_game::settings::{SETTINGS, When};

/// How each language says it, in small letters, in the menu's texts (`locales`) and in the launcher's.
const WORDS: &[(&str, &[&str])] = &[
    ("de", &["nächsten start"]),
    ("en", &["next start"]),
    ("es", &["próximo inicio"]),
    ("fr", &["prochain lancement"]),
    ("it", &["prossimo avvio"]),
    (
        "pl",
        &[
            "następnym uruchomieni",
            "następnego uruchomieni",
            "następnym starci",
            "następnego start",
        ],
    ),
    ("pt", &["próximo início", "próxima inicialização"]),
    ("pt-BR", &["próximo início", "próxima inicialização"]),
    ("ru", &["следующего запуска", "следующем запуске"]),
    ("tr", &["sonraki başlat", "sonraki açılış"]),
    ("zh-CN", &["下次启动"]),
    ("zh-TW", &["下次啟動"]),
];

/// Settings taken in play of which a part waits all the same, and says so: some of the trainer's actions, one of the
/// frame generators, and the samplers inside the title's shaders.
const PARTLY: &[&str] = &["trainer", "frame_generator", "anisotropic_16"];

/// The value of `key` in a file of texts, one to a line.
fn text<'a>(all: &'a str, key: &str) -> Option<&'a str> {
    let from = format!("\"{key}\": \"");
    let line = all
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(&from))?;
    line.trim_end().trim_end_matches(',').strip_suffix('"')
}

/// Each language's file in `folder` with its words, and how many there are.
fn languages(folder: &str) -> Vec<(String, String, &'static [&'static str])> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(folder);
    let mut all = Vec::new();
    for file in std::fs::read_dir(&folder)
        .expect("the folder of texts")
        .map(|f| f.unwrap().path())
    {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        if name.contains('.') {
            continue; // (the backend's own messages)
        }
        let (_, words) = WORDS
            .iter()
            .find(|w| w.0 == name)
            .unwrap_or_else(|| panic!("{name}: how does it say it?"));
        all.push((name, std::fs::read_to_string(&file).unwrap(), *words));
    }
    all
}

#[test]
fn a_setting_taken_in_play_is_not_said_to_wait() {
    for (folder, of) in [
        ("locales", "about"),
        ("launcher/src/lib/i18n/locales", "hint"),
    ] {
        let languages = languages(folder);
        assert!(languages.len() >= 6, "{folder}");
        for (language, all, words) in &languages {
            let mut looked = 0;
            for s in SETTINGS {
                let Some(said) = text(all, &format!("setting.{}.{of}", s.key)) else {
                    continue;
                };
                looked += 1;
                let waits = words.iter().any(|w| said.to_lowercase().contains(w));
                assert!(
                    !waits || matches!(s.when, When::Start(_)) || PARTLY.contains(&s.key),
                    "{folder} {language}, {}: {said}",
                    s.key
                );
            }
            assert!(looked > 10, "{folder} {language}: {looked} texts looked at");
        }
    }
}

/// The launcher has no other place to say it: a setting that waits says so there, in its hint.
#[test]
fn a_setting_that_waits_says_so_in_the_launcher() {
    let waits: Vec<&str> = SETTINGS
        .iter()
        .filter(|s| matches!(s.when, When::Start(_)))
        .map(|s| s.key)
        .collect();
    assert_eq!(
        waits,
        [
            "resolution",
            "hdr",
            "depth_of_field",
            "heat_haze",
            "picture_preset",
            "nvapi_cvv",
            "ultimate_edition",
            "rt_lod_light_shadows",
            "shadow_alpha_tinted_shadows",
            "shadow_long_shadows",
            "shadow_particle_shadows"
        ]
    );
    for (language, all, words) in &languages("launcher/src/lib/i18n/locales") {
        for key in &waits {
            // (Some have no hint at all: the launcher names them and says no more.)
            let said = text(all, &format!("setting.{key}.hint")).unwrap_or_default();
            assert!(
                said.is_empty() || words.iter().any(|w| said.to_lowercase().contains(w)),
                "{language}, {key}: {said}"
            );
        }
    }
}

/// The reasons and the notes in the settings file are the table's own.
#[test]
fn the_table_says_next_start_of_none_that_does_not_wait() {
    for s in SETTINGS
        .iter()
        .filter(|s| !matches!(s.when, When::Start(_)) && !PARTLY.contains(&s.key))
    {
        assert!(!s.about.contains("next start"), "{}: {}", s.key, s.about);
    }
}

// Leonida's part of the co-op engine's config: included into `config.rs`. Written for Leonida.

/// Where the engine keeps its files (its player id, its settings); Leonida's `online\` folder
/// instead of Menyoo's `menyooStuff\` beside the exe. Before the engine first reads it.
pub fn leonida_set_stuff_dir(dir: PathBuf) {
    let _ = DEFAULT_STUFF_DIR.set(dir);
}

#[cfg(test)]
mod leonida_config_tests {
    use super::*;

    #[test]
    fn more_players_than_a_session_holds_are_brought_down_to_it() {
        for (said, kept) in [("2", 2), ("8", 8), ("9", 8), ("16", 8), ("300", 8), ("1", 2)] {
            let cfg = MenyooConfig::parse_ini(&format!("[coop]\nlobby_max_players = {said}\n"));
            assert_eq!(cfg.coop_lobby_max_players, kept, "{said}");
        }
    }
}

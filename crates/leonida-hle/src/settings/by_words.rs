//! A row of F1 given a value by the words of the settings files, for a test with no keyboard and no mouse
//! (`apps/leonida` `game_actions.rs`, the command `setting <key> <value>`). The value goes the way of the row itself
//! ([`look::set_to`]): what is fixed, faded or not offered there is refused here, the files are written and the features
//! told as they are when a player picks it.

use super::look::{self, Item};
use super::{State, When, choices, extra, menu};

/// Gives the row of `key` the `value`, as it is written in `settings.ini` or in the menu's own file (`default` too). What
/// it had, what it has and when that counts, in one line; or why nothing was changed.
pub fn set_by_words(key: &str, value: &str) -> Result<String, String> {
    // (A switch of a variable's, with no row: to see the one beside the other in one run.)
    if key == RAW_ON_SCREEN {
        return raw_on_screen(value);
    }
    let mut guard = super::state();
    let s = guard.as_mut().ok_or("the settings are not there")?;
    let done = change(s, key, value);
    if menu::is_open() {
        menu::show(s);
    }
    done
}

/// `LEONIDA_RR_RAW_ON_SCREEN` while the title runs.
const RAW_ON_SCREEN: &str = "raw_reflections_on_screen";

fn raw_on_screen(value: &str) -> Result<String, String> {
    use leonida_gpu::rr::raw;
    let on = match value.to_ascii_lowercase().as_str() {
        "1" | "on" | "default" => true,
        "0" | "off" => false,
        _ => return Err(format!("{value} is none of its values: default, 0, 1")),
    };
    let was = raw::on_screen();
    raw::ask_on_screen(on);
    Ok(format!("{} -> {}, taken now", u8::from(was), u8::from(on)))
}

fn change(s: &mut State, key: &str, value: &str) -> Result<String, String> {
    let item = row(s, key)?;
    if look::fixed(s, item) {
        return Err(format!("fixed by {} for this run", fixed_by(s, item)));
    }
    let list = choices::of(s, item).ok_or("its row has no values")?;
    let to = place(s, item, &list, value)?;
    if look::dimmed(s, item, &list).get(to) == Some(&true) {
        return Err(format!("{value} cannot be chosen here: F1 shows it faded"));
    }
    let was = words(s, item);
    // (The foot of the menu keeps what it says; what the change has to say goes into the line.)
    let foot = s.menu.note.take();
    look::set_to(s, item, to);
    let said = std::mem::replace(&mut s.menu.note, foot);
    let said = said.map(|note| format!(" ({note})")).unwrap_or_default();
    let now = words(s, item);
    if was != now {
        return Ok(format!("{was} -> {now}, {}{said}", moment(s, item)));
    }
    let has_it = choices::of(s, item).is_some_and(|c| c.at == to && c.own.is_none());
    if has_it { Ok(format!("{now} already, nothing to change")) } else { Err(format!("F1 did not take it, still {now}{said}")) }
}

/// The row of a key of the files.
fn row(s: &State, key: &str) -> Result<Item, String> {
    if key == "keyboard_driving" {
        return Ok(Item::KeyboardDriving);
    }
    if key == look::IN_CONSOLE_ROW {
        return Err("a value of the console's row in F1, with no row of its own".to_owned());
    }
    if let Some(o) = s.opts.iter().position(|o| o.def.key == key) {
        let there = !look::without_row(s, o);
        return there.then_some(Item::Opt(o)).ok_or_else(|| "F1 has no row for it on this PC, as the others stand".to_owned());
    }
    extra::start(key).map(Item::Start).ok_or_else(|| "no setting of F1 has this key".to_owned())
}

/// Where the value of these words stands among those of the row.
fn place(s: &State, item: Item, list: &choices::Choices, value: &str) -> Result<usize, String> {
    let (raw, known): (Option<usize>, Vec<&str>) = match item {
        Item::Opt(o) => {
            let opt = &s.opts[o];
            // (The value that is the option's default is taken by leaving it at its default, as the row does.)
            let default = choices::default_value(opt);
            let is_default = |i: usize| default.is_some_and(|v| (opt.def.choices[i].value - v).abs() < 1e-4);
            let pick = super::parse(opt.def, value).map(|pick| pick.filter(|&i| !is_default(i)));
            (pick.map(menu::index), opt.def.choices.iter().map(|c| c.text).collect())
        }
        Item::Start(i) => {
            let values = extra::STARTS[i].values;
            let at = values.iter().position(|v| !v.0.is_empty() && v.0.eq_ignore_ascii_case(value));
            let at = if value.eq_ignore_ascii_case("default") { Some(0) } else { at };
            (at, values.iter().map(|v| v.0).filter(|v| !v.is_empty()).collect())
        }
        _ if value.eq_ignore_ascii_case("default") => (Some(look::keyboard_driving_default()), Vec::new()),
        _ => (["0", "1"].iter().position(|v| *v == value), vec!["0", "1"]),
    };
    let raw = raw.ok_or_else(|| format!("{value} is none of its values: default, {}", known.join(", ")))?;
    let at = list.list.iter().position(|c| c.raw == raw);
    at.ok_or_else(|| format!("F1 does not offer {value} on this PC"))
}

/// The value of the row, as the files write it.
fn words(s: &State, item: Item) -> String {
    match item {
        Item::Opt(o) => s.opts[o].text(s.opts[o].wanted),
        Item::Start(i) => match extra::kept(s, i) {
            kept if kept.is_empty() => "default".to_owned(),
            kept => kept,
        },
        _ => u8::from(crate::modules::gameinput::mouse::keyboard_driving_wanted()).to_string(),
    }
}

/// When the value it has now counts.
fn moment(s: &State, item: Item) -> String {
    let later = "waits for the next start";
    match item {
        Item::Opt(o) => match s.opts[o].when(s.live) {
            When::Start(why) => format!("{later}: {why}"),
            _ if look::given_and_waits(&s.opts[o]) => format!("{later}: this run cannot take it as it is"),
            When::Reset => "taken now, by the game's frame reset (about a second)".to_owned(),
            When::Now => "taken now".to_owned(),
        },
        _ if look::at_next_start(s, item) == Some(true) => later.to_owned(),
        _ => "taken now".to_owned(),
    }
}

/// What fixes a row for this run ([`look::fixed`]).
fn fixed_by(s: &State, item: Item) -> &'static str {
    let by = match item {
        Item::Opt(o) => s.opts[o].def.env,
        Item::Start(i) => extra::STARTS[i].first,
        _ => None,
    };
    by.unwrap_or("the command line")
}

#[cfg(test)]
mod tests {
    use super::super::cards::tests::state;
    use super::*;

    fn wanted(s: &State, key: &str) -> Option<&'static str> {
        let opt = s.opts.iter().find(|o| o.def.key == key).expect("an option");
        opt.wanted.map(|i| opt.def.choices[i].text)
    }

    /// The switch of the raw reflections' hits on the screen, which has no row.
    #[test]
    fn a_switch_without_a_row_goes_both_ways_and_refuses_the_rest() {
        assert!(raw_on_screen("1").is_ok(), "as it starts, whatever the variable says here");
        assert_eq!(raw_on_screen("0"), Ok("1 -> 0, taken now".to_owned()));
        assert!(!leonida_gpu::rr::raw::on_screen());
        assert!(raw_on_screen("2").is_err() && !leonida_gpu::rr::raw::on_screen());
        assert_eq!(raw_on_screen("default"), Ok("0 -> 1, taken now".to_owned()));
        assert!(leonida_gpu::rr::raw::on_screen());
    }

    /// A key taken in play: its value by its word or its number, said as taken now; the file has it, and the default is
    /// kept as no value at all, as the row does it.
    #[test]
    fn a_live_setting_is_taken_now_and_written() {
        let mut s = state(None);
        assert_eq!(change(&mut s, "color_sharpness", "0.5"), Ok("default (off) -> 0.5, taken now".to_owned()));
        assert_eq!(wanted(&s, "color_sharpness"), Some("0.5"));
        assert!(s.file.text().lines().any(|l| l.starts_with("color_sharpness") && l.ends_with("0.5")), "{}", s.file.text());
        assert_eq!(change(&mut s, "color_sharpness", "0.5"), Ok("0.5 already, nothing to change".to_owned()));
        assert_eq!(change(&mut s, "color_sharpness", "default"), Ok("0.5 -> default (off), taken now".to_owned()));
        assert_eq!(wanted(&s, "color_sharpness"), None);
        // A row kept in the menu's own file.
        assert_eq!(change(&mut s, "stretch", "1"), Ok("0 -> 1, taken now".to_owned()));
        assert_eq!(menu::value(&s, "stretch").as_deref(), Some("1"));
        assert_eq!(change(&mut s, "stretch", "0"), Ok("1 -> 0, taken now".to_owned()));
        assert_eq!(menu::value(&s, "stretch"), None, "a default is kept nowhere");
        assert_eq!(s.menu.note, None, "the foot of the menu is as it was");
    }

    /// One that waits says so, with why.
    #[test]
    fn a_setting_that_waits_says_so() {
        let mut s = state(None);
        for (key, value) in [("depth_of_field", "0"), ("hdr", "1")] {
            let said = change(&mut s, key, value).unwrap();
            assert!(said.contains("waits for the next start: "), "{key}: {said}");
        }
        assert_eq!(wanted(&s, "depth_of_field"), Some("off"));
        let said = change(&mut s, "skip_intro", "1").unwrap();
        assert_eq!(said, "0 -> 1, waits for the next start");
    }

    #[test]
    fn a_key_f1_has_not_is_refused() {
        let mut s = state(None);
        for key in ["full_reflection", "", "*restart", "=jump", "+stretch", ">pad"] {
            assert_eq!(change(&mut s, key, "1"), Err("no setting of F1 has this key".to_owned()), "{key:?}");
        }
        assert!(change(&mut s, look::IN_CONSOLE_ROW, "1").is_err_and(|why| why.contains("console")));
        // (It counts only while no cap is set.)
        assert!(change(&mut s, "sync_interval", "1").is_err_and(|why| why.contains("no row")));
        assert_eq!(s.file.text(), state(None).file.text(), "nothing is written");
    }

    #[test]
    fn a_value_the_setting_has_not_is_refused() {
        let mut s = state(None);
        for (key, value, known) in
            [("full_reflections", "maybe", "off, on"), ("color_sharpness", "7", "off, 0.1, 0.2"), ("rr_preset", "K", "E, D, F"), ("stretch", "on", "0, 1")]
        {
            let why = change(&mut s, key, value).unwrap_err();
            assert!(why.starts_with(&format!("{value} is none of its values: ")) && why.contains(known), "{key}: {why}");
        }
        assert_eq!(change(&mut s, "keyboard_driving", "2"), Err("2 is none of its values: default, 0, 1".to_owned()));
        assert_eq!(s.file.text(), state(None).file.text(), "nothing is written");
    }

    #[test]
    fn what_a_variable_fixes_is_refused() {
        let mut s = state(Some("full_reflections"));
        let why = change(&mut s, "full_reflections", "1").unwrap_err();
        assert_eq!(why, "fixed by LEONIDA_FULL_REFLECTIONS for this run");
        assert_eq!(wanted(&s, "full_reflections"), None);
    }
}

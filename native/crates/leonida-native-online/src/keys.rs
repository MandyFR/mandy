//! The two keys of a session, those of `controls.ini` by the usual engine's rules, and the names of keys.
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

include!(concat!(env!("OUT_DIR"), "/keys.rs"));

struct Keys {
    chat: Vec<u8>,
    accept: Vec<u8>,
}

static KEYS: Mutex<Keys> = Mutex::new(Keys { chat: Vec::new(), accept: Vec::new() });
/// The key that opens F1.
static MENU: AtomicU8 = AtomicU8::new(0x70);

fn keys() -> std::sync::MutexGuard<'static, Keys> {
    KEYS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn has_menu_key(vk: u8) {
    MENU.store(vk, Relaxed);
}

/// The player's keys: `whole`, a line for every control as they stand, and `file`, what the player's file says by itself.
pub(crate) fn follow(whole: &str, file: &str) {
    *keys() = keys_of(whole, file);
}

fn keys_of(whole: &str, file: &str) -> Keys {
    let (whole, own) = (parse_ini_text(whole), parse_ini_text(file));
    let read = |text: &str| text.split(',').filter_map(|name| parse_vk(name.trim())).collect::<Vec<u8>>();
    let others = |vk: u8| whole.iter().any(|(control, keys)| !control.starts_with("online") && read(keys).contains(&vk));
    // (Asked for by the player: as asked. The one it has by itself gives way to what the player's keys do with it. Either is where `whole` has it: at its
    // place on the player's keyboard.)
    let of = |names: [&str; 2], usual: &str| {
        let asked = names.iter().find_map(|name| own.get(*name)).map(String::as_str);
        let keys = read(whole.get(names[0]).map_or(asked.unwrap_or(usual), String::as_str));
        keys.into_iter().filter(|vk| asked.is_some() || !others(*vk)).collect::<Vec<u8>>()
    };
    let chat = of(["online_chat", "onlinechat"], CHAT_KEY);
    let mut accept = of(["online_accept", "onlineaccept"], ACCEPT_KEY);
    if !["online_accept", "onlineaccept"].iter().any(|name| own.contains_key(*name)) {
        accept.retain(|vk| !chat.contains(vk));
    }
    Keys { chat, accept }
}

/// The keys of a control as the player reads them; `none` where it has none.
pub(crate) fn shown_binding(control: &str) -> Option<String> {
    let keys = keys();
    let of = match control {
        "online_chat" => &keys.chat,
        "online_accept" => &keys.accept,
        _ => return None,
    };
    if of.is_empty() {
        return Some("none".to_owned());
    }
    let names: Vec<String> = of.iter().map(|vk| vk_name(*vk)).collect();
    Some(as_printed(&names.join(", "), layout_char))
}

pub(crate) fn chat_key_held(vks: &[u8]) -> bool {
    any_held(&keys().chat, vks)
}

pub(crate) fn accept_key_held(vks: &[u8]) -> bool {
    any_held(&keys().accept, vks)
}

pub(crate) fn menu_key() -> u8 {
    MENU.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_of_a_session_are_where_the_others_are() {
        let of = |whole: &str, file: &str| {
            let keys = keys_of(whole, file);
            (keys.chat, keys.accept)
        };
        assert_eq!(of("move_up = W\nonline_chat = Y\nonline_accept = U\n", ""), (vec![b'Y'], vec![b'U']));
        // On a German keyboard Z has the place of Y, and aiming has Y.
        assert_eq!(of("aim_key = Y\nonline_chat = Z\nonline_accept = U\n", "profile = classic\n"), (vec![b'Z'], vec![b'U']));
        // By themselves they give way to a control's key; one the player asked for stays.
        assert_eq!(of("jump = Y\nonline_chat = Y\nonline_accept = U\n", ""), (vec![], vec![b'U']));
        assert_eq!(of("jump = K\nonline_chat = K\nonline_accept = U\n", "online_chat = K\n"), (vec![b'K'], vec![b'U']));
    }
}

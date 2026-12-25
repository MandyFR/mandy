//! An invitation as people read it out, type it and paste it.

use crate::crypto::{LETTERS, SECRET_LEN, Secret};

/// A room's code before the secret.
const CODE_LEN: usize = 6;

/// What stands between the groups of letters: spaces, and the dashes a chat makes of one.
fn between(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '_' | '\u{2010}'..='\u{2015}' | '\u{2212}')
}

/// The letters of `text`, in capitals; `None` when something else is in it.
pub(crate) fn letters(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .filter(|c| !between(*c))
        .map(|c| {
            u8::try_from(c.to_ascii_uppercase())
                .ok()
                .filter(|b| LETTERS.contains(b))
        })
        .collect()
}

/// What of a secret a text has in it.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing: a short code or an address alone, or no invitation at all.
    None,
    /// A part of one: the invitation was not copied whole.
    Cut,
    Whole(Secret),
}

/// The code (with its dash) and the secret of fourteen letters.
fn code_and_secret(all: &[u8]) -> Option<(String, Secret)> {
    if all.len() != CODE_LEN + SECRET_LEN {
        return None;
    }
    let all = std::str::from_utf8(all).ok()?;
    let code = format!("{}-{}", &all[..CODE_LEN / 2], &all[CODE_LEN / 2..CODE_LEN]);
    Some((code, Secret::parse(&all[CODE_LEN..])?))
}

/// `text` without its secret (where to go, as before there were secrets), and that secret.
pub fn split(text: &str) -> (String, Found) {
    let text = text.trim();
    let not_ours = |c: char| !c.is_ascii_alphanumeric();
    // An address: the secret is behind a `#`. Extra `#`s may have been copied along with it, so
    // look behind each from the right until one has a whole secret; otherwise a room code below
    // may still be whole.
    let had_hash = text.contains('#');
    for (at, _) in text.match_indices('#').rev() {
        let (to, after) = (&text[..at], &text[at + 1..]);
        let word = after
            .split(|c: char| c.is_whitespace() || c == '#')
            .next()
            .unwrap_or_default()
            .trim_matches(not_ours);
        if let Some(secret) = Secret::parse(word).or_else(|| Secret::parse(after)) {
            return (to.trim().to_owned(), Found::Whole(secret));
        }
    }
    // A room: one word of a longer text, with its dashes; alone they may be missing.
    let alone = !text.contains(char::is_whitespace);
    let whole = |text: &str| {
        text.split_whitespace()
            .map(|w| w.trim_matches(not_ours))
            .filter(|word| alone || word.contains(between))
            .find_map(|word| {
                let (code, secret) = letters(word).as_deref().and_then(code_and_secret)?;
                Some((word.to_owned(), code, secret))
            })
    };
    if let Some((mut word, mut code, secret)) = whole(text) {
        // Wherever it stands, inside a longer word too, then each other word that is an invitation (the same one, written
        // another way). The text gets shorter each round.
        let mut to = text.to_owned();
        loop {
            to = to.replace(&word, &code);
            match whole(&to) {
                Some(next) => (word, code, _) = next,
                None => return (to, Found::Whole(secret)),
            }
        }
    }
    // The same in several words, as it was read out; behind the address of a relay or not.
    let (relay, rest) = match text.split_once(char::is_whitespace) {
        Some((first, rest)) if first.contains(['.', ':']) => (Some(first), rest),
        _ => (None, text),
    };
    let groups: Vec<usize> = rest
        .split(between)
        .map(str::len)
        .filter(|n| *n != 0)
        .collect();
    let Some(all) = letters(rest) else {
        return (
            text.to_owned(),
            if had_hash { Found::Cut } else { Found::None },
        );
    };
    if matches!(groups[..], [3, 3, 4, 4] | [3, 3, 8] | [6, 4, 4] | [6, 8])
        && let Some((code, secret)) = code_and_secret(&all)
    {
        let to = relay.map_or_else(|| code.clone(), |relay| format!("{relay} {code}"));
        return (to, Found::Whole(secret));
    }
    // Longer than a code and not the whole: some letters too few, or too many.
    let cut = (CODE_LEN + 1..=CODE_LEN + 2 * SECRET_LEN).contains(&all.len())
        && (alone || groups[0] == CODE_LEN / 2 || groups[0] == CODE_LEN)
        && rest.contains(|c: char| c.is_ascii_digit() || c == '-');
    (
        text.to_owned(),
        if had_hash || cut {
            Found::Cut
        } else {
            Found::None
        },
    )
}

/// The invitation: where to go (a room's code, alone or behind its relay's address, or a host's
/// address) with `secret` behind it.
pub fn whole(to: &str, secret: &Secret) -> String {
    // (A space copied with it is no part of it: a code would be taken for an address.)
    let to = to.trim();
    let last = to.rsplit(char::is_whitespace).next().unwrap_or_default();
    let is_code = last.len() == CODE_LEN + 1
        && last.as_bytes()[CODE_LEN / 2] == b'-'
        && letters(last).is_some_and(|l| l.len() == CODE_LEN);
    format!("{to}{}{}", if is_code { '-' } else { '#' }, secret.text())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> Secret {
        Secret::parse("4HTQ-XB7P").unwrap()
    }

    #[test]
    fn an_invitation_is_read_however_it_was_copied_typed_or_read_out() {
        let is = |text: &str, to: &str| {
            assert_eq!(
                split(text),
                (to.to_owned(), Found::Whole(secret())),
                "{text}"
            );
        };
        for text in [
            "K7M-9P2-4HTQ-XB7P",
            " k7m9p24htqxb7p ",
            "k7m-9p2-4htq-xb7p",
            "K7M9P2-4HTQXB7P",
            "k7m 9p2 4htq xb7p",
            "K7M-9P2 4HTQ-XB7P",
            "K7M9P2 4HTQXB7P",
            "K7M\u{2013}9P2\u{2013}4HTQ\u{2013}XB7P",
        ] {
            is(text, "K7M-9P2");
        }
        is("Viens ! **K7M-9P2-4HTQ-XB7P**.", "Viens ! **K7M-9P2**.");
        is(
            "192.168.1.40:27019 K7M-9P2-4HTQ-XB7P",
            "192.168.1.40:27019 K7M-9P2",
        );
        is(
            "192.168.1.40:27019 k7m 9p2 4htq xb7p",
            "192.168.1.40:27019 K7M-9P2",
        );
        is("192.168.1.20:7788#4HTQ-XB7P", "192.168.1.20:7788");
        is("192.168.1.20 # 4htq xb7p", "192.168.1.20");
        is("`192.168.1.20:7788#4htqxb7p` viens", "`192.168.1.20:7788");
        is("[2001:db8::1]:7788#4HTQ-XB7P", "[2001:db8::1]:7788");
    }

    #[test]
    fn extra_hashes_do_not_hide_the_invitation() {
        let is = |text: &str, to: &str| {
            assert_eq!(
                split(text),
                (to.to_owned(), Found::Whole(secret())),
                "{text}"
            );
        };
        is("#general K7M-9P2-4HTQ-XB7P", "#general K7M-9P2");
        is("192.168.1.20:7788#4HTQ-XB7P #note", "192.168.1.20:7788");
        is("192.168.1.20:7788#4HTQ-XB7P#note", "192.168.1.20:7788");
        // Extra `#` without a whole secret behind any of them still cuts.
        for cut in [
            "#general K7M-9P2-4HTQ",
            "192.168.1.20:7788#4HTQ #note",
            "192.168.1.20:7788#4HTQ-XB7 #note",
        ] {
            assert_eq!(split(cut).1, Found::Cut, "{cut}");
        }
    }

    #[test]
    fn a_text_without_a_whole_secret_has_none() {
        for text in [
            "",
            "K7M-9P2",
            "k7m9p2",
            "192.168.1.20:7788",
            "[2001:db8::1]:7788",
            "K7M-9P2:password",
            "192.168.1.40:27019 K7M-9P2",
            "hello there",
            "bonjour tout le monde",
            "Join me! 192.168.1.40:27019 K7M-9P2",
        ] {
            assert_eq!(split(text), (text.to_owned(), Found::None), "{text}");
        }
        for cut in [
            "K7M-9P2-4HTQ",
            "K7M-9P2-4HTQ-XB7",
            "K7M-9P2-4HTQ-XB7PP",
            "k7m9p24htqxb7",
            "192.168.1.40:27019 K7M-9P2-4HTQ",
            "192.168.1.20:7788#",
            "192.168.1.20:7788#4HTQ",
            "192.168.1.20:7788#4HTQ-XB70",
        ] {
            assert_eq!(split(cut).1, Found::Cut, "{cut}");
        }
    }

    #[test]
    fn what_is_given_out_is_read_back() {
        for to in [
            "K7M-9P2",
            "192.168.1.40:27019 K7M-9P2",
            "203.0.113.5:7788",
            "[::1]:7788",
        ] {
            let invitation = whole(to, &secret());
            assert_eq!(
                split(&invitation),
                (to.to_owned(), Found::Whole(secret())),
                "{to}"
            );
        }
        assert_eq!(whole("K7M-9P2", &secret()), "K7M-9P2-4HTQ-XB7P");
        assert_eq!(whole("1.2.3.4:7788", &secret()), "1.2.3.4:7788#4HTQ-XB7P");
        for _ in 0..500 {
            let s = Secret::random().unwrap();
            assert_eq!(
                split(&whole("K7M-9P2", &s)),
                ("K7M-9P2".to_owned(), Found::Whole(s))
            );
        }
    }

    /// The first place that has the letters may be inside a longer word: what is left must have the secret nowhere.
    #[test]
    fn the_secret_stays_in_no_word_around_the_invitation() {
        for (text, to) in [
            ("re:K7M-9P2-4HTQ-XB7P_tail K7M-9P2-4HTQ-XB7P", "re:K7M-9P2_tail K7M-9P2"),
            ("K7M-9P2-4HTQ-XB7P, re:K7M-9P2-4HTQ-XB7P", "K7M-9P2, re:K7M-9P2"),
            ("Viens !\t **K7M-9P2-4HTQ-XB7P**.", "Viens !\t **K7M-9P2**."),
            ("K7M-9P2-4HTQ-XB7P k7m-9p2-4htq-xb7p", "K7M-9P2 K7M-9P2"),
            ("k7m-9p2-4htq-xb7p, K7M-9P2-4HTQXB7P !", "K7M-9P2, K7M-9P2 !"),
        ] {
            assert_eq!(split(text), (to.to_owned(), Found::Whole(secret())), "{text}");
            assert!(!to.contains("4HTQ"));
        }
    }

    #[test]
    fn a_space_around_a_code_or_an_address_changes_nothing_of_the_invitation() {
        for (to, expected) in [
            ("K7M-9P2 ", "K7M-9P2-4HTQ-XB7P"),
            (" \tK7M-9P2  \n", "K7M-9P2-4HTQ-XB7P"),
            (" 192.168.1.40:27019 K7M-9P2 ", "192.168.1.40:27019 K7M-9P2-4HTQ-XB7P"),
            ("1.2.3.4:7788 ", "1.2.3.4:7788#4HTQ-XB7P"),
        ] {
            assert_eq!(whole(to, &secret()), expected, "{to:?}");
            assert_eq!(split(expected), (to.trim().to_owned(), Found::Whole(secret())));
        }
    }
}

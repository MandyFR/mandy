// A player who burns, as the others see them: included into `hook.rs`. Written for Leonida.
//
// Who stands in the flames is found at home (`leonida_blasts.rs`), and the character that stands for a friend is kept from
// fire here: it never caught any, and a friend who burned walked about here as if nothing was. So each says whether their
// own character burns, by the title's list of fires, and in the others' games the one that stands for them is lit by the
// title's own call, as its scripts light one, and put out when they are.
//
// The title lights none that flames cannot harm: the character is open to them for the call that lights it, and no
// longer. It loses nothing by them.
//
// `LEONIDA_ONLINE_ALIGHT=0`: this player says nothing of it, and nobody burns here for it.

fn burning_is_shared() -> bool {
    static SHARED: OnceLock<bool> = OnceLock::new();
    *SHARED.get_or_init(|| std::env::var("LEONIDA_ONLINE_ALIGHT").map_or(true, |v| !matches!(v.trim(), "0" | "off")))
}

/// A friend who burns, and what was lit for them here.
#[derive(Clone, Copy, Debug)]
struct Alight {
    peer: u32,
    /// The title's word for the character that stands for them, and where it is.
    word: u32,
    at: [f32; 3],
    number: Option<u32>,
    lit_ms: u64,
    tries: u8,
}

/// Lights an entity the title keeps from flames, which it stays kept from.
fn light_one_kept_from_fire(base: u64, rvas: &RvaTable, entity: u64) -> Option<u32> {
    let has = proofs_of(base, rvas, entity_number(rvas, entity))
        .and_then(|comp| trainer::safe_read::<u32>((comp + 0x10) as usize))
        .unwrap_or(0);
    let kept = has & (FIRE | ANYTHING);
    set_proofs_of(base, rvas, entity, kept, false);
    let number = light_a_fire_on(base, rvas, [0.0; 3], entity);
    set_proofs_of(base, rvas, entity, kept, true);
    number
}

impl Flames {
    /// `on_things`: the fires that burn on somebody or something; `me` and `words`: the title's words for this player's
    /// character and for those of `now.others`.
    fn step_alight(
        &mut self,
        base: u64,
        rvas: &RvaTable,
        on_things: &[FireHere],
        me: Option<u32>,
        words: &[Option<u32>],
        now: &FlamesNow,
    ) {
        let burn_on = |word: u32| on_things.iter().filter(move |f| f.on == Some(word));
        crate::coop::leonida_say_alight(me.is_some_and(|me| burn_on(me).next().is_some()));

        let said = crate::coop::leonida_others_alight();
        let burning: Vec<(&FlamesOf, u32)> = now
            .others
            .iter()
            .zip(words)
            .filter(|(o, _)| said.contains(&o.peer))
            .filter_map(|(o, word)| Some((o, (*word)?)))
            .collect();
        self.alight.retain(|a| {
            let burns = burning.iter().any(|(o, word)| (o.peer, *word) == (a.peer, a.word));
            if !burns {
                // (One the title lit there itself as well.)
                burn_on(a.word).filter(|f| f.number.is_none()).for_each(|f| put_out_here(base, rvas, f));
                a.number.into_iter().for_each(|n| put_out(base, rvas, n));
                tracing::info!(target: "leonida_coop::meter", "online: player {} burns no more", a.peer);
            }
            burns
        });
        for (other, word) in burning {
            let i = self.alight.iter().position(|a| a.peer == other.peer).unwrap_or_else(|| {
                self.alight.push(Alight { peer: other.peer, word, at: [0.0; 3], number: None, lit_ms: 0, tries: 0 });
                self.alight.len() - 1
            });
            let a = &mut self.alight[i];
            if let Some((_, _, _, at)) = trainer::read_entity_basis_and_pos(other.character, rvas) {
                a.at = at;
            }
            let since = now.now_ms.saturating_sub(a.lit_ms);
            if burn_on(word).next().is_some() || a.tries >= AGAIN_MOST || (a.lit_ms != 0 && since < AGAIN_AFTER_MS) {
                continue;
            }
            // What was lit before is over: the title let it go, in the water for one.
            a.number.take().into_iter().for_each(|n| put_out(base, rvas, n));
            (a.lit_ms, a.tries) = (now.now_ms, a.tries + 1);
            a.number = light_one_kept_from_fire(base, rvas, other.character);
            tracing::info!(
                target: "leonida_coop::meter",
                "online: player {} burns: their character here {} (time {})",
                a.peer,
                if a.number.is_some() { "is lit" } else { "could not be lit" },
                a.tries
            );
        }
    }
}

#[cfg(test)]
mod leonida_alight_tests {
    use super::fake_fires::{asked, begins_on, burn_on, burn_out_all, fires, goes_out, refuses};
    use super::fake_title::{BASE, Kind, Title, proofs, set_place, set_proofs, title};
    use super::*;

    const FRIEND: u32 = 7;
    const HERE: [f32; 3] = [100.0, 200.0, 20.0];
    /// What the character that stands for a friend is kept from.
    const KEPT: u32 = FIRE | BLASTS | STEAM_AND_SMOKE | 1 << 3;

    struct World {
        t: Title,
        me: u64,
        friend: u64,
    }

    impl World {
        fn new() -> Self {
            let mut t = title();
            fires(&mut t);
            crate::coop::leonida_forget_burns();
            let (me, friend) = (t.player(HERE), t.make(Kind::Ped, [HERE[0] + 5.0, HERE[1], HERE[2]]));
            set_proofs(friend, KEPT);
            Self { t, me, friend }
        }

        fn word(&self, ped: u64) -> Option<u32> {
            title_word(BASE, &self.t.table, self.t.table.ped_pool, ped)
        }

        /// Updates of the game from `from` to `to`, 28 a second.
        fn plays(&self, peace: bool, from: u64, to: u64) {
            let others = [FlamesOf { peer: FRIEND, character: self.friend, may_burn_me: !peace }];
            for now_ms in (from..to).step_by(36) {
                let at = super::fake_title::place(self.me);
                let now = FlamesNow { me: [self.me, 0], at, others: &others, may_burn_me: !peace, now_ms };
                step_flames(BASE, &self.t.table, &now);
            }
        }
    }

    /// Each says it of their own character alone, for as long as there is a fire on it.
    #[test]
    fn a_player_says_that_they_burn_for_as_long_as_they_do() {
        let w = World::new();
        let on_the_friend = begins_on(HERE, None, w.word(w.friend).unwrap());
        w.plays(false, 1_000, 1_200);
        assert!(!crate::coop::leonida_own_alight());
        let on_me = begins_on(HERE, w.word(w.friend), w.word(w.me).unwrap());
        w.plays(false, 1_200, 1_400);
        assert!(crate::coop::leonida_own_alight());
        assert!(crate::coop::leonida_own_fires().is_empty(), "it is no fire on the ground");
        goes_out(on_me);
        w.plays(false, 1_400, 1_600);
        assert!(!crate::coop::leonida_own_alight());
        // Nobody said that the friend burns, or that they do not: what the title did there is left alone.
        assert_eq!(burn_on(w.word(w.friend)), 1);
        goes_out(on_the_friend);
    }

    /// The friend walks into a fire: their character here burns until they do not, and is kept from harm all along.
    #[test]
    fn a_friend_who_burns_is_seen_burning_and_loses_nothing_here() {
        let w = World::new();
        w.plays(false, 1_000, 1_200);
        assert_eq!(asked(), 0);
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 1_200, 5_000);
        assert_eq!((burn_on(w.word(w.friend)), asked()), (1, 1), "lit, and once");
        assert_eq!(proofs(w.friend), KEPT, "nothing can harm it that could not before");
        assert!(!crate::coop::leonida_own_alight(), "and it is not said back as this player's");
        // The title lets it go, in the water for one: lit again if they still burn, but not for ever.
        burn_out_all();
        w.plays(false, 5_000, 5_400);
        assert_eq!((burn_on(w.word(w.friend)), asked()), (1, 2));
        crate::coop::leonida_heard_alight(FRIEND, false);
        w.plays(false, 5_400, 5_600);
        assert_eq!((burn_on(w.word(w.friend)), proofs(w.friend)), (0, KEPT));
        w.plays(false, 5_600, 9_000);
        assert_eq!(asked(), 2);
        // The next time it is a new one; and at the end of the session nobody is left burning.
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 9_000, 9_200);
        assert_eq!(burn_on(w.word(w.friend)), 1);
        forget_flames(BASE, &w.t.table);
        assert_eq!(burn_on(w.word(w.friend)), 0);
    }

    /// The one that stands for them is another, after they died for one: it burns if they do, and the old one no more.
    #[test]
    fn it_is_the_character_that_stands_for_them_now() {
        let mut w = World::new();
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 1_000, 1_200);
        let before = std::mem::replace(&mut w.friend, w.t.make(Kind::Ped, HERE));
        set_proofs(w.friend, KEPT);
        w.plays(false, 1_200, 1_400);
        assert_eq!((burn_on(w.word(before)), burn_on(w.word(w.friend))), (0, 1));
    }

    #[test]
    fn a_title_that_refuses_is_not_asked_for_ever() {
        let w = World::new();
        refuses(true);
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(false, 1_000, 60_000);
        assert_eq!((asked(), proofs(w.friend)), (usize::from(AGAIN_MOST), KEPT));
    }

    /// Where the players leave each other alone, who stands beside a friend who burns does not catch fire from them.
    #[test]
    fn who_leaves_the_other_alone_does_not_burn_with_them() {
        let w = World::new();
        crate::coop::leonida_heard_alight(FRIEND, true);
        w.plays(true, 1_000, 1_400);
        assert_eq!(proofs(w.me) & FIRE, FIRE);
        set_place(w.me, [HERE[0] - 60.0, HERE[1], HERE[2]]);
        w.plays(true, 1_400, 1_600);
        assert_eq!(proofs(w.me) & FIRE, 0);
        set_place(w.me, HERE);
        w.plays(false, 1_600, 1_800);
        assert_eq!(proofs(w.me) & FIRE, 0, "with the shooting on, as beside anybody who burns");
    }
}

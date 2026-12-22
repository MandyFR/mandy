//! What is worked out from the secret, with `ring`'s primitives.

use std::fmt;
use std::num::NonZeroU32;

use ring::rand::{SecureRandom, SystemRandom};
use ring::{aead, agreement, hkdf, hmac, pbkdf2};

/// No 0 and O, no 1 and I: the letters of the room codes, 32 of them.
pub(crate) const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// 32^8 is 2^40.
pub(crate) const SECRET_LEN: usize = 8;

/// The rounds of the slow derivation: 0.22 s on the maintainer's PC (146 ns a round), once a
/// session on each side, off the game's thread. It is what one try costs who has a proof to try
/// secrets on.
pub const ROUNDS: u32 = 1_500_000;

pub(crate) const COOKIE: usize = 32;
pub(crate) const SHARE: usize = 32;
pub(crate) const PROOF: usize = 32;
pub(crate) const SALT: usize = 16;
/// The session's key once sealed.
pub(crate) const SEALED: usize = 32 + 16;

/// `None` only when the system gives no random numbers.
pub(crate) fn random<const N: usize>() -> Option<[u8; N]> {
    let mut out = [0u8; N];
    SystemRandom::new().fill(&mut out).ok()?;
    Some(out)
}

/// What an invitation carries besides where to go. Drawn anew for each session.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret([u8; SECRET_LEN]);

impl Secret {
    /// A new one, from the system's random numbers.
    pub fn random() -> Option<Self> {
        // (32 letters: five bits each, none more likely than another.)
        random::<SECRET_LEN>().map(|r| Self(r.map(|b| LETTERS[usize::from(b & 31)])))
    }

    /// Of eight letters, in either case and whatever dashes or spaces are between them.
    pub fn parse(text: &str) -> Option<Self> {
        let letters = crate::text::letters(text)?;
        Some(Self(letters.try_into().ok()?))
    }

    /// `4HTQ-XB7P`: for the invitation, never for a log.
    pub fn text(&self) -> String {
        let all: String = self.0.iter().map(|b| char::from(*b)).collect();
        format!("{}-{}", &all[..SECRET_LEN / 2], &all[SECRET_LEN / 2..])
    }

    /// The slow derivation, for the session of `salt` at `place` (its room's code; nothing for a
    /// direct one): a fifth of a second, so never on the game's thread.
    pub(crate) fn strengthen(&self, salt: &[u8; SALT], place: &[u8]) -> Strong {
        let mut with = b"mandy invite v1 ".to_vec();
        with.extend_from_slice(salt);
        with.extend_from_slice(place);
        let rounds = NonZeroU32::new(ROUNDS).unwrap_or(NonZeroU32::MIN);
        let mut out = [0u8; 32];
        pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, rounds, &with, &self.0, &mut out);
        Strong(out)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// The secret after the slow derivation.
#[derive(Clone)]
pub(crate) struct Strong([u8; 32]);

/// What one proof is for: nothing of it holds for another player, address or session.
pub(crate) struct About<'a> {
    pub guest: u32,
    pub host: u32,
    pub place: &'a [u8],
    pub salt: &'a [u8; SALT],
    /// The number of the guest's address, as the host checked it.
    pub cookie: &'a [u8; COOKIE],
}

/// This side's half of an exchange, good for one.
pub(crate) struct Half {
    key: agreement::EphemeralPrivateKey,
    pub share: [u8; SHARE],
}

impl Half {
    pub(crate) fn new() -> Option<Self> {
        let rng = SystemRandom::new();
        let key = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &rng).ok()?;
        let share = key.compute_public_key().ok()?.as_ref().try_into().ok()?;
        Some(Self { key, share })
    }

    /// The exchange with the other side's half. `None`: that half is no point to agree on.
    pub(crate) fn agree(
        self,
        theirs: &[u8; SHARE],
        we_are_the_guest: bool,
        strong: &Strong,
        about: &About,
    ) -> Option<Agreed> {
        let ours = self.share;
        let (guest, host) = if we_are_the_guest {
            (&ours, theirs)
        } else {
            (theirs, &ours)
        };
        let place = [u8::try_from(about.place.len()).ok()?];
        let (from, to) = (about.guest.to_le_bytes(), about.host.to_le_bytes());
        // Of a fixed length each, but the place, whose length is said.
        let info: [&[u8]; 9] = [
            b"mandy door v1",
            &from,
            &to,
            &place,
            about.place,
            about.salt,
            about.cookie,
            guest,
            host,
        ];
        let theirs = agreement::UnparsedPublicKey::new(&agreement::X25519, theirs);
        agreement::agree_ephemeral(self.key, &theirs, |shared| {
            let keys = hkdf::Salt::new(hkdf::HKDF_SHA256, &strong.0).extract(shared);
            let mut out = [0u8; 96];
            keys.expand(&info, Len96)
                .and_then(|okm| okm.fill(&mut out))
                .ok()?;
            let key = |n: usize| hmac::Key::new(hmac::HMAC_SHA256, &out[n * 32..][..32]);
            Some(Agreed {
                guest: key(0),
                host: key(1),
                seal: out[64..].try_into().ok()?,
            })
        })
        .ok()?
    }
}

struct Len96;

impl hkdf::KeyType for Len96 {
    fn len(&self) -> usize {
        96
    }
}

/// What both sides of an exchange have when both knew the secret.
pub(crate) struct Agreed {
    guest: hmac::Key,
    host: hmac::Key,
    seal: [u8; 32],
}

fn mac(key: &hmac::Key, what: &[u8]) -> [u8; PROOF] {
    let mut out = [0u8; PROOF];
    out.copy_from_slice(hmac::sign(key, what).as_ref());
    out
}

impl Agreed {
    pub(crate) fn guest_proof(&self) -> [u8; PROOF] {
        mac(&self.guest, b"guest")
    }

    /// In constant time, as every check here (`ring::hmac::verify`).
    pub(crate) fn is_guest(&self, proof: &[u8; PROOF]) -> bool {
        hmac::verify(&self.guest, b"guest", proof).is_ok()
    }

    pub(crate) fn host_proof(&self) -> [u8; PROOF] {
        mac(&self.host, b"host")
    }

    pub(crate) fn is_host(&self, proof: &[u8; PROOF]) -> bool {
        hmac::verify(&self.host, b"host", proof).is_ok()
    }

    fn sealing(&self) -> Option<aead::LessSafeKey> {
        let key = aead::UnboundKey::new(&aead::CHACHA20_POLY1305, &self.seal).ok()?;
        Some(aead::LessSafeKey::new(key))
    }

    /// The session's key for this guest. The sealing key is this exchange's and seals this one
    /// thing, always the same, so its nonce may be 0.
    pub(crate) fn seal(&self, room: &RoomKey) -> Option<[u8; SEALED]> {
        let mut out = room.bytes.to_vec();
        let nonce = aead::Nonce::assume_unique_for_key([0; 12]);
        let what = aead::Aad::from(b"room key");
        self.sealing()?
            .seal_in_place_append_tag(nonce, what, &mut out)
            .ok()?;
        out.try_into().ok()
    }

    pub(crate) fn open(&self, sealed: &[u8; SEALED]) -> Option<RoomKey> {
        let mut all = *sealed;
        let nonce = aead::Nonce::assume_unique_for_key([0; 12]);
        let what = aead::Aad::from(b"room key");
        let room = self.sealing()?.open_in_place(nonce, what, &mut all).ok()?;
        Some(RoomKey::from(<[u8; 32]>::try_from(&*room).ok()?))
    }
}

/// The session's own key, which the host gives those who proved the secret. Not guessed: the
/// proofs made with it may be seen by anybody.
pub(crate) struct RoomKey {
    bytes: [u8; 32],
    key: hmac::Key,
}

impl From<[u8; 32]> for RoomKey {
    fn from(bytes: [u8; 32]) -> Self {
        Self {
            bytes,
            key: hmac::Key::new(hmac::HMAC_SHA256, &bytes),
        }
    }
}

impl RoomKey {
    pub(crate) fn random() -> Option<Self> {
        random().map(Self::from)
    }

    fn said(from: u32, to: u32, cookie: &[u8; COOKIE]) -> Vec<u8> {
        [
            b"here".as_slice(),
            &from.to_le_bytes(),
            &to.to_le_bytes(),
            cookie,
        ]
        .concat()
    }

    /// `from` tells `to` it is in the session, over the number `to` made for its address.
    pub(crate) fn prove(&self, from: u32, to: u32, cookie: &[u8; COOKIE]) -> [u8; PROOF] {
        mac(&self.key, &Self::said(from, to, cookie))
    }

    pub(crate) fn proves(
        &self,
        from: u32,
        to: u32,
        cookie: &[u8; COOKIE],
        proof: &[u8; PROOF],
    ) -> bool {
        hmac::verify(&self.key, &Self::said(from, to, cookie), proof).is_ok()
    }
}

/// How often the number of an address changes; the one before is still taken.
const PERIOD_MS: u64 = 10_000;

/// The numbers asked back of an address: a MAC of the address, of who speaks from it and of the
/// time, so that nothing is kept of an address that has not answered.
pub(crate) struct Cookies(hmac::Key);

impl Cookies {
    pub(crate) fn random() -> Option<Self> {
        random::<32>().map(|k| Self(hmac::Key::new(hmac::HMAC_SHA256, &k)))
    }

    fn said(of: &[u8], id: u32, period: u64) -> Vec<u8> {
        [
            b"from".as_slice(),
            &id.to_le_bytes(),
            &period.to_le_bytes(),
            of,
        ]
        .concat()
    }

    pub(crate) fn make(&self, of: &[u8], id: u32, now_ms: u64) -> [u8; COOKIE] {
        mac(&self.0, &Self::said(of, id, now_ms / PERIOD_MS))
    }

    /// Whether `cookie` was made for `id` at that address in the last ten to twenty seconds.
    pub(crate) fn made(&self, of: &[u8], id: u32, now_ms: u64, cookie: &[u8; COOKIE]) -> bool {
        let now = now_ms / PERIOD_MS;
        let is = |period| hmac::verify(&self.0, &Self::said(of, id, period), cookie).is_ok();
        is(now) || now.checked_sub(1).is_some_and(is)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about(cookie: &[u8; COOKIE]) -> About<'_> {
        About {
            guest: 1,
            host: 2,
            place: b"K7M9P2",
            salt: &[7; SALT],
            cookie,
        }
    }

    /// Both sides of one exchange: what the guest has of it, and the host.
    fn exchange(ours: &Strong, theirs: &Strong, guest: &About, host: &About) -> (Agreed, Agreed) {
        let (a, b) = (Half::new().unwrap(), Half::new().unwrap());
        let (share_a, share_b) = (a.share, b.share);
        let at_guest = a.agree(&share_b, true, ours, guest).unwrap();
        let at_host = b.agree(&share_a, false, theirs, host).unwrap();
        (at_guest, at_host)
    }

    #[test]
    fn who_knows_the_secret_proves_it_and_gets_the_key() {
        let strong = Strong([9; 32]);
        let cookie = [3; COOKIE];
        let (guest, host) = exchange(&strong, &strong, &about(&cookie), &about(&cookie));
        assert!(host.is_guest(&guest.guest_proof()) && guest.is_host(&host.host_proof()));
        // One side's proof is not the other's, nor is a proof with one bit changed.
        assert!(!guest.is_host(&guest.guest_proof()) && !host.is_guest(&host.host_proof()));
        for bit in 0..256 {
            let mut proof = guest.guest_proof();
            proof[bit / 8] ^= 1 << (bit % 8);
            assert!(!host.is_guest(&proof));
        }
        let room = RoomKey::random().unwrap();
        let sealed = host.seal(&room).unwrap();
        assert_eq!(guest.open(&sealed).unwrap().bytes, room.bytes);
        assert!(
            !sealed
                .windows(8)
                .any(|w| room.bytes.windows(8).any(|r| r == w))
        );
        let mut torn = sealed;
        torn[0] ^= 1;
        assert!(guest.open(&torn).is_none());
    }

    #[test]
    fn another_secret_player_address_place_or_session_proves_nothing() {
        let (strong, other) = (Strong([9; 32]), Strong([8; 32]));
        let (cookie, elsewhere) = ([3; COOKIE], [4; COOKIE]);
        let is = |strong: &Strong, guest: &About| {
            let (g, h) = exchange(strong, &Strong([9; 32]), guest, &about(&cookie));
            h.is_guest(&g.guest_proof()) || g.is_host(&h.host_proof())
        };
        assert!(is(&strong, &about(&cookie)));
        assert!(!is(&other, &about(&cookie)));
        assert!(!is(&strong, &about(&elsewhere)));
        assert!(!is(
            &strong,
            &About {
                guest: 3,
                ..about(&cookie)
            }
        ));
        assert!(!is(
            &strong,
            &About {
                host: 3,
                ..about(&cookie)
            }
        ));
        assert!(!is(
            &strong,
            &About {
                place: b"",
                ..about(&cookie)
            }
        ));
        assert!(!is(
            &strong,
            &About {
                salt: &[6; SALT],
                ..about(&cookie)
            }
        ));
        // And two exchanges with the same secret have nothing in common.
        let (a, _) = exchange(&strong, &strong, &about(&cookie), &about(&cookie));
        let (b, _) = exchange(&strong, &strong, &about(&cookie), &about(&cookie));
        assert_ne!(a.guest_proof(), b.guest_proof());
        // A half that is no point: an exchange with it would be the same for everybody.
        let half = Half::new().unwrap();
        assert!(
            half.agree(&[0; SHARE], false, &strong, &about(&cookie))
                .is_none()
        );
    }

    #[test]
    fn the_slow_derivation_follows_the_secret_the_session_and_the_place() {
        let one = Secret::parse("4HTQ-XB7P").unwrap();
        let of = |s: &Secret, salt: u8, place: &[u8]| s.strengthen(&[salt; SALT], place).0;
        let is = of(&one, 1, b"K7M9P2");
        assert_eq!(is, of(&Secret::parse("4htq xb7p").unwrap(), 1, b"K7M9P2"));
        assert_ne!(is, of(&Secret::parse("4HTQ-XB7Q").unwrap(), 1, b"K7M9P2"));
        assert_ne!(is, of(&one, 2, b"K7M9P2"));
        assert_ne!(is, of(&one, 1, b""));
    }

    /// The cost of one try, as `docs/online.md` gives it. Run with `--ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_the_slow_derivation_takes() {
        let one = Secret::random().unwrap();
        let from = std::time::Instant::now();
        for salt in 0..5 {
            one.strengthen(&[salt; SALT], b"");
        }
        println!("{:?} each, {ROUNDS} rounds", from.elapsed() / 5);
    }

    #[test]
    fn a_secret_is_drawn_from_all_the_letters_and_says_nothing_of_itself() {
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let s = Secret::random().unwrap();
            assert_eq!(Secret::parse(&s.text()).as_ref(), Some(&s));
            assert_eq!(format!("{s:?}"), "Secret(..)");
            seen.extend(s.0);
        }
        let mut all = LETTERS.to_vec();
        all.sort_unstable();
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), all);
    }

    #[test]
    fn a_number_is_one_players_at_one_address_for_a_while() {
        let c = Cookies::random().unwrap();
        let now = 500_000;
        let cookie = c.make(b"here", 1, now);
        assert!(c.made(b"here", 1, now, &cookie) && c.made(b"here", 1, now + 10_000, &cookie));
        assert!(!c.made(b"here", 1, now + 20_000, &cookie), "not for ever");
        assert!(!c.made(b"there", 1, now, &cookie) && !c.made(b"here", 2, now, &cookie));
        assert!(
            !Cookies::random().unwrap().made(b"here", 1, now, &cookie),
            "another session's"
        );
        assert!(!c.made(b"here", 1, 5, &[0; COOKIE]));
    }

    #[test]
    fn the_room_key_speaks_for_one_player_to_one_other() {
        let (room, other) = (RoomKey::random().unwrap(), RoomKey::random().unwrap());
        let cookie = [5; COOKIE];
        let proof = room.prove(1, 2, &cookie);
        assert!(room.proves(1, 2, &cookie, &proof));
        assert!(
            !room.proves(2, 1, &cookie, &proof),
            "sent back to who asked"
        );
        assert!(!room.proves(1, 3, &cookie, &proof) && !room.proves(1, 2, &[6; COOKIE], &proof));
        assert!(!other.proves(1, 2, &cookie, &proof));
    }
}

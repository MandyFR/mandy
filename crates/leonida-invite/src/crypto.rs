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
/// Drawn by each player for a session: what tells their packets' key from the one of another
/// player, or of the same one who came back with the count at zero again.
pub(crate) const EPOCH: usize = 16;
/// The session's key and the host's epoch once sealed.
pub(crate) const SEALED: usize = 32 + EPOCH + 16;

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
            let mut out = [0u8; 128];
            keys.expand(&info, Len128)
                .and_then(|okm| okm.fill(&mut out))
                .ok()?;
            let key = |n: usize| hmac::Key::new(hmac::HMAC_SHA256, &out[n * 32..][..32]);
            Some(Agreed {
                guest: key(0),
                host: key(1),
                seal: out[64..96].try_into().ok()?,
                pair: out[96..].try_into().ok()?,
            })
        })
        .ok()?
    }
}

struct Len128;

impl hkdf::KeyType for Len128 {
    fn len(&self) -> usize {
        128
    }
}

/// What both sides of an exchange have when both knew the secret.
pub(crate) struct Agreed {
    guest: hmac::Key,
    host: hmac::Key,
    seal: [u8; 32],
    pair: [u8; 32],
}

fn mac(key: &hmac::Key, what: &[u8]) -> [u8; PROOF] {
    let mut out = [0u8; PROOF];
    out.copy_from_slice(hmac::sign(key, what).as_ref());
    out
}

impl Agreed {
    /// The key these two have from now on, and no other player of the session.
    pub(crate) fn pair(&self) -> RoomKey {
        RoomKey::from(self.pair)
    }

    /// The guest knows the secret, and this is its epoch.
    pub(crate) fn guest_proof(&self, epoch: &[u8; EPOCH]) -> [u8; PROOF] {
        mac(&self.guest, &[b"guest", epoch.as_slice()].concat())
    }

    /// In constant time, as every check here (`ring::hmac::verify`).
    pub(crate) fn is_guest(&self, proof: &[u8; PROOF], epoch: &[u8; EPOCH]) -> bool {
        let said = [b"guest", epoch.as_slice()].concat();
        hmac::verify(&self.guest, &said, proof).is_ok()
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

    /// The session's key for this guest, and the host's epoch. The sealing key is this exchange's
    /// and seals this one thing, always the same, so its nonce may be 0.
    pub(crate) fn seal(&self, room: &RoomKey, epoch: &[u8; EPOCH]) -> Option<[u8; SEALED]> {
        let mut out = [room.bytes.as_slice(), epoch].concat();
        let nonce = aead::Nonce::assume_unique_for_key([0; 12]);
        let what = aead::Aad::from(b"room key");
        self.sealing()?
            .seal_in_place_append_tag(nonce, what, &mut out)
            .ok()?;
        out.try_into().ok()
    }

    pub(crate) fn open(&self, sealed: &[u8; SEALED]) -> Option<(RoomKey, [u8; EPOCH])> {
        let mut all = *sealed;
        let nonce = aead::Nonce::assume_unique_for_key([0; 12]);
        let what = aead::Aad::from(b"room key");
        let both = self.sealing()?.open_in_place(nonce, what, &mut all).ok()?;
        let (room, epoch) = both.split_first_chunk::<32>()?;
        Some((RoomKey::from(*room), (&*epoch).try_into().ok()?))
    }
}

/// The session's own key, which the host gives those who proved the secret; or the one the host
/// and a guest alone have ([`Agreed::pair`]). Not guessed: the proofs made with it may be seen by
/// anybody.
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

    fn said(from: u32, to: u32, cookie: &[u8; COOKIE], epoch: &[u8; EPOCH]) -> Vec<u8> {
        [
            b"here".as_slice(),
            &from.to_le_bytes(),
            &to.to_le_bytes(),
            cookie,
            epoch,
        ]
        .concat()
    }

    /// `from` tells `to` it is in the session, over the number `to` made for its address, and
    /// which epoch is its own.
    pub(crate) fn prove(
        &self,
        from: u32,
        to: u32,
        cookie: &[u8; COOKIE],
        epoch: &[u8; EPOCH],
    ) -> [u8; PROOF] {
        mac(&self.key, &Self::said(from, to, cookie, epoch))
    }

    pub(crate) fn proves(
        &self,
        from: u32,
        to: u32,
        cookie: &[u8; COOKIE],
        epoch: &[u8; EPOCH],
        proof: &[u8; PROOF],
    ) -> bool {
        hmac::verify(&self.key, &Self::said(from, to, cookie, epoch), proof).is_ok()
    }

    /// The key of the packets that `who` sends in this epoch. Those who have this key can all work
    /// it out: the session's tells them from strangers, not from each other.
    pub(crate) fn of(&self, who: u32, epoch: &[u8; EPOCH]) -> Option<Voice> {
        let keys = hkdf::Salt::new(hkdf::HKDF_SHA256, b"mandy packets v1").extract(&self.bytes);
        let who = who.to_le_bytes();
        let info = [who.as_slice(), epoch];
        let key = keys.expand(&info, &aead::CHACHA20_POLY1305).ok()?;
        Some(Voice(aead::LessSafeKey::new(key.into())))
    }
}

/// What a sealed packet has more than the one inside.
pub(crate) const TAG: usize = 16;

/// The key of one player's packets.
pub(crate) struct Voice(aead::LessSafeKey);

impl Voice {
    /// The number of a packet is its nonce: never twice with one key.
    fn nonce(number: u64) -> aead::Nonce {
        let mut out = [0u8; aead::NONCE_LEN];
        out[4..].copy_from_slice(&number.to_le_bytes());
        aead::Nonce::assume_unique_for_key(out)
    }

    /// Seals what follows the first `head` bytes of `packet`, for the player `to`; the head stays
    /// readable, and none of it can be changed.
    pub(crate) fn seal(&self, number: u64, to: u32, packet: &mut Vec<u8>, head: usize) -> bool {
        let about = [&packet[..head], &to.to_le_bytes()].concat();
        let about = aead::Aad::from(about.as_slice());
        let (nonce, body) = (Self::nonce(number), &mut packet[head..]);
        let Ok(tag) = self.0.seal_in_place_separate_tag(nonce, about, body) else {
            return false;
        };
        packet.extend_from_slice(tag.as_ref());
        true
    }

    /// What `packet` has in it behind its head, if that player sealed it for `to`.
    pub(crate) fn open(&self, number: u64, to: u32, packet: &[u8], head: usize) -> Option<Vec<u8>> {
        let about = [packet.get(..head)?, &to.to_le_bytes()].concat();
        let mut body = packet[head..].to_vec();
        let about = aead::Aad::from(about.as_slice());
        let nonce = Self::nonce(number);
        let long = self.0.open_in_place(nonce, about, &mut body).ok()?.len();
        body.truncate(long);
        Some(body)
    }
}

/// How far behind the newest a packet may come: those of one player go two ways, straight and
/// through the relay, and are on them for up to a second.
pub(crate) const BEHIND: u64 = 1_024;

/// The numbers of the packets that came from one player: each is taken once.
pub(crate) struct Came {
    newest: u64,
    /// One bit for each of the last [`BEHIND`].
    seen: [u64; BEHIND as usize / 64],
}

impl Came {
    pub(crate) const NEW: Self = Self {
        newest: 0,
        seen: [0; BEHIND as usize / 64],
    };

    fn bit(number: u64) -> (usize, u64) {
        ((number % BEHIND / 64) as usize, 1 << (number % 64))
    }

    /// Whether that packet has not come yet, as far as is known; one too old counts as come, and
    /// so does 0, which no packet has.
    pub(crate) fn is_new(&self, number: u64) -> bool {
        let (at, bit) = Self::bit(number);
        let late = number > 0 && self.newest.saturating_sub(number) < BEHIND;
        number > self.newest || (late && self.seen[at] & bit == 0)
    }

    /// Whether any came.
    pub(crate) fn any(&self) -> bool {
        self.newest > 0
    }

    pub(crate) fn note(&mut self, number: u64) {
        // (Those in between have not come.)
        for skipped in (self.newest + 1..=number).rev().take(BEHIND as usize) {
            let (at, bit) = Self::bit(skipped);
            self.seen[at] &= !bit;
        }
        self.newest = self.newest.max(number);
        let (at, bit) = Self::bit(number);
        self.seen[at] |= bit;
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

    const EP: [u8; EPOCH] = [1; EPOCH];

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
        let (hers, his) = ([1; EPOCH], [2; EPOCH]);
        let proof = guest.guest_proof(&hers);
        assert!(host.is_guest(&proof, &hers) && guest.is_host(&host.host_proof()));
        // One side's proof is not the other's, nor is a proof with one bit changed, or one that
        // says another epoch.
        assert!(!guest.is_host(&proof) && !host.is_guest(&host.host_proof(), &hers));
        assert!(!host.is_guest(&proof, &his));
        for bit in 0..256 {
            let mut proof = proof;
            proof[bit / 8] ^= 1 << (bit % 8);
            assert!(!host.is_guest(&proof, &hers));
        }
        let room = RoomKey::random().unwrap();
        let sealed = host.seal(&room, &his).unwrap();
        let (key, epoch) = guest.open(&sealed).unwrap();
        assert_eq!((key.bytes, epoch), (room.bytes, his));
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
            h.is_guest(&g.guest_proof(&EP), &EP) || g.is_host(&h.host_proof())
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
        assert_ne!(a.guest_proof(&EP), b.guest_proof(&EP));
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
        let proof = room.prove(1, 2, &cookie, &EP);
        assert!(room.proves(1, 2, &cookie, &EP, &proof));
        assert!(
            !room.proves(2, 1, &cookie, &EP, &proof),
            "sent back to who asked"
        );
        assert!(!room.proves(1, 3, &cookie, &EP, &proof));
        assert!(!room.proves(1, 2, &[6; COOKIE], &EP, &proof));
        assert!(!room.proves(1, 2, &cookie, &[2; EPOCH], &proof));
        assert!(!other.proves(1, 2, &cookie, &EP, &proof));
    }

    #[test]
    fn a_packet_is_one_players_for_one_other_once_sealed() {
        let room = RoomKey::random().unwrap();
        let ann = room.of(1, &EP).unwrap();
        let mut packet = b"headI am at 210, 300".to_vec();
        assert!(ann.seal(7, 2, &mut packet, 4));
        assert_eq!(packet.len(), 4 + 16 + TAG);
        assert_eq!(packet[..4], *b"head");
        assert!(!packet.windows(4).any(|w| w == b"210,"));
        let open = |v: &Voice, number, to, p: &[u8]| v.open(number, to, p, 4);
        assert_eq!(open(&ann, 7, 2, &packet).unwrap(), b"I am at 210, 300");
        assert!(open(&ann, 8, 2, &packet).is_none(), "another number");
        assert!(open(&ann, 7, 3, &packet).is_none(), "for somebody else");
        for of in [
            room.of(2, &EP),
            room.of(1, &[2; EPOCH]),
            RoomKey::random().unwrap().of(1, &EP),
        ] {
            assert!(open(&of.unwrap(), 7, 2, &packet).is_none());
        }
        for at in 0..packet.len() {
            let mut torn = packet.clone();
            torn[at] ^= 1;
            assert!(open(&ann, 7, 2, &torn).is_none(), "byte {at}, the head too");
        }
        for long in 0..packet.len() {
            assert!(open(&ann, 7, 2, &packet[..long]).is_none());
        }
    }

    #[test]
    fn a_packet_counts_once_in_whatever_order_they_come() {
        let mut came = Came::NEW;
        let mut take = |n: u64| {
            let new = came.is_new(n);
            if new {
                came.note(n);
            }
            new
        };
        assert!(!take(0), "the count begins at 1");
        for n in [1, 2, 5, 3, 4] {
            assert!(take(n) && !take(n), "{n}");
        }
        // Some lost, some late, and the late ones once.
        assert!(take(900) && take(6) && !take(6) && !take(5));
        assert!(take(1_500) && take(700) && !take(700) && !take(900));
        assert!(!take(1_500 - BEHIND), "too late to be known");
        assert!(take(1_500 - BEHIND + 1));
        // Far ahead, nothing of before is taken for new.
        assert!(take(1 << 40) && !take(1_499) && take((1 << 40) - 1));
        // As a plain list of what came would have it, over a long shuffled way.
        let (mut came, mut all) = (Came::NEW, std::collections::HashSet::new());
        let mut at = 1u64;
        for i in 0..20_000u64 {
            at = at.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let n = (i / 2 + 1_100 - (at >> 33) % 1_000).max(1);
            let new = came.is_new(n);
            assert_eq!(new, !all.contains(&n), "{n}");
            came.note(n);
            all.insert(n);
        }
    }

    /// What sealing costs, as `docs/online.md` gives it. Run in release with `--ignored
    /// --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_packet_takes() {
        let voice = RoomKey::random().unwrap().of(1, &EP).unwrap();
        for long in [160, 1_134] {
            let plain = vec![7u8; long];
            let (mut seal, mut open) = (std::time::Duration::ZERO, std::time::Duration::ZERO);
            for number in 1..=200_000 {
                let mut packet = plain.clone();
                let from = std::time::Instant::now();
                assert!(voice.seal(number, 2, &mut packet, 12));
                seal += from.elapsed();
                let from = std::time::Instant::now();
                assert!(voice.open(number, 2, &packet, 12).is_some());
                open += from.elapsed();
            }
            println!(
                "{long} bytes: sealed in {:?}, opened in {:?}",
                seal / 200_000,
                open / 200_000
            );
        }
    }
}

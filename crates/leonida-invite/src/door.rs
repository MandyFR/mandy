//! Who is in a session, one door for each player's PC: who showed the invitation, on which way,
//! and what is still to be said to whom. It is given what came ([`Door::hear`] and the calls
//! beside it) and the time ([`Door::step`]), and gives what to send ([`Door::take_out`]) and what
//! happened ([`Door::take_news`]).
//!
//! A guest proves the secret to the host alone, whom the room's relay names (or who is at the
//! address of a direct session). With the session's key it then shows itself to the others, and
//! they to it: nobody is in for having been seen with somebody who is.

use std::cell::{Cell, RefCell};
use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc::{Receiver, channel};

use crate::crypto::{About, Agreed, COOKIE, Came, Cookies, EPOCH, Half, PROOF, RoomKey, SALT};
use crate::crypto::{SEALED, SHARE, Secret, Strong, Voice, random};
use crate::limits::{Limits, Source, Who};
use crate::wire::{
    BACK, ECHO, Packet, SEALED_HEAD, Say, another, is_sealed, number, opened, to_seal,
};

/// How a packet came or goes: straight from an address, or through the room's relay, which says
/// which of its players sent it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    Straight(SocketAddr),
    Relay(u32),
}

impl Way {
    fn bytes(self) -> Vec<u8> {
        match self {
            Way::Straight(at) => {
                let ip = match at.ip().to_canonical() {
                    IpAddr::V4(ip) => ip.to_ipv6_mapped(),
                    IpAddr::V6(ip) => ip,
                };
                [ip.octets().as_slice(), &at.port().to_le_bytes()].concat()
            }
            Way::Relay(id) => id.to_le_bytes().to_vec(),
        }
    }
}

/// Why this player is not in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// They came with the short code or the address alone.
    Short,
    /// The secret is not this session's.
    Wrong,
    Full,
    /// Another session is at this address now.
    Over,
    /// The game there has another version, and says other things in a session.
    Version,
    /// Nobody answers there. The guest's own finding: no host says it.
    Silent,
}

impl Why {
    fn number(self) -> u8 {
        match self {
            Why::Short => 1,
            Why::Wrong => 2,
            Why::Full => 3,
            Why::Over => 4,
            Why::Version => 5,
            Why::Silent => 6,
        }
    }

    fn of(number: u8) -> Option<Self> {
        [Why::Short, Why::Wrong, Why::Full, Why::Over, Why::Version]
            .into_iter()
            .find(|w| w.number() == number)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum News {
    /// `id` showed they are of the session, on this way; `new`: on none before.
    In { id: u32, way: Way, new: bool },
    /// The host does not let this player in.
    Refused(Why),
    /// Who has an engine that knows nothing of this: to be told in words.
    Old { id: u32, way: Way },
}

/// Somebody who showed the invitation.
struct Member {
    id: u32,
    relay: bool,
    /// The addresses they showed it from, the newest last.
    at: Vec<SocketAddr>,
    /// When they said goodbye.
    leaves_ms: Option<u64>,
}

/// How a player who showed the invitation is heard: kept when they are gone, so that nothing they
/// said is taken for new when they are back.
struct Ear {
    id: u32,
    epoch: [u8; EPOCH],
    voice: Voice,
    came: Came,
    /// Where they were last heard, and when.
    heard: Vec<(Way, u64)>,
}

/// What this player and one other alone have, from the exchange that let one of them in.
struct Pair {
    id: u32,
    key: RoomKey,
    /// This player's, for them.
    voice: Voice,
}

/// Somebody seen who has not.
struct Stranger {
    id: u32,
    way: Way,
    ip: Option<IpAddr>,
    since_ms: u64,
    asked_ms: u64,
    asked: u32,
    /// They sent something else than the packets of the door, and one of those.
    talks: bool,
    answers: bool,
    told_ms: u64,
    told: u8,
}

/// An exchange a guest began, at the host.
struct Trial {
    id: u32,
    way: Way,
    share: [u8; SHARE],
    reply: Vec<u8>,
    agreed: Agreed,
    born_ms: u64,
    /// What was said once they had proved the secret: said again if it was lost.
    welcome: Option<Vec<u8>>,
}

/// Where a guest is with its host.
enum Call {
    Knocks,
    Opened {
        half: Half,
        cookie: [u8; COOKIE],
        host: u32,
        said: Vec<u8>,
        since_ms: u64,
    },
    Proved {
        agreed: Box<Agreed>,
        echo: [u8; ECHO],
        said: Vec<u8>,
        since_ms: u64,
    },
}

/// Asked again after this long, what may be lost.
const AGAIN_MS: u64 = 300;
/// A guest with no answer for this long knocks less often, and begins an exchange again.
const PATIENT_MS: u64 = 5_000;
const STUCK_MS: u64 = 3_000;
/// An exchange is over after this long.
const TRIAL_MS: u64 = 10_000;
/// Exchanges at the same time, in all and of one source.
const TRIALS: usize = 32;
const TRIALS_OF_ONE: usize = 4;
/// Strangers kept, the newest.
const STRANGERS: usize = 64;
const STRANGER_MS: u64 = 30_000;
/// The keys that sealed packets from nowhere known are tried with between two steps
/// ([`Door::whose`]): a packet may be any player's, and anybody can send such packets. As many
/// again for those that come from where a player may be, which others cannot use up.
const LOOKS: u32 = 64;
/// Questions sent straight to strangers between two steps. (To the players of the room, who are
/// few, they are not counted.) As many as the packets the game reads in an update, 128 of each of
/// its two sockets: with fewer, a crowd at the port would leave none for the friend read after it.
pub const ASKS: usize = 256;
/// The addresses of one player that are kept.
const ADDRESSES: usize = 4;
/// An engine that did not answer so many questions over so long knows nothing of them.
const OLD_AFTER: (u32, u64) = (3, 1_500);
const TELL_EVERY_MS: u64 = 4_000;
const TELL_TIMES: u8 = 5;
/// A player of the room who has not shown the invitation after this long is sent away.
const OVERDUE_MS: u64 = 15_000;
/// Who said goodbye is forgotten after this long, if nothing else told that they left.
const GOODBYE_MS: u64 = 1_000;
/// The slow derivations a guest does for one session: a host has one salt.
const WORKS: u8 = 4;
/// Who was heard so lately is there: nobody takes their number or their address meanwhile.
const THERE_MS: u64 = 2_000;
/// The players whose voices and keys are known, those who are there and the newest: a session has
/// eight at a time.
const EARS: usize = 32;

pub struct Door {
    secret: Secret,
    /// The room's code; nothing for a direct session.
    place: Vec<u8>,
    me: u32,
    hosts: bool,
    /// Whom a guest proves the secret to; the number may not be known yet (0).
    host: (Way, u32),
    strong: Option<([u8; SALT], Strong)>,
    /// The slow derivation being done, on a thread of its own.
    work: Option<Receiver<([u8; SALT], Strong)>>,
    works: u8,
    room: Option<RoomKey>,
    /// This player's own, and the number of its last sealed packet.
    epoch: [u8; EPOCH],
    voice: Option<Voice>,
    sealed: Cell<u64>,
    ears: RefCell<Vec<Ear>>,
    looks: [Cell<u32>; 2],
    pairs: Vec<Pair>,
    /// What a knock says for its answer to give back: a question that has it comes from where the
    /// host is.
    knock: [u8; BACK],
    cookies: Cookies,
    limits: Limits,
    /// The players besides this one that a host lets in.
    most: usize,
    members: Vec<Member>,
    strangers: Vec<Stranger>,
    trials: Vec<Trial>,
    call: Call,
    /// When a guest first and last knocked or said again what it had said.
    began_ms: Option<u64>,
    said_ms: Option<u64>,
    asks: usize,
    out: Vec<(Way, Vec<u8>)>,
    news: Vec<News>,
}

impl Door {
    /// The door of the player `me` who hosts, at `place`. Takes a fifth of a second. `None` when
    /// the system gives no random numbers: then there is no session.
    pub fn host(secret: Secret, place: &[u8], me: u32) -> Option<Self> {
        let salt = random()?;
        let strong = secret.strengthen(&salt, place);
        let mut door = Self::guest(secret, place, me, Way::Relay(me), me)?;
        door.hosts = true;
        door.strong = Some((salt, strong));
        door.has(RoomKey::random()?);
        Some(door)
    }

    /// The door of a guest, who proves the secret on the way `host`, to that player (0: whoever
    /// is there).
    pub fn guest(secret: Secret, place: &[u8], me: u32, host: Way, host_id: u32) -> Option<Self> {
        Some(Self {
            secret,
            place: place.to_vec(),
            me,
            hosts: false,
            host: (host, host_id),
            strong: None,
            work: None,
            works: 0,
            room: None,
            epoch: random()?,
            voice: None,
            sealed: Cell::new(0),
            ears: RefCell::new(Vec::new()),
            looks: [Cell::new(0), Cell::new(0)],
            pairs: Vec::new(),
            knock: random()?,
            cookies: Cookies::random()?,
            limits: Limits::new(),
            most: usize::MAX,
            members: Vec::new(),
            strangers: Vec::new(),
            trials: Vec::new(),
            call: Call::Knocks,
            began_ms: None,
            said_ms: None,
            asks: 0,
            out: Vec::new(),
            news: Vec::new(),
        })
    }

    fn has(&mut self, room: RoomKey) {
        self.voice = room.of(self.me, &self.epoch);
        self.room = Some(room);
    }

    /// What tells `id` and this player who the other is: their own key if one of them let the
    /// other in, else the session's, which any player of it has.
    fn key_with(&self, id: u32) -> Option<&RoomKey> {
        let pair = self.pairs.iter().find(|p| p.id == id);
        pair.map(|p| &p.key).or(self.room.as_ref())
    }

    /// `id` and this player have a key of their own.
    fn shares(&mut self, id: u32, key: RoomKey) {
        let Some(voice) = key.of(self.me, &self.epoch) else {
            return;
        };
        self.pairs.retain(|p| p.id != id);
        if self.pairs.len() >= EARS {
            let gone = |p: &Pair| self.members.iter().all(|m| m.id != p.id);
            let n = self.pairs.iter().position(gone).unwrap_or(0);
            self.pairs.remove(n);
        }
        self.pairs.push(Pair { id, key, voice });
        self.ears.get_mut().retain(|e| e.id != id);
    }

    /// Whether `id` was heard with the key only they and this player have: they need no other
    /// exchange, and whoever begins one in their name is another player. (Each player draws a new
    /// number for each session.)
    fn is_sure_of(&self, id: u32) -> bool {
        self.pairs.iter().any(|p| p.id == id)
            && self
                .ears
                .borrow()
                .iter()
                .any(|e| e.id == id && e.came.any())
    }

    /// `packet`, sealed for the player `to`, who showed the invitation; `None` for anybody else.
    pub fn seals(&self, to: u32, packet: &[u8]) -> Option<Vec<u8>> {
        self.members.iter().find(|m| m.id == to)?;
        let pair = self.pairs.iter().find(|p| p.id == to);
        let voice = pair.map(|p| &p.voice).or(self.voice.as_ref())?;
        let number = self.sealed.get() + 1;
        self.sealed.set(number);
        let mut out = to_seal(number, packet);
        voice.seal(number, to, &mut out, SEALED_HEAD).then_some(out)
    }

    /// The packet in `bytes`, which came that way, if the player who is there sealed it for this
    /// one and it did not come before.
    pub fn opens(&self, way: Way, bytes: &[u8], now_ms: u64) -> Option<Vec<u8>> {
        let id = match way {
            Way::Relay(id) => Some(id).filter(|id| self.knows(*id)),
            Way::Straight(at) => self.at(at),
        }?;
        if !is_sealed(bytes) {
            return None;
        }
        let mut ears = self.ears.borrow_mut();
        let ear = ears.iter_mut().find(|e| e.id == id)?;
        let number = number(bytes);
        if !ear.came.is_new(number) {
            return None;
        }
        let inside = ear.voice.open(number, self.me, bytes, SEALED_HEAD)?;
        ear.came.note(number);
        ear.heard.retain(|(at, _)| *at != way);
        ear.heard.push((way, now_ms));
        if ear.heard.len() > ADDRESSES {
            ear.heard.remove(0);
        }
        Some(opened(bytes, inside))
    }

    /// Whose sealed packet this is, that came from an address where nobody is known to be: a new
    /// one of theirs, perhaps, or somebody passed it on. They are to be asked. `likely`: a player
    /// of the session may be at that address.
    pub fn whose(&self, bytes: &[u8], likely: bool) -> Option<u32> {
        if !is_sealed(bytes) {
            return None;
        }
        let (number, ears) = (number(bytes), self.ears.borrow());
        let is = |e: &&Ear| {
            let looks = &self.looks[usize::from(likely)];
            if looks.get() >= LOOKS || !e.came.is_new(number) {
                return false;
            }
            looks.set(looks.get() + 1);
            e.voice.open(number, self.me, bytes, SEALED_HEAD).is_some()
        };
        ears.iter().find(is).map(|e| e.id)
    }

    /// The secret of the session's invitation.
    pub fn secret(&self) -> &Secret {
        &self.secret
    }

    /// Whether this player is of the session: hosts it, or was let in.
    pub fn is_in(&self) -> bool {
        self.room.is_some()
    }

    /// How many players besides itself a host lets in.
    pub fn lets_in(&mut self, most: usize) {
        self.most = most;
    }

    /// The players who showed the invitation through the relay.
    pub fn by_relay(&self) -> impl Iterator<Item = u32> + '_ {
        self.members.iter().filter(|m| m.relay).map(|m| m.id)
    }

    /// Those who showed it, on any way.
    pub fn members(&self) -> impl Iterator<Item = u32> + '_ {
        self.members.iter().map(|m| m.id)
    }

    /// Whether the player whom the relay calls `id` showed it.
    pub fn knows(&self, id: u32) -> bool {
        self.members.iter().any(|m| m.relay && m.id == id)
    }

    /// Who showed it from this address.
    pub fn at(&self, addr: SocketAddr) -> Option<u32> {
        self.members
            .iter()
            .find(|m| m.at.contains(&addr))
            .map(|m| m.id)
    }

    pub fn take_out(&mut self) -> Vec<(Way, Vec<u8>)> {
        std::mem::take(&mut self.out)
    }

    pub fn take_news(&mut self) -> Vec<News> {
        std::mem::take(&mut self.news)
    }

    /// The question for `id` at an address where they may be (none was heard from it yet).
    pub fn question(&self, id: u32, at: SocketAddr, now_ms: u64) -> Option<Vec<u8>> {
        let salt = self.strong.as_ref()?.0;
        let cookie = self.cookies.make(&Way::Straight(at).bytes(), id, now_ms);
        Some(
            Packet {
                from: self.me,
                to: id,
                say: Say::Ask {
                    cookie,
                    salt,
                    back: [0; BACK],
                },
            }
            .encode(),
        )
    }

    /// The relay says that `id` came into the room, from `ip`: whoever had that number before.
    pub fn introduced(&mut self, id: u32, ip: Option<IpAddr>, now_ms: u64) {
        self.gone(id);
        self.see(Way::Relay(id), id, ip, now_ms);
    }

    /// `id` is in the room, says the relay to who comes in.
    pub fn is_there(&mut self, id: u32, ip: Option<IpAddr>, now_ms: u64) {
        if id != 0 && id != self.me && !self.knows(id) {
            self.see(Way::Relay(id), id, ip, now_ms);
        }
    }

    /// `id` left.
    pub fn gone(&mut self, id: u32) {
        self.members.retain(|m| m.id != id);
        self.strangers.retain(|s| s.id != id);
        self.not_heard(id);
    }

    /// `id` is not there any more, whenever they were last heard.
    fn not_heard(&mut self, id: u32) {
        if let Some(e) = self.ears.get_mut().iter_mut().find(|e| e.id == id) {
            e.heard.clear();
        }
    }

    /// `id` says goodbye: what they said before may still be on its way.
    pub fn leaves(&mut self, id: u32, now_ms: u64) {
        if let Some(m) = self.members.iter_mut().find(|m| m.id == id) {
            m.leaves_ms = Some(now_ms);
        }
    }

    /// Nothing was heard of `id` for so long that the session goes on without them. They may come
    /// back, and show the invitation again.
    pub fn silent(&mut self, id: u32, now_ms: u64) {
        let Some(n) = self.members.iter().position(|m| m.id == id) else {
            return;
        };
        let m = self.members.remove(n);
        self.not_heard(id);
        if m.leaves_ms.is_some() {
            self.strangers.retain(|s| s.id != id);
        } else if m.relay {
            self.see(Way::Relay(id), id, None, now_ms);
        } else if !self.hosts && id == self.host.1 {
            self.see(self.host.0, id, None, now_ms);
        }
    }

    /// Whether `id` showed the invitation from another port of this address.
    pub fn is_from(&self, id: u32, ip: IpAddr) -> bool {
        self.members
            .iter()
            .any(|m| m.id == id && m.at.iter().any(|a| a.ip() == ip))
    }

    /// The relay names another host. The secret and the session's key stay as they are, so the
    /// invitation still works, and who was in still is.
    ///
    /// Who is not in yet proves nothing to the new one: the relay names whoever was there first,
    /// with the short code alone too, and a proof is something to try secrets on. It is over for
    /// them; they may come again.
    pub fn host_is(&mut self, id: u32) {
        if !self.is_in() && id != self.me {
            if id != self.host.1 {
                self.call = Call::Knocks;
                self.news.push(News::Refused(Why::Over));
            }
            return;
        }
        self.host = (Way::Relay(id), id);
        self.hosts = id == self.me;
        // The room is this player's before anybody let them in: they open it anew.
        if !self.is_in()
            && let (Some(salt), Some(room)) = (random(), RoomKey::random())
        {
            self.call = Call::Knocks;
            self.has(room);
            self.strengthen(salt);
        }
    }

    /// Something else than a packet of the door came from somebody who has not shown the
    /// invitation: they are asked for it. (0: a sealed packet of nobody known, at a direct host;
    /// a guest of the session that was at this address before.)
    pub fn stranger(&mut self, way: Way, id: u32, now_ms: u64) {
        let nobody = id == 0 && !(self.hosts && self.place.is_empty());
        if !self.is_in() || nobody || id == self.me {
            return;
        }
        let n = self.see(way, id, None, now_ms);
        self.strangers[n].talks = true;
        if now_ms.saturating_sub(self.strangers[n].asked_ms) >= AGAIN_MS {
            self.ask(n, now_ms);
        }
    }

    /// The stranger's place in the list, which they may be new in.
    fn see(&mut self, way: Way, id: u32, ip: Option<IpAddr>, now_ms: u64) -> usize {
        if let Some(n) = self
            .strangers
            .iter()
            .position(|s| s.way == way && s.id == id)
        {
            return n;
        }
        if self.strangers.len() >= STRANGERS {
            // Anybody may knock straight at the port; the room's players are few.
            let straight = |s: &Stranger| matches!(s.way, Way::Straight(_));
            let n = self.strangers.iter().position(straight).unwrap_or(0);
            self.strangers.remove(n);
        }
        self.strangers.push(Stranger {
            id,
            way,
            ip,
            since_ms: now_ms,
            asked_ms: 0,
            asked: 0,
            talks: false,
            answers: false,
            told_ms: 0,
            told: 0,
        });
        self.strangers.len() - 1
    }

    fn ask(&mut self, n: usize, now_ms: u64) {
        let Some((salt, _)) = &self.strong else {
            return;
        };
        let salt = *salt;
        let way = self.strangers[n].way;
        if !self.may_ask(way) {
            return;
        }
        let s = &mut self.strangers[n];
        (s.asked_ms, s.asked) = (now_ms, s.asked.saturating_add(1));
        let id = s.id;
        let cookie = self.cookies.make(&way.bytes(), id, now_ms);
        let back = [0; BACK];
        self.send(way, id, Say::Ask { cookie, salt, back });
    }

    /// Whether one more question may go that way in this update.
    fn may_ask(&mut self, way: Way) -> bool {
        let counted = matches!(way, Way::Straight(_)) && way != self.host.0;
        self.asks += usize::from(counted);
        !counted || self.asks <= ASKS
    }

    fn send(&mut self, way: Way, to: u32, say: Say) {
        self.out.push((
            way,
            Packet {
                from: self.me,
                to,
                say,
            }
            .encode(),
        ));
    }

    /// One of the packets of the door. `known`: for one that came straight, whether the session
    /// knows by something else than this packet that the player it speaks for is at that very
    /// address; nobody is shown anything anywhere else.
    pub fn hear(&mut self, way: Way, known: bool, bytes: &[u8], now_ms: u64) {
        let Some(Packet { from, to, say }) = Packet::decode(bytes) else {
            self.hear_another(way, bytes);
            return;
        };
        // (The relay says who sent what it brings.)
        if from == self.me
            || (to != self.me && to != 0)
            || matches!(way, Way::Relay(id) if id != from)
        {
            return;
        }
        if let Some(s) = self
            .strangers
            .iter_mut()
            .find(|s| s.way == way && (s.id == from || s.id == 0))
        {
            s.answers = true;
        }
        let known = known || self.is_known(way, from);
        match say {
            Say::Ask { cookie, salt, back } => {
                self.asked(way, known, from, cookie, (salt, back), now_ms);
            }
            Say::Open { cookie, share } => self.opened(way, from, cookie, share, now_ms),
            Say::Reply { echo, share } => self.replied(way, from, echo, share, now_ms),
            Say::Proof { echo, proof, epoch } => {
                self.proved(way, from, echo, proof, epoch, now_ms);
            }
            Say::Welcome {
                echo,
                proof,
                sealed,
            } => self.welcomed(way, from, echo, proof, sealed),
            Say::Refuse { echo, why } => self.refused(way, from, echo, why),
            Say::Here {
                cookie,
                proof,
                epoch,
            } => self.here(way, known, from, cookie, (proof, epoch), now_ms),
        }
    }

    /// A packet of a game of another version. Who knocks at a host is told, in a packet every version reads; a guest
    /// learns it as well from a host that says anything back.
    fn hear_another(&mut self, way: Way, bytes: &[u8]) {
        let Some((from, echo)) = another(bytes) else {
            return;
        };
        if self.hosts {
            if let Some(echo) = echo {
                let why = Why::Version.number();
                self.send(way, from, Say::Refuse { echo, why });
            }
        } else if !self.is_in()
            && self.is_host(way, from)
            && bytes.windows(BACK).any(|said| *said == self.knock)
        {
            self.news.push(News::Refused(Why::Version));
        }
    }

    /// Whether `from` is there by what the door knows: what the relay says it is, the address of
    /// the host this player joined, or one the player showed the invitation from.
    fn is_known(&self, way: Way, from: u32) -> bool {
        match way {
            Way::Relay(_) => true,
            Way::Straight(at) => self.is_host(way, from) || self.at(at) == Some(from),
        }
    }

    fn is_host(&self, way: Way, from: u32) -> bool {
        !self.hosts && self.host.0 == way && (self.host.1 == 0 || self.host.1 == from)
    }

    /// Somebody asks who this player is.
    fn asked(
        &mut self,
        way: Way,
        known: bool,
        from: u32,
        cookie: [u8; COOKIE],
        (salt, back): ([u8; SALT], [u8; BACK]),
        now_ms: u64,
    ) {
        let ours = self.strong.as_ref().is_some_and(|(s, _)| *s == salt);
        // It answers what this player said, so it comes from where that was sent.
        let half = match &self.call {
            Call::Opened { half, .. } => half.share[..BACK] == back,
            _ => false,
        };
        let answers = half || back == self.knock;
        if self.is_in() {
            // Only there: whoever is elsewhere may have got the question from the one it is of,
            // and would give the answer as their own.
            if ours
                && known
                && let Some(key) = self.key_with(from)
            {
                let epoch = self.epoch;
                let proof = key.prove(self.me, from, &cookie, &epoch);
                let say = Say::Here {
                    cookie,
                    proof,
                    epoch,
                };
                self.send(way, from, say);
            }
            let host = !self.hosts && self.host.0 == way;
            match way {
                // (By another number: the host draws one for each session.) An address is easily
                // forged, so it is asked whether it is so.
                Way::Straight(_) if !ours && host && answers => {
                    self.news.push(News::Refused(Why::Over));
                }
                Way::Straight(_) if !ours && host => self.knock_again(now_ms),
                // Somebody this host no longer knows, or whose address is new: asked in turn,
                // their answer says it all.
                Way::Straight(at)
                    if self.at(at) != Some(from)
                        && (known || (self.hosts && self.place.is_empty())) =>
                {
                    self.stranger(way, from, now_ms);
                }
                _ => {}
            }
            return;
        }
        if !self.is_host(way, from) || !answers {
            return;
        }
        if !ours {
            if self.work.is_none() && self.works < WORKS {
                self.works += 1;
                self.strengthen(salt);
            }
            return;
        }
        match &self.call {
            // Asked more than once, or while the host works out its answer.
            Call::Opened { cookie: now, .. } if *now == cookie => return,
            Call::Proved { since_ms, .. } if now_ms.saturating_sub(*since_ms) < STUCK_MS => return,
            _ => {}
        }
        let Some(half) = Half::new() else { return };
        let say = Say::Open {
            cookie,
            share: half.share,
        };
        let said = Packet {
            from: self.me,
            to: from,
            say,
        }
        .encode();
        self.out.push((way, said.clone()));
        self.said_ms = Some(now_ms);
        self.call = Call::Opened {
            half,
            cookie,
            host: from,
            said,
            since_ms: now_ms,
        };
    }

    /// The slow derivation, on a thread of its own; [`Self::step`] takes what comes of it.
    fn strengthen(&mut self, salt: [u8; SALT]) {
        let (to, from) = channel();
        let (secret, place) = (self.secret.clone(), self.place.clone());
        let started = std::thread::Builder::new()
            .name("leonida-invite".to_owned())
            .spawn(move || to.send((salt, secret.strengthen(&salt, &place))));
        self.work = started.is_ok().then_some(from);
    }

    fn source(&self, way: Way) -> Source {
        match way {
            Way::Straight(at) => at.ip().into(),
            Way::Relay(id) => {
                let ip = self
                    .strangers
                    .iter()
                    .find(|s| s.way == way)
                    .and_then(|s| s.ip);
                ip.map_or(Source::Player(id), Source::from)
            }
        }
    }

    /// Which of those who share a source.
    fn who(way: Way, id: u32) -> Who {
        match way {
            Way::Straight(at) => (id, at.port()),
            Way::Relay(_) => (id, 0),
        }
    }

    /// The host's side: a guest knocks, or begins an exchange.
    fn opened(
        &mut self,
        way: Way,
        from: u32,
        cookie: [u8; COOKIE],
        share: [u8; SHARE],
        now_ms: u64,
    ) {
        // (To a room one comes by its relay, which says who is who.)
        let elsewhere = matches!(way, Way::Straight(_)) && !self.place.is_empty();
        if !self.hosts || elsewhere {
            return;
        }
        let Some((salt, strong)) = &self.strong else {
            return;
        };
        if !self.cookies.made(&way.bytes(), from, now_ms, &cookie) {
            let salt = *salt;
            if self.may_ask(way) {
                let cookie = self.cookies.make(&way.bytes(), from, now_ms);
                let mut back = [0; BACK];
                back.copy_from_slice(&share[..BACK]);
                self.send(way, from, Say::Ask { cookie, salt, back });
            }
            return;
        }
        let same = |t: &&Trial| t.way == way && t.id == from && t.share == share;
        if let Some(t) = self.trials.iter().find(same) {
            self.out.push((way, t.reply.clone()));
            return;
        }
        let source = self.source(way);
        if !self.limits.may_try(source, Self::who(way, from), now_ms) {
            return;
        }
        let about = About {
            guest: from,
            host: self.me,
            place: &self.place,
            salt,
            cookie: &cookie,
        };
        let Some(half) = Half::new() else { return };
        let ours = half.share;
        let Some(agreed) = half.agree(&share, false, strong, &about) else {
            return;
        };
        let say = Say::Reply {
            echo: echo(&share),
            share: ours,
        };
        let reply = Packet {
            from: self.me,
            to: from,
            say,
        }
        .encode();
        self.out.push((way, reply.clone()));
        let theirs = |t: &Trial| self.source(t.way) == source;
        if self.trials.iter().filter(|t| theirs(t)).count() >= TRIALS_OF_ONE
            && let Some(n) = self.trials.iter().position(theirs)
        {
            self.give_up(n, now_ms);
        }
        if self.trials.len() >= TRIALS {
            self.give_up(0, now_ms);
        }
        let born_ms = now_ms;
        self.trials.push(Trial {
            id: from,
            way,
            share,
            reply,
            agreed,
            born_ms,
            welcome: None,
        });
    }

    /// An exchange ends. One that was never proven counts as a failure: else who only begins some
    /// would take the place of those who mean it.
    fn give_up(&mut self, n: usize, now_ms: u64) {
        let trial = self.trials.remove(n);
        if trial.welcome.is_none() {
            let source = self.source(trial.way);
            let who = Self::who(trial.way, trial.id);
            self.limits.failed(source, who, now_ms);
        }
    }

    /// The guest's side: the host's half is there.
    fn replied(&mut self, way: Way, from: u32, of: [u8; ECHO], share: [u8; SHARE], now_ms: u64) {
        let Call::Opened { half, host, .. } = &self.call else {
            return;
        };
        if !self.is_host(way, from) || *host != from || echo(&half.share) != of {
            return;
        }
        let Call::Opened { half, cookie, .. } = std::mem::replace(&mut self.call, Call::Knocks)
        else {
            return;
        };
        let Some((salt, strong)) = &self.strong else {
            return;
        };
        let about = About {
            guest: self.me,
            host: from,
            place: &self.place,
            salt,
            cookie: &cookie,
        };
        let Some(agreed) = half.agree(&share, true, strong, &about) else {
            return;
        };
        let say = Say::Proof {
            echo: of,
            proof: agreed.guest_proof(&self.epoch),
            epoch: self.epoch,
        };
        let said = Packet {
            from: self.me,
            to: from,
            say,
        }
        .encode();
        self.out.push((way, said.clone()));
        self.said_ms = Some(now_ms);
        self.call = Call::Proved {
            agreed: Box::new(agreed),
            echo: of,
            said,
            since_ms: now_ms,
        };
    }

    /// The host's side: a guest's proof, looked at once.
    fn proved(
        &mut self,
        way: Way,
        from: u32,
        of: [u8; ECHO],
        proof: [u8; PROOF],
        epoch: [u8; EPOCH],
        now_ms: u64,
    ) {
        let is = |t: &Trial| t.way == way && t.id == from && echo(&t.share) == of;
        let Some(n) = self.trials.iter().position(is) else {
            return;
        };
        if let Some(welcome) = &self.trials[n].welcome {
            self.out.push((way, welcome.clone()));
            return;
        }
        let source = self.source(way);
        if !self.trials[n].agreed.is_guest(&proof, &epoch) {
            self.trials.remove(n);
            let who = Self::who(way, from);
            self.limits.failed(source, who, now_ms);
            self.send(
                way,
                from,
                Say::Refuse {
                    echo: of,
                    why: Why::Wrong.number(),
                },
            );
            return;
        }
        self.limits.passed(source);
        // (They begin again: by then the other one is gone, or it was not theirs to take.)
        if self.is_sure_of(from) || self.is_somebody_else(way, false, from, &epoch, now_ms) {
            return;
        }
        if self.is_full(from) {
            self.trials.remove(n);
            self.send(
                way,
                from,
                Say::Refuse {
                    echo: of,
                    why: Why::Full.number(),
                },
            );
            return;
        }
        let agreed = &self.trials[n].agreed;
        let ours = &self.epoch;
        let Some(sealed) = self.room.as_ref().and_then(|r| agreed.seal(r, ours)) else {
            return;
        };
        let say = Say::Welcome {
            echo: of,
            proof: agreed.host_proof(),
            sealed,
        };
        let welcome = Packet {
            from: self.me,
            to: from,
            say,
        }
        .encode();
        self.out.push((way, welcome.clone()));
        self.trials[n].welcome = Some(welcome);
        self.shares(from, self.trials[n].agreed.pair());
        self.admit(from, way, epoch);
    }

    fn is_full(&self, but: u32) -> bool {
        self.hosts && self.members.iter().filter(|m| m.id != but).count() >= self.most
    }

    /// The guest's side: the host knows the secret too, and gives the session's key.
    fn welcomed(
        &mut self,
        way: Way,
        from: u32,
        of: [u8; ECHO],
        proof: [u8; PROOF],
        sealed: [u8; SEALED],
    ) {
        let Call::Proved { agreed, echo, .. } = &self.call else {
            return;
        };
        if !self.is_host(way, from) || *echo != of || !agreed.is_host(&proof) {
            return;
        }
        let Some((room, epoch)) = agreed.open(&sealed) else {
            return;
        };
        let pair = agreed.pair();
        self.has(room);
        self.shares(from, pair);
        self.host.1 = from;
        self.call = Call::Knocks;
        self.admit(from, way, epoch);
    }

    fn refused(&mut self, way: Way, from: u32, of: [u8; ECHO], why: u8) {
        let why = Why::of(why);
        let said = match &self.call {
            Call::Proved { echo, .. } => *echo == of,
            // Before anything was proved a host says only that it has another version, to what this player sent it.
            Call::Opened { half, .. } if why == Some(Why::Version) => half.share[..ECHO] == of,
            Call::Knocks if why == Some(Why::Version) => self.knock[..ECHO] == of,
            _ => false,
        };
        if self.is_host(way, from)
            && said
            && let Some(why) = why
        {
            self.call = Call::Knocks;
            self.news.push(News::Refused(why));
        }
    }

    /// Somebody who has the session's key answers what they were asked.
    fn here(
        &mut self,
        way: Way,
        known: bool,
        from: u32,
        cookie: [u8; COOKIE],
        (proof, epoch): ([u8; PROOF], [u8; EPOCH]),
        now_ms: u64,
    ) {
        let Some(key) = self.key_with(from) else {
            return;
        };
        if self.cookies.made(&way.bytes(), from, now_ms, &cookie)
            && key.proves(from, self.me, &cookie, &epoch, &proof)
            && !self.is_somebody_else(way, known, from, &epoch, now_ms)
            && !self.is_full(from)
        {
            self.admit(from, way, epoch);
        }
    }

    /// Whether who says to be `id` on that way is another player, by who was heard just now: `id`
    /// themselves somewhere else, or somebody else there. All who are in have the session's key,
    /// so it does not tell one guest from another ([`Self::key_with`]).
    fn is_somebody_else(
        &self,
        way: Way,
        known: bool,
        id: u32,
        epoch: &[u8; EPOCH],
        now_ms: u64,
    ) -> bool {
        let there = |at: u64| now_ms.saturating_sub(at) < THERE_MS;
        let straight = |way: Way| matches!(way, Way::Straight(_));
        self.ears.borrow().iter().any(|e| {
            let mut heard = e.heard.iter().filter(|(_, at)| there(*at));
            if e.id == id {
                heard.any(|(w, _)| {
                    e.epoch != *epoch || (!known && straight(way) && straight(*w) && *w != way)
                })
            } else {
                heard.any(|(w, _)| *w == way)
            }
        })
    }

    fn admit(&mut self, id: u32, way: Way, epoch: [u8; EPOCH]) {
        let is = |e: &Ear| e.id == id && e.epoch == epoch;
        if !self.ears.borrow().iter().any(is) {
            let Some(voice) = self.key_with(id).and_then(|key| key.of(id, &epoch)) else {
                return;
            };
            let ears = self.ears.get_mut();
            ears.retain(|e| e.id != id);
            if ears.len() >= EARS {
                let gone = |e: &Ear| self.members.iter().all(|m| m.id != e.id);
                let n = ears.iter().position(gone).unwrap_or(0);
                ears.remove(n);
            }
            ears.push(Ear {
                id,
                epoch,
                voice,
                came: Came::NEW,
                heard: Vec::new(),
            });
        }
        self.strangers.retain(|s| s.id != id || s.way != way);
        let n = self.members.iter().position(|m| m.id == id);
        let n = n.unwrap_or_else(|| {
            self.members.push(Member {
                id,
                relay: false,
                at: Vec::new(),
                leaves_ms: None,
            });
            self.members.len() - 1
        });
        self.members[n].leaves_ms = None;
        let (relay, had) = (self.members[n].relay, self.members[n].at.len());
        match way {
            Way::Relay(_) => self.members[n].relay = true,
            Way::Straight(addr) => {
                // An address is one player's, the last who showed the invitation from it.
                for m in &mut self.members {
                    m.at.retain(|a| *a != addr);
                }
                let at = &mut self.members[n].at;
                at.push(addr);
                if at.len() > ADDRESSES {
                    at.remove(0);
                }
                if id == self.host.1 && matches!(self.host.0, Way::Straight(_)) {
                    self.host.0 = way;
                }
            }
        }
        self.news.push(News::In {
            id,
            way,
            new: !relay && had == 0,
        });
    }

    /// What time brings: to be called at each update of the game.
    pub fn step(&mut self, now_ms: u64) {
        self.asks = 0;
        self.looks.iter().for_each(|l| l.set(0));
        if let Some(work) = &self.work {
            match work.try_recv() {
                Ok(strong) => {
                    self.strong = Some(strong);
                    self.work = None;
                    self.said_ms = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.work = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        while self
            .trials
            .first()
            .is_some_and(|t| now_ms.saturating_sub(t.born_ms) >= TRIAL_MS)
        {
            self.give_up(0, now_ms);
        }
        if self.is_in() {
            self.ask_strangers(now_ms);
        } else {
            self.call_again(now_ms);
        }
    }

    /// Says to the host's address that this player is there: its answer has this knock's number.
    fn knock_again(&mut self, now_ms: u64) {
        if self
            .said_ms
            .is_some_and(|at| now_ms.saturating_sub(at) < AGAIN_MS)
        {
            return;
        }
        self.said_ms = Some(now_ms);
        let (way, id) = (self.host.0, 0);
        let said = self.knocks(id);
        self.out.push((way, said));
    }

    fn knocks(&self, to: u32) -> Vec<u8> {
        let mut share = [0; SHARE];
        share[..BACK].copy_from_slice(&self.knock);
        let say = Say::Open {
            cookie: [0; COOKIE],
            share,
        };
        Packet {
            from: self.me,
            to,
            say,
        }
        .encode()
    }

    fn call_again(&mut self, now_ms: u64) {
        let began = *self.began_ms.get_or_insert(now_ms);
        let patient = now_ms.saturating_sub(began) >= PATIENT_MS || self.work.is_some();
        let every = if patient { 1_000 } else { AGAIN_MS };
        if self
            .said_ms
            .is_some_and(|at| now_ms.saturating_sub(at) < every)
        {
            return;
        }
        self.said_ms = Some(now_ms);
        let (way, id) = self.host;
        let said = match &self.call {
            Call::Opened { said, since_ms, .. } | Call::Proved { said, since_ms, .. }
                if now_ms.saturating_sub(*since_ms) < STUCK_MS =>
            {
                said.clone()
            }
            _ => {
                self.call = Call::Knocks;
                self.knocks(id)
            }
        };
        self.out.push((way, said));
    }

    fn ask_strangers(&mut self, now_ms: u64) {
        self.members.retain(|m| {
            m.leaves_ms
                .is_none_or(|at| now_ms.saturating_sub(at) < GOODBYE_MS)
        });
        // Who only knocked straight at the port is asked when they speak, and forgotten; the
        // players of the room, and the host of this guest, until they answer.
        let host = self.host.0;
        let stays = |way: Way| matches!(way, Way::Relay(_)) || way == host;
        self.strangers
            .retain(|s| stays(s.way) || now_ms.saturating_sub(s.since_ms) < STRANGER_MS);
        for n in 0..self.strangers.len() {
            let s = &self.strangers[n];
            let every = if s.asked < 10 { 1_000 } else { 5_000 };
            let due = s.asked == 0 || now_ms.saturating_sub(s.asked_ms) >= every;
            if stays(s.way) && due {
                self.ask(n, now_ms);
            }
            let (hosts, s) = (self.hosts, &mut self.strangers[n]);
            let old = s.talks && !s.answers && s.asked >= OLD_AFTER.0;
            if hosts
                && old
                && now_ms.saturating_sub(s.since_ms) >= OLD_AFTER.1
                && s.told < TELL_TIMES
                && (s.told == 0 || now_ms.saturating_sub(s.told_ms) >= TELL_EVERY_MS)
            {
                (s.told, s.told_ms) = (s.told + 1, now_ms);
                // Again only if they still speak: the address may be somebody else's.
                s.talks = false;
                self.news.push(News::Old {
                    id: s.id,
                    way: s.way,
                });
            }
        }
    }

    /// The players of the room who have not shown the invitation for too long: for a host to send
    /// away, so that they do not take a friend's place.
    pub fn overdue(&mut self, now_ms: u64) -> Vec<u32> {
        if !self.hosts {
            return Vec::new();
        }
        let trials = &self.trials;
        let is = |s: &Stranger| {
            matches!(s.way, Way::Relay(_))
                && now_ms.saturating_sub(s.since_ms) >= OVERDUE_MS
                && !trials.iter().any(|t| t.way == s.way)
        };
        let out: Vec<u32> = self
            .strangers
            .iter()
            .filter(|s| is(s))
            .map(|s| s.id)
            .collect();
        self.strangers.retain(|s| !out.contains(&s.id));
        out
    }
}

fn echo(share: &[u8; SHARE]) -> [u8; ECHO] {
    let mut out = [0; ECHO];
    out.copy_from_slice(&share[..ECHO]);
    out
}

#[cfg(test)]
#[path = "door_tests.rs"]
mod tests;

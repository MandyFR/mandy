//! A real host's street on tape: `--enregistre FILE` writes down what a real host tells the pretend guest, and
//! `--heberge SECRET --rejoue FILE` tells it all again to a real guest, at the same instants, round after round.
//!
//! A made-up street (`crowd.rs`) stands on flat ground and nobody drives through its houses; this is the city as a game had
//! it: its roads, its heights, its models, what comes and goes.
//!
//! The file is this program's own and stays on this PC: nothing sends it. In it is what the host's own game says of itself
//! and its street, and nothing else ([`is_kept`]): not the invitation nor anything of the session's seal, for packets are
//! written once they are opened; no name, no chat, nothing of other players. What is read from one is looked at by the same
//! rule again, so that a file cannot make a guest's game do anything a street does not.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use leonida_mp::blows::{BlowsPacket, Who};
use leonida_mp::burns::{BurnsMsg, BurnsPacket};
use leonida_mp::named::{NamedPacket, WHOLE};
use leonida_mp::*;

const HEAD: &[u8; 8] = b"MDRUE\x00\x00\x01";
/// The host's number and the guest's, after that.
const HEAD_BYTES: usize = 16;
/// Of each packet: how many milliseconds after the first, how it came, and how long it is.
const WORD_BYTES: usize = 7;
/// It came the way that is said again until it is there.
const SURE: u8 = 1;
/// No file is longer than this; five minutes of a full street are some 60 MB.
const BYTES_MOST: u64 = 400_000_000;
const LASTS_MOST_MS: u32 = 3_600_000;
const NAME: &str = "Hote";
/// Between two rounds nothing of the street is there, for so long: a guest sees everything go before it comes again.
const PAUSE_MS: u64 = 4_000;
const STANDS_EVERY_MS: u64 = 33;
const NAMED_MS: u64 = 1_000;

/// What of `bytes`, that `host` or somebody else said, goes on the tape.
pub fn is_kept(bytes: &[u8], host: u32) -> Option<Vec<u8>> {
    let Some(packet) = MycpPacket::decode(bytes) else {
        // A newer packet of ours this program does not know: all of them begin alike, with whose it is.
        let ours = bytes.len() >= 12 && bytes[..4] == COOP_MAGIC && bytes[4] == COOP_PROTO_VER && bytes[5] >= 0xA0 && bytes[6] == b'M';
        return (ours && bytes[8..12] == host.to_le_bytes()).then(|| bytes.to_vec());
    };
    let (whose, is) = match &packet {
        MycpPacket::State(s) => (s.peer_id, s.kind == PKT_STATE && s.pos.iter().any(|v| v.abs() > 0.25)),
        MycpPacket::WorldSync(w) => (w.host_peer_id, true),
        MycpPacket::StateBag(b) => (b.peer_id, !matches!(b.bag, BagKind::PlayerMeta { .. })),
        MycpPacket::Share(p) => (p.peer_id, matches!(p.msg, ShareMsg::Things { .. })),
        MycpPacket::Looks(p) => (p.peer_id, true),
        MycpPacket::Lives(p) => (p.peer_id, true),
        MycpPacket::Doors(p) => (p.peer_id, true),
        MycpPacket::Burns(p) => (p.peer_id, true),
        MycpPacket::Blows(p) => (p.peer_id, true),
        MycpPacket::Holds(p) => (p.peer_id, true),
        MycpPacket::Named(p) => (p.host_peer_id, true),
        MycpPacket::Colours(p) => (p.host_peer_id, true),
        MycpPacket::Turned(p) => (p.host_peer_id, true),
        MycpPacket::Riders(p) => (p.host_peer_id, true),
        MycpPacket::DeadRiders(p) => (p.host_peer_id, true),
        MycpPacket::Pins(p) => (p.peer_id, true),
        MycpPacket::Busy(p) => (p.host_peer_id, true),
        MycpPacket::Clothes(p) => (p.host_peer_id, true),
        // (Not the vehicle the player is in: what is on its plate may be theirs.)
        MycpPacket::Cars(p) => (p.host_peer_id, p.cars.iter().all(|car| car.net_id != leonida_mp::cars::PLAYERS_OWN)),
        MycpPacket::Event(e) => (e.peer_id, is_of_the_street(&e.kind)),
        MycpPacket::StorySync(_)
        | MycpPacket::StoryAt(_)
        | MycpPacket::PartySync(_)
        | MycpPacket::Chat(_)
        | MycpPacket::KillNotice(_)
        | MycpPacket::Time(_)
        | MycpPacket::Sure(_)
        | MycpPacket::Room(_)
        | MycpPacket::Asks(_)
        | MycpPacket::Heard(_)
        | MycpPacket::Able(_) => return None,
    };
    if whose != host || host == 0 || !is {
        return None;
    }
    Some(match packet {
        MycpPacket::State(s) => CoopStatePacket { name: NAME.to_owned(), ..s }.encode().to_vec(),
        _ => bytes.to_vec(),
    })
}

fn is_of_the_street(kind: &CoopEventKind) -> bool {
    use CoopEventKind::{EmoteTrigger, Explosion, ExplosionEx, Gunshot, VehDamage, VehRadio, WeaponShot, WorldNpcCombatState};
    matches!(
        kind,
        WeaponShot { .. }
            | Explosion { .. }
            | ExplosionEx { .. }
            | Gunshot { .. }
            | EmoteTrigger { .. }
            | VehRadio { .. }
            | VehDamage { .. }
            | WorldNpcCombatState { .. }
    )
}

/// What writes it.
pub struct Recorder {
    out: BufWriter<File>,
    began: Option<Instant>,
    bytes: u64,
    words: u64,
    full: bool,
    pub failed: Option<String>,
}

impl Recorder {
    /// A new file: one that is there already is left alone.
    pub fn new(path: &Path) -> std::io::Result<Self> {
        let out = BufWriter::with_capacity(1 << 20, File::create_new(path)?);
        Ok(Self { out, began: None, bytes: 0, words: 0, full: false, failed: None })
    }

    /// This came from the host, or whoever spoke. It begins with the first word of the host's own.
    pub fn heard(&mut self, host: Option<u32>, guest: u32, bytes: &[u8], sure: bool, now: Instant) {
        let Some(host) = host.filter(|_| !self.full && self.failed.is_none()) else { return };
        let Some(word) = is_kept(bytes, host) else { return };
        let mut all = Vec::with_capacity(HEAD_BYTES + WORD_BYTES + word.len());
        if self.began.is_none() {
            all.extend(HEAD);
            all.extend(host.to_le_bytes());
            all.extend(guest.to_le_bytes());
        }
        let ms = now.duration_since(*self.began.get_or_insert(now)).as_millis() as u32;
        if ms > LASTS_MOST_MS || self.bytes + word.len() as u64 > BYTES_MOST {
            self.full = true;
            return;
        }
        all.extend(ms.to_le_bytes());
        all.push(if sure { SURE } else { 0 });
        all.extend((word.len() as u16).to_le_bytes());
        all.extend(word);
        (self.bytes, self.words) = (self.bytes + all.len() as u64, self.words + 1);
        if let Err(e) = self.out.write_all(&all) {
            self.failed = Some(e.to_string());
        }
    }

    pub fn says(&mut self) -> String {
        if let Err(e) = self.out.flush() {
            self.failed.get_or_insert(e.to_string());
        }
        let is = match (&self.failed, self.full) {
            (Some(why), _) => format!("ARRÊTÉ : {why}"),
            (None, true) => "plein, le reste n'y est pas".to_owned(),
            _ => "en cours".to_owned(),
        };
        format!("enregistrement {is} : {} paquets, {:.1} Mo", self.words, self.bytes as f32 / 1e6)
    }
}

/// One packet of it, `ms` after the first.
struct Word {
    ms: u32,
    sure: bool,
    bytes: Vec<u8>,
}

pub struct Tape {
    host: u32,
    guest: u32,
    words: Vec<Word>,
    /// What the host's clock said when the first came: by the packet that took the least time to come.
    clock_ms: u32,
    /// The host as it was first.
    first: CoopStatePacket,
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tape of {} words", self.words.len())
    }
}

impl PartialEq for Tape {
    fn eq(&self, other: &Self) -> bool {
        (self.host, self.words.len()) == (other.host, other.words.len())
    }
}

/// The host's time a packet is of, if it says one.
fn said_at(bytes: &[u8]) -> Option<u32> {
    match MycpPacket::decode(bytes)? {
        MycpPacket::State(s) => Some(s.tx_stamp_ms),
        MycpPacket::WorldSync(_) => streets::at_ms(bytes),
        MycpPacket::Turned(t) => Some(t.at_ms),
        MycpPacket::Riders(r) => Some(r.at_ms),
        MycpPacket::DeadRiders(r) => Some(r.at_ms),
        _ => None,
    }
}

impl Tape {
    pub fn read(path: &Path) -> Result<Self, String> {
        let long = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if long > BYTES_MOST + (1 << 20) {
            return Err("trop long".to_owned());
        }
        Self::of(&std::fs::read(path).map_err(|e| e.to_string())?)
    }

    /// (A file whose end was not written, for the program was closed, is good up to there.)
    fn of(all: &[u8]) -> Result<Self, String> {
        let number = |at: usize| all.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let (Some(host), Some(guest)) = (number(8), number(12)) else { return Err("ce n'est pas un enregistrement".to_owned()) };
        if &all[..8] != HEAD {
            return Err("ce n'est pas un enregistrement".to_owned());
        }
        let (mut at, mut words, mut last) = (HEAD_BYTES, Vec::<Word>::new(), 0);
        while let (Some(ms), Some(&[how, a, b])) = (number(at), all.get(at + 4..at + WORD_BYTES)) {
            let long = usize::from(u16::from_le_bytes([a, b]));
            let Some(bytes) = all.get(at + WORD_BYTES..at + WORD_BYTES + long) else { break };
            if long > MAX_UDP_PAYLOAD || ms < last || ms > LASTS_MOST_MS {
                return Err(format!("abîmé à l'octet {at}"));
            }
            (at, last) = (at + WORD_BYTES + long, ms);
            words.extend(is_kept(bytes, host).map(|bytes| Word { ms, sure: how & SURE != 0, bytes }));
        }
        let first = words.iter().find_map(|w| match MycpPacket::decode(&w.bytes) {
            Some(MycpPacket::State(s)) => Some(s),
            _ => None,
        });
        let first = first.ok_or("l'hôte n'y est pas")?;
        // (The farther a packet was on its way, the smaller this is.)
        let began: Vec<u32> = words.iter().filter_map(|w| Some(said_at(&w.bytes)?.wrapping_sub(w.ms))).collect();
        let one = began.first().copied().unwrap_or(0);
        let clock_ms = began.iter().map(|b| b.wrapping_sub(one) as i32).filter(|d| d.abs() < 60_000).max().unwrap_or(0);
        Ok(Self { host, guest, words, clock_ms: one.wrapping_add(clock_ms as u32), first })
    }

    pub fn lasts_s(&self) -> f32 {
        self.words.last().map_or(0.0, |w| w.ms as f32 / 1_000.0)
    }

    /// Where the host is at the beginning.
    pub fn place(&self) -> [f32; 3] {
        self.first.pos
    }

    /// What is on it, for whoever plays it.
    pub fn says(&self) -> String {
        let (mut cars, mut people, mut far) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new(), 0.0f32);
        for word in &self.words {
            match MycpPacket::decode(&word.bytes) {
                Some(MycpPacket::WorldSync(w)) => {
                    let of = |vehicle: bool| w.entities.iter().filter(move |e| e.is_veh == vehicle).map(|e| e.net_id);
                    cars.extend(of(true));
                    people.extend(of(false));
                }
                Some(MycpPacket::State(s)) => far = far.max(flat(s.pos, self.first.pos)),
                _ => {}
            }
        }
        let [x, y, z] = self.place();
        format!(
            "enregistrement de {:.0} s : {} paquets, {} véhicules et {} personnes en tout ; l'hôte s'éloigne jusqu'à {far:.0} m. Il \
             commence à {x:.1},{y:.1},{z:.1} : c'est là que l'invité doit être (l'hôte l'y appelle)",
            self.lasts_s(),
            self.words.len(),
            cars.len(),
            people.len(),
        )
    }
}

pub fn flat(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Whom it is told by and to, by their numbers in this session.
#[derive(Clone, Copy, Debug)]
pub struct Between {
    pub host: u32,
    pub guest: u32,
}

/// A number that goes up with each packet of a kind: it goes on where the last round left off.
#[derive(Clone, Copy, Default)]
struct Counts {
    on_tape: Option<u16>,
    is: u16,
}

impl Counts {
    fn follows(&mut self, on_tape: u16) -> u16 {
        let is = match self.on_tape {
            Some(was) => self.is.wrapping_add(on_tape.wrapping_sub(was)),
            None => self.is.wrapping_add(1),
        };
        if is.wrapping_sub(self.is) < 0x8000 {
            *self = Self { on_tape: Some(on_tape), is };
        }
        is
    }
}

/// Tells it again.
pub struct Replay {
    tape: Tape,
    next: usize,
    /// When this round began, by this program's clock; none before the first.
    began_ms: Option<u64>,
    pub round: u32,
    counts: BTreeMap<u8, Counts>,
    said: u16,
    stood_ms: u64,
    named_ms: u64,
    /// Where the host is now, and how fast.
    pub host: ([f32; 3], f32),
    /// It drives a vehicle that is another player's, or its own.
    pub drives: bool,
}

impl Replay {
    pub fn new(tape: Tape) -> Self {
        let host = (tape.place(), 0.0);
        let counts = BTreeMap::new();
        Self { tape, next: 0, began_ms: None, round: 0, counts, said: 0, stood_ms: 0, named_ms: 0, host, drives: false }
    }

    pub fn begin(&mut self, now_ms: u64) {
        self.began_ms = Some(now_ms);
    }

    pub fn has_begun(&self) -> bool {
        self.began_ms.is_some()
    }

    /// The host's game stood still for so long: what it did next it does as much later.
    pub fn stood_still(&mut self, ms: u64) {
        self.began_ms = self.began_ms.map(|began| began + ms);
    }

    /// What is due by now, and whether it goes the way that is said again until it is there.
    pub fn due(&mut self, to: Between, now_ms: u64) -> Vec<(bool, Vec<u8>)> {
        let Some(began) = self.began_ms else { return self.stands(to, now_ms, false) };
        let mut out = Vec::new();
        while let Some(word) = self.tape.words.get(self.next).filter(|w| began + u64::from(w.ms) <= now_ms) {
            let (sure, bytes) = (word.sure, word.bytes.clone());
            self.next += 1;
            out.extend(self.again(&bytes, to, began).into_iter().map(|bytes| (sure, bytes)));
        }
        let over = began + u64::from(self.tape.words.last().map_or(0, |w| w.ms));
        if self.next < self.tape.words.len() {
            return out;
        }
        if now_ms >= over + PAUSE_MS {
            (self.next, self.round) = (0, self.round + 1);
            self.counts.values_mut().for_each(|c| c.on_tape = None);
            self.began_ms = Some(now_ms);
        } else {
            out.extend(self.stands(to, now_ms, true));
        }
        out
    }

    /// The host stands where the tape begins; `alone`: with nothing around, so that all of the last round goes.
    fn stands(&mut self, to: Between, now_ms: u64, alone: bool) -> Vec<(bool, Vec<u8>)> {
        let mut out = Vec::new();
        if now_ms.saturating_sub(self.stood_ms) >= STANDS_EVERY_MS {
            self.stood_ms = now_ms;
            self.host = (self.tape.first.pos, 0.0);
            self.drives = false;
            let is = &self.tape.first;
            let state = CoopStatePacket {
                peer_id: to.host,
                seq: self.said.wrapping_add(1),
                tx_stamp_ms: now_ms as u32,
                vel: [0.0; 3],
                pos: is.pos,
                heading_deg: is.heading_deg,
                ped_model: is.ped_model,
                protag_slot: is.protag_slot,
                name: NAME.to_owned(),
                flags: is.flags & !(FLAG_IN_VEHICLE | FLAG_PASSENGER),
                seat_idx: -1,
                weather_id: is.weather_id,
                hour: is.hour,
                minute: is.minute,
                ..CoopStatePacket::default()
            };
            self.said = state.seq;
            out.push((false, state.encode().to_vec()));
        }
        if alone && now_ms.saturating_sub(self.named_ms) >= NAMED_MS {
            self.named_ms = now_ms;
            let counts = self.counts.entry(named::PKT_NAMED).or_default();
            counts.on_tape = None;
            let list = NamedPacket {
                host_peer_id: to.host,
                seq: counts.follows(0),
                shares: true,
                reach: [WHOLE; 4],
                vehicles: Vec::new(),
                people: Vec::new(),
                long: None,
            };
            out.push((false, list.encode()));
        }
        out
    }

    /// A packet of the tape as this host says it now, in a round that began at `began` ms.
    fn again(&mut self, bytes: &[u8], to: Between, began: u64) -> Vec<Vec<u8>> {
        let (from, guest, clock, round) = (self.tape.host, self.tape.guest, self.tape.clock_ms, self.round);
        let at = |ms: u32| ms.wrapping_sub(clock).wrapping_add(began as u32);
        // (The things of another round are others: a host gives no number twice so soon. The title uses the bits below.)
        let id = |id: u32| if id == 0 { 0 } else { id ^ (round % 4) << 28 };
        let mut follows = |kind: u8, seq: u16| self.counts.entry(kind).or_default().follows(seq);
        let Some(packet) = MycpPacket::decode(bytes) else {
            // What this program does not know has numbers of things it cannot change: they are right in the first round alone.
            let mut bytes = bytes.to_vec();
            bytes[8..12].copy_from_slice(&to.host.to_le_bytes());
            return if round.is_multiple_of(4) { vec![bytes] } else { Vec::new() };
        };
        let one = |packet: MycpPacket| vec![packet.encode()];
        match packet {
            MycpPacket::State(s) => {
                self.said = self.said.wrapping_add(1);
                self.host = (s.pos, vec3_len(s.vel));
                self.drives = s.flags & FLAG_IN_VEHICLE != 0;
                let rides = if s.ride_host_peer_id == guest { to.guest } else { s.ride_host_peer_id };
                let (seq, tx_stamp_ms) = (self.said, at(s.tx_stamp_ms));
                one(MycpPacket::State(CoopStatePacket { peer_id: to.host, seq, tx_stamp_ms, ride_host_peer_id: rides, ..s }))
            }
            MycpPacket::WorldSync(w) => {
                let when = streets::at_ms(bytes);
                let all = w.entities.into_iter().map(|e| WorldSyncEntity { net_id: id(e.net_id), ..e });
                let (cars, people): (Vec<_>, Vec<_>) = all.partition(|e| e.is_veh);
                match when {
                    Some(ms) => streets::encode(to.host, &cars, &people, at(ms)),
                    None => encode_world_sync_chunks(to.host, &cars, &people),
                }
            }
            MycpPacket::Named(mut n) => {
                n.vehicles.iter_mut().chain(&mut n.people).for_each(|one| *one = id(*one));
                (n.host_peer_id, n.seq) = (to.host, follows(named::PKT_NAMED, n.seq));
                one(MycpPacket::Named(n))
            }
            MycpPacket::Colours(mut c) => {
                c.host_peer_id = to.host;
                c.cars.iter_mut().for_each(|car| car.net_id = id(car.net_id));
                one(MycpPacket::Colours(c))
            }
            MycpPacket::Turned(mut t) => {
                (t.host_peer_id, t.at_ms) = (to.host, at(t.at_ms));
                t.things.iter_mut().for_each(|thing| thing.net_id = id(thing.net_id));
                one(MycpPacket::Turned(t))
            }
            MycpPacket::Riders(mut r) => {
                (r.host_peer_id, r.at_ms) = (to.host, at(r.at_ms));
                r.cars.iter_mut().for_each(|car| car.net_id = id(car.net_id));
                one(MycpPacket::Riders(r))
            }
            MycpPacket::DeadRiders(mut r) => {
                (r.host_peer_id, r.at_ms) = (to.host, at(r.at_ms));
                r.cars.iter_mut().for_each(|car| car.0 = id(car.0));
                one(MycpPacket::DeadRiders(r))
            }
            MycpPacket::Cars(mut c) => {
                c.host_peer_id = to.host;
                c.cars.iter_mut().for_each(|car| car.net_id = id(car.net_id));
                one(MycpPacket::Cars(c))
            }
            MycpPacket::Clothes(mut c) => {
                c.host_peer_id = to.host;
                c.people.iter_mut().for_each(|one| one.net_id = id(one.net_id));
                one(MycpPacket::Clothes(c))
            }
            MycpPacket::Busy(mut b) => {
                (b.host_peer_id, b.at_ms) = (to.host, at(b.at_ms));
                b.people.iter_mut().for_each(|one| one.net_id = id(one.net_id));
                one(MycpPacket::Busy(b))
            }
            MycpPacket::Pins(mut p) => {
                (p.peer_id, p.seq) = (to.host, follows(pins::PKT_PINS, p.seq));
                p.net_ids.iter_mut().for_each(|one| *one = id(*one));
                one(MycpPacket::Pins(p))
            }
            MycpPacket::Burns(b) => {
                let msg = match b.msg {
                    BurnsMsg::Streets(all) => BurnsMsg::Streets(all.into_iter().map(id).collect()),
                    msg => msg,
                };
                one(MycpPacket::Burns(BurnsPacket { peer_id: to.host, at_ms: at(b.at_ms), msg }))
            }
            MycpPacket::Blows(mut b) => {
                let who = |who: Who| match who {
                    Who::Player(p) if p == from => Some(Who::Player(to.host)),
                    Who::Player(p) if p == guest => Some(Who::Player(to.guest)),
                    Who::Player(_) => None,
                    Who::Street(n) => Some(Who::Street(id(n))),
                };
                let blows = b.blows.iter().filter_map(|blow| {
                    let seq = follows(blows::PKT_BLOWS, blow.seq);
                    Some(blows::Blow { seq, who: who(blow.who)?, whom: blow.whom.and_then(who), ..*blow })
                });
                let blows = blows.collect();
                b.downs.iter_mut().for_each(|down| down.net_id = id(down.net_id));
                one(MycpPacket::Blows(BlowsPacket { peer_id: to.host, blows, downs: b.downs }))
            }
            MycpPacket::Holds(mut h) => {
                (h.peer_id, h.seq) = (to.host, follows(holds::PKT_HOLDS, h.seq));
                h.held.iter_mut().for_each(|held| held.net_id = id(held.net_id));
                one(MycpPacket::Holds(h))
            }
            MycpPacket::Looks(mut p) => {
                (p.peer_id, p.seq) = (to.host, follows(looks::PKT_LOOKS, p.seq));
                one(MycpPacket::Looks(p))
            }
            MycpPacket::Lives(mut p) => {
                (p.peer_id, p.seq) = (to.host, follows(lives::PKT_LIVES, p.seq));
                one(MycpPacket::Lives(p))
            }
            MycpPacket::Doors(mut p) => {
                (p.peer_id, p.seq) = (to.host, follows(doors::PKT_DOORS, p.seq));
                one(MycpPacket::Doors(p))
            }
            MycpPacket::Share(mut p) => {
                (p.peer_id, p.seq) = (to.host, follows(share::PKT_SHARE, p.seq));
                one(MycpPacket::Share(p))
            }
            MycpPacket::StateBag(mut b) => {
                (b.peer_id, b.bag_seq) = (to.host, follows(PKT_STATE_BAG, b.bag_seq));
                one(MycpPacket::StateBag(b))
            }
            MycpPacket::Event(mut e) => {
                e.peer_id = to.host;
                match &mut e.kind {
                    // (A player's own vehicle goes by that player's number.)
                    CoopEventKind::VehDamage { net_ent_id, .. } if *net_ent_id == from => *net_ent_id = to.host,
                    CoopEventKind::VehDamage { net_ent_id, .. } | CoopEventKind::WorldNpcCombatState { net_ent_id, .. } => {
                        *net_ent_id = id(*net_ent_id);
                    }
                    CoopEventKind::VehRadio { veh_net_id, .. } if *veh_net_id == from => *veh_net_id = to.host,
                    _ => {}
                }
                one(MycpPacket::Event(e))
            }
            // (Never on a tape: [`is_kept`].)
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_mp::riders::{Rider, Riders, RidersPacket};
    use std::time::Duration;

    const HOST: u32 = 0x0BAD_CAFE;
    const GUEST: u32 = 0x0000_0777;
    const NOW: Between = Between { host: 0x00C0_FFEE, guest: 0x0000_0042 };
    const START: [f32; 3] = [-1_334.0, 819.0, 4.0];

    fn state(ms: u32, x: f32) -> Vec<u8> {
        let s = CoopStatePacket {
            peer_id: HOST,
            kind: PKT_STATE,
            seq: 60_000u16.wrapping_add(ms as u16),
            tx_stamp_ms: ms,
            flags: FLAG_IS_HOST,
            name: "Quelqu'un".to_owned(),
            pos: [START[0] + x, START[1], START[2]],
            vel: [5.0, 0.0, 0.0],
            ..Default::default()
        };
        s.encode().to_vec()
    }

    fn car(ms: u32, x: f32) -> Vec<u8> {
        let one = WorldSyncEntity { net_id: 0x0184_0195, is_veh: true, model_hash: 7, pos: [START[0] + x, START[1], 3.0], flags: 1, ..Default::default() };
        streets::encode(HOST, &[one], &[], ms).remove(0)
    }

    fn list(seq: u16) -> Vec<u8> {
        let (vehicles, people) = (vec![0x0184_0195], vec![0x0021_0003]);
        NamedPacket { host_peer_id: HOST, seq, shares: true, reach: [WHOLE; 4], vehicles, people, long: None }.encode()
    }

    fn harm() -> Vec<u8> {
        let kind = CoopEventKind::VehDamage {
            net_ent_id: 0x0184_0195,
            doors_broken_mask: 1,
            doors_open_mask: 0,
            windows_broken_mask: 0,
            lights_state_mask: 0,
            tire_burst_mask: 0,
            damage_flags: 0,
        };
        CoopEvent { peer_id: HOST, kind }.encode()
    }

    /// Two seconds of a host whose clock says 500 000 when they begin, as a pretend guest wrote them down.
    fn recorded(more: &[Vec<u8>]) -> Vec<u8> {
        let path = std::env::temp_dir().join(format!("leonida_tape_{}_{:?}.rue", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_file(&path);
        let mut tape = Recorder::new(&path).unwrap();
        assert!(Recorder::new(&path).is_err(), "one that is there is left alone");
        let began = Instant::now();
        let mut hears = |ms: u32, bytes: &[u8], sure: bool| tape.heard(Some(HOST), GUEST, bytes, sure, began + Duration::from_millis(ms.into()));
        for i in 0..40u32 {
            // Each took 5 ms to come, and now and then 25.
            let (ms, late) = (i * 50, if i % 7 == 3 { 25 } else { 5 });
            hears(ms + late, &state(500_000 + ms, 0.25 * i as f32), false);
            hears(ms + late, &car(500_000 + ms, 30.0 - 0.5 * i as f32), false);
            if i % 20 == 0 {
                hears(ms + late, &list(100 + (i / 20) as u16), false);
                hears(ms + late, &harm(), true);
            }
            more.iter().for_each(|bytes| hears(ms + late, bytes, false));
        }
        assert!(tape.says().contains("en cours"));
        drop(tape);
        let all = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        all
    }

    /// No name, no chat, nobody else's word, nothing that is not of a street: neither written down nor read back.
    #[test]
    fn nothing_but_the_hosts_street_is_on_it() {
        let chat = ChatPacket {
            sender_peer_id: HOST,
            platform: PlatformTag::PcWindows,
            flags: 0,
            seq: 1,
            name: "Quelqu'un".into(),
            text: "127.0.0.1:7788#4HTQ-XB7P".into(),
        };
        let event = |peer_id: u32, kind: CoopEventKind| CoopEvent { peer_id, kind }.encode();
        let another = state(5, 0.0);
        let another = match MycpPacket::decode(&another) {
            Some(MycpPacket::State(s)) => CoopStatePacket { peer_id: 99, name: "Un autre".into(), ..s }.encode().to_vec(),
            _ => unreachable!(),
        };
        let not = [
            chat.encode(),
            another,
            event(HOST, CoopEventKind::ServerTeleport { pos: [1.0; 3] }),
            event(HOST, CoopEventKind::SummonAll { pos: [1.0; 3] }),
            event(HOST, CoopEventKind::PeerKicked { target_peer_id: GUEST, banned: true }),
            event(99, CoopEventKind::Explosion { pos: [1.0; 3], tag: 1 }),
            b"not a packet".to_vec(),
        ];
        for one in &not {
            assert_eq!(is_kept(one, HOST), None, "{:?}", MycpPacket::decode(one));
        }
        let all = recorded(&not);
        assert_eq!(all, recorded(&[]));
        for word in ["Quelqu", "autre", "4HTQ", "127.0"] {
            assert!(!all.windows(word.len()).any(|w| w == word.as_bytes()), "{word}");
        }
        // A file somebody made: what is no street is not told to anybody.
        let mut made = all;
        let (bad, last) = (&not[2], Tape::of(&made).unwrap().words.last().unwrap().ms);
        made.extend(last.to_le_bytes());
        made.push(0);
        made.extend((bad.len() as u16).to_le_bytes());
        made.extend(bad);
        assert_eq!(Tape::of(&made).unwrap().words.len(), Tape::of(&made[..made.len() - 1]).unwrap().words.len());
        // A newer packet of ours goes on it as it is, if it is the host's.
        let newer = [&COOP_MAGIC[..], &[COOP_PROTO_VER, 0xBE, b'M', 1], &HOST.to_le_bytes()[..], &[1, 2, 3]].concat();
        assert_eq!(is_kept(&newer, HOST), Some(newer.clone()));
        assert_eq!(is_kept(&newer, 99), None);
    }

    #[test]
    fn a_damaged_file_is_refused_and_a_short_one_read_as_far_as_it_goes() {
        let all = recorded(&[]);
        let whole = Tape::of(&all).unwrap();
        assert_eq!((whole.words.len(), whole.place()), (40 * 2 + 4, START));
        assert!(whole.says().contains("-1334.0,819.0,4.0"), "{}", whole.says());
        assert_eq!(Tape::of(&all[..all.len() - 3]).unwrap().words.len(), 40 * 2 + 3);
        for bad in [&all[..10], b"something else entirely, and long enough"] {
            assert!(Tape::of(bad).is_err());
        }
        let mut back = all.clone();
        back[HEAD_BYTES..HEAD_BYTES + 4].copy_from_slice(&900_000u32.to_le_bytes());
        assert!(Tape::of(&back).is_err(), "time does not go back");
    }

    /// Told again it is the same street at the same instants, by this session's host and its clock; and the next round is a
    /// street of its own, after a while with nothing there.
    #[test]
    fn it_is_told_again_as_it_was_round_after_round() {
        let riders = RidersPacket { host_peer_id: HOST, at_ms: 500_000, cars: vec![Riders { net_id: 0x0184_0195, all: vec![Rider { seat: 0, model: 5, outfit: 0 }] }] };
        let mut replay = Replay::new(Tape::of(&recorded(&[riders.encode()])).unwrap());
        // Before it begins the host stands there.
        let waits: Vec<_> = (0..10).flat_map(|i| replay.due(NOW, 1_000 + 10 * i)).collect();
        assert!((3..=4).contains(&waits.len()));
        replay.begin(2_000);
        let (mut places, mut ids, mut lists, mut states, mut sure) = (Vec::new(), std::collections::BTreeSet::new(), Vec::new(), Vec::new(), 0);
        for now in 2_000..=9_900u64 {
            for (is_sure, bytes) in replay.due(NOW, now) {
                sure += u32::from(is_sure);
                match MycpPacket::decode(&bytes).expect("a game reads it") {
                    MycpPacket::State(s) => {
                        assert_eq!((s.peer_id, s.name.as_str()), (NOW.host, NAME));
                        states.push((now, s.seq, s.tx_stamp_ms, s.pos[0] - START[0]));
                    }
                    MycpPacket::WorldSync(w) => {
                        assert_eq!(w.host_peer_id, NOW.host);
                        places.push((now, streets::at_ms(&bytes).unwrap(), w.entities[0].pos[0] - START[0]));
                        ids.insert((replay.round, w.entities[0].net_id));
                    }
                    MycpPacket::Named(n) => lists.push((now, n.seq, n.vehicles)),
                    MycpPacket::Riders(r) => assert!(ids.contains(&(replay.round, r.cars[0].net_id)) && r.host_peer_id == NOW.host),
                    MycpPacket::Event(e) => {
                        let CoopEventKind::VehDamage { net_ent_id, .. } = e.kind else { panic!("{e:?}") };
                        assert!(is_sure && ids.contains(&(replay.round, net_ent_id)));
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        // The first round, each place at its instant: 5 or 25 ms after the time it is of.
        assert_eq!(places.len(), 80);
        for (i, (now, at, x)) in places[..40].iter().enumerate() {
            let late = *now as i64 - i64::from(*at);
            assert_eq!((*x, late), (30.0 - 0.5 * i as f32, if i % 7 == 3 { 20 } else { 0 }), "{i}: {now}");
        }
        assert_eq!(sure, 4);
        // Its numbers go on, whatever they were on the tape; so do the lists', and between the rounds one is empty.
        assert!(states.windows(2).all(|s| s[1].1 == s[0].1.wrapping_add(1) && s[1].2 as i32 - s[0].2 as i32 >= -25), "{states:?}");
        assert!(lists.windows(2).all(|l| (1..0x8000).contains(&l[1].1.wrapping_sub(l[0].1))), "{lists:?}");
        let empty: Vec<u64> = lists.iter().filter(|l| l.2.is_empty()).map(|l| l.0).collect();
        assert!(empty.len() >= 3 && empty.iter().all(|ms| (3_900..8_100).contains(ms) || *ms == 9_900), "{empty:?}");
        // The second round's car is another one.
        let ids: Vec<u32> = ids.into_iter().map(|one| one.1).collect();
        assert!(ids.len() == 2 && ids[0] != ids[1] && replay.round >= 1);
    }

    /// A pretend guest writes down a host it joined with its invitation: the file is there and has that host alone.
    #[test]
    fn a_guest_writes_down_its_host() {
        let secret = leonida_invite::Secret::random().unwrap();
        let host = crate::sim_host::SimHost::start(crate::sim_host::Plays::Car, secret.clone()).unwrap();
        let path = std::env::temp_dir().join(format!("leonida_guest_tape_{}.rue", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let line = format!("--to {} --scenario passager --seconds 4 --enregistre {}", host.addr, path.display());
        let Ok(crate::Command::Join(config)) = crate::parse_args(line.split(' ').map(str::to_owned)) else { panic!("{line}") };
        let config = crate::Config { secret: Some(secret), ..config };
        let players = crate::run(&config, false).unwrap();
        assert!(players[0].met_host());
        drop(players);
        host.finish();
        let tape = Tape::read(&path);
        std::fs::remove_file(&path).unwrap();
        let tape = tape.unwrap();
        assert!(tape.lasts_s() > 2.0 && tape.words.len() > 60, "{} s, {} words", tape.lasts_s(), tape.words.len());
        let is = |w: &Word| MycpPacket::decode(&w.bytes).is_some() && is_kept(&w.bytes, tape.host).is_some();
        assert!(tape.words.iter().all(is) && tape.guest != tape.host);
    }

    #[test]
    fn a_host_that_hangs_goes_on_later_where_it_was() {
        let mut replay = Replay::new(Tape::of(&recorded(&[])).unwrap());
        replay.begin(0);
        let before = (0..=500).flat_map(|now| replay.due(NOW, now)).count();
        replay.stood_still(300);
        let after: Vec<_> = (800..=900).flat_map(|now| replay.due(NOW, now)).collect();
        assert!(before > 20 && (2..=8).contains(&after.len()), "{before}, {}", after.len());
        let at = after.iter().find_map(|(_, bytes)| streets::at_ms(bytes)).unwrap();
        assert!((770..=900).contains(&at), "{at}");
    }
}

//! F1 > Online's invitation: the secret it carries, and how who joins shows they know it.
//!
//! The host's PC draws a secret of eight letters for each session. The invitation is the room's
//! code or the host's address with that secret behind it (`K7M-9P2-4HTQ-XB7P`,
//! `192.168.1.20:7788#4HTQ-XB7P`), so a friend pastes one thing and is asked for nothing else,
//! and who only found the address or the short code stays outside.
//!
//! How it is shown, none of it sent as it is ([`Door`]):
//!
//! 1. Who knocks is asked to send back a number made for their address (`crypto::Cookies`).
//!    Nothing is worked out for them before.
//! 2. Both draw a key pair for this one time (X25519). The guest proves the secret first: a MAC
//!    whose key comes from both the exchange and the secret put through a slow derivation
//!    (PBKDF2, [`ROUNDS`]), over everything said, the address's number included.
//! 3. The host checks it once, then proves the same and gives the session's own key (256 bits,
//!    drawn by the PC), sealed for this guest.
//! 4. From there that key is what the players show each other (`crypto::RoomKey`): each one to
//!    each other one, at every address they speak from, after a cut and once the host has changed.
//!    A player shows it only where the one who asks is known to be, never back to where a question
//!    just came from: somebody in between could else pass the question on, and the answer.
//! 5. And with it every packet of the game is sealed (`crypto::Voice`): who has not got it reads
//!    nothing, changes nothing and sends nothing in a player's name, whatever address they have.
//! 6. All the players have that key. The host and a guest it let in use one of their own instead,
//!    from their exchange: no other player is taken for the host, nor for a guest by it.
//!
//! Who listens gets nothing to try secrets on. Who answers in the host's place (somebody on the
//! path, the relay) gets one proof they can try secrets on at home, at the slow derivation's
//! pace; the numbers are in `docs/online.md`. The building blocks are `ring`'s, none is ours.
//!
//! This crate opens no socket: it is given the packets and gives those to send. The secret and
//! the keys have no way into a log: their `Debug` says nothing of them.

#![forbid(unsafe_code)]

// Built from another checkout into the same target folder, it is built again (`.cargo/config.toml`).
const _: Option<&str> = option_env!("MANDY_SOURCE_TREE");

mod crypto;
mod door;
mod limits;
mod text;
mod wire;

pub use crypto::{ROUNDS, Secret};
pub use door::{ASKS, Door, News, Way, Why};
pub use text::{Found, split, whole};
pub use wire::{ASKING, KIND, SEALING, is_ours, is_sealed, who_asks};

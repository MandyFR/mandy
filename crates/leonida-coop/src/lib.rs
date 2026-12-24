//! F1 > Online's multiplayer: Menyoo DX12 v4.3.2's co-op engine by joeplenty (MIT; see
//! LICENSE-MIT and docs/credits.md). `coop` is its `src/coop.rs`; `hook`, `trainer`, `config` and
//! `names` hold the items of its files that the multiplayer reaches, unchanged; `shim` stands in
//! for the parts of Menyoo left out (its menu, overlay, plugins and scripts).
#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_assignments, unreachable_code, unexpected_cfgs, clippy::all)]

mod clock;
pub mod config;
pub mod coop;
pub mod creation;
pub mod gifts;
pub mod guard;
pub mod hook;
mod lock;
pub mod meter;
pub mod names;
mod reads;
mod receive;
pub mod seating;
pub mod share;
pub mod trainer;
/// The invitation of a session, and how it is shown (`leonida_door.rs`).
pub use leonida_invite as invite;
pub use menyoo_mp_proto::{MAX_LOBBY_PLAYERS, Offer, OfferKind, Reply};
mod shim;
pub use shim::*;

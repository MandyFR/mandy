//! `menyoo-mp-proto`: Pure-Rust, zero-external-dependency, `#![no_std]` + `alloc` cross-platform
//! multiplayer wire protocol (`MYCP` v3 + `MYRL` v1) and pure-math synchronization engine.
//!
//! Designed for byte-for-byte wire compatibility across Windows PC, Linux/Proton, and little-endian
//! x86-64 FreeBSD/Prospero C99 clients via `include/menyoo_mp_proto.h`.

#![no_std]

// Built from another checkout into the same target folder, it is built again (`.cargo/config.toml`).
const _: Option<&str> = option_env!("MANDY_SOURCE_TREE");

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

pub mod able;
pub mod burns;
pub mod busy;
pub mod cars;
pub mod clothes;
pub mod course;
pub mod doors;
pub mod edge;
pub mod lives;
pub mod looks;
pub mod math_core;
pub mod mycp;
pub mod named;
pub mod path;
pub mod riders;
pub mod turned;
pub mod blows;
pub mod heard;
pub mod holds;
pub mod pins;
pub mod myrl;
pub mod share;
pub mod streets;
pub mod story_at;
pub mod sure;
pub mod sync_math;
pub mod time;
pub mod wire;

pub use math_core::{
    DEG_TO_RAD, Quat, RAD_TO_DEG, acosf, asinf, atan2f, cosf, lerp_angle_deg, roundf,
    shortest_angle_delta_deg, sinf, sqrtf, tanf, vec3_add, vec3_dist, vec3_dot, vec3_len,
    vec3_scale, vec3_sub, wrap_angle_deg,
};
pub use mycp::*;
pub use myrl::*;
pub use share::*;
pub use sync_math::*;
pub use wire::*;

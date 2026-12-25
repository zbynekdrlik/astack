//! Pan laws. [`constant_power`] is the one to use. [`reaper`] is there for mixes
//! made on it; it puts a sound in the same place, only its volume differs, and
//! [`reaper::to_constant_power`] says by how much.
//!
//! Nothing here allocates, locks, waits or can panic.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic
    )
)]

pub mod constant_power;
mod gain;
pub mod reaper;

pub use gain::{Law, StereoGain, mono_downmix};

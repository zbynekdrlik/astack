//! Pan. Everything plays on [`constant_power`]. Mixes made on REAPER's law move
//! over with [`reaper::to_constant_power`]: that law puts a sound in the same
//! place, only its volume differs.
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

pub use gain::mono_downmix;

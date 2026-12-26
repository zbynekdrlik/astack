//! A compressor, a gate and a safety limiter, stereo and in place.
//!
//! The compressor and the gate are set by numbers that mean what they mean on
//! Ableton Live's. Each states its delay ([`latency`](astack_core::Insert::latency)): its look-ahead, and nothing else. Broken
//! samples belong into [`astack_core::sanitize`] before they come here.
//!
//! Processing allocates nothing, locks nothing, waits for nothing and cannot
//! panic.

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

mod compressor;
mod dynamics;
mod gate;
mod limiter;

pub use compressor::{Compressor, CompressorSettings};
pub use gate::{Gate, GateSettings};
pub use limiter::Limiter;

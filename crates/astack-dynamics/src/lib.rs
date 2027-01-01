//! A compressor, one for a sum, one with three bands, a gate, a safety
//! limiter, one for a sum and one for the end of a programme, stereo and in
//! place.
//!
//! The compressors and the gate are set by numbers that mean what they mean on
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
mod glue;
mod half_band;
mod limiter;
mod multiband;
mod sum_limiter;
mod true_peak_limiter;

pub use compressor::{Compressor, CompressorSettings};
pub use gate::{Gate, GateSettings};
pub use glue::{Glue, GlueAttack, GlueRelease, GlueSettings};
pub use limiter::Limiter;
pub use multiband::{BandSettings, Multiband, MultibandSettings};
pub use sum_limiter::{SumLimiter, SumLimiterSettings};
pub use true_peak_limiter::TruePeakLimiter;

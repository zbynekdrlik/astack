//! What every part of astack needs: linear ramps, peak meters and the guard
//! against broken samples.
//!
//! Numbers are `f64`. What runs in the sound thread allocates nothing, locks
//! nothing, waits for nothing and cannot panic.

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

pub mod meter;
pub mod ramp;
pub mod sanitize;
